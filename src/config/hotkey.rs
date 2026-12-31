//! Hotkey detection configuration.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::default_true;

/// Hotkey activation mode
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ActivationMode {
    /// Hold key to record, release to stop (default)
    #[default]
    PushToTalk,
    /// Press once to start recording, press again to stop
    Toggle,
}

/// Hotkey detection configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct HotkeyConfig {
    /// Key name (evdev KEY_* constant name, without the KEY_ prefix)
    /// Examples: "SCROLLLOCK", "RIGHTALT", "PAUSE", "F24"
    #[serde(default = "default_hotkey_key")]
    pub key: String,

    /// Optional modifier keys that must also be held
    /// Examples: ["LEFTCTRL"], ["LEFTALT", "LEFTSHIFT"]
    #[serde(default)]
    pub modifiers: Vec<String>,

    /// Activation mode: push_to_talk (hold to record) or toggle (press to start/stop)
    #[serde(default)]
    pub mode: ActivationMode,

    /// Minimum hold time in milliseconds for a push-to-talk press to count as
    /// dictation. Releasing the hotkey earlier sends a TooShort (discard)
    /// instead of a Released, so the recording is discarded rather than
    /// transcribed: short accidental taps of the hotkey produce no text. Only
    /// applies in push_to_talk mode. 0 (default) keeps the previous behavior
    /// where every release transcribes.
    #[serde(default)]
    pub min_hold_ms: u64,

    /// Enable built-in hotkey detection (default: true)
    /// Set to false when using compositor keybindings (Hyprland, Sway) instead
    /// When disabled, use `voxtype record start/stop/toggle` to control recording
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// Optional cancel key (evdev KEY_* constant name, without KEY_ prefix)
    /// When pressed, cancels the current recording or transcription
    /// Examples: "ESC", "BACKSPACE", "F12"
    #[serde(default)]
    pub cancel_key: Option<String>,

    /// Optional key that pastes the last dictation again (built-in hotkey
    /// detection only). A key, or modifiers and a key joined with `+`.
    /// CTRL, ALT, SHIFT and SUPER match either side; LEFTCTRL and friends
    /// match one. Needs history on, since that is where the text is kept.
    /// Examples: "CTRL+ALT+V", "F9"
    #[serde(default)]
    pub paste_last_key: Option<String>,

    /// Optional modifier key for secondary model selection (evdev KEY_* name, without KEY_ prefix)
    /// When held while pressing the hotkey, uses secondary_model instead of the default model
    /// Examples: "LEFTSHIFT", "RIGHTALT", "LEFTCTRL"
    #[serde(default)]
    pub model_modifier: Option<String>,

    /// Optional modifier keys that activate named profiles (evdev KEY_* names, without KEY_ prefix)
    /// When held while pressing the hotkey, activates the named profile for post-processing
    /// Example: { "LEFTSHIFT" = "translate" } activates [profiles.translate] when Shift is held
    #[serde(default)]
    pub profile_modifiers: HashMap<String, String>,

    /// Modifier keys that pick the Whisper language for one recording,
    /// skipping language detection. Held when the hotkey goes down, or
    /// pressed any time before the recording stops.
    /// Example: { "RIGHTSHIFT" = "pt" }
    #[serde(default)]
    pub language_modifiers: HashMap<String, String>,

    /// Double-tap the hotkey to keep recording without holding it
    /// (push_to_talk only). The recording then runs until the next press.
    /// A single short tap is discarded instead of transcribed.
    #[serde(default)]
    pub double_tap_latch: bool,

    /// Longest press, in milliseconds, that counts as a tap for the
    /// double-tap latch
    #[serde(default = "default_double_tap_max_tap_ms")]
    pub double_tap_max_tap_ms: u32,

    /// How long after a tap, in milliseconds, a second press latches the
    /// recording on
    #[serde(default = "default_double_tap_window_ms")]
    pub double_tap_window_ms: u32,
    /// Cancel the recording when another key is pressed while the hotkey is
    /// held, so a shortcut that shares the hotkey (Right Ctrl+C with
    /// key = "RIGHTCTRL") doesn't start a dictation. Modifier keys don't count.
    #[serde(default)]
    pub cancel_on_other_key: bool,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            key: default_hotkey_key(),
            modifiers: Vec::new(),
            mode: ActivationMode::default(),
            min_hold_ms: 0,
            enabled: true,
            cancel_key: None,
            paste_last_key: None,
            model_modifier: None,
            profile_modifiers: HashMap::new(),
            language_modifiers: HashMap::new(),
            double_tap_latch: false,
            double_tap_max_tap_ms: default_double_tap_max_tap_ms(),
            double_tap_window_ms: default_double_tap_window_ms(),
            cancel_on_other_key: false,
        }
    }
}

fn default_double_tap_max_tap_ms() -> u32 {
    250
}

fn default_double_tap_window_ms() -> u32 {
    300
}

pub(super) fn default_hotkey_key() -> String {
    #[cfg(target_os = "macos")]
    {
        "FN".to_string()
    }
    #[cfg(not(target_os = "macos"))]
    {
        "SCROLLLOCK".to_string()
    }
}

/// Recommendation shown when `[hotkey] key` is unusable or problematic on macOS.
pub const MACOS_HOTKEY_RECOMMENDATION: &str =
    "Use F13-F20 (e.g. key = \"F13\"), RIGHTALT/RIGHTOPTION, FN (works on built-in Apple and \
     Magic Keyboards; third-party keyboards such as Logitech MX Keys handle Fn in firmware), \
     or bind `voxtype record toggle` with [hotkey] enabled = false.";

/// Return a warning message if `key` is unsupported or unreliable as a built-in
/// macOS hotkey (`rdev` listener), or `None` if it is a supported macOS key.
///
/// Exposed unconditionally (not gated to `target_os = "macos"`) so unit tests
/// verify macOS hotkey validation on Linux CI as well as macOS (#1317).
pub fn macos_hotkey_issue(key: &str) -> Option<String> {
    let upper = key.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return Some("Hotkey key is empty.".to_string());
    }

    match upper.as_str() {
        "INSERT" | "INS" => Some(
            "Hotkey 'INSERT' is not supported on macOS (Mac keyboards have no Insert key and \
             macOS does not emit Key::Insert)."
                .to_string(),
        ),
        "F21" | "F22" | "F23" | "F24" => Some(format!(
            "Hotkey '{upper}' is not supported on macOS (macOS only defines virtual keycodes \
             through F20)."
        )),
        "SCROLLLOCK" | "PAUSE" | "PRINTSCREEN" | "SYSRQ" => Some(format!(
            "Hotkey '{upper}' is a Linux/PC key absent on Apple keyboards (it only fires on \
             external PC keyboards via macOS F13-F15 translation)."
        )),
        // Keys emitted by rdev on macOS (matching src/hotkey_macos.rs::parse_key_name)
        "F1" | "F2" | "F3" | "F4" | "F5" | "F6" | "F7" | "F8" | "F9" | "F10" | "F11" | "F12"
        | "F13" | "F14" | "F15" | "F16" | "F17" | "F18" | "F19" | "F20" | "FN" | "FUNCTION"
        | "GLOBE" | "LEFTALT" | "LEFTOPT" | "LEFTOPTION" | "ALT" | "OPTION" | "RIGHTALT"
        | "RIGHTOPT" | "RIGHTOPTION" | "LEFTCTRL" | "LEFTCONTROL" | "CTRL" | "CONTROL"
        | "RIGHTCTRL" | "RIGHTCONTROL" | "LEFTSHIFT" | "SHIFT" | "RIGHTSHIFT" | "LEFTMETA"
        | "LEFTCMD" | "LEFTCOMMAND" | "CMD" | "COMMAND" | "META" | "RIGHTMETA" | "RIGHTCMD"
        | "RIGHTCOMMAND" | "ESCAPE" | "ESC" | "SPACE" | "TAB" | "CAPSLOCK" | "BACKSPACE"
        | "ENTER" | "RETURN" | "UP" | "UPARROW" | "DOWN" | "DOWNARROW" | "LEFT" | "LEFTARROW"
        | "RIGHT" | "RIGHTARROW" | "HOME" | "END" | "PAGEUP" | "PAGEDOWN" | "DELETE" => None,
        single if single.len() == 1 && single.as_bytes()[0].is_ascii_uppercase() => None,
        _ => Some(format!(
            "Hotkey '{upper}' is not supported by macOS global hotkey capture."
        )),
    }
}

impl HotkeyConfig {
    /// Apply `VOXTYPE_*` environment overrides to this section.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) {
        if let Some(key) = env.var("VOXTYPE_HOTKEY") {
            self.key = key;
        }
        if let Some(val) = env.var("VOXTYPE_HOTKEY_ENABLED") {
            self.enabled = crate::config::load::parse_bool_env(&val);
        }
        if let Some(key) = env.var("VOXTYPE_CANCEL_KEY") {
            self.cancel_key = Some(key);
        }
        if let Some(key) = env.var("VOXTYPE_PASTE_LAST_KEY") {
            self.paste_last_key = Some(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn test_parse_hotkey_disabled_without_key() {
        // Regression test for GitHub issue #17
        // When hotkey is disabled, the key field should not be required
        let toml_str = r#"
            [hotkey]
            enabled = false

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(!config.hotkey.enabled);
        assert_eq!(config.hotkey.key, default_hotkey_key()); // platform default
    }

    #[test]
    fn test_parse_toggle_mode() {
        let toml_str = r#"
            [hotkey]
            key = "F13"
            mode = "toggle"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [audio.feedback]
            enabled = true
            theme = "subtle"
            volume = 0.5

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.hotkey.key, "F13");
        assert_eq!(config.hotkey.mode, ActivationMode::Toggle);
        assert!(config.audio.feedback.enabled);
        assert_eq!(config.audio.feedback.theme, "subtle");
        assert_eq!(config.audio.feedback.volume, 0.5);
    }

    #[test]
    fn test_parse_min_hold_ms() {
        let toml_str = r#"
            [hotkey]
            key = "CAPSLOCK"
            min_hold_ms = 1500

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.hotkey.min_hold_ms, 1500);
    }

    #[test]
    fn test_min_hold_ms_defaults_to_zero() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.hotkey.min_hold_ms, 0);
    }

    #[test]
    fn test_parse_profile_modifiers() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [hotkey.profile_modifiers]
            LEFTSHIFT = "translate"
            RIGHTALT = "formal"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"

            [profiles.translate]
            post_process_command = "translate.sh"

            [profiles.formal]
            post_process_command = "formal.sh"
            post_process_timeout_ms = 15000
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.hotkey.profile_modifiers.len(), 2);
        assert_eq!(
            config.hotkey.profile_modifiers.get("LEFTSHIFT").unwrap(),
            "translate"
        );
        assert_eq!(
            config.hotkey.profile_modifiers.get("RIGHTALT").unwrap(),
            "formal"
        );
        assert!(config.get_profile("translate").is_some());
        assert!(config.get_profile("formal").is_some());
        assert_eq!(
            config
                .get_profile("translate")
                .unwrap()
                .post_process_command
                .as_deref(),
            Some("translate.sh")
        );
    }

    #[test]
    fn test_profile_modifiers_default_empty() {
        let toml_str = r#"
            [hotkey]
            key = "SCROLLLOCK"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert!(config.hotkey.profile_modifiers.is_empty());
    }

    #[test]
    fn test_parse_language_modifiers() {
        let toml_str = r#"
            [hotkey]
            key = "RIGHTCTRL"

            [hotkey.language_modifiers]
            RIGHTSHIFT = "pt"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
        "#;

        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config
                .hotkey
                .language_modifiers
                .get("RIGHTSHIFT")
                .map(String::as_str),
            Some("pt")
        );
        assert!(HotkeyConfig::default().language_modifiers.is_empty());
    }

    #[test]
    fn macos_hotkey_issue_flags_insert_and_linux_only_keys() {
        for bad in ["INSERT", "insert", " ins "] {
            let issue = macos_hotkey_issue(bad).expect("INSERT must warn on macOS");
            assert!(issue.contains("INSERT"), "{bad}: {issue}");
        }
        for pc_key in ["SCROLLLOCK", "PAUSE", "PRINTSCREEN", "SYSRQ"] {
            let issue = macos_hotkey_issue(pc_key).expect("PC key must warn on macOS");
            assert!(issue.contains(pc_key), "{pc_key}: {issue}");
        }
        for high_f in ["F21", "F22", "F23", "F24"] {
            let issue = macos_hotkey_issue(high_f).expect("F21+ must warn on macOS");
            assert!(issue.contains("F20"), "{high_f}: {issue}");
        }
        for unknown in ["", "MENU", "COMPOSE", "NUMLOCK", "KEY_INSERT", "BTN_SIDE"] {
            assert!(
                macos_hotkey_issue(unknown).is_some(),
                "{unknown} must warn on macOS"
            );
        }
    }

    #[test]
    fn macos_hotkey_issue_accepts_supported_macos_keys() {
        for good in [
            "FN",
            "fn",
            "GLOBE",
            "F1",
            "F12",
            "F13",
            "F16",
            "F20",
            "RIGHTALT",
            "RIGHTOPTION",
            "RIGHTCTRL",
            "RIGHTMETA",
            "CAPSLOCK",
        ] {
            assert_eq!(
                macos_hotkey_issue(good),
                None,
                "{good} should be accepted on macOS"
            );
        }
    }
}
