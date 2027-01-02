//! Shared `[streaming]` tuning and `[streaming_recovery]` safety config.
//!
//! `transcribe::sliding_window::SlidingWindowStreamingTranscriber` wraps any
//! batch `Transcriber` (whisper.cpp, OpenVINO GenAI, …) to add live
//! incremental transcription. Every backend that wraps itself in that engine
//! needs the exact same seven tuning knobs, so they live here once instead of
//! being copied into each engine's own config struct.
//!
//! This is deliberately separate from each engine's own `streaming: bool`
//! switch (e.g. `[whisper] streaming`, `[openvino] streaming`), which stays
//! per-engine: it is what selects the sliding-window engine for *that*
//! backend in the first place (and, for whisper, is gated on `mode =
//! "local"`), not a tunable knob shared across backends.
//!
//! Before this section existed, `[whisper]` and `[openvino]` each carried
//! their own verbatim copy of these seven fields (prefixed
//! `streaming_*`). Those per-engine fields are kept — unchanged, still
//! read straight out of `config.toml` — purely as a fallback for old
//! configs; see [`StreamingConfig::resolve`].
//!
//! Streaming recovery is configured separately so a user can opt out or tune
//! its deadline without changing the legacy tuning precedence.

use serde::{Deserialize, Serialize};

/// Tuning knobs for the shared sliding-window streaming engine, configured
/// once under `[streaming]` instead of once per engine.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct StreamingConfig {
    /// Seconds between re-transcriptions of the rolling buffer. Lower =
    /// more responsive partials, higher CPU/NPU cost.
    pub interval_secs: f32,

    /// Maximum buffered audio (seconds) before the window slides (drops old
    /// samples to respect the model's context limit).
    pub max_buffer_secs: f32,

    /// Close the sentence after a pause this long (seconds): its text gets
    /// one last pass and is never revised again, and the next sentence
    /// starts from an empty buffer. Keeps long dictations out of sliding
    /// mode. `0` (default) disables it; around `0.6` suits dictation.
    pub commit_on_pause_secs: f32,

    /// Skip transcription while whole-buffer RMS is below this.
    pub min_speech_rms: f32,

    /// Minimum buffered audio (seconds) before the first partial is
    /// attempted.
    pub min_audio_secs: f32,

    /// Minimum number of new stable words before a delta is
    /// committed/typed.
    pub partial_min_words: usize,

    /// Type committed deltas live at the cursor (`true`) or only commit
    /// whole segments at once (`false`).
    pub type_partials: bool,

    /// Experimental: type the current best-guess tail immediately and
    /// correct it later via backspace + retype if a later tick disagrees,
    /// instead of withholding it until two consecutive ticks agree. See
    /// `transcribe::sliding_window`'s "Revision mode" doc section.
    pub revision_mode: bool,

    /// Type each sentence once, when it is finished, instead of typing words
    /// while they are spoken. Works with every engine that runs a model on
    /// this machine, needs no `streaming` flag of the engine, and shares one
    /// loaded model with ordinary recordings. The `sentence_*` and `idle_*`
    /// keys tune it; of the keys above it uses only `min_speech_rms`. See
    /// `transcribe::sliding_window::sentence`.
    pub sentence_mode: bool,

    /// Sentence mode only for recordings started with this profile
    /// (`voxtype record start --profile live`); every other recording is
    /// transcribed when it stops. Unset: every recording is live.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,

    /// Seconds between checks for a pause.
    pub sentence_check_secs: f32,

    /// A pause this long (seconds) ends the piece being spoken.
    pub sentence_pause_secs: f32,

    /// A pause this long ends a piece that already lasts
    /// `sentence_short_pause_after_secs`. `0` turns this off.
    pub sentence_short_pause_secs: f32,

    /// See `sentence_short_pause_secs`.
    pub sentence_short_pause_after_secs: f32,

    /// Without any pause, a piece is cut at a quiet moment after this long.
    pub sentence_max_secs: f32,

    /// Digital silence put before and after each piece for the model.
    pub sentence_padding_secs: f32,

    /// Words of the text before a piece given to the model as context.
    /// Whisper only; other engines ignore it.
    pub sentence_context_words: usize,

    /// How many times louder than the background speech must be to be heard.
    pub sentence_noise_ratio: f32,

    /// A full stop that ends a piece waits until the next words show whether
    /// the sentence went on, or until it was quiet for this long (seconds).
    /// `0` types every full stop at once.
    pub sentence_period_hold_secs: f32,

    /// Words that go on with the sentence before the pause, so its full stop
    /// is dropped. English; applied only to English dictation.
    pub sentence_continuation_words: Vec<String>,

    /// Words that go on with the sentence only after a gap shorter than
    /// `sentence_conjunction_gap_secs`.
    pub sentence_conjunctions: Vec<String>,

    /// See `sentence_conjunctions`.
    pub sentence_conjunction_gap_secs: f32,

    /// Stop a live dictation after this long (seconds) without a finished
    /// sentence. `0` never stops it.
    pub idle_stop_secs: f32,

    /// Announce that stop this long before it.
    pub idle_warning_secs: f32,
}

/// Prepositions, relative pronouns and conjunctions that rarely start a
/// sentence. Chosen on 20 minutes of interviews and checked on 20 others.
const CONTINUATION_WORDS: &str = "to of that which who whom whose with without because where by \
     from for like than as at on in into onto or if while during through between about against \
     until unless per via";

fn words(list: &str) -> Vec<String> {
    list.split_whitespace().map(str::to_string).collect()
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            interval_secs: 0.8,
            max_buffer_secs: 29.0,
            commit_on_pause_secs: 0.0,
            min_speech_rms: 0.005,
            min_audio_secs: 1.0,
            partial_min_words: 1,
            type_partials: true,
            revision_mode: false,
            sentence_mode: false,
            profile: None,
            sentence_check_secs: 0.1,
            sentence_pause_secs: 0.65,
            sentence_short_pause_secs: 0.3,
            sentence_short_pause_after_secs: 10.0,
            sentence_max_secs: 18.0,
            sentence_padding_secs: 0.3,
            sentence_context_words: 40,
            sentence_noise_ratio: 2.0,
            sentence_period_hold_secs: 1.1,
            sentence_continuation_words: words(CONTINUATION_WORDS),
            sentence_conjunctions: words("and but so"),
            sentence_conjunction_gap_secs: 0.6,
            idle_stop_secs: 60.0,
            idle_warning_secs: 10.0,
        }
    }
}

/// Recovery settings shared by every streaming backend.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct StreamingRecoveryConfig {
    /// Recover a dictation with the configured batch transcriber when a
    /// streaming backend ends before delivering text.
    pub enabled: bool,

    /// Maximum number of seconds to wait for a streaming backend after the
    /// microphone stops before tearing it down and recovering the dictation.
    pub stop_timeout_secs: u64,
}

impl Default for StreamingRecoveryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            stop_timeout_secs: 30,
        }
    }
}

impl StreamingConfig {
    /// Resolve the effective sliding-window tuning knobs for one engine.
    ///
    /// The shared `[streaming]` section (`shared`) wins outright when
    /// present in config.toml. Otherwise, fall back to `legacy` — that
    /// engine's own deprecated per-field copies (`[whisper]
    /// streaming_interval_secs`, etc.), which used to be the only place
    /// these settings lived. A one-time warning is logged the first time
    /// the fallback is actually carrying a customization (i.e. `legacy`
    /// isn't just the defaults again), so a user who genuinely relies on
    /// the old fields is told to migrate; a user who never touched them
    /// gets identical behavior either way and no noise.
    pub fn resolve(
        shared: Option<&StreamingConfig>,
        legacy: StreamingConfig,
        engine: &str,
    ) -> StreamingConfig {
        if let Some(shared) = shared {
            return shared.clone();
        }

        if legacy != StreamingConfig::default() {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                tracing::warn!(
                    "[{engine}] streaming_* fields are deprecated in favor of a shared \
                     [streaming] section (same field names, minus the 'streaming_' \
                     prefix, e.g. streaming_interval_secs -> [streaming] interval_secs). \
                     The old per-engine fields still work for now."
                );
            });
        }

        legacy
    }
}

impl StreamingRecoveryConfig {
    /// Apply `VOXTYPE_*` environment overrides, creating the section only
    /// when one of its variables is set.
    pub(crate) fn apply_env(slot: &mut Option<Self>, env: &crate::config::load::Env) {
        if let Some(value) = env.var("VOXTYPE_STREAMING_RECOVERY") {
            slot.get_or_insert_with(Default::default).enabled =
                crate::config::load::parse_bool_env(&value);
        }
        if let Some(value) = env.var("VOXTYPE_STREAMING_STOP_TIMEOUT_SECS") {
            if let Ok(timeout_secs) = value.parse::<u64>() {
                // Same range as --streaming-stop-timeout-secs and `config set`.
                slot.get_or_insert_with(Default::default).stop_timeout_secs =
                    timeout_secs.clamp(1, 120);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_prefers_shared_section_when_present() {
        let shared = StreamingConfig {
            interval_secs: 0.3,
            ..StreamingConfig::default()
        };
        let legacy = StreamingConfig {
            interval_secs: 5.0,
            ..StreamingConfig::default()
        };
        let resolved = StreamingConfig::resolve(Some(&shared), legacy, "whisper");
        assert_eq!(resolved, shared);
    }

    #[test]
    fn resolve_falls_back_to_legacy_when_shared_absent() {
        let legacy = StreamingConfig {
            interval_secs: 5.0,
            ..StreamingConfig::default()
        };
        let resolved = StreamingConfig::resolve(None, legacy.clone(), "whisper");
        assert_eq!(resolved, legacy);
    }

    #[test]
    fn recovery_defaults_enable_fallback_and_bound_stop() {
        let serialized = toml::to_string(&StreamingRecoveryConfig::default()).unwrap();
        assert!(serialized.contains("enabled = true"));
        assert!(serialized.contains("stop_timeout_secs = 30"));
        assert_eq!(StreamingRecoveryConfig::default().stop_timeout_secs, 30);
    }

    #[test]
    fn recovery_config_does_not_change_streaming_tuning_precedence() {
        let config: crate::config::Config =
            toml::from_str("[streaming_recovery]\nenabled = false\nstop_timeout_secs = 15\n")
                .unwrap();
        assert!(config.streaming.is_none());
        assert_eq!(config.streaming_recovery.unwrap().stop_timeout_secs, 15);
        assert!(!config.streaming_recovery.unwrap().enabled);
    }

    #[test]
    fn resolve_with_default_legacy_and_no_shared_matches_default() {
        let resolved = StreamingConfig::resolve(None, StreamingConfig::default(), "whisper");
        assert_eq!(resolved, StreamingConfig::default());
    }

    #[test]
    fn default_config_omits_the_streaming_table() {
        // A None `Option<StreamingConfig>` field must serialize with no
        // [streaming] table at all, so `parse_config_with_defaults`'s
        // defaults-then-merge dance doesn't fabricate a shared section for
        // configs that never had one (see config::parse).
        #[derive(Serialize, Default)]
        struct Holder {
            #[serde(default)]
            streaming: Option<StreamingConfig>,
        }
        let value = toml::Value::try_from(Holder::default()).unwrap();
        assert!(value.get("streaming").is_none());
    }
}
