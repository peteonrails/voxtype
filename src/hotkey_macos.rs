//! macOS global hotkey support using rdev
//!
//! Provides global keyboard event capture on macOS using the rdev crate.
//! Requires Accessibility permission to be granted to the terminal/app.
//!
//! Fallback: If rdev doesn't work (permissions not granted), users can use
//! Hammerspoon or Karabiner-Elements to trigger `voxtype record toggle`.

use crate::config::HotkeyConfig;
use crate::error::{HotkeyError, Result};
use crate::hotkey_matcher::{MacosHotkeyMatcher, MatcherConfig, MatcherEvent, DEFAULT_DEBOUNCE};
use rdev::{listen, Event, EventType, Key};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Hotkey events that can be sent from the listener
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyEvent {
    /// The hotkey was pressed, optionally with a model override and/or profile
    /// override when `model_modifier` or `profile_modifiers` are held.
    Pressed {
        model_override: Option<String>,
        profile_override: Option<String>,
    },
    Released,
    Cancel,
    /// The paste-last key was pressed. The rdev backend does not read
    /// `paste_last_key` yet, so this is never sent on macOS; it exists so the
    /// daemon's match on the Linux variant compiles here too.
    PasteLast,
    /// The hotkey was released before `min_hold_ms` elapsed. The rdev backend
    /// does not enforce `min_hold_ms` yet, so this is never sent on macOS; it
    /// exists so the daemon's match on the Linux variant compiles here too.
    TooShort,
}

/// Hotkey listener trait for macOS
pub trait HotkeyListener: Send {
    /// Start listening for hotkey events
    fn start(&mut self) -> Result<mpsc::Receiver<HotkeyEvent>>;

    /// Stop listening
    fn stop(&mut self) -> Result<()>;

    /// Tell the listener whether a recording is running, however it was
    /// started or stopped
    fn set_recording(&self, _recording: bool) {}
}

/// rdev-based hotkey listener for macOS
pub struct RdevHotkeyListener {
    target_keys: Vec<Key>,
    modifier_keys: Vec<Key>,
    cancel_key: Option<Key>,
    model_modifier: Option<Key>,
    secondary_model: Option<String>,
    profile_modifiers: Vec<(Key, String)>,
    cancel_on_other_key: bool,
    running: Arc<AtomicBool>,
    thread_handle: Option<std::thread::JoinHandle<()>>,
}

impl RdevHotkeyListener {
    /// Create a new rdev hotkey listener
    pub fn new(config: &HotkeyConfig) -> Result<Self> {
        let mut target_keys = Vec::new();
        for key_name in config.all_keys() {
            let parsed =
                parse_key_name(&key_name).ok_or_else(|| HotkeyError::UnknownKey(key_name))?;
            if !target_keys.contains(&parsed) {
                target_keys.push(parsed);
            }
        }

        let mut modifier_keys = Vec::new();
        for mod_name in &config.modifiers {
            let parsed = parse_key_name(mod_name)
                .ok_or_else(|| HotkeyError::UnknownKey(mod_name.clone()))?;
            if !modifier_keys.contains(&parsed) {
                modifier_keys.push(parsed);
            }
        }

        let cancel_key = config.cancel_key.as_ref().and_then(|k| parse_key_name(k));

        let model_modifier = match config.model_modifier.as_ref() {
            Some(name) => {
                Some(parse_key_name(name).ok_or_else(|| HotkeyError::UnknownKey(name.clone()))?)
            }
            None => None,
        };

        let mut profile_modifiers = Vec::with_capacity(config.profile_modifiers.len());
        for (key_name, profile_name) in &config.profile_modifiers {
            let parsed = parse_key_name(key_name)
                .ok_or_else(|| HotkeyError::UnknownKey(key_name.clone()))?;
            profile_modifiers.push((parsed, profile_name.clone()));
        }

        Ok(Self {
            target_keys,
            modifier_keys,
            cancel_key,
            model_modifier,
            secondary_model: None,
            profile_modifiers,
            cancel_on_other_key: config.cancel_on_other_key,
            running: Arc::new(AtomicBool::new(false)),
            thread_handle: None,
        })
    }

    /// Set the secondary model to use when `model_modifier` is held.
    pub fn set_secondary_model(&mut self, model: Option<String>) {
        self.secondary_model = model;
    }
}

fn is_modifier_key(key: Key) -> bool {
    matches!(
        key,
        Key::Alt
            | Key::AltGr
            | Key::ControlLeft
            | Key::ControlRight
            | Key::ShiftLeft
            | Key::ShiftRight
            | Key::MetaLeft
            | Key::MetaRight
            | Key::Function
    )
}

impl HotkeyListener for RdevHotkeyListener {
    fn start(&mut self) -> Result<mpsc::Receiver<HotkeyEvent>> {
        // Check/request Accessibility permission before starting the listener.
        // This triggers the macOS system dialog if permission hasn't been granted.
        if !check_accessibility_permission() {
            tracing::warn!(
                "Accessibility permission not granted. \
                 macOS should have shown a permission dialog. \
                 Grant access in: System Settings > Privacy & Security > Accessibility"
            );
        }

        let (tx, rx) = mpsc::channel(32);
        let matcher_config = MatcherConfig {
            target_keys: self.target_keys.clone(),
            modifier_keys: self.modifier_keys.clone(),
            cancel_key: self.cancel_key,
            model_modifier: self.model_modifier,
            secondary_model: self.secondary_model.clone(),
            profile_modifiers: self.profile_modifiers.clone(),
            cancel_on_other_key: self.cancel_on_other_key,
            debounce: DEFAULT_DEBOUNCE,
        };
        let running = self.running.clone();
        running.store(true, Ordering::SeqCst);

        // If Accessibility permission isn't granted, rdev::listen() creates a dead
        // event tap that never fires. The only fix is to restart the process after
        // permission is granted. Spawn a watcher that re-execs when permission appears.
        if !is_accessibility_granted() {
            let running_watcher = running.clone();
            std::thread::spawn(move || {
                loop {
                    if !running_watcher.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                    if is_accessibility_granted() {
                        tracing::info!(
                            "Accessibility permission granted, restarting daemon to activate hotkey..."
                        );
                        // Remove lock file so the new process can acquire it
                        let lock_path = crate::config::Config::runtime_dir().join("voxtype.lock");
                        let _ = std::fs::remove_file(&lock_path);
                        // Spawn a new daemon and exit. The dead CGEvent tap in this
                        // process can't be revived; a fresh process is needed.
                        let exe = std::env::current_exe().expect("current_exe");
                        let args: Vec<String> = std::env::args().skip(1).collect();
                        match std::process::Command::new(&exe).args(&args).spawn() {
                            Ok(_) => std::process::exit(0),
                            Err(e) => {
                                tracing::error!("Failed to restart: {}", e);
                                return;
                            }
                        }
                    }
                }
            });
        }

        let thread_handle = std::thread::spawn(move || {
            let tx_clone = tx.clone();
            let running_clone = running.clone();
            let matcher = Mutex::new(MacosHotkeyMatcher::new(matcher_config));

            let callback = move |event: Event| {
                if !running_clone.load(Ordering::SeqCst) {
                    return;
                }

                let outcome = match event.event_type {
                    EventType::KeyPress(key) => {
                        let mut guard = matcher.lock().unwrap();
                        let allowed = if guard.is_watched_trigger(key) {
                            let ok = hotkey_allowed(session_on_console());
                            if !ok {
                                tracing::debug!(
                                    "Ignoring hotkey: this session is not on the console"
                                );
                            }
                            ok
                        } else {
                            true
                        };
                        guard.on_key_press(key, Instant::now(), allowed, is_modifier_key(key))
                    }
                    EventType::KeyRelease(key) => {
                        let mut guard = matcher.lock().unwrap();
                        guard.on_key_release(key)
                    }
                    _ => None,
                };

                if let Some(ev) = outcome {
                    let hotkey_event = match ev {
                        MatcherEvent::Pressed {
                            model_override,
                            profile_override,
                        } => HotkeyEvent::Pressed {
                            model_override,
                            profile_override,
                        },
                        MatcherEvent::Released => HotkeyEvent::Released,
                        MatcherEvent::Cancel => HotkeyEvent::Cancel,
                    };
                    let _ = tx_clone.blocking_send(hotkey_event);
                }
            };

            // This blocks until an error occurs or the process is terminated
            if let Err(e) = listen(callback) {
                tracing::error!("rdev listen error: {:?}", e);
                tracing::warn!(
                    "Global hotkey capture failed. Grant Accessibility permission in \
                     System Settings > Privacy & Security > Accessibility, \
                     or use Hammerspoon for hotkey support."
                );
            }
        });

        self.thread_handle = Some(thread_handle);
        Ok(rx)
    }

    fn stop(&mut self) -> Result<()> {
        self.running.store(false, Ordering::SeqCst);
        // Note: rdev's listen() doesn't have a clean way to stop from another thread
        // The thread will stop when the process exits or on the next event
        Ok(())
    }
}

/// Parse a key name string to rdev Key
pub(crate) fn parse_key_name(name: &str) -> Option<Key> {
    match name.trim().to_uppercase().as_str() {
        // Function keys
        "F1" => Some(Key::F1),
        "F2" => Some(Key::F2),
        "F3" => Some(Key::F3),
        "F4" => Some(Key::F4),
        "F5" => Some(Key::F5),
        "F6" => Some(Key::F6),
        "F7" => Some(Key::F7),
        "F8" => Some(Key::F8),
        "F9" => Some(Key::F9),
        "F10" => Some(Key::F10),
        "F11" => Some(Key::F11),
        "F12" => Some(Key::F12),

        // F13-F20: rdev 0.5.3 has no Key::F13+ variants on macOS, so keys
        // beyond F12 arrive as Key::Unknown(keycode) using Apple's Carbon
        // virtual keycodes (Events.h kVK_F13..kVK_F20). F21+ have no macOS
        // virtual keycodes and stay unsupported (fall through to `None`).
        "F13" => Some(Key::Unknown(105)),
        "F14" => Some(Key::Unknown(107)),
        "F15" => Some(Key::Unknown(113)),
        "F16" => Some(Key::Unknown(106)),
        "F17" => Some(Key::Unknown(64)),
        "F18" => Some(Key::Unknown(79)),
        "F19" => Some(Key::Unknown(80)),
        "F20" => Some(Key::Unknown(90)),

        // Modifier keys
        "LEFTALT" | "LEFTOPT" | "LEFTOPTION" | "ALT" | "OPTION" => Some(Key::Alt),
        "RIGHTALT" | "RIGHTOPT" | "RIGHTOPTION" => Some(Key::AltGr),
        "LEFTCTRL" | "LEFTCONTROL" | "CTRL" | "CONTROL" => Some(Key::ControlLeft),
        // rdev 0.5.3 omits CONTROL_RIGHT (Carbon kVK_RightControl = 62) from
        // `key_from_code`, so Right Control arrives as `Key::Unknown(62)`.
        "RIGHTCTRL" | "RIGHTCONTROL" => Some(Key::Unknown(62)),
        "LEFTSHIFT" | "SHIFT" => Some(Key::ShiftLeft),
        "RIGHTSHIFT" => Some(Key::ShiftRight),
        "LEFTMETA" | "LEFTCMD" | "LEFTCOMMAND" | "CMD" | "COMMAND" | "META" => Some(Key::MetaLeft),
        "RIGHTMETA" | "RIGHTCMD" | "RIGHTCOMMAND" => Some(Key::MetaRight),

        // Special keys
        "ESCAPE" | "ESC" => Some(Key::Escape),
        "SPACE" => Some(Key::Space),
        "TAB" => Some(Key::Tab),
        "CAPSLOCK" => Some(Key::CapsLock),
        "BACKSPACE" => Some(Key::Backspace),
        "ENTER" | "RETURN" => Some(Key::Return),

        // Navigation (rdev 0.5.3 emits Home/End/PageUp/PageDown/ForwardDelete
        // as Key::Unknown(Carbon keycode) on macOS)
        "UP" | "UPARROW" => Some(Key::UpArrow),
        "DOWN" | "DOWNARROW" => Some(Key::DownArrow),
        "LEFT" | "LEFTARROW" => Some(Key::LeftArrow),
        "RIGHT" | "RIGHTARROW" => Some(Key::RightArrow),
        "HOME" => Some(Key::Unknown(115)),
        "END" => Some(Key::Unknown(119)),
        "PAGEUP" => Some(Key::Unknown(116)),
        "PAGEDOWN" => Some(Key::Unknown(121)),

        // Other
        "DELETE" => Some(Key::Unknown(117)),
        // INSERT intentionally omitted: Mac keyboards have no Insert key and
        // rdev 0.5.3 never emits Key::Insert on macOS (#1317).
        // macOS's HID driver translates a PC keyboard's PrintScreen/ScrollLock/
        // Pause keys into F13/F14/F15, so these alias the same F13/F14/F15
        // Key::Unknown keycodes above rather than rdev's Key::PrintScreen/
        // ScrollLock/Pause, which rdev never emits on macOS.
        "PRINTSCREEN" => Some(Key::Unknown(105)),
        "SCROLLLOCK" => Some(Key::Unknown(107)),
        "PAUSE" => Some(Key::Unknown(113)),
        "FN" | "FUNCTION" | "GLOBE" => Some(Key::Function),

        // Letters (for completeness, though unusual for hotkeys)
        "A" => Some(Key::KeyA),
        "B" => Some(Key::KeyB),
        "C" => Some(Key::KeyC),
        "D" => Some(Key::KeyD),
        "E" => Some(Key::KeyE),
        "F" => Some(Key::KeyF),
        "G" => Some(Key::KeyG),
        "H" => Some(Key::KeyH),
        "I" => Some(Key::KeyI),
        "J" => Some(Key::KeyJ),
        "K" => Some(Key::KeyK),
        "L" => Some(Key::KeyL),
        "M" => Some(Key::KeyM),
        "N" => Some(Key::KeyN),
        "O" => Some(Key::KeyO),
        "P" => Some(Key::KeyP),
        "Q" => Some(Key::KeyQ),
        "R" => Some(Key::KeyR),
        "S" => Some(Key::KeyS),
        "T" => Some(Key::KeyT),
        "U" => Some(Key::KeyU),
        "V" => Some(Key::KeyV),
        "W" => Some(Key::KeyW),
        "X" => Some(Key::KeyX),
        "Y" => Some(Key::KeyY),
        "Z" => Some(Key::KeyZ),

        _ => None,
    }
}

/// Create a hotkey listener for macOS
pub fn create_listener(
    config: &HotkeyConfig,
    secondary_model: Option<String>,
) -> Result<Box<dyn HotkeyListener>> {
    let mut listener = RdevHotkeyListener::new(config)?;
    listener.set_secondary_model(secondary_model);
    Ok(Box::new(listener))
}

/// Check if Accessibility permission is granted by trying to create an event tap.
/// Unlike AXIsProcessTrusted(), this is not cached and reflects the current state.
fn is_accessibility_granted() -> bool {
    use core_graphics::event::{
        CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
    };

    let tap = CGEventTap::new(
        CGEventTapLocation::Session,
        CGEventTapPlacement::HeadInsertEventTap,
        CGEventTapOptions::ListenOnly,
        vec![CGEventType::KeyDown],
        |_, _, _| None,
    );
    tap.is_ok()
}

/// Whether this process's login session currently owns the console, or None
/// when there is no session info (e.g. a daemon started over SSH).
///
/// rdev taps keyboard events at the HID level, which sees every key press on
/// the Mac regardless of which user is active. With fast user switching, a
/// daemon left running in a background session would otherwise record on the
/// active user's hotkey and type its transcription into their session.
fn session_on_console() -> Option<bool> {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGSessionCopyCurrentDictionary() -> core_foundation::dictionary::CFDictionaryRef;
    }

    use core_foundation::base::{CFType, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;

    let dict = unsafe { CGSessionCopyCurrentDictionary() };
    if dict.is_null() {
        return None;
    }
    let dict: CFDictionary<CFString, CFType> =
        unsafe { CFDictionary::wrap_under_create_rule(dict) };
    let key = CFString::from_static_string("kCGSSessionOnConsoleKey");
    dict.find(&key)
        .and_then(|value| value.downcast::<CFBoolean>())
        .map(bool::from)
}

/// Act on a hotkey press unless this session is known to be in the background.
fn hotkey_allowed(on_console: Option<bool>) -> bool {
    on_console.unwrap_or(true)
}

/// Check if Accessibility permission is granted, prompting the user if not.
///
/// Calls AXIsProcessTrustedWithOptions with kAXTrustedCheckOptionPrompt=true,
/// which makes macOS show the "App wants to control this computer" dialog
/// if permission hasn't been granted yet.
pub fn check_accessibility_permission() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrustedWithOptions(options: core_foundation::base::CFTypeRef) -> bool;
    }

    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::CFString;

    let key = CFString::new("AXTrustedCheckOptionPrompt");
    let value = CFBoolean::true_value();
    let options = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), value.as_CFType())]);

    unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef() as _) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_is_ignored_only_when_session_is_known_to_be_inactive() {
        // Fast user switching: another user's session owns the console.
        assert!(!hotkey_allowed(Some(false)));
        assert!(hotkey_allowed(Some(true)));
        // No session info (e.g. started over SSH): keep the old behaviour.
        assert!(hotkey_allowed(None));
    }

    #[test]
    fn session_on_console_does_not_panic() {
        // The value depends on the machine (CI runners may have no GUI
        // session); this only exercises the CoreGraphics call itself.
        let _ = session_on_console();
    }

    #[test]
    fn test_parse_key_name() {
        assert_eq!(parse_key_name("F1"), Some(Key::F1));
        assert_eq!(parse_key_name("f1"), Some(Key::F1));
        assert_eq!(parse_key_name("RIGHTALT"), Some(Key::AltGr));
        assert_eq!(parse_key_name("rightoption"), Some(Key::AltGr));
        assert_eq!(parse_key_name("CMD"), Some(Key::MetaLeft));
        assert_eq!(parse_key_name("UNKNOWN"), None);
    }

    #[test]
    fn test_parse_key_name_f13_f20_use_apple_virtual_keycodes() {
        // rdev 0.5.3 has no Key::F13+ variants on macOS; keys beyond F12 arrive
        // as Key::Unknown(keycode) using Apple's Carbon virtual keycodes.
        assert_eq!(parse_key_name("F13"), Some(Key::Unknown(105)));
        assert_eq!(parse_key_name("f20"), Some(Key::Unknown(90)));
        assert_eq!(parse_key_name("F14"), Some(Key::Unknown(107)));
        assert_eq!(parse_key_name("F15"), Some(Key::Unknown(113)));
        assert_eq!(parse_key_name("F16"), Some(Key::Unknown(106)));
        assert_eq!(parse_key_name("F17"), Some(Key::Unknown(64)));
        assert_eq!(parse_key_name("F18"), Some(Key::Unknown(79)));
        assert_eq!(parse_key_name("F19"), Some(Key::Unknown(80)));
    }

    #[test]
    fn test_parse_key_name_printscreen_scrolllock_pause_alias_macos_f_keys() {
        // macOS's HID driver translates a PC keyboard's PrintScreen/ScrollLock/Pause
        // into F13/F14/F15, so these names must resolve to the same keycodes.
        assert_eq!(parse_key_name("PRINTSCREEN"), Some(Key::Unknown(105)));
        assert_eq!(parse_key_name("SCROLLLOCK"), Some(Key::Unknown(107)));
        assert_eq!(parse_key_name("PAUSE"), Some(Key::Unknown(113)));
    }

    #[test]
    fn test_parse_key_name_f21_unsupported() {
        // macOS has no virtual keycodes for F21+; these must remain unsupported.
        assert_eq!(parse_key_name("F21"), None);
    }

    #[test]
    fn test_parse_key_name_insert_unsupported() {
        // rdev never emits Key::Insert on macOS (#1317).
        assert_eq!(parse_key_name("INSERT"), None);
        assert_eq!(parse_key_name("insert"), None);
    }

    #[test]
    fn test_rdev_listener_parses_multiple_keys_and_rejects_unknown_additional() {
        let cfg = HotkeyConfig {
            key: "F14".to_string(),
            additional_keys: vec![
                "RIGHTALT".to_string(),
                "PRINTSCREEN".to_string(),
                "F13".to_string(),
            ],
            ..Default::default()
        };
        let listener = RdevHotkeyListener::new(&cfg).unwrap();
        // PRINTSCREEN and F13 alias the same macOS virtual keycode and deduplicate.
        assert_eq!(
            listener.target_keys,
            vec![Key::Unknown(107), Key::AltGr, Key::Unknown(105)]
        );

        let bad = HotkeyConfig {
            key: "F14".to_string(),
            additional_keys: vec!["F21".to_string()],
            ..Default::default()
        };
        assert!(RdevHotkeyListener::new(&bad).is_err());
    }
}
