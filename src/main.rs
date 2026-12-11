// No console window for Windows release builds.
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod config;
mod discord;
mod icon;
mod icon_image;
mod install;
mod last_track;
mod media;
mod single_instance;
mod taskbar;
mod update_sig;
mod updater;
#[cfg(all(target_os = "windows", target_env = "gnu"))]
mod webview2_shim;

use config::{Config, Paths};
use discord::Discord;
use last_track::{LastTrack, Tracker};
use media::{Media, PlayerState};
use serde::{Deserialize, Serialize};
use souvlaki::{MediaControlEvent, SeekDirection};
use tao::{
    dpi::{LogicalSize, PhysicalPosition},
    event::{Event, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Icon as WindowIcon, Theme, Window, WindowBuilder},
};
use taskbar::{Progress, Taskbar, ThumbButton};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem},
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

const APP_NAME: &str = "YouTube Music";
const INJECT_JS: &str = include_str!("web/inject.js");
const ADBLOCK_JS: &str = include_str!("web/adblock.js");
const SETTINGS_JS: &str = include_str!("web/settings.js");

/// Events that reach the event loop from other threads/callbacks.
#[derive(Debug)]
enum UserEvent {
    /// IPC message; `bool`: it came from music.youtube.com.
    Ipc(String, bool),
    Menu(MenuEvent),
    Tray(TrayIconEvent),
    Media(MediaControlEvent),
    /// Another instance was started: show the window.
    Activate,
    /// The updater's status changed.
    Update(updater::Status),
    /// Button in the taskbar thumbnail preview.
    Thumb(ThumbButton),
}

/// Messages from the injected JavaScript.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum IpcMessage {
    State(PlayerState),
    /// Current track with playlist and position (for "resume last track").
    Track {
        video_id: String,
        playlist_id: Option<String>,
        position: f64,
        duration: f64,
        playing: bool,
    },
    /// The settings dialog asks for the current values.
    #[serde(rename = "settings_get")]
    SettingsGet,
    /// A setting was toggled in the dialog.
    Setting {
        key: String,
        value: bool,
    },
    /// "Check for updates" in the dialog.
    #[serde(rename = "update_check")]
    UpdateCheck,
    /// "Restart to update" in the dialog.
    #[serde(rename = "update_restart")]
    UpdateRestart,
}

/// What the settings dialog (settings.js) shows.
#[derive(Debug, Serialize)]
struct SettingsView {
    adblock: bool,
    close_to_tray: bool,
    resume_last_track: bool,
    taskbar_progress: bool,
    discord_rpc: bool,
    auto_update: bool,
    /// The taskbar progress bar only exists on Windows.
    taskbar_available: bool,
    version: &'static str,
    /// The GitHub repository (Cargo.toml `repository`), for the GitHub button.
    repo_url: &'static str,
    /// Installed app with an update source.
    update_supported: bool,
    update_status: String,
    update_ready: bool,
}

/// Commands for the player in the WebView.
enum Cmd {
    PlayPause,
    Play,
    Pause,
    Next,
    Previous,
    SeekBy(f64),
    SeekTo(f64),
}

impl Cmd {
    fn js(&self) -> String {
        let call = match self {
            Cmd::PlayPause => "playPause()".to_string(),
            Cmd::Play => "play()".to_string(),
            Cmd::Pause => "pause()".to_string(),
            Cmd::Next => "next()".to_string(),
            Cmd::Previous => "previous()".to_string(),
            Cmd::SeekBy(d) => format!("seekBy({d})"),
            Cmd::SeekTo(t) => format!("seekTo({t})"),
        };
        format!("window.__ytmw && window.__ytmw.{call};")
    }
}

struct TrayMenu {
    menu: Menu,
    /// Only in the menu while an update is ready.
    update: MenuItem,
    update_separator: PredefinedMenuItem,
    update_shown: bool,
    now_playing: MenuItem,
    settings: MenuItem,
    play_pause: MenuItem,
    next: MenuItem,
    previous: MenuItem,
    reload: MenuItem,
    quit: MenuItem,
}

impl TrayMenu {
    fn new() -> Self {
        let mut m = Self {
            menu: Menu::new(),
            update: MenuItem::new("Restart to update", true, None),
            update_separator: PredefinedMenuItem::separator(),
            update_shown: false,
            now_playing: MenuItem::new("Nothing playing", false, None),
            settings: MenuItem::new("Settings", true, None),
            play_pause: MenuItem::new("Play / Pause", true, None),
            next: MenuItem::new("Next track", true, None),
            previous: MenuItem::new("Previous track", true, None),
            reload: MenuItem::new("Reload", true, None),
            quit: MenuItem::new("Quit", true, None),
        };
        m.build_menu();
        m
    }

    fn build_menu(&mut self) {
        let sep = || PredefinedMenuItem::separator();
        let _ = self.menu.append_items(&[
            &self.now_playing,
            &sep(),
            &self.play_pause,
            &self.next,
            &self.previous,
            &sep(),
            &self.settings,
            &self.reload,
            &sep(),
            &self.quit,
        ]);
    }

    /// Shows "Restart to update to X" at the top while an update is ready.
    fn show_update(&mut self, version: Option<&str>) {
        match version {
            Some(v) => {
                self.update.set_text(format!("Restart to update to {v}"));
                if !self.update_shown {
                    let _ = self.menu.insert_items(&[&self.update, &self.update_separator], 0);
                    self.update_shown = true;
                }
            }
            None if self.update_shown => {
                let _ = self.menu.remove(&self.update);
                let _ = self.menu.remove(&self.update_separator);
                self.update_shown = false;
            }
            None => {}
        }
    }
}

struct App {
    window: Window,
    webview: WebView,
    tray: Option<TrayIcon>,
    tray_menu: TrayMenu,
    media: Media,
    config: Config,
    paths: Paths,
    state: PlayerState,
    tracker: Tracker,
    /// Progress bar and thumbnail buttons on the taskbar button (None = unavailable).
    taskbar: Option<Taskbar>,
    /// Discord Rich Presence (None = off).
    discord: Option<Discord>,
    updater: updater::Updater,
    update_status: updater::Status,
}

impl App {
    fn send(&self, cmd: Cmd) {
        if let Err(e) = self.webview.evaluate_script(&cmd.js()) {
            eprintln!("[webview] Script error: {e}");
        }
    }

    fn show(&mut self) {
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
    }

    fn hide(&mut self) {
        self.remember_window();
        self.window.set_visible(false);
    }

    fn toggle_visibility(&mut self) {
        if self.window.is_visible() && !self.window.is_minimized() {
            self.hide();
        } else {
            self.show();
        }
    }

    /// Remember the window geometry in the configuration (only if visible & not maximized).
    fn remember_window(&mut self) {
        if !self.window.is_visible() || self.window.is_minimized() {
            return;
        }
        let ws = &mut self.config.window;
        ws.maximized = self.window.is_maximized();
        if !ws.maximized {
            let size: LogicalSize<f64> = self.window.inner_size().to_logical(self.window.scale_factor());
            ws.width = size.width;
            ws.height = size.height;
            if let Ok(pos) = self.window.outer_position() {
                ws.x = Some(pos.x);
                ws.y = Some(pos.y);
            }
        }
    }

    fn save(&mut self) {
        self.remember_window();
        self.config.save(&self.paths);
        self.tracker.flush(&self.paths.last_track);
    }

    fn on_track(&mut self, track: LastTrack, playing: bool) {
        if let Some(t) = self.taskbar.as_ref().filter(|_| self.config.taskbar_progress) {
            t.set_progress(Progress::from_track(track.position, track.duration, playing));
        }
        self.tracker.update(track, !playing, &self.paths.last_track);
    }

    fn settings_view(&self) -> SettingsView {
        SettingsView {
            adblock: self.config.adblock,
            close_to_tray: self.config.close_to_tray,
            resume_last_track: self.config.resume_last_track,
            taskbar_progress: self.config.taskbar_progress,
            discord_rpc: self.config.discord_rpc,
            auto_update: self.config.auto_update,
            taskbar_available: cfg!(target_os = "windows"),
            version: env!("CARGO_PKG_VERSION"),
            repo_url: env!("CARGO_PKG_REPOSITORY"),
            update_supported: self.update_status.supported(),
            update_status: self.update_status.text(),
            update_ready: matches!(self.update_status, updater::Status::Ready(_)),
        }
    }

    /// Send the current values to the settings dialog (it shows them if it is open).
    fn push_settings(&self) {
        let Ok(json) = serde_json::to_string(&self.settings_view()) else {
            return;
        };
        let _ = self.webview.evaluate_script(&format!(
            "window.__ytmwSettings && window.__ytmwSettings.update({json});"
        ));
    }

    fn open_settings(&mut self) {
        self.show();
        let _ = self
            .webview
            .evaluate_script("window.__ytmwSettings && window.__ytmwSettings.open();");
    }

    /// Apply a setting from the dialog. Unknown keys are ignored.
    fn set_setting(&mut self, key: &str, value: bool) {
        match key {
            "adblock" if value != self.config.adblock => return self.set_adblock(value),
            "adblock" => {}
            "close_to_tray" => self.config.close_to_tray = value,
            "resume_last_track" => self.config.resume_last_track = value,
            "taskbar_progress" => {
                self.config.taskbar_progress = value;
                self.apply_taskbar_setting();
            }
            "auto_update" => {
                self.config.auto_update = value;
                self.updater.set_enabled(value);
            }
            "discord_rpc" => {
                self.config.discord_rpc = value;
                self.discord = start_discord(&self.config);
                if let Some(d) = &self.discord {
                    d.update(&self.state);
                }
            }
            _ => return eprintln!("[settings] Unknown key: {key}"),
        }
        self.config.save(&self.paths);
        self.push_settings();
    }

    fn set_adblock(&mut self, on: bool) {
        self.config.adblock = on;
        self.config.save(&self.paths);
        // Applies to this session right away; after a restart the value comes from config.json.
        let flag = if on { "1" } else { "0" };
        self.reload_page(&format!(
            "try {{ sessionStorage.setItem('ytmw-adblock', '{flag}'); }} catch (_) {{}}"
        ));
    }

    /// Reloads the page without YouTube Music's "Reload site?" prompt. `before` runs first.
    /// Without inject.js (broken page) a plain reload, which may ask.
    fn reload_page(&self, before: &str) {
        let script = format!(
            "{before} if (window.__ytmw && window.__ytmw.reload) window.__ytmw.reload(); else location.reload();"
        );
        if self.webview.evaluate_script(&script).is_err() {
            let _ = self.webview.reload();
        }
    }

    /// Turning the bar off hides it right away; turned on, the next track report shows it.
    fn apply_taskbar_setting(&mut self) {
        if let Some(t) = self.taskbar.as_ref().filter(|_| !self.config.taskbar_progress) {
            t.set_progress(Progress::Hidden);
        }
    }

    fn on_state(&mut self, s: PlayerState) {
        let label = s.display();
        let title_changed = label != self.state.display() || s.playing != self.state.playing;
        self.media.update(&s);
        if let Some(d) = &self.discord {
            d.update(&s);
        }
        if let Some(t) = &self.taskbar {
            t.set_playing(s.playing);
        }
        self.state = s;

        if title_changed {
            self.window
                .set_title(&window_title(label.as_deref(), self.state.playing));
            self.tray_menu
                .now_playing
                .set_text(label.clone().unwrap_or_else(|| "Nothing playing".into()));
            if let Some(tray) = &self.tray {
                let _ = tray.set_tooltip(Some(label.unwrap_or_else(|| APP_NAME.into())));
            }
        }
        self.tray_menu
            .play_pause
            .set_text(if self.state.playing { "Pause" } else { "Play" });
    }

    /// The DPI changed (e.g. the window was moved to another monitor):
    /// set the icons again at the matching pixel size.
    fn on_scale_changed(&mut self) {
        apply_window_icons(&self.window);
        if let (Some(tray), Some(icon)) = (&self.tray, tray_icon_image(&self.window)) {
            let _ = tray.set_icon(Some(icon));
        }
    }

    fn on_media(&mut self, ev: MediaControlEvent, control_flow: &mut ControlFlow) {
        match ev {
            MediaControlEvent::Toggle => self.send(Cmd::PlayPause),
            MediaControlEvent::Play => self.send(Cmd::Play),
            MediaControlEvent::Pause | MediaControlEvent::Stop => self.send(Cmd::Pause),
            MediaControlEvent::Next => self.send(Cmd::Next),
            MediaControlEvent::Previous => self.send(Cmd::Previous),
            MediaControlEvent::Seek(dir) => self.send(Cmd::SeekBy(signed(dir, 10.0))),
            MediaControlEvent::SeekBy(dir, d) => self.send(Cmd::SeekBy(signed(dir, d.as_secs_f64()))),
            MediaControlEvent::SetPosition(p) => self.send(Cmd::SeekTo(p.0.as_secs_f64())),
            MediaControlEvent::Raise => self.show(),
            MediaControlEvent::Quit => self.quit(control_flow),
            _ => {}
        }
    }

    fn on_menu(&mut self, id: &MenuId, control_flow: &mut ControlFlow) {
        let m = &self.tray_menu;
        if id == m.play_pause.id() {
            self.send(Cmd::PlayPause);
        } else if id == m.next.id() {
            self.send(Cmd::Next);
        } else if id == m.previous.id() {
            self.send(Cmd::Previous);
        } else if id == m.reload.id() {
            self.reload_page("");
        } else if id == m.settings.id() {
            self.open_settings();
        } else if id == m.update.id() {
            self.restart_to_update(control_flow);
        } else if id == m.quit.id() {
            self.quit(control_flow);
        }
    }

    fn on_close_requested(&mut self, control_flow: &mut ControlFlow) {
        if self.config.close_to_tray && self.tray.is_some() {
            self.hide();
            self.config.save(&self.paths);
            self.tracker.flush(&self.paths.last_track);
        } else {
            self.quit(control_flow);
        }
    }

    fn on_update_status(&mut self, status: updater::Status) {
        let ready = match &status {
            updater::Status::Ready(v) => Some(v.as_str()),
            _ => None,
        };
        self.tray_menu.show_update(ready);
        self.update_status = status;
        self.push_settings();
    }

    /// Installs a ready update right away and starts the app again.
    fn restart_to_update(&mut self, control_flow: &mut ControlFlow) {
        self.save();
        if self.updater.apply_on_exit(true) {
            self.quit(control_flow);
        } else {
            self.on_update_status(updater::Status::Failed("could not start the updater".into()));
        }
    }

    fn quit(&mut self, control_flow: &mut ControlFlow) {
        // A ready update is installed by Velopack once the app has exited (no restart).
        if self.updater.is_ready() {
            self.updater.apply_on_exit(false);
        }
        self.save();
        // Remove the tray icon before quitting so no "ghost icon" is left behind.
        self.tray.take();
        *control_flow = ControlFlow::Exit;
    }
}

/// Rough detection of ad/tracking addresses (host suffixes).
fn is_ad_url(url: &str) -> bool {
    const AD_HOSTS: &[&str] = &[
        "doubleclick.net",
        "googlesyndication.com",
        "googleadservices.com",
        "googletagservices.com",
        "google-analytics.com",
        "imasdk.googleapis.com",
    ];
    let Some(rest) = url.split_once("://").map(|(_, r)| r) else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    AD_HOSTS.iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// Window title: the app name always comes first so it does not move when the track
/// changes, then a play/pause symbol (also visible in the taskbar preview and Alt+Tab).
/// "❚❚" instead of "⏸": Windows draws U+23F8 as a boxed emoji-style symbol.
fn window_title(label: Option<&str>, playing: bool) -> String {
    let symbol = if playing { "\u{25B6}" } else { "\u{275A}\u{275A}" };
    label.map_or(APP_NAME.to_string(), |l| format!("{APP_NAME}  {symbol}  {l}"))
}

fn signed(dir: SeekDirection, secs: f64) -> f64 {
    match dir {
        SeekDirection::Forward => secs,
        SeekDirection::Backward => -secs,
    }
}

fn window_icon(size: u32) -> Option<WindowIcon> {
    WindowIcon::from_rgba(icon::rgba(size), size, size).ok()
}

/// Sets the window icons at the pixel size matching the window's DPI.
/// Windows: small icon (title bar, 16 pt) and big icon (ICON_BIG) separately.
/// The Windows 11 taskbar draws ICON_BIG at 24 pt (measured: 36 px at 150 %), not at
/// the classic 32 pt. With exactly 24 pt it does not have to rescale.
#[cfg(target_os = "windows")]
fn apply_window_icons(window: &Window) {
    use tao::platform::windows::WindowExtWindows;
    let scale = window.scale_factor();
    window.set_window_icon(window_icon(icon::px(16, scale)));
    window.set_taskbar_icon(window_icon(icon::px(24, scale)));
}

#[cfg(not(target_os = "windows"))]
fn apply_window_icons(window: &Window) {
    window.set_window_icon(window_icon(128));
}

/// Tray icon: on Windows at the size of small system icons (system DPI = primary monitor).
fn tray_icon_image(window: &Window) -> Option<tray_icon::Icon> {
    let size = if cfg!(target_os = "windows") {
        let scale = window
            .primary_monitor()
            .map_or(window.scale_factor(), |m| m.scale_factor());
        icon::px(16, scale)
    } else {
        128
    };
    tray_icon::Icon::from_rgba(icon::rgba(size), size, size).ok()
}

fn build_window(event_loop: &tao::event_loop::EventLoopWindowTarget<UserEvent>, config: &Config) -> Window {
    let ws = &config.window;
    let mut builder = WindowBuilder::new()
        .with_title(APP_NAME)
        .with_inner_size(LogicalSize::new(ws.width.max(400.0), ws.height.max(300.0)))
        .with_min_inner_size(LogicalSize::new(400.0, 300.0))
        .with_maximized(ws.maximized)
        // YouTube Music is always dark: light caption buttons, dark menus.
        .with_theme(Some(Theme::Dark));
    if let (Some(x), Some(y)) = (ws.x, ws.y) {
        builder = builder.with_position(PhysicalPosition::new(x, y));
    }
    let window = builder
        .build(event_loop)
        .unwrap_or_else(|e| fatal(&format!("Could not create the window:\n{e}")));
    apply_window_icons(&window);
    style_title_bar(&window);
    window
}

/// Windows 11: title bar in the page's black (#030303) with its text color (#F1F1F1),
/// so it blends into the page instead of standing out as a grey strip. Older Windows
/// versions ignore the attributes.
#[cfg(target_os = "windows")]
fn style_title_bar(window: &Window) {
    use tao::platform::windows::WindowExtWindows;
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut std::ffi::c_void,
            attr: u32,
            value: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;
    // COLORREF = 0x00BBGGRR
    for (attr, color) in [(DWMWA_CAPTION_COLOR, 0x0003_0303u32), (DWMWA_TEXT_COLOR, 0x00F1_F1F1)] {
        // SAFETY: valid window handle, value points to a u32 of the given size.
        unsafe { DwmSetWindowAttribute(window.hwnd() as _, attr, &color as *const u32 as *const _, 4) };
    }
}

#[cfg(not(target_os = "windows"))]
fn style_title_bar(_window: &Window) {}

/// Starts the Discord presence if it is enabled.
fn start_discord(config: &Config) -> Option<Discord> {
    config
        .discord_rpc
        .then(|| Discord::new(config::DISCORD_CLIENT_ID.to_string()))
}

/// Track to resume on start: only if enabled and the start URL is the normal
/// home page (a custom start URL takes precedence).
fn resume_track(config: &Config, saved: Option<&LastTrack>) -> Option<LastTrack> {
    let default_start = config.start_url.trim_end_matches('/') == config::DEFAULT_URL.trim_end_matches('/');
    (config.resume_last_track && default_start)
        .then(|| saved.cloned())
        .flatten()
}

fn build_webview(
    window: &Window,
    web_context: &mut WebContext,
    config: &Config,
    resume: Option<&LastTrack>,
    proxy: EventLoopProxy<UserEvent>,
) -> WebView {
    let start_url = resume.map_or_else(|| config.start_url.clone(), LastTrack::url);
    let builder = WebViewBuilder::new_with_web_context(web_context).with_url(&start_url);
    let builder = match resume {
        Some(track) => builder.with_initialization_script(track.resume_script()),
        None => builder,
    };
    // Only set a custom user agent when needed (see config::DEFAULT_USER_AGENT).
    let builder = match config.user_agent() {
        Some(ua) => builder.with_user_agent(ua),
        None => builder,
    };
    let builder = builder
        .with_initialization_script(format!("window.__YTMW_ADBLOCK_DEFAULT = {};", config.adblock))
        .with_initialization_script(ADBLOCK_JS)
        .with_initialization_script(INJECT_JS)
        .with_initialization_script(SETTINGS_JS)
        .with_autoplay(true)
        .with_devtools(cfg!(debug_assertions))
        .with_ipc_handler(move |req| {
            let trusted = req.uri().host() == Some("music.youtube.com");
            let _ = proxy.send_event(UserEvent::Ipc(req.body().clone(), trusted));
        })
        // Block navigations to ad servers (e.g. ad iframes).
        .with_navigation_handler({
            let adblock = config.adblock;
            move |url| !(adblock && is_ad_url(&url))
        })
        // Open links that would open a new window (e.g. external links)
        // in the system's default browser.
        .with_new_window_req_handler(|url, _features| {
            if is_ad_url(&url) {
                return NewWindowResponse::Deny;
            }
            if url.starts_with("http://") || url.starts_with("https://") {
                if let Err(e) = open::that_detached(&url) {
                    eprintln!("[webview] Could not open {url}: {e}");
                }
            }
            NewWindowResponse::Deny
        });

    #[cfg(not(target_os = "linux"))]
    let webview = builder.build(window);

    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().unwrap_or_else(|| fatal("GTK container missing"));
        builder.build_gtk(vbox)
    };

    webview.unwrap_or_else(|e| {
        fatal(&format!(
            "Could not create the WebView:\n{e}\n\n\
             On Windows the Microsoft Edge WebView2 Runtime is required \
             (https://developer.microsoft.com/microsoft-edge/webview2/)."
        ))
    })
}

fn build_tray(menu: &TrayMenu, window: &Window) -> Option<TrayIcon> {
    let icon = tray_icon_image(window)?;
    match TrayIconBuilder::new()
        .with_menu(Box::new(menu.menu.clone()))
        .with_menu_on_left_click(false)
        .with_tooltip(APP_NAME)
        .with_icon(icon)
        .build()
    {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("[tray] Tray icon unavailable: {e}");
            None
        }
    }
}

/// macOS needs an application menu for Cmd+C/V/Q etc. to work.
#[cfg(target_os = "macos")]
fn install_macos_menu() -> Menu {
    use tray_icon::menu::Submenu;
    let menu = Menu::new();
    let app = Submenu::with_items(
        APP_NAME,
        true,
        &[
            &PredefinedMenuItem::about(None, None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::hide(None),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::quit(None),
        ],
    )
    .unwrap();
    let edit = Submenu::with_items(
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(None),
            &PredefinedMenuItem::redo(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ],
    )
    .unwrap();
    let window = Submenu::with_items(
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(None),
            &PredefinedMenuItem::fullscreen(None),
        ],
    )
    .unwrap();
    let _ = menu.append_items(&[&app, &edit, &window]);
    menu.init_for_nsapp();
    menu
}

#[cfg(target_os = "windows")]
fn native_handle(window: &Window) -> Option<*mut std::ffi::c_void> {
    use tao::platform::windows::WindowExtWindows;
    Some(window.hwnd() as *mut std::ffi::c_void)
}

#[cfg(not(target_os = "windows"))]
fn native_handle(_window: &Window) -> Option<*mut std::ffi::c_void> {
    None
}

/// Exits the app with an error message. On Windows as a message box, since the
/// release .exe has no console.
fn fatal(msg: &str) -> ! {
    eprintln!("[error] {msg}");
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (text, caption) = (wide(msg), wide(APP_NAME));
        // MB_OK | MB_ICONERROR
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), 0x10) };
    }
    std::process::exit(1)
}

fn main() {
    // Velopack hooks (install/uninstall) first: they exit right away.
    install::startup();
    let paths = Paths::resolve();
    // If an instance with this data directory is already running, it brings its window to the front.
    let instance = match single_instance::acquire(&paths.webview_data) {
        single_instance::Instance::Primary(guard) => guard,
        single_instance::Instance::Secondary => return,
    };
    let config = Config::load(&paths);

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();

    // Forward tray/menu callbacks into the event loop.
    {
        let proxy = event_loop.create_proxy();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e| {
            let _ = proxy.send_event(UserEvent::Menu(e));
        })));
        let proxy = event_loop.create_proxy();
        TrayIconEvent::set_event_handler(Some(move |e| {
            let _ = proxy.send_event(UserEvent::Tray(e));
        }));
        let proxy = event_loop.create_proxy();
        instance.on_activate(move || {
            let _ = proxy.send_event(UserEvent::Activate);
        });
    }

    let window = build_window(&event_loop, &config);
    let mut web_context = WebContext::new(Some(paths.webview_data.clone()));
    let saved_track = LastTrack::load(&paths.last_track);
    let resume = resume_track(&config, saved_track.as_ref());
    let webview = build_webview(
        &window,
        &mut web_context,
        &config,
        resume.as_ref(),
        event_loop.create_proxy(),
    );

    let media = {
        let proxy = event_loop.create_proxy();
        Media::new(native_handle(&window), move |e| {
            let _ = proxy.send_event(UserEvent::Media(e));
        })
    };

    #[cfg(target_os = "macos")]
    let _app_menu = install_macos_menu();

    let discord = start_discord(&config);
    let taskbar = {
        let proxy = event_loop.create_proxy();
        Taskbar::new(&window, move |b| {
            let _ = proxy.send_event(UserEvent::Thumb(b));
        })
    };
    let tray_menu = TrayMenu::new();
    let updater = {
        let proxy = event_loop.create_proxy();
        let spec = config.update_source.as_deref().or(config::UPDATE_SOURCE);
        updater::Updater::start(spec, config.auto_update, move |s| {
            let _ = proxy.send_event(UserEvent::Update(s));
        })
    };
    let mut app = App {
        window,
        webview,
        tray: None,
        tray_menu,
        media,
        config,
        paths,
        state: PlayerState::default(),
        tracker: Tracker::new(saved_track),
        taskbar,
        discord,
        updater,
        update_status: updater::Status::Idle,
    };

    event_loop.run(move |event, _target, control_flow| {
        *control_flow = ControlFlow::Wait;
        // The WebContext has to live as long as the WebView.
        let _ = &web_context;

        match event {
            Event::NewEvents(StartCause::Init) => {
                // Create the tray only after the event loop has started (required on macOS).
                app.tray = build_tray(&app.tray_menu, &app.window);
            }
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => app.on_close_requested(control_flow),
                WindowEvent::Moved(_) | WindowEvent::Resized(_) => app.remember_window(),
                WindowEvent::ScaleFactorChanged { .. } => app.on_scale_changed(),
                _ => {}
            },
            Event::UserEvent(UserEvent::Ipc(body, trusted)) => match serde_json::from_str::<IpcMessage>(&body) {
                Ok(IpcMessage::State(s)) => app.on_state(s),
                Ok(IpcMessage::Track {
                    video_id,
                    playlist_id,
                    position,
                    duration,
                    playing,
                }) => app.on_track(
                    LastTrack {
                        video_id,
                        playlist_id,
                        position,
                        duration,
                    },
                    playing,
                ),
                Ok(IpcMessage::SettingsGet) => app.push_settings(),
                // Only the YouTube Music page itself may change settings.
                Ok(IpcMessage::Setting { key, value }) if trusted => app.set_setting(&key, value),
                Ok(IpcMessage::Setting { key, .. }) => eprintln!("[ipc] Ignored setting {key} from a foreign page"),
                Ok(IpcMessage::UpdateCheck) if trusted => app.updater.check_now(),
                Ok(IpcMessage::UpdateRestart) if trusted => app.restart_to_update(control_flow),
                Ok(IpcMessage::UpdateCheck | IpcMessage::UpdateRestart) => {
                    eprintln!("[ipc] Ignored update command from a foreign page")
                }
                Err(e) => eprintln!("[ipc] Unknown message ({e}): {body}"),
            },
            Event::UserEvent(UserEvent::Menu(e)) => app.on_menu(&e.id, control_flow),
            Event::UserEvent(UserEvent::Media(e)) => app.on_media(e, control_flow),
            Event::UserEvent(UserEvent::Activate) => app.show(),
            Event::UserEvent(UserEvent::Update(s)) => app.on_update_status(s),
            Event::UserEvent(UserEvent::Thumb(b)) => app.send(match b {
                ThumbButton::Previous => Cmd::Previous,
                ThumbButton::PlayPause => Cmd::PlayPause,
                ThumbButton::Next => Cmd::Next,
            }),
            Event::UserEvent(UserEvent::Tray(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            })) => app.toggle_visibility(),
            Event::UserEvent(UserEvent::Tray(TrayIconEvent::DoubleClick { .. })) => app.show(),
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => app.show(),
            _ => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_state_parses() {
        let json = r#"{"type":"state","title":"Song","artist":"Band","album":"LP","artwork":"","playing":true,"position":12.5,"duration":200}"#;
        let Ok(IpcMessage::State(s)) = serde_json::from_str(json) else {
            panic!("not a state")
        };
        assert_eq!(s.display().as_deref(), Some("Song – Band"));
        assert!(s.playing);
    }

    #[test]
    fn ipc_track_parses() {
        let json = r#"{"type":"track","video_id":"k2qgadSvNyU","playlist_id":"LM","position":95.5,"duration":225,"playing":false}"#;
        let Ok(IpcMessage::Track {
            video_id,
            playlist_id,
            playing,
            ..
        }) = serde_json::from_str(json)
        else {
            panic!("not a track")
        };
        assert_eq!(
            (video_id.as_str(), playlist_id.as_deref(), playing),
            ("k2qgadSvNyU", Some("LM"), false)
        );
        let json = r#"{"type":"track","video_id":"x","playlist_id":null,"position":0,"duration":0,"playing":true}"#;
        assert!(matches!(
            serde_json::from_str(json),
            Ok(IpcMessage::Track { playlist_id: None, .. })
        ));
    }

    #[test]
    fn resume_only_with_default_start() {
        let saved = LastTrack {
            video_id: "k2qgadSvNyU".into(),
            playlist_id: None,
            position: 1.0,
            duration: 9.0,
        };
        let mut c = Config::default();
        assert!(resume_track(&c, Some(&saved)).is_some());
        c.start_url = "https://music.youtube.com".into(); // without trailing slash: same home page
        assert!(resume_track(&c, Some(&saved)).is_some());
        c.start_url = "https://music.youtube.com/library".into();
        assert!(resume_track(&c, Some(&saved)).is_none());
        c = Config {
            resume_last_track: false,
            ..Config::default()
        };
        assert!(resume_track(&c, Some(&saved)).is_none());
    }

    #[test]
    fn window_title_app_first() {
        assert_eq!(window_title(None, true), "YouTube Music");
        assert_eq!(
            window_title(Some("Song – Band"), true),
            "YouTube Music  \u{25B6}  Song – Band"
        );
        assert_eq!(
            window_title(Some("Song – Band"), false),
            "YouTube Music  \u{275A}\u{275A}  Song – Band"
        );
    }

    #[test]
    fn ipc_settings_parse() {
        assert!(matches!(
            serde_json::from_str(r#"{"type":"settings_get"}"#),
            Ok(IpcMessage::SettingsGet)
        ));
        let json = r#"{"type":"setting","key":"close_to_tray","value":false}"#;
        let Ok(IpcMessage::Setting { key, value }) = serde_json::from_str(json) else {
            panic!("not a setting")
        };
        assert_eq!((key.as_str(), value), ("close_to_tray", false));
        // Booleans only: anything else is not even accepted.
        assert!(serde_json::from_str::<IpcMessage>(r#"{"type":"setting","key":"start_url","value":"x"}"#).is_err());
    }

    #[test]
    fn cmd_js() {
        assert_eq!(Cmd::SeekBy(-10.0).js(), "window.__ytmw && window.__ytmw.seekBy(-10);");
    }

    #[test]
    fn ad_urls() {
        assert!(is_ad_url("https://googleads.g.doubleclick.net/pagead/id"));
        assert!(is_ad_url("https://tpc.googlesyndication.com/x"));
        assert!(!is_ad_url("https://music.youtube.com/watch?v=abc"));
        assert!(!is_ad_url("https://notdoubleclick.net/"));
        assert!(!is_ad_url("about:blank"));
    }
}
