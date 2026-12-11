//! Automatic updates through Velopack (only in the installed app).
//!
//! A background thread checks the update source shortly after start and then every
//! 6 hours (or on request). A new version is only downloaded after its signature
//! (`update_sig.rs`) checked out, and it is never installed mid-song: it is applied when
//! the app quits ("Quit" in the tray) or right away via "Restart to update". If the app
//! is ended some other way, Velopack applies the downloaded package on the next start.

use crate::update_sig;
use std::{
    sync::{
        mpsc::{self, RecvTimeoutError, Sender},
        Arc, Mutex,
    },
    time::Duration,
};
use velopack::{
    sources::{AutoSource, GithubSource, UpdateSource},
    UpdateCheck, UpdateInfo, UpdateManager, UpdateOptions, VelopackAsset,
};

const FIRST_CHECK: Duration = Duration::from_secs(15);
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// What the settings dialog shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Portable .exe / `cargo run`: Velopack has no install to update.
    NotInstalled,
    /// No update source configured.
    NoSource,
    Idle,
    Checking,
    UpToDate,
    Downloading(String),
    /// Downloaded and verified, applied on quit/restart.
    Ready(String),
    Failed(String),
}

impl Status {
    pub fn text(&self) -> String {
        match self {
            Status::NotInstalled => "Updates only in the installed app".into(),
            Status::NoSource => "No update source configured".into(),
            Status::Idle => String::new(),
            Status::Checking => "Checking for updates…".into(),
            Status::UpToDate => "Up to date".into(),
            Status::Downloading(v) => format!("Downloading version {v}…"),
            Status::Ready(v) => format!("Version {v} is ready"),
            Status::Failed(e) => format!("Update failed: {e}"),
        }
    }

    /// Updates can run at all (installed and a source is set).
    pub fn supported(&self) -> bool {
        !matches!(self, Status::NotInstalled | Status::NoSource)
    }
}

enum Cmd {
    CheckNow,
    SetEnabled(bool),
}

pub struct Updater {
    tx: Option<Sender<Cmd>>,
    /// Verified, downloaded update waiting to be applied.
    ready: Arc<Mutex<Option<(UpdateManager, VelopackAsset)>>>,
}

/// `spec`: GitHub repository URL (https://github.com/owner/repo), another URL or a
/// local folder with releases.win.json (testing).
fn source(spec: &str) -> Box<dyn UpdateSource> {
    if spec.starts_with("https://github.com/") {
        Box::new(GithubSource::new(spec, None, false))
    } else {
        Box::new(AutoSource::new(spec))
    }
}

impl Updater {
    /// `notify` is called from the background thread on every status change.
    pub fn start(spec: Option<&str>, enabled: bool, notify: impl Fn(Status) + Send + 'static) -> Self {
        let ready = Arc::new(Mutex::new(None));
        let Some(spec) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
            notify(Status::NoSource);
            return Self { tx: None, ready };
        };
        // Full packages only: Velopack does not check a package rebuilt from deltas
        // against the (signed) hash of the full release.
        let options = UpdateOptions {
            MaximumDeltasBeforeFallback: -1,
            ..Default::default()
        };
        let manager = match UpdateManager::new_boxed(source(spec), Some(options), None) {
            Ok(m) => m,
            Err(_) => {
                notify(Status::NotInstalled);
                return Self { tx: None, ready };
            }
        };
        let signatures = source(spec);
        let (tx, rx) = mpsc::channel();
        let ready_bg = ready.clone();
        std::thread::Builder::new()
            .name("updater".into())
            .spawn(move || {
                notify(Status::Idle);
                let mut enabled = enabled;
                let mut wait = FIRST_CHECK;
                loop {
                    let manual = match rx.recv_timeout(wait) {
                        Ok(Cmd::CheckNow) => true,
                        Ok(Cmd::SetEnabled(on)) => {
                            enabled = on;
                            continue;
                        }
                        Err(RecvTimeoutError::Timeout) => false,
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    wait = INTERVAL;
                    if (!enabled && !manual) || ready_bg.lock().unwrap().is_some() {
                        continue;
                    }
                    notify(Status::Checking);
                    let status = match check_and_download(&manager, signatures.as_ref(), &notify) {
                        Ok(Some(asset)) => {
                            let version = asset.Version.clone();
                            *ready_bg.lock().unwrap() = Some((manager.clone(), asset));
                            Status::Ready(version)
                        }
                        Ok(None) => Status::UpToDate,
                        Err(e) => {
                            eprintln!("[update] {e}");
                            Status::Failed(e)
                        }
                    };
                    notify(status);
                }
            })
            .expect("could not start the updater thread");
        Self { tx: Some(tx), ready }
    }

    pub fn check_now(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::CheckNow);
        }
    }

    pub fn set_enabled(&self, on: bool) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Cmd::SetEnabled(on));
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready.lock().unwrap().is_some()
    }

    /// Hands a ready update to Velopack's updater, which installs it once this process
    /// has exited (`restart`: and starts the app again). The caller then quits normally.
    pub fn apply_on_exit(&self, restart: bool) -> bool {
        let Some((manager, asset)) = self.ready.lock().unwrap().take() else {
            return false;
        };
        match manager.wait_exit_then_apply_updates(&asset, true, restart, Vec::<String>::new()) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("[update] Could not apply {}: {e}", asset.Version);
                false
            }
        }
    }
}

/// Returns the downloaded, verified package, or None if there is no newer version.
fn check_and_download(
    manager: &UpdateManager,
    signatures: &dyn UpdateSource,
    notify: &dyn Fn(Status),
) -> Result<Option<VelopackAsset>, String> {
    let info = match manager.check_for_updates().map_err(|e| format!("check failed ({e})"))? {
        UpdateCheck::UpdateAvailable(info) => info,
        UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty => return Ok(None),
    };
    let target = info.TargetFullRelease.clone();
    if target.PackageId != manager.get_app_id() {
        return Err(format!("package {} does not belong to this app", target.PackageId));
    }
    verify_signature(&target, signatures)?;
    notify(Status::Downloading(target.Version.clone()));
    // Always the full package, which is what the signature covers.
    let full = UpdateInfo {
        BaseRelease: None,
        DeltasToTarget: Vec::new(),
        ..*info
    };
    manager
        .download_updates(&full, None)
        .map_err(|e| format!("download failed ({e})"))?;
    Ok(Some(target))
}

/// Downloads `<package>.sig` from the same source and checks it *before* Velopack
/// downloads (and partly unpacks) the package itself.
fn verify_signature(target: &VelopackAsset, signatures: &dyn UpdateSource) -> Result<(), String> {
    if target.SHA256.is_empty() {
        return Err("the release feed has no SHA256".into());
    }
    let sig_asset = VelopackAsset {
        FileName: format!("{}.sig", target.FileName),
        ..Default::default()
    };
    let tmp = std::env::temp_dir().join(format!("ytmw-update-{}.sig", std::process::id()));
    let downloaded = signatures.download_release_entry(&sig_asset, &tmp, None);
    let sig = std::fs::read_to_string(&tmp);
    let _ = std::fs::remove_file(&tmp);
    let sig = match (downloaded, sig) {
        (Ok(()), Ok(sig)) => sig,
        (Err(e), _) => {
            eprintln!("[update] {}: {e}", sig_asset.FileName);
            return Err(format!("no signature found for version {}", target.Version));
        }
        (_, Err(e)) => {
            eprintln!("[update] {}: {e}", sig_asset.FileName);
            return Err(format!("no signature found for version {}", target.Version));
        }
    };
    let msg = update_sig::message(&target.PackageId, &target.Version, &target.FileName, &target.SHA256);
    if update_sig::verify(update_sig::PUBLIC_KEY_HEX, &msg, &sig) {
        Ok(())
    } else {
        Err(format!("invalid signature for version {}", target.Version))
    }
}
