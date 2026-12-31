//! Hotkey detection configuration.

use std::collections::{HashMap, HashSet};
use std::fmt;

use serde::de::{self, Deserializer, SeqAccess, Visitor};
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
#[derive(Debug, Clone, Serialize)]
pub struct HotkeyConfig {
    /// Primary key name (evdev KEY_* constant name, without the KEY_ prefix)
    /// Examples: "SCROLLLOCK", "RIGHTALT", "PAUSE", "F24"
    ///
    /// In TOML, `key` also accepts a non-empty array of key names (e.g.
    /// `key = ["INSERT", "RIGHTALT"]`): the first entry becomes `key` and
    /// the remaining entries are prepended to `additional_keys`.
    pub key: String,

    /// Additional key names that trigger the same push-to-talk / toggle action
    /// as `key` (e.g. one key per keyboard when switching between a split
    /// keyboard and a laptop keyboard).
    /// Examples: ["RIGHTALT"], ["RIGHTALT", "F13"]
    pub additional_keys: Vec<String>,

    /// Optional modifier keys that must also be held
    /// Examples: ["LEFTCTRL"], ["LEFTALT", "LEFTSHIFT"]
    pub modifiers: Vec<String>,

    /// Activation mode: push_to_talk (hold to record) or toggle (press to start/stop)
    pub mode: ActivationMode,

    /// Minimum hold time in milliseconds for a push-to-talk press to count as
    /// dictation. Releasing the hotkey earlier sends a TooShort (discard)
    /// instead of a Released, so the recording is discarded rather than
    /// transcribed: short accidental taps of the hotkey produce no text. Only
    /// applies in push_to_talk mode. 0 (default) keeps the previous behavior
    /// where every release transcribes.
    pub min_hold_ms: u64,

    /// Enable built-in hotkey detection (default: true)
    /// Set to false when using compositor keybindings (Hyprland, Sway) instead
    /// When disabled, use `voxtype record start/stop/toggle` to control recording
    pub enabled: bool,

    /// Optional cancel key (evdev KEY_* constant name, without KEY_ prefix)
    /// When pressed, cancels the current recording or transcription
    /// Examples: "ESC", "BACKSPACE", "F12"
    pub cancel_key: Option<String>,

    /// Optional key that pastes the last dictation again (built-in hotkey
    /// detection only). A key, or modifiers and a key joined with `+`.
    /// CTRL, ALT, SHIFT and SUPER match either side; LEFTCTRL and friends
    /// match one. Needs history on, since that is where the text is kept.
    /// Examples: "CTRL+ALT+V", "F9"
    pub paste_last_key: Option<String>,

    /// Optional modifier key for secondary model selection (evdev KEY_* name, without KEY_ prefix)
    /// When held while pressing the hotkey, uses secondary_model instead of the default model
    /// Examples: "LEFTSHIFT", "RIGHTALT", "LEFTCTRL"
    pub model_modifier: Option<String>,

    /// Optional modifier keys that activate named profiles (evdev KEY_* names, without KEY_ prefix)
    /// When held while pressing the hotkey, activates the named profile for post-processing
    /// Example: { "LEFTSHIFT" = "translate" } activates [profiles.translate] when Shift is held
    pub profile_modifiers: HashMap<String, String>,

    /// Modifier keys that pick the Whisper language for one recording,
    /// skipping language detection. Held when the hotkey goes down, or
    /// pressed any time before the recording stops.
    /// Example: { "RIGHTSHIFT" = "pt" }
    pub language_modifiers: HashMap<String, String>,

    /// Double-tap the hotkey to keep recording without holding it
    /// (push_to_talk only). The recording then runs until the next press.
    /// A single short tap is discarded instead of transcribed.
    pub double_tap_latch: bool,

    /// Longest press, in milliseconds, that counts as a tap for the
    /// double-tap latch
    pub double_tap_max_tap_ms: u32,

    /// How long after a tap, in milliseconds, a second press latches the
    /// recording on
    pub double_tap_window_ms: u32,
    /// Cancel the recording when another key is pressed while the hotkey is
    /// held, so a shortcut that shares the hotkey (Right Ctrl+C with
    /// key = "RIGHTCTRL") doesn't start a dictation. Modifier keys don't count.
    pub cancel_on_other_key: bool,
}

enum HotkeyKeyField {
    Single(String),
    Multiple(Vec<String>),
}

fn default_hotkey_key_field() -> HotkeyKeyField {
    HotkeyKeyField::Single(default_hotkey_key())
}

impl<'de> Deserialize<'de> for HotkeyKeyField {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct HotkeyKeyVisitor;

        impl<'de> Visitor<'de> for HotkeyKeyVisitor {
            type Value = HotkeyKeyField;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a key name string or a non-empty array of key names")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(HotkeyKeyField::Single(value.to_string()))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(HotkeyKeyField::Single(value))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut keys = Vec::new();
                while let Some(key) = seq.next_element::<String>()? {
                    if key.trim().is_empty() {
                        return Err(de::Error::custom(
                            "hotkey.key array entries cannot be empty",
                        ));
                    }
                    keys.push(key);
                }
                if keys.is_empty() {
                    return Err(de::Error::custom(
                        "hotkey.key array must contain at least one key",
                    ));
                }
                Ok(HotkeyKeyField::Multiple(keys))
            }
        }

        deserializer.deserialize_any(HotkeyKeyVisitor)
    }
}

#[derive(Deserialize)]
struct HotkeyConfigRaw {
    #[serde(default = "default_hotkey_key_field")]
    key: HotkeyKeyField,
    #[serde(default)]
    additional_keys: Vec<String>,
    #[serde(default)]
    modifiers: Vec<String>,
    #[serde(default)]
    mode: ActivationMode,
    #[serde(default)]
    min_hold_ms: u64,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    cancel_key: Option<String>,
    #[serde(default)]
    paste_last_key: Option<String>,
    #[serde(default)]
    model_modifier: Option<String>,
    #[serde(default)]
    profile_modifiers: HashMap<String, String>,
    #[serde(default)]
    language_modifiers: HashMap<String, String>,
    #[serde(default)]
    double_tap_latch: bool,
    #[serde(default = "default_double_tap_max_tap_ms")]
    double_tap_max_tap_ms: u32,
    #[serde(default = "default_double_tap_window_ms")]
    double_tap_window_ms: u32,
    #[serde(default)]
    cancel_on_other_key: bool,
}

impl<'de> Deserialize<'de> for HotkeyConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = HotkeyConfigRaw::deserialize(deserializer)?;
        let (key, additional_keys) = match raw.key {
            HotkeyKeyField::Single(key) => (key, raw.additional_keys),
            HotkeyKeyField::Multiple(mut keys) => {
                let primary = keys.remove(0);
                keys.extend(raw.additional_keys);
                (primary, keys)
            }
        };

        Ok(Self {
            key,
            additional_keys,
            modifiers: raw.modifiers,
            mode: raw.mode,
            min_hold_ms: raw.min_hold_ms,
            enabled: raw.enabled,
            cancel_key: raw.cancel_key,
            paste_last_key: raw.paste_last_key,
            model_modifier: raw.model_modifier,
            profile_modifiers: raw.profile_modifiers,
            language_modifiers: raw.language_modifiers,
            double_tap_latch: raw.double_tap_latch,
            double_tap_max_tap_ms: raw.double_tap_max_tap_ms,
            double_tap_window_ms: raw.double_tap_window_ms,
            cancel_on_other_key: raw.cancel_on_other_key,
        })
    }
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            key: default_hotkey_key(),
            additional_keys: Vec::new(),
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
    /// Parse a comma-separated list of key names (as used by
    /// `VOXTYPE_HOTKEY_ADDITIONAL_KEYS` and `voxtype config set hotkey.additional_keys`).
    pub fn parse_key_list(raw: &str) -> Vec<String> {
        raw.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// All configured hotkey names, deduplicated (case-insensitive) with the
    /// primary `key` always first. Blank entries in `additional_keys` are
    /// ignored.
    pub fn all_keys(&self) -> Vec<String> {
        let primary = self.key.trim().to_string();
        let mut seen = HashSet::new();
        let mut keys = Vec::with_capacity(1 + self.additional_keys.len());
        seen.insert(primary.to_ascii_uppercase());
        keys.push(primary);

        for extra in &self.additional_keys {
            let trimmed = extra.trim();
            if trimmed.is_empty() {
                continue;
            }
            if seen.insert(trimmed.to_ascii_uppercase()) {
                keys.push(trimmed.to_string());
            }
        }

        keys
    }

    /// Apply `VOXTYPE_*` environment overrides to this section.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) {
        if let Some(key) = env.var("VOXTYPE_HOTKEY") {
            self.key = key;
        }
        if let Some(keys) = env.var("VOXTYPE_HOTKEY_ADDITIONAL_KEYS") {
            self.additional_keys = Self::parse_key_list(&keys);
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

    #[test]
    fn test_parse_additional_keys() {
        let toml_str = r#"
            [hotkey]
            key = "INSERT"
            additional_keys = ["RIGHTALT", "F13"]
        "#;

        let config: Config = crate::config::parse::parse_config_with_defaults(toml_str).unwrap();
        assert_eq!(config.hotkey.key, "INSERT");
        assert_eq!(config.hotkey.additional_keys, vec!["RIGHTALT", "F13"]);
        assert_eq!(config.hotkey.all_keys(), vec!["INSERT", "RIGHTALT", "F13"]);
    }

    #[test]
    fn test_parse_key_array_shorthand() {
        let toml_str = r#"
            [hotkey]
            key = ["INSERT", "RIGHTALT", "F13"]
        "#;

        let config: Config = crate::config::parse::parse_config_with_defaults(toml_str).unwrap();
        assert_eq!(config.hotkey.key, "INSERT");
        assert_eq!(config.hotkey.additional_keys, vec!["RIGHTALT", "F13"]);
        assert_eq!(config.hotkey.all_keys(), vec!["INSERT", "RIGHTALT", "F13"]);

        // Serializes cleanly back to TOML and round-trips identically
        let serialized = toml::to_string(&config.hotkey).unwrap();
        let round_tripped: HotkeyConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(round_tripped.key, "INSERT");
        assert_eq!(round_tripped.additional_keys, vec!["RIGHTALT", "F13"]);
    }

    #[test]
    fn test_parse_key_single_element_array_and_combined_with_additional_keys() {
        let single: Config =
            crate::config::parse::parse_config_with_defaults("[hotkey]\nkey = [\"INSERT\"]\n")
                .unwrap();
        assert_eq!(single.hotkey.key, "INSERT");
        assert!(single.hotkey.additional_keys.is_empty());

        let combined: Config = crate::config::parse::parse_config_with_defaults(
            "[hotkey]\nkey = [\"INSERT\", \"RIGHTALT\"]\nadditional_keys = [\"F13\"]\n",
        )
        .unwrap();
        assert_eq!(combined.hotkey.key, "INSERT");
        assert_eq!(combined.hotkey.additional_keys, vec!["RIGHTALT", "F13"]);
    }

    #[test]
    fn test_parse_key_empty_array_and_blank_entries_rejected() {
        let empty = toml::from_str::<HotkeyConfig>("key = []");
        assert!(empty.is_err(), "empty key array must be rejected");
        assert!(empty.unwrap_err().to_string().contains("at least one key"));

        let blank_first = toml::from_str::<HotkeyConfig>("key = [\"  \"]");
        assert!(blank_first.is_err(), "blank key entry must be rejected");

        let blank_second = toml::from_str::<HotkeyConfig>("key = [\"INSERT\", \"\"]");
        assert!(blank_second.is_err(), "blank key entry must be rejected");

        // Section-salvaging rejects only [hotkey] and keeps other sections
        let (salvaged, rejected) = crate::config::parse_config_salvaging(
            "[hotkey]\nkey = []\n[audio]\nmax_duration_secs = 45\n",
        )
        .unwrap();
        assert_eq!(rejected, vec!["hotkey".to_string()]);
        assert_eq!(salvaged.hotkey.key, default_hotkey_key());
        assert_eq!(salvaged.audio.max_duration_secs, 45);
    }

    #[test]
    fn test_all_keys_deduplicates_preserving_primary_first() {
        let cfg = HotkeyConfig {
            key: " INSERT ".to_string(),
            additional_keys: vec![
                "rightalt".to_string(),
                "insert".to_string(),
                "  RIGHTALT ".to_string(),
                "".to_string(),
                "   ".to_string(),
                "F13".to_string(),
            ],
            ..Default::default()
        };

        assert_eq!(cfg.all_keys(), vec!["INSERT", "rightalt", "F13"]);
    }

    #[test]
    fn test_env_overrides_primary_and_additional_keys_independently() {
        let mut cfg = HotkeyConfig {
            key: "INSERT".to_string(),
            additional_keys: vec!["RIGHTALT".to_string()],
            ..Default::default()
        };

        let only_primary =
            |name: &str| (name == "VOXTYPE_HOTKEY").then(|| std::ffi::OsString::from("PAUSE"));
        cfg.apply_env(&crate::config::load::Env::new(&only_primary));
        assert_eq!(cfg.key, "PAUSE");
        assert_eq!(cfg.additional_keys, vec!["RIGHTALT"]);

        let additional = |name: &str| {
            (name == "VOXTYPE_HOTKEY_ADDITIONAL_KEYS")
                .then(|| std::ffi::OsString::from(" F13 , , F14 "))
        };
        cfg.apply_env(&crate::config::load::Env::new(&additional));
        assert_eq!(cfg.key, "PAUSE");
        assert_eq!(cfg.additional_keys, vec!["F13", "F14"]);

        let clear = |name: &str| {
            (name == "VOXTYPE_HOTKEY_ADDITIONAL_KEYS").then(|| std::ffi::OsString::from(""))
        };
        cfg.apply_env(&crate::config::load::Env::new(&clear));
        assert!(cfg.additional_keys.is_empty());
    }
}
