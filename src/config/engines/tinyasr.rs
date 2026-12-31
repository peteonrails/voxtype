//! Telegram TinyASR engine configuration.

use serde::{Deserialize, Serialize};

use super::super::{default_on_demand_loading, LanguageConfig};

/// Default TinyASR language pack filename (`en-ru-uk.tzf`, ~36.5 MiB).
pub const DEFAULT_TINYASR_MODEL: &str = "en-ru-uk.tzf";

/// Default beam width for TinyASR decoding (`4`; `1` = greedy).
pub const DEFAULT_TINYASR_BEAM_SIZE: usize = 4;

/// Telegram TinyASR (~30–38 MiB INT4 Zipformer, 75+ languages, pure Rust via
/// `voxasr::tinyasr`) configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TinyAsrConfig {
    /// Language pack filename (e.g. `"en-ru-uk.tzf"`), pack name without
    /// `.tzf` (e.g. `"en-ru-uk"`), or absolute path to a `.tzf` file.
    #[serde(default = "default_model")]
    pub model: String,

    /// Language for transcription:
    /// - `"auto"` (default): detect with `tinylid.bin` among the pack's languages
    /// - Single language code: `"en"`, `"sr-Latn"`, `"zh-CN"`, etc.
    /// - Constrained list: `["en", "ru"]` or `"en,ru"`
    #[serde(default = "default_language")]
    pub language: LanguageConfig,

    /// Optional initial prompt / context biasing words (names, jargon, rare terms).
    #[serde(default)]
    pub initial_prompt: Option<String>,

    /// Beam width for full-context decoding (clamped to `>= 1`, default `4`).
    #[serde(default = "default_beam_size")]
    pub beam_size: usize,

    /// Enable native live streaming via `TinyAsrModel::start_stream`.
    #[serde(default)]
    pub streaming: bool,

    /// Number of CPU threads for inference (falls back to `[inference] threads`, then auto).
    #[serde(default)]
    pub threads: Option<usize>,

    /// Load model on-demand when recording starts (`true`) or keep loaded (`false`).
    #[serde(default = "default_on_demand_loading")]
    pub on_demand_loading: bool,
}

fn default_model() -> String {
    DEFAULT_TINYASR_MODEL.to_string()
}

fn default_language() -> LanguageConfig {
    LanguageConfig::Single("auto".to_string())
}

fn default_beam_size() -> usize {
    DEFAULT_TINYASR_BEAM_SIZE
}

impl Default for TinyAsrConfig {
    fn default() -> Self {
        Self {
            model: default_model(),
            language: default_language(),
            initial_prompt: None,
            beam_size: default_beam_size(),
            streaming: false,
            threads: None,
            on_demand_loading: false,
        }
    }
}

impl TinyAsrConfig {
    /// Effective beam width, clamped to at least 1.
    pub fn effective_beam_size(&self) -> usize {
        self.beam_size.max(1)
    }

    /// Apply `VOXTYPE_TINYASR_*` environment overrides, creating the section
    /// only when one of its variables is set.
    pub(crate) fn apply_env(slot: &mut Option<Self>, env: &crate::config::load::Env) {
        if let Some(model) = env.var("VOXTYPE_TINYASR_MODEL") {
            let trimmed = model.trim();
            if !trimmed.is_empty() {
                slot.get_or_insert_with(Default::default).model = trimmed.to_string();
            }
        }
        if let Some(language) = env.var("VOXTYPE_TINYASR_LANGUAGE") {
            let trimmed = language.trim();
            if !trimmed.is_empty() {
                slot.get_or_insert_with(Default::default).language =
                    LanguageConfig::from_comma_separated(trimmed);
            }
        }
        if let Some(prompt) = env.var("VOXTYPE_TINYASR_INITIAL_PROMPT") {
            let trimmed = prompt.trim();
            slot.get_or_insert_with(Default::default).initial_prompt =
                (!trimmed.is_empty()).then(|| trimmed.to_string());
        }
        if let Some(value) = env.var("VOXTYPE_TINYASR_BEAM_SIZE") {
            if let Ok(beam) = value.trim().parse::<usize>() {
                slot.get_or_insert_with(Default::default).beam_size = beam.max(1);
            }
        }
        if let Some(value) = env.var("VOXTYPE_TINYASR_STREAMING") {
            slot.get_or_insert_with(Default::default).streaming =
                crate::config::load::parse_bool_env(&value);
        }
        if let Some(value) = env.var("VOXTYPE_TINYASR_THREADS") {
            if let Ok(threads) = value.trim().parse::<usize>() {
                slot.get_or_insert_with(Default::default).threads = Some(threads);
            }
        }
        if let Some(value) = env.var("VOXTYPE_TINYASR_ON_DEMAND_LOADING") {
            slot.get_or_insert_with(Default::default).on_demand_loading =
                crate::config::load::parse_bool_env(&value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, TranscriptionEngine};

    #[test]
    fn tinyasr_defaults_and_full_section_parse() {
        let minimal: Config = toml::from_str("engine = \"tinyasr\"\n[tinyasr]\n").unwrap();
        assert_eq!(minimal.engine, TranscriptionEngine::TinyAsr);
        let cfg = minimal.tinyasr.as_ref().unwrap();
        assert_eq!(cfg.model, "en-ru-uk.tzf");
        assert_eq!(cfg.language, LanguageConfig::Single("auto".to_string()));
        assert_eq!(cfg.initial_prompt, None);
        assert_eq!(cfg.beam_size, 4);
        assert_eq!(cfg.effective_beam_size(), 4);
        assert!(!cfg.streaming);
        assert_eq!(cfg.threads, None);
        assert!(!cfg.on_demand_loading);

        let rich: Config = toml::from_str(
            r#"
engine = "tinyasr"

[tinyasr]
model = "bg-sr-hr-bs-sl-mk"
language = ["sr-Latn", "hr"]
initial_prompt = "Voxtype, PipeWire"
beam_size = 2
streaming = true
threads = 4
on_demand_loading = false
"#,
        )
        .unwrap();
        let cfg = rich.tinyasr.as_ref().unwrap();
        assert_eq!(cfg.model, "bg-sr-hr-bs-sl-mk");
        assert_eq!(
            cfg.language,
            LanguageConfig::Multiple(vec!["sr-Latn".into(), "hr".into()])
        );
        assert_eq!(cfg.initial_prompt.as_deref(), Some("Voxtype, PipeWire"));
        assert_eq!(cfg.beam_size, 2);
        assert!(cfg.streaming);
        assert_eq!(cfg.threads, Some(4));
        assert!(rich.streaming_enabled());
        assert!(rich.streaming_active());
    }

    #[test]
    fn tinyasr_beam_size_zero_clamps_to_one() {
        let cfg: TinyAsrConfig = toml::from_str("beam_size = 0\n").unwrap();
        assert_eq!(cfg.effective_beam_size(), 1);
    }
}
