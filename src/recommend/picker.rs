//! Shared language-first selection planner for CLI setup, `voxtype info`,
//! TUI, and GUI settings (#997).
//!
//! Guarantees:
//! - Setup, CLI, TUI, and GUI all share one language list and recommendation engine.
//! - Existing working configurations are never silently replaced.
//! - Nothing is downloaded or migrated without explicit consent.
//! - Manual model/backend overrides are preserved.
//! - In automatic mode, accepted language changes apply between utterances,
//!   never mid-utterance.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{Config, DictationSource, TranscriptionEngine};
use crate::model_catalog::model_installed_in;

use super::engine::{
    normalize_language, recommend_for_language_and_hardware, LanguageHardwareRecommendation,
};
use super::matrix::find_model_record;
use super::probe::HardwareProbe;

/// One language choice shown in language-first pickers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageOption {
    pub code: &'static str,
    pub name: &'static str,
    pub native_name: &'static str,
}

const LANGUAGE_OPTIONS: &[LanguageOption] = &[
    LanguageOption {
        code: "auto",
        name: "Automatic (Multilingual)",
        native_name: "Auto",
    },
    LanguageOption {
        code: "en",
        name: "English",
        native_name: "English",
    },
    LanguageOption {
        code: "fr",
        name: "French",
        native_name: "Français",
    },
    LanguageOption {
        code: "de",
        name: "German",
        native_name: "Deutsch",
    },
    LanguageOption {
        code: "es",
        name: "Spanish",
        native_name: "Español",
    },
    LanguageOption {
        code: "it",
        name: "Italian",
        native_name: "Italiano",
    },
    LanguageOption {
        code: "pt",
        name: "Portuguese",
        native_name: "Português",
    },
    LanguageOption {
        code: "nl",
        name: "Dutch",
        native_name: "Nederlands",
    },
    LanguageOption {
        code: "pl",
        name: "Polish",
        native_name: "Polski",
    },
    LanguageOption {
        code: "ru",
        name: "Russian",
        native_name: "Русский",
    },
    LanguageOption {
        code: "uk",
        name: "Ukrainian",
        native_name: "Українська",
    },
    LanguageOption {
        code: "zh",
        name: "Chinese (Mandarin)",
        native_name: "中文",
    },
    LanguageOption {
        code: "yue",
        name: "Cantonese",
        native_name: "粵語",
    },
    LanguageOption {
        code: "ja",
        name: "Japanese",
        native_name: "日本語",
    },
    LanguageOption {
        code: "ko",
        name: "Korean",
        native_name: "한국어",
    },
    LanguageOption {
        code: "ar",
        name: "Arabic",
        native_name: "العربية",
    },
    LanguageOption {
        code: "hi",
        name: "Hindi",
        native_name: "हिन्दी",
    },
    LanguageOption {
        code: "vi",
        name: "Vietnamese",
        native_name: "Tiếng Việt",
    },
    LanguageOption {
        code: "tr",
        name: "Turkish",
        native_name: "Türkçe",
    },
    LanguageOption {
        code: "sv",
        name: "Swedish",
        native_name: "Svenska",
    },
    LanguageOption {
        code: "da",
        name: "Danish",
        native_name: "Dansk",
    },
    LanguageOption {
        code: "fi",
        name: "Finnish",
        native_name: "Suomi",
    },
    LanguageOption {
        code: "cs",
        name: "Czech",
        native_name: "Čeština",
    },
    LanguageOption {
        code: "el",
        name: "Greek",
        native_name: "Ελληνικά",
    },
    LanguageOption {
        code: "hu",
        name: "Hungarian",
        native_name: "Magyar",
    },
    LanguageOption {
        code: "ro",
        name: "Romanian",
        native_name: "Română",
    },
];

/// Return the canonical advertised language list for all pickers.
pub fn advertised_languages() -> &'static [LanguageOption] {
    LANGUAGE_OPTIONS
}

/// Plan computed before changing anything when the user picks a language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LanguageSelectionPlan {
    pub language: String,
    pub recommendation: LanguageHardwareRecommendation,
    pub existing_engine: String,
    pub existing_model: String,
    pub existing_config_ready: bool,
    pub existing_config_compatible: bool,
    pub requires_download: bool,
    /// Consent is always required before downloading or replacing a working config.
    pub consent_required: bool,
    /// Accepted language changes take effect between utterances, never during one.
    pub applies_between_utterances: bool,
}

/// What the user chose in response to a [`LanguageSelectionPlan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionDecision {
    /// Accept the recommended model for the chosen language.
    Accept,
    /// Keep or choose a specific engine and model manually.
    ManualOverride { engine: String, model: String },
    /// Decline any change; leave existing configuration untouched.
    Decline,
}

/// Resulting config + action metadata after applying a [`SelectionDecision`].
#[derive(Debug, Clone)]
pub struct SelectionOutcome {
    pub config: Config,
    pub changed: bool,
    pub needs_download: bool,
    pub manual_override_kept: bool,
    pub applies_between_utterances: bool,
    pub summary: String,
}

/// Compute a non-destructive language-first selection plan for `language`.
pub fn plan_language_selection(
    config: &Config,
    language: &str,
    probe: &HardwareProbe,
    models_dir: &Path,
) -> LanguageSelectionPlan {
    let normalized = normalize_language(Some(language));
    let recommendation = recommend_for_language_and_hardware(Some(&normalized), probe);

    let existing_engine = config.engine.name().to_string();
    let existing_model = config.model_name().to_string();
    let existing_config_ready = crate::first_run::local_model_ready_in(config, models_dir)
        || config.setup_configured(DictationSource::Cloud);

    let existing_config_compatible = find_model_record(&existing_model)
        .is_some_and(|record| record.supports_language(&normalized));

    let recommended_installed = model_installed_in(
        models_dir,
        &recommendation.primary.engine,
        &recommendation.primary.model,
    );
    let requires_download = !recommended_installed;
    let consent_required = requires_download || existing_config_ready;

    LanguageSelectionPlan {
        language: normalized,
        recommendation,
        existing_engine,
        existing_model,
        existing_config_ready,
        existing_config_compatible,
        requires_download,
        consent_required,
        applies_between_utterances: true,
    }
}

/// Apply the user's explicit decision to a copy of `config` without touching
/// disk or downloading anything. Callers persist only after user consent.
pub fn apply_selection_decision(
    config: &Config,
    plan: &LanguageSelectionPlan,
    decision: SelectionDecision,
) -> Result<SelectionOutcome, String> {
    match decision {
        SelectionDecision::Decline => Ok(SelectionOutcome {
            config: config.clone(),
            changed: false,
            needs_download: false,
            manual_override_kept: false,
            applies_between_utterances: true,
            summary: format!(
                "Kept existing configuration ({} / {}); nothing downloaded or changed.",
                plan.existing_engine, plan.existing_model
            ),
        }),
        SelectionDecision::ManualOverride { engine, model } => {
            let parsed: TranscriptionEngine = engine
                .parse()
                .map_err(|_| format!("Unknown transcription engine '{engine}'"))?;
            let mut next = config.clone();
            next.set_model_for(parsed, &model);
            if plan.language != "auto" {
                next.text.language = plan.language.clone();
            }
            let _ = next.set_engine_language(&plan.language);
            Ok(SelectionOutcome {
                config: next,
                changed: true,
                needs_download: false,
                manual_override_kept: true,
                applies_between_utterances: true,
                summary: format!(
                    "Kept manual choice {} / {} for language '{}' (takes effect between utterances).",
                    engine, model, plan.language
                ),
            })
        }
        SelectionDecision::Accept => {
            let pick = &plan.recommendation.primary;
            let parsed: TranscriptionEngine = pick
                .engine
                .parse()
                .map_err(|_| format!("Unknown recommended engine '{}'", pick.engine))?;
            let mut next = config.clone();
            next.set_model_for(parsed, &pick.model);
            if parsed == TranscriptionEngine::Gguf {
                if let Some(arch) = &pick.gguf_architecture {
                    next.gguf.get_or_insert_with(Default::default).architecture = arch.clone();
                }
            }
            if plan.language != "auto" {
                next.text.language = plan.language.clone();
            }
            let _ = next.set_engine_language(&plan.language);
            Ok(SelectionOutcome {
                config: next,
                changed: true,
                needs_download: plan.requires_download,
                manual_override_kept: false,
                applies_between_utterances: true,
                summary: format!(
                    "Selected {} ({}) for '{}' (takes effect between utterances).",
                    pick.display_name, pick.model, plan.language
                ),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_manual_override_decline_and_upgrade_flows() {
        let tmp = tempfile::tempdir().unwrap();
        let probe = HardwareProbe::synthetic_discrete_gpu("AMD Radeon RX 7800 XT", 16_384);

        // Existing working Whisper English setup.
        std::fs::write(
            tmp.path().join("ggml-base.en.bin"),
            [b"lmgg".as_slice(), &[0u8; 44]].concat(),
        )
        .unwrap();
        let mut existing: Config =
            toml::from_str("[whisper]\nmodel = \"base.en\"\nlanguage = \"en\"\n").unwrap();
        existing.resolve_dictation();

        let plan = plan_language_selection(&existing, "ru", &probe, tmp.path());
        assert!(plan.existing_config_ready);
        assert!(!plan.existing_config_compatible);
        assert!(plan.consent_required);
        assert!(plan.requires_download);
        assert!(plan.applies_between_utterances);
        assert_eq!(
            plan.recommendation.primary.model,
            "gigaam-v4-e2e-rnnt-Q8_0.gguf"
        );

        // 1. Decline leaves existing working config completely unchanged.
        let declined =
            apply_selection_decision(&existing, &plan, SelectionDecision::Decline).unwrap();
        assert!(!declined.changed);
        assert!(!declined.needs_download);
        assert_eq!(declined.config.engine, TranscriptionEngine::Whisper);
        assert_eq!(declined.config.model_name(), "base.en");

        // 2. Manual override preserves user's chosen engine/model.
        let manual = apply_selection_decision(
            &existing,
            &plan,
            SelectionDecision::ManualOverride {
                engine: "whisper".to_string(),
                model: "small".to_string(),
            },
        )
        .unwrap();
        assert!(manual.changed);
        assert!(manual.manual_override_kept);
        assert_eq!(manual.config.engine, TranscriptionEngine::Whisper);
        assert_eq!(manual.config.model_name(), "small");
        assert_eq!(manual.config.text.language, "ru");

        // 3. Accept switches to recommended model + architecture and applies between utterances.
        let accepted =
            apply_selection_decision(&existing, &plan, SelectionDecision::Accept).unwrap();
        assert!(accepted.changed);
        assert!(accepted.needs_download);
        assert!(accepted.applies_between_utterances);
        assert_eq!(accepted.config.engine, TranscriptionEngine::Gguf);
        assert_eq!(accepted.config.model_name(), "gigaam-v4-e2e-rnnt-Q8_0.gguf");
        assert_eq!(
            accepted.config.gguf.as_ref().unwrap().architecture,
            "gigaam"
        );
        assert_eq!(accepted.config.text.language, "ru");
    }

    #[test]
    fn upgrade_from_existing_compatible_config_never_replaces_silently() {
        let tmp = tempfile::tempdir().unwrap();
        let probe = HardwareProbe::synthetic_fast_cpu(16_384);
        std::fs::write(
            tmp.path().join("ggml-small.en.bin"),
            [b"lmgg".as_slice(), &[0u8; 44]].concat(),
        )
        .unwrap();
        let mut existing: Config =
            toml::from_str("[whisper]\nmodel = \"small.en\"\nlanguage = \"en\"\n").unwrap();
        existing.resolve_dictation();

        let plan = plan_language_selection(&existing, "en", &probe, tmp.path());
        assert!(plan.existing_config_ready);
        assert!(plan.existing_config_compatible);
        assert!(plan.consent_required);
    }
}
