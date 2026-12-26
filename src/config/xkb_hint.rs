//! Per-language XKB layout hints for the typing drivers.

use super::OutputConfig;

/// Result of applying a per-language XKB layout/variant hint to output config.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppliedLanguageXkbHint {
    /// Layout found in `language_to_layout`, if any.
    pub layout: Option<String>,
    /// Variant found in `language_to_variant`, if any.
    pub variant: Option<String>,
    /// Whether the layout was applied to eitype for this transcription.
    pub eitype_layout_applied: bool,
    /// Whether the layout was applied to dotool for this transcription.
    pub dotool_layout_applied: bool,
    /// Whether the variant was applied to eitype for this transcription.
    pub eitype_variant_applied: bool,
    /// Whether the variant was applied to dotool for this transcription.
    pub dotool_variant_applied: bool,
}

impl AppliedLanguageXkbHint {
    pub fn is_empty(&self) -> bool {
        self.layout.is_none() && self.variant.is_none()
    }
}

/// Built-in mapping from two-letter ISO 639-1 language codes to XKB layout
/// codes. Used when the transcriber reports a detected language and the user
/// has not set an explicit `eitype_xkb_layout` / `dotool_xkb_layout`.
///
/// Covers the most common cases where layout code matches language code
/// (en→us is the notable exception). Users can extend or override this map
/// in config under `[output] language_to_layout`. To disable automatic
/// layout selection entirely, set `language_to_layout = {}` in config.
pub fn default_language_to_layout() -> std::collections::HashMap<String, String> {
    let mut m = std::collections::HashMap::new();
    // English uses "us" by convention, not "en".
    m.insert("en".to_string(), "us".to_string());
    // Other common languages where layout name matches ISO 639-1.
    for code in [
        "ru", "de", "fr", "es", "it", "pl", "uk", "cs", "sk", "sv", "no", "fi", "da", "nl", "pt",
        "tr", "gr", "hu", "ro", "bg", "hr", "sr", "sl", "lt", "lv", "et", "is", "ca", "eu",
    ] {
        m.insert(code.to_string(), code.to_string());
    }
    // Greek uses "gr" not "el".
    m.insert("el".to_string(), "gr".to_string());
    // Japanese, Korean, Chinese typically need IMEs rather than XKB layouts,
    // but voxtype passes the hint through so users can map them as they wish.
    m.insert("ja".to_string(), "jp".to_string());
    m.insert("ko".to_string(), "kr".to_string());
    m
}

impl OutputConfig {
    /// Apply per-language XKB layout/variant hints to eitype and dotool.
    ///
    /// Explicit driver-specific settings win independently per field:
    /// `dotool_xkb_layout` prevents only the automatic dotool layout, while
    /// `dotool_xkb_variant` prevents only the automatic dotool variant.
    pub fn apply_language_xkb_hint(&mut self, lang: &str) -> AppliedLanguageXkbHint {
        let layout = self.language_to_layout.get(lang).cloned();
        let variant = self.language_to_variant.get(lang).cloned();
        let mut applied = AppliedLanguageXkbHint {
            layout,
            variant,
            ..AppliedLanguageXkbHint::default()
        };

        if let Some(ref layout) = applied.layout {
            if self.eitype_xkb_layout.is_none() {
                self.eitype_xkb_layout = Some(layout.clone());
                applied.eitype_layout_applied = true;
            }
            if self.dotool_xkb_layout.is_none() {
                self.dotool_xkb_layout = Some(layout.clone());
                applied.dotool_layout_applied = true;
            }
        }

        if let Some(ref variant) = applied.variant {
            if self.eitype_xkb_variant.is_none() {
                self.eitype_xkb_variant = Some(variant.clone());
                applied.eitype_variant_applied = true;
            }
            if self.dotool_xkb_variant.is_none() {
                self.dotool_xkb_variant = Some(variant.clone());
                applied.dotool_variant_applied = true;
            }
        }

        applied
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn test_default_language_to_layout_common_cases() {
        let map = default_language_to_layout();
        // English maps to "us", the XKB convention.
        assert_eq!(map.get("en"), Some(&"us".to_string()));
        // Russian, German, French, Spanish are direct passthroughs.
        assert_eq!(map.get("ru"), Some(&"ru".to_string()));
        assert_eq!(map.get("de"), Some(&"de".to_string()));
        assert_eq!(map.get("fr"), Some(&"fr".to_string()));
        assert_eq!(map.get("es"), Some(&"es".to_string()));
        // Greek uses "gr", not "el".
        assert_eq!(map.get("el"), Some(&"gr".to_string()));
        // Japanese / Korean map to common XKB names.
        assert_eq!(map.get("ja"), Some(&"jp".to_string()));
        assert_eq!(map.get("ko"), Some(&"kr".to_string()));
    }

    #[test]
    fn test_output_config_default_includes_language_layout_map() {
        let cfg = Config::default();
        assert!(!cfg.output.language_to_layout.is_empty());
        assert_eq!(
            cfg.output.language_to_layout.get("en"),
            Some(&"us".to_string())
        );
        assert!(cfg.output.language_to_variant.is_empty());
        // New eitype layout fields are unset by default; the layout is
        // inferred from the detected language only when both fields are
        // empty (see daemon::handle_transcription_result).
        assert!(cfg.output.eitype_xkb_layout.is_none());
        assert!(cfg.output.eitype_xkb_variant.is_none());
    }

    #[test]
    fn test_parse_eitype_layout_from_toml() {
        let toml_str = r#"
            [hotkey]
            key = "PAUSE"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"
            eitype_xkb_layout = "ru"
            eitype_xkb_variant = "phonetic"
        "#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(config.output.eitype_xkb_layout, Some("ru".to_string()));
        assert_eq!(
            config.output.eitype_xkb_variant,
            Some("phonetic".to_string())
        );
    }

    #[test]
    fn test_parse_language_to_layout_override() {
        // User can override individual mappings (e.g. Brazilian Portuguese
        // typically needs the `br` layout, not `pt`). Providing the field
        // replaces the built-in defaults; users are expected to copy
        // entries they want to keep (documented in CONFIGURATION.md).
        let toml_str = r#"
            [hotkey]
            key = "PAUSE"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = "en"

            [output]
            mode = "type"

            [output.language_to_layout]
            pt = "br"
            en = "dvorak"
        "#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config.output.language_to_layout.get("pt"),
            Some(&"br".to_string())
        );
        assert_eq!(
            config.output.language_to_layout.get("en"),
            Some(&"dvorak".to_string())
        );
    }

    #[test]
    fn test_parse_language_to_variant() {
        let toml_str = r#"
            [hotkey]
            key = "PAUSE"

            [audio]
            device = "default"
            sample_rate = 16000
            max_duration_secs = 60

            [whisper]
            model = "base.en"
            language = ["en", "ru"]

            [output]
            mode = "type"

            [output.language_to_layout]
            en = "us"
            ru = "ru"

            [output.language_to_variant]
            ru = "phonetic"
        "#;
        let config: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(
            config.output.language_to_variant.get("ru"),
            Some(&"phonetic".to_string())
        );
        assert!(!config.output.language_to_variant.contains_key("en"));
    }

    #[test]
    fn test_apply_language_xkb_hint_applies_layout_and_variant() {
        let mut output = Config::default().output;
        output
            .language_to_variant
            .insert("ru".to_string(), "phonetic".to_string());

        let applied = output.apply_language_xkb_hint("ru");

        assert_eq!(applied.layout, Some("ru".to_string()));
        assert_eq!(applied.variant, Some("phonetic".to_string()));
        assert!(applied.eitype_layout_applied);
        assert!(applied.dotool_layout_applied);
        assert!(applied.eitype_variant_applied);
        assert!(applied.dotool_variant_applied);
        assert_eq!(output.eitype_xkb_layout, Some("ru".to_string()));
        assert_eq!(output.dotool_xkb_layout, Some("ru".to_string()));
        assert_eq!(output.eitype_xkb_variant, Some("phonetic".to_string()));
        assert_eq!(output.dotool_xkb_variant, Some("phonetic".to_string()));
    }

    #[test]
    fn test_apply_language_xkb_hint_does_not_leak_variant_between_languages() {
        let mut output = Config::default().output;
        output
            .language_to_variant
            .insert("ru".to_string(), "phonetic".to_string());

        let applied = output.apply_language_xkb_hint("en");

        assert_eq!(applied.layout, Some("us".to_string()));
        assert_eq!(applied.variant, None);
        assert_eq!(output.eitype_xkb_layout, Some("us".to_string()));
        assert_eq!(output.dotool_xkb_layout, Some("us".to_string()));
        assert_eq!(output.eitype_xkb_variant, None);
        assert_eq!(output.dotool_xkb_variant, None);
    }

    #[test]
    fn test_apply_language_xkb_hint_preserves_explicit_variant() {
        let mut output = Config::default().output;
        output.eitype_xkb_variant = Some("explicit-eitype".to_string());
        output.dotool_xkb_variant = Some("explicit-dotool".to_string());
        output
            .language_to_variant
            .insert("ru".to_string(), "phonetic".to_string());

        let applied = output.apply_language_xkb_hint("ru");

        assert_eq!(applied.variant, Some("phonetic".to_string()));
        assert!(!applied.eitype_variant_applied);
        assert!(!applied.dotool_variant_applied);
        assert_eq!(
            output.eitype_xkb_variant,
            Some("explicit-eitype".to_string())
        );
        assert_eq!(
            output.dotool_xkb_variant,
            Some("explicit-dotool".to_string())
        );
    }
}
