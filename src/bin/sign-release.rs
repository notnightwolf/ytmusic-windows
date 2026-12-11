//! Signs update packages for the app's updater (see src/update_sig.rs).
//!
//!   sign-release keygen          creates the private key (once) and prints the public key
//!   sign-release sign <dir>      writes <package>.sig for every full package in
//!                                <dir>/releases.win.json
//!
//! The private key (PKCS#8, hex) is read from the environment variable
//! YTMW_UPDATE_KEY (CI) or the file %USERPROFILE%\.ytmusic-windows\update-signing-key.hex.
//! It must never be committed. Losing it means installed copies can no longer be
//! updated automatically (a new key needs a manual reinstall).

#[path = "../update_sig.rs"]
mod update_sig;

use aws_lc_rs::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::Deserialize;
use std::{env, fs, path::PathBuf, process::exit};

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct Feed {
    Assets: Vec<Asset>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct Asset {
    PackageId: String,
    Version: String,
    Type: String,
    FileName: String,
    #[serde(default)]
    SHA256: String,
}

fn key_file() -> PathBuf {
    let home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .unwrap_or_default();
    PathBuf::from(home)
        .join(".ytmusic-windows")
        .join("update-signing-key.hex")
}

fn fail(msg: &str) -> ! {
    eprintln!("sign-release: {msg}");
    exit(1)
}

fn load_key() -> Ed25519KeyPair {
    let hex = match env::var("YTMW_UPDATE_KEY") {
        Ok(k) if !k.trim().is_empty() => k,
        _ => fs::read_to_string(key_file())
            .unwrap_or_else(|e| fail(&format!("no key: set YTMW_UPDATE_KEY or create {:?} ({e})", key_file()))),
    };
    let der = update_sig::from_hex(hex.trim()).unwrap_or_else(|| fail("key is not valid hex"));
    Ed25519KeyPair::from_pkcs8(&der).unwrap_or_else(|_| fail("key is not an Ed25519 PKCS#8 key"))
}

fn keygen() {
    let path = key_file();
    if path.exists() {
        fail(&format!(
            "{path:?} already exists; delete it only if you really want a new key"
        ));
    }
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap_or_else(|_| fail("key generation failed"));
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap_or_else(|e| fail(&e.to_string()));
    fs::write(&path, update_sig::to_hex(pkcs8.as_ref())).unwrap_or_else(|e| fail(&e.to_string()));
    println!("Private key written to {path:?} (back it up, never commit it).");
    println!("Public key for src/update_sig.rs:");
    println!("{}", update_sig::to_hex(pair.public_key().as_ref()));
}

fn sign(dir: PathBuf) {
    let pair = load_key();
    let public = update_sig::to_hex(pair.public_key().as_ref());
    if public != update_sig::PUBLIC_KEY_HEX {
        fail("this key does not match PUBLIC_KEY_HEX in src/update_sig.rs");
    }
    let feed_path = dir.join("releases.win.json");
    let feed: Feed =
        serde_json::from_str(&fs::read_to_string(&feed_path).unwrap_or_else(|e| fail(&format!("{feed_path:?}: {e}"))))
            .unwrap_or_else(|e| fail(&format!("{feed_path:?}: {e}")));
    let mut count = 0;
    for a in feed.Assets.iter().filter(|a| a.Type.eq_ignore_ascii_case("full")) {
        if a.SHA256.is_empty() {
            fail(&format!("{} has no SHA256 in the feed", a.FileName));
        }
        let msg = update_sig::message(&a.PackageId, &a.Version, &a.FileName, &a.SHA256);
        let sig = update_sig::to_hex(pair.sign(&msg).as_ref());
        fs::write(dir.join(format!("{}.sig", a.FileName)), &sig).unwrap_or_else(|e| fail(&e.to_string()));
        println!("signed {}", a.FileName);
        count += 1;
    }
    if count == 0 {
        fail("no full packages in the feed");
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd] if cmd == "keygen" => keygen(),
        [cmd, dir] if cmd == "sign" => sign(PathBuf::from(dir)),
        _ => fail("usage: sign-release keygen | sign-release sign <releases dir>"),
    }
}
