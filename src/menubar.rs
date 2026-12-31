//! macOS menu bar integration
//!
//! Provides a system tray icon showing voxtype status with a context menu
//! for controlling recording and configuring settings.

use crate::config::{ActivationMode, Config, EngineLocation, OutputMode, TranscriptionEngine};
use crate::lock::{ChildReaper, InstanceLock};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use objc2::AnyThread;
use objc2_app_kit::{NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext, NSImage};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
    Icon, TrayIconBuilder,
};

/// Current voxtype state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoxtypeState {
    Idle,
    Recording,
    Transcribing,
    Stopped,
}

impl VoxtypeState {
    fn from_str(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "idle" => VoxtypeState::Idle,
            "recording" => VoxtypeState::Recording,
            "transcribing" => VoxtypeState::Transcribing,
            _ => VoxtypeState::Stopped,
        }
    }

    /// Emoji glyph, used as the tray *title* when SF Symbols are unavailable.
    fn icon(&self) -> &'static str {
        match self {
            VoxtypeState::Idle => "🎙",
            VoxtypeState::Recording => "🔴",
            VoxtypeState::Transcribing => "⏳",
            VoxtypeState::Stopped => "⬛",
        }
    }

    /// SF Symbol name for this state, drawn as a template image so the icon
    /// picks up the menu bar's tint in both light and dark mode.
    fn sf_symbol(&self) -> &'static str {
        match self {
            VoxtypeState::Idle => "mic",
            VoxtypeState::Recording => "waveform.circle.fill",
            VoxtypeState::Transcribing => "hourglass",
            VoxtypeState::Stopped => "mic.slash",
        }
    }

    fn status_text(&self) -> &'static str {
        match self {
            VoxtypeState::Idle => "Status: Ready",
            VoxtypeState::Recording => "Status: Recording...",
            VoxtypeState::Transcribing => "Status: Transcribing...",
            VoxtypeState::Stopped => "Status: Daemon not running",
        }
    }
}

/// Menu item IDs
mod menu_ids {
    // Recording controls
    pub const TOGGLE: &str = "toggle";
    pub const CANCEL: &str = "cancel";

    // Engine selection (actual ID will be engine_<name>)
    pub const ENGINE_PREFIX: &str = "engine_";

    // Hotkey mode
    pub const HOTKEY_PTT: &str = "hotkey_ptt";
    pub const HOTKEY_TOGGLE: &str = "hotkey_toggle";

    // Output mode
    pub const OUTPUT_TYPE: &str = "output_type";
    pub const OUTPUT_CLIPBOARD: &str = "output_clipboard";
    pub const OUTPUT_PASTE: &str = "output_paste";

    // Model prefixes (actual ID will be model_<name>)
    pub const MODEL_PREFIX: &str = "model_";

    // Utilities
    pub const DOWNLOAD_MODEL: &str = "download_model";
    pub const OPEN_CONFIG: &str = "open_config";
    pub const VIEW_LOGS: &str = "view_logs";
    pub const RESTART_DAEMON: &str = "restart_daemon";

    // Auto-start
    pub const AUTOSTART_ENABLE: &str = "autostart_enable";

    // Quit
    pub const QUIT: &str = "quit";
}

/// Read state from file
fn read_state_from_file(path: &Path) -> VoxtypeState {
    std::fs::read_to_string(path)
        .map(|s| VoxtypeState::from_str(&s))
        .unwrap_or(VoxtypeState::Stopped)
}

/// Effective daemon state: always `Stopped` when no live daemon holds the
/// lock, preventing a stale state file from displaying "Ready" after a crash.
fn read_effective_state(path: &Path) -> VoxtypeState {
    if !crate::daemon_status::is_daemon_running() {
        return VoxtypeState::Stopped;
    }
    read_state_from_file(path)
}

/// Get the voxtype binary path.
///
/// The menu bar runs inside the voxtype CLI executable itself (including
/// `voxtype-bin` inside `/Applications/Voxtype.app`), so `current_exe()`
/// works even when launched from Finder or Login Items without a shell PATH
/// (#725).
fn get_voxtype_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if exe.exists() {
            return exe;
        }
        if let Some(sibling) = exe.parent().map(|d| d.join("voxtype")) {
            if sibling.exists() {
                return sibling;
            }
        }
    }
    PathBuf::from("voxtype")
}

/// Execute voxtype command and register the child with `reaper` so it never
/// remains as a `<defunct>` zombie after exiting.
fn voxtype_cmd(args: &[&str], reaper: &ChildReaper) {
    let voxtype_path = get_voxtype_path();
    if let Ok(child) = std::process::Command::new(voxtype_path).args(args).spawn() {
        reaper.track(child);
    }
}

/// Execute voxtype command and wait for completion
fn voxtype_cmd_wait(args: &[&str]) -> bool {
    let voxtype_path = get_voxtype_path();
    std::process::Command::new(voxtype_path)
        .args(args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Open a file or URL with the default application
fn open_path(path: &str, reaper: &ChildReaper) {
    if let Ok(child) = std::process::Command::new("open").arg(path).spawn() {
        reaper.track(child);
    }
}

/// Check if LaunchAgent is installed
fn is_autostart_enabled() -> bool {
    let home = dirs::home_dir().unwrap_or_default();
    let plist = home.join("Library/LaunchAgents/io.voxtype.daemon.plist");
    plist.exists()
}

/// Update config file with new engine
fn set_engine(engine: TranscriptionEngine) -> bool {
    let path = match Config::default_path() {
        Some(p) => p,
        None => {
            tracing::error!("menubar: no config path available");
            return false;
        }
    };
    match crate::config_set::set_engine(path, engine.name()) {
        Ok(_) => true,
        Err(e) => {
            tracing::error!("menubar: could not set engine: {}", e);
            false
        }
    }
}

/// Write one key through `config_set`, the same schema-validated path that
/// backs `voxtype config set` and the TUI.
///
/// These three settings used to rewrite config.toml with regular
/// expressions, which corrupted files in two distinct ways (#576):
///
/// The output-mode replacement used `$1mode` in its replacement string. The
/// regex crate reads that as a capture group *named* `1mode`, not group 1
/// followed by literal text, so it expanded to nothing: the `[output]`
/// header and its comments were replaced by a bare ` = "clipboard"` line,
/// every key that had been under `[output]` fell into the preceding
/// section, and the daemon would not start.
///
/// The hotkey-mode replacement matched `mode = "..."` across the whole file
/// with no section scoping, so it rewrote whichever `mode` key came first,
/// which in a normal config is the one under `[output]`.
///
/// `config_set` parses the document properly, checks the key against the
/// schema, validates the result by loading it before the file is replaced,
/// and renames atomically. Neither class of bug is expressible through it,
/// and unlike this module it is compiled and tested on every platform.
fn set_config_key(key: &str, value: &str) -> bool {
    let path = match Config::default_path() {
        Some(p) => p,
        None => {
            tracing::error!("menubar: no config path available");
            return false;
        }
    };
    match crate::config_set::set_key(path, key, value) {
        Ok(_) => true,
        Err(e) => {
            tracing::error!("menubar: could not set {}: {}", key, e);
            false
        }
    }
}

/// Update config file with new output mode
fn set_output_mode(mode: OutputMode) -> bool {
    // Exhaustive on purpose: a new OutputMode variant should fail to compile
    // here until the menu offers it, rather than silently falling through.
    let mode_str = match mode {
        OutputMode::Type => "type",
        OutputMode::Clipboard => "clipboard",
        OutputMode::Paste => "paste",
        OutputMode::File => "file",
    };
    set_config_key("output.mode", mode_str)
}

/// Update config file with new hotkey mode
fn set_hotkey_mode(mode: ActivationMode) -> bool {
    let mode_str = match mode {
        ActivationMode::PushToTalk => "push_to_talk",
        ActivationMode::Toggle => "toggle",
    };
    set_config_key("hotkey.mode", mode_str)
}

/// Update config to use a specific model for an engine
fn set_model(engine_name: &str, model_name: &str) -> bool {
    set_config_key(&format!("{}.model", engine_name), model_name)
}

/// Resolve the current user's numeric UID for `launchctl gui/<uid>/...`.
fn current_uid() -> Option<String> {
    let output = std::process::Command::new("id").arg("-u").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let uid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!uid.is_empty() && uid.chars().all(|c| c.is_ascii_digit())).then_some(uid)
}

/// Spawn the daemon child with logs redirected to `~/Library/Logs/voxtype/`
/// (matching `AppLaunch`) and attach a background reaper thread so exiting
/// children never become `<defunct>` zombies (#1316).
fn spawn_reaped_daemon(runtime_dir: &Path, state_file: &Path, state_changed: Arc<AtomicBool>) {
    let voxtype_path = get_voxtype_path();
    let mut cmd = std::process::Command::new(voxtype_path);
    cmd.arg("daemon");

    let logs_dir = dirs::home_dir()
        .map(|h| h.join("Library/Logs/voxtype"))
        .unwrap_or_else(|| PathBuf::from("/tmp/voxtype"));
    if std::fs::create_dir_all(&logs_dir).is_ok() {
        if let (Ok(stdout), Ok(stderr)) = (
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(logs_dir.join("stdout.log")),
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(logs_dir.join("stderr.log")),
        ) {
            cmd.stdout(stdout).stderr(stderr);
        }
    }

    match cmd.spawn() {
        Ok(child) => {
            crate::lock::spawn_daemon_reaper(
                child,
                runtime_dir.to_path_buf(),
                Some(state_file.to_path_buf()),
                Some(state_changed),
            );
        }
        Err(e) => {
            tracing::error!("menubar: failed to spawn daemon: {}", e);
        }
    }
}

/// Restart the daemon (#725, #1316).
fn restart_daemon(runtime_dir: &Path, state_file: &Path, state_changed: Arc<AtomicBool>) {
    // Try launchctl first with the expanded numeric UID; if it succeeds,
    // launchd handles stopping and relaunching the daemon on its own.
    if let Some(uid) = current_uid() {
        let target = format!("gui/{uid}/io.voxtype.daemon");
        if std::process::Command::new("launchctl")
            .args(["kickstart", "-k", &target])
            .status()
            .is_ok_and(|s| s.success())
        {
            return;
        }
    }

    // Fallback when not managed by launchd: stop both CLI (`voxtype daemon`)
    // and app-bundle (`voxtype-bin daemon`) processes and wait for the old
    // daemon to exit before starting a replacement.
    let _ = std::process::Command::new("pkill")
        .args(["-f", "voxtype(-bin)? daemon"])
        .status();

    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && crate::daemon_status::is_daemon_running() {
        std::thread::sleep(Duration::from_millis(50));
    }

    // Clear any stale unlocked artifacts (such as an orphaned `start_requested`
    // or leftover lockfile from an exited daemon) before starting fresh.
    crate::lock::cleanup_exited_daemon_artifacts(runtime_dir, Some(state_file), None);

    spawn_reaped_daemon(runtime_dir, state_file, state_changed);
}

/// Show notification
fn notify(title: &str, message: &str, reaper: &ChildReaper) {
    if let Ok(child) = std::process::Command::new("osascript")
        .args([
            "-e",
            &format!(
                "display notification \"{}\" with title \"{}\"",
                message, title
            ),
        ])
        .spawn()
    {
        reaper.track(child);
    }
}

/// Build the settings submenus
/// Returns (menu, status_item) so status can be updated later
fn build_menu(config: &Config) -> (Menu, MenuItem) {
    let menu = Menu::new();

    // Recording controls
    let toggle_item = MenuItem::with_id(menu_ids::TOGGLE, "Toggle Recording", true, None);
    let cancel_item = MenuItem::with_id(menu_ids::CANCEL, "Cancel Recording", true, None);

    menu.append(&toggle_item).unwrap();
    menu.append(&cancel_item).unwrap();
    menu.append(&PredefinedMenuItem::separator()).unwrap();

    // Engine submenu: list every engine compiled into this binary and check
    // only the active one (never assume non-Parakeet means Whisper, #674).
    let engine_menu = Submenu::new("Engine", true);
    let mut compiled_engines = crate::config_set::compiled_engines();
    if config.engine.info().compiled && !compiled_engines.contains(&config.engine) {
        compiled_engines.push(config.engine);
    }
    for engine in compiled_engines {
        let info = engine.info();
        let item = CheckMenuItem::with_id(
            format!("{}{}", menu_ids::ENGINE_PREFIX, engine.name()),
            info.display_name,
            true,
            engine == config.engine,
            None,
        );
        engine_menu.append(&item).unwrap();
    }
    menu.append(&engine_menu).unwrap();

    // Model submenu: scoped to the active engine's own models.
    let model_menu = Submenu::new("Model", true);
    let active_engine_name = config.engine.name();
    let current_model = crate::config_set::active_engine_model(config);

    if config.engine.info().location == EngineLocation::Cloud {
        let label = if current_model.is_empty() {
            "Cloud engine".to_string()
        } else {
            format!("Cloud model: {}", current_model)
        };
        let cloud_item = MenuItem::new(label, false, None);
        model_menu.append(&cloud_item).unwrap();
    } else {
        let downloaded_models = crate::model_catalog::installed_models_for(active_engine_name);
        if downloaded_models.is_empty() {
            let no_models = MenuItem::new("No models downloaded", false, None);
            model_menu.append(&no_models).unwrap();
        } else {
            for model_name in &downloaded_models {
                let is_current = model_name == &current_model;
                let item = CheckMenuItem::with_id(
                    format!(
                        "{}{}:{}",
                        menu_ids::MODEL_PREFIX,
                        active_engine_name,
                        model_name
                    ),
                    model_name,
                    true,
                    is_current,
                    None,
                );
                model_menu.append(&item).unwrap();
            }
        }
    }

    model_menu.append(&PredefinedMenuItem::separator()).unwrap();
    let download_item =
        MenuItem::with_id(menu_ids::DOWNLOAD_MODEL, "Download Model...", true, None);
    model_menu.append(&download_item).unwrap();
    menu.append(&model_menu).unwrap();

    // Output mode submenu
    let output_menu = Submenu::new("Output Mode", true);
    let output_type = CheckMenuItem::with_id(
        menu_ids::OUTPUT_TYPE,
        "Type Text",
        true,
        config.output.mode == OutputMode::Type,
        None,
    );
    let output_clipboard = CheckMenuItem::with_id(
        menu_ids::OUTPUT_CLIPBOARD,
        "Copy to Clipboard",
        true,
        config.output.mode == OutputMode::Clipboard,
        None,
    );
    let output_paste = CheckMenuItem::with_id(
        menu_ids::OUTPUT_PASTE,
        "Clipboard + Paste",
        true,
        config.output.mode == OutputMode::Paste,
        None,
    );
    output_menu.append(&output_type).unwrap();
    output_menu.append(&output_clipboard).unwrap();
    output_menu.append(&output_paste).unwrap();
    menu.append(&output_menu).unwrap();

    // Hotkey mode submenu
    let hotkey_menu = Submenu::new("Hotkey Mode", true);
    let is_toggle = config.hotkey.mode == ActivationMode::Toggle;
    let ptt_item = CheckMenuItem::with_id(
        menu_ids::HOTKEY_PTT,
        "Push-to-Talk (hold)",
        true,
        !is_toggle,
        None,
    );
    let toggle_item = CheckMenuItem::with_id(
        menu_ids::HOTKEY_TOGGLE,
        "Toggle (press to start/stop)",
        true,
        is_toggle,
        None,
    );
    hotkey_menu.append(&ptt_item).unwrap();
    hotkey_menu.append(&toggle_item).unwrap();
    menu.append(&hotkey_menu).unwrap();

    // Auto-start submenu
    let autostart_menu = Submenu::new("Auto-start", true);
    let autostart_enabled = is_autostart_enabled();
    let enable_item = CheckMenuItem::with_id(
        menu_ids::AUTOSTART_ENABLE,
        "Start at Login",
        true,
        autostart_enabled,
        None,
    );
    autostart_menu.append(&enable_item).unwrap();
    menu.append(&autostart_menu).unwrap();

    menu.append(&PredefinedMenuItem::separator()).unwrap();

    // Status (disabled, just for display)
    let status_item = MenuItem::new("Status: Checking...", false, None);
    menu.append(&status_item).unwrap();

    menu.append(&PredefinedMenuItem::separator()).unwrap();

    // Utilities
    let config_item = MenuItem::with_id(menu_ids::OPEN_CONFIG, "Edit Config File...", true, None);
    let logs_item = MenuItem::with_id(menu_ids::VIEW_LOGS, "View Logs", true, None);
    let restart_item = MenuItem::with_id(menu_ids::RESTART_DAEMON, "Restart Daemon", true, None);

    menu.append(&config_item).unwrap();
    menu.append(&logs_item).unwrap();
    menu.append(&restart_item).unwrap();

    menu.append(&PredefinedMenuItem::separator()).unwrap();

    // Quit
    let quit_item = MenuItem::with_id(menu_ids::QUIT, "Quit Menu Bar", true, None);
    menu.append(&quit_item).unwrap();

    (menu, status_item)
}

/// Rasterize an SF Symbol into a `tray_icon::Icon`.
///
/// The result is drawn as a template image: only the alpha channel matters, so
/// AppKit tints it to match the menu bar in light mode, dark mode, and while
/// the menu is highlighted. Returns `None` if the symbol doesn't exist on this
/// macOS version or the bitmap can't be allocated, letting callers fall back to
/// the emoji title.
fn sf_symbol_icon(name: &str) -> Option<Icon> {
    // Menu bar icons are 18pt; rasterize at 2x so they stay sharp on Retina.
    const POINTS: f64 = 18.0;
    const PX: usize = 36;

    unsafe {
        let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(name),
            None,
        )?;
        symbol.setTemplate(true);
        symbol.setSize(NSSize::new(POINTS, POINTS));

        let rep = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            PX as isize,
            PX as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            (PX * 4) as isize,
            32,
        )?;

        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        symbol.drawInRect(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(PX as f64, PX as f64),
        ));
        NSGraphicsContext::restoreGraphicsState_class();

        let bitmap = rep.bitmapData();
        if bitmap.is_null() {
            return None;
        }
        let rgba = std::slice::from_raw_parts(bitmap as *const u8, PX * PX * 4).to_vec();
        Icon::from_rgba(rgba, PX as u32, PX as u32).ok()
    }
}

/// Run the menu bar application
/// This should be called from the main thread
/// Note: This function never returns (runs the macOS event loop)
pub fn run(state_file: PathBuf) -> ! {
    run_with_daemon(state_file, None)
}

/// Run the menu bar application, optionally reaping a `voxtype-bin daemon`
/// child spawned by `Voxtype.app` (`Commands::AppLaunch`).
pub fn run_with_daemon(state_file: PathBuf, initial_daemon: Option<Child>) -> ! {
    println!("Starting Voxtype menu bar...");
    println!("State file: {}", state_file.display());

    // Single instance check using flock(2) so a crashed or zombie menubar
    // process never leaves a stale lock behind. The app launcher starts the
    // daemon and the menubar together, so the runtime dir may not exist yet.
    let runtime_dir = Config::runtime_dir();
    if let Err(e) = std::fs::create_dir_all(&runtime_dir) {
        eprintln!(
            "Error: Failed to create runtime directory {}: {}",
            runtime_dir.display(),
            e
        );
        std::process::exit(1);
    }
    let lock_path = runtime_dir.join("menubar.lock");
    let menubar_lock = match InstanceLock::acquire(&lock_path) {
        Ok(lock) => {
            println!("Acquired menu bar lock");
            lock
        }
        Err(_) => {
            eprintln!("Error: Another voxtype menubar instance is already running.");
            std::process::exit(1);
        }
    };

    // Check if state file exists (daemon should be running)
    if !state_file.exists() {
        println!("\nWarning: State file not found. Is the voxtype daemon running?");
        println!("Start it with: voxtype daemon\n");
    }

    // Load config
    let config = crate::config::load_config(None).unwrap_or_default();

    // Build menu (returns menu and status item for updates)
    let (menu, status_item) = build_menu(&config);

    // Get initial state
    let initial_state = read_effective_state(&state_file);

    // Update status item with initial state
    status_item.set_text(initial_state.status_text());

    // Create tray icon
    // Prefer a native SF Symbol; fall back to the emoji title if the symbol
    // isn't available (older macOS, renamed symbol, allocation failure).
    let mut tray_builder = TrayIconBuilder::new()
        .with_tooltip("Voxtype")
        .with_menu(Box::new(menu));
    tray_builder = match sf_symbol_icon(initial_state.sf_symbol()) {
        Some(icon) => tray_builder.with_icon(icon).with_icon_as_template(true),
        None => tray_builder.with_title(initial_state.icon()),
    };
    let tray = tray_builder.build().expect("Failed to create tray icon");

    println!("Menu bar is running. Look for the icon in your menu bar.");
    println!("Press Ctrl+C to stop.\n");

    // Track state
    let mut last_state = initial_state;
    let mut last_liveness_check = Instant::now();
    let running = Arc::new(AtomicBool::new(true));
    let reaper = ChildReaper::new();

    // Watch state file for changes via kqueue (instant notification, no polling)
    let state_changed = Arc::new(AtomicBool::new(false));

    // Reap the initial daemon child spawned by AppLaunch immediately on exit
    // so it never lingers as a `<defunct>` zombie (#1316).
    if let Some(daemon_child) = initial_daemon {
        crate::lock::spawn_daemon_reaper(
            daemon_child,
            runtime_dir.clone(),
            Some(state_file.clone()),
            Some(state_changed.clone()),
        );
    }

    let state_changed_writer = state_changed.clone();
    let watch_path = state_file.clone();
    let _watcher = {
        let mut watcher: RecommendedWatcher =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(event) = res {
                    if matches!(
                        event.kind,
                        EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
                    ) {
                        state_changed_writer.store(true, Ordering::SeqCst);
                    }
                }
            })
            .expect("Failed to create file watcher");
        // Watch the parent directory since the state file may be recreated
        if let Some(parent) = watch_path.parent() {
            watcher
                .watch(parent, RecursiveMode::NonRecursive)
                .unwrap_or_else(|e| eprintln!("Warning: could not watch state dir: {}", e));
        }
        watcher // keep alive
    };

    // Set up menu event receiver
    let menu_channel = MenuEvent::receiver();

    // Create event loop.
    //
    // Accessory activation policy keeps voxtype out of the Dock and the
    // Cmd-Tab switcher: it owns a status bar item, not a window. tao defaults
    // to `Regular`, which applies `setActivationPolicy(.regular)` when the
    // event loop starts and overrides `LSUIElement` in the bundle's
    // Info.plist, so setting it here is what actually takes effect. Must be
    // called before `run()`.
    let mut event_loop = EventLoopBuilder::new().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);

    event_loop.run(move |_event, _, control_flow| {
        // Keep the flock(2) lock alive for the entire menubar lifetime.
        let _ = &menubar_lock;

        // Reap any finished helper child processes spawned by menu actions.
        let _ = reaper.reap_exited();

        // Wake every 100ms to check menu events; state updates arrive via kqueue flag
        *control_flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(100));

        // Check for menu events (non-blocking)
        if let Ok(event) = menu_channel.try_recv() {
            let id = event.id().0.as_str();

            match id {
                // Recording controls
                menu_ids::TOGGLE => {
                    voxtype_cmd(&["record", "toggle"], &reaper);
                }
                menu_ids::CANCEL => {
                    voxtype_cmd(&["record", "cancel"], &reaper);
                }

                // Engine selection (dynamic IDs)
                _ if id.starts_with(menu_ids::ENGINE_PREFIX) => {
                    let engine_name = id.strip_prefix(menu_ids::ENGINE_PREFIX).unwrap_or("");
                    if let Some(engine) = crate::config_set::parse_engine(engine_name) {
                        if set_engine(engine) {
                            notify(
                                "Voxtype",
                                &format!(
                                    "Switched to {} engine. Restart daemon to apply.",
                                    engine.info().display_name
                                ),
                                &reaper,
                            );
                        }
                    }
                }

                // Hotkey mode
                menu_ids::HOTKEY_PTT => {
                    if set_hotkey_mode(ActivationMode::PushToTalk) {
                        notify(
                            "Voxtype",
                            "Switched to push-to-talk mode. Restart daemon to apply.",
                            &reaper,
                        );
                    }
                }
                menu_ids::HOTKEY_TOGGLE => {
                    if set_hotkey_mode(ActivationMode::Toggle) {
                        notify(
                            "Voxtype",
                            "Switched to toggle mode. Restart daemon to apply.",
                            &reaper,
                        );
                    }
                }

                // Output mode
                menu_ids::OUTPUT_TYPE => {
                    if set_output_mode(OutputMode::Type) {
                        notify("Voxtype", "Output mode: Type text", &reaper);
                    }
                }
                menu_ids::OUTPUT_CLIPBOARD => {
                    if set_output_mode(OutputMode::Clipboard) {
                        notify("Voxtype", "Output mode: Copy to clipboard", &reaper);
                    }
                }
                menu_ids::OUTPUT_PASTE => {
                    if set_output_mode(OutputMode::Paste) {
                        notify("Voxtype", "Output mode: Clipboard + Paste", &reaper);
                    }
                }

                // Auto-start
                menu_ids::AUTOSTART_ENABLE => {
                    if is_autostart_enabled() {
                        // Disable
                        if voxtype_cmd_wait(&["setup", "launchd", "--uninstall"]) {
                            notify("Voxtype", "Auto-start disabled", &reaper);
                        }
                    } else {
                        // Enable
                        if voxtype_cmd_wait(&["setup", "launchd"]) {
                            notify("Voxtype", "Auto-start enabled", &reaper);
                        }
                    }
                }

                // Utilities
                menu_ids::DOWNLOAD_MODEL => {
                    // Open terminal with model download command
                    let voxtype_path = get_voxtype_path();
                    let script = format!(
                        "tell application \"Terminal\" to do script \"{}\" & \" setup model\"",
                        voxtype_path.display()
                    );
                    if let Ok(child) = std::process::Command::new("osascript")
                        .args(["-e", &script])
                        .spawn()
                    {
                        reaper.track(child);
                    }
                }
                menu_ids::OPEN_CONFIG => {
                    if let Some(config_path) = Config::default_path() {
                        open_path(config_path.to_str().unwrap_or(""), &reaper);
                    }
                }
                menu_ids::VIEW_LOGS => {
                    let home = dirs::home_dir().unwrap_or_default();
                    let log_path = home.join("Library/Logs/voxtype");
                    open_path(log_path.to_str().unwrap_or(""), &reaper);
                }
                menu_ids::RESTART_DAEMON => {
                    notify("Voxtype", "Restarting daemon...", &reaper);
                    restart_daemon(&runtime_dir, &state_file, state_changed.clone());
                }

                // Quit
                menu_ids::QUIT => {
                    running.store(false, Ordering::SeqCst);
                    *control_flow = ControlFlow::Exit;
                }

                // Model selection (dynamic IDs: model_<engine>:<model>)
                _ if id.starts_with(menu_ids::MODEL_PREFIX) => {
                    if let Some(rest) = id.strip_prefix(menu_ids::MODEL_PREFIX) {
                        if let Some((engine_name, model_name)) = rest.split_once(':') {
                            if set_model(engine_name, model_name) {
                                notify(
                                    "Voxtype",
                                    &format!("Switched to model: {}", model_name),
                                    &reaper,
                                );
                            }
                        }
                    }
                }

                _ => {}
            }
        }

        // Update state when file watcher or daemon reaper signals a change,
        // and periodically re-check daemon liveness in case an external daemon
        // exited without updating the state file.
        let periodic_check = last_liveness_check.elapsed() >= Duration::from_millis(500);
        if state_changed.swap(false, Ordering::SeqCst) || periodic_check {
            last_liveness_check = Instant::now();
            let new_state = read_effective_state(&state_file);

            if new_state != last_state {
                match sf_symbol_icon(new_state.sf_symbol()) {
                    Some(icon) => {
                        let _ = tray.set_icon(Some(icon));
                        tray.set_icon_as_template(true);
                    }
                    None => {
                        tray.set_title(Some(new_state.icon()));
                    }
                }
                status_item.set_text(new_state.status_text());
                last_state = new_state;
            }
        }

        if !running.load(Ordering::SeqCst) {
            *control_flow = ControlFlow::Exit;
        }
    });
}
