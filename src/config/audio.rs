//! Audio capture and feedback configuration.

use super::default_true;
use serde::{Deserialize, Serialize};

/// Hard upper bound for `[audio] warm_mic_secs` (2 minutes).
pub const MAX_WARM_MIC_SECS: u64 = 120;

/// Hard upper bound for `[audio] pre_roll_ms` (2 seconds).
pub const MAX_PRE_ROLL_MS: u32 = 2_000;

/// Audio capture configuration
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AudioConfig {
    /// PipeWire/PulseAudio device name, or "default"
    #[serde(default = "default_audio_device")]
    pub device: String,

    /// Sample rate in Hz (whisper expects 16000)
    #[serde(default = "default_audio_sample_rate")]
    pub sample_rate: u32,

    /// Maximum recording duration in seconds (safety limit)
    #[serde(default = "default_audio_max_duration_secs")]
    pub max_duration_secs: u32,

    /// Keep the audio of a recording whose transcription failed, so it can
    /// be retried with `voxtype transcribe <file>`. The most recent 20 are
    /// kept under the state directory, readable only by the user. Off means
    /// nothing is written and a failed dictation is gone.
    #[serde(default = "default_keep_failed_recordings")]
    pub keep_failed_recordings: bool,

    /// After the recording stops, keep capturing until the microphone goes
    /// quiet, for at most this many milliseconds, so a word still being
    /// spoken isn't cut off. 0 (default) stops at once
    #[serde(default)]
    pub stop_tail_ms: u32,

    /// Pause MPRIS media players during recording and resume on stop
    #[serde(default)]
    pub pause_media: bool,

    /// MPRIS player bus-name suffixes to skip when pausing. Matched against
    /// the part after `org.mpris.MediaPlayer2.` either exactly or as a
    /// `<entry>.<instance>` prefix (e.g. `"chromium"` matches
    /// `chromium.instance123`). Useful for ignoring browsers whose MPRIS
    /// status is unreliable, or background players you never want paused.
    #[serde(default)]
    pub pause_media_ignored_players: Vec<String>,

    /// Lower active media stream volume during recording and restore on stop
    #[serde(default)]
    pub duck_media: bool,

    /// Fraction of its current amplitude a ducked stream keeps, in percent
    /// (50 = half the amplitude, -6 dB). Converted internally to PulseAudio's
    /// cubic percentage scale.
    #[serde(default = "default_duck_media_volume_percent")]
    pub duck_media_volume_percent: u8,

    /// Fade duration in milliseconds for the ducking ramp (0 = instant)
    #[serde(default = "default_duck_media_fade_ms")]
    pub duck_media_fade_ms: u32,
    /// Guard settings for captures that deliver no audible input.
    #[serde(default)]
    pub dead_input: DeadInputConfig,

    /// Wait for the input device to deliver real audio before playing the
    /// recording-start cue and showing the OSD. Devices resuming from idle
    /// suspend produce ~0.5s of digital silence; without this gate, users
    /// who speak as soon as they see/hear the cue lose their first word.
    #[serde(default = "default_true")]
    pub wait_for_device: bool,

    /// Keep the capture stream open for up to this many seconds after a
    /// dictation stops (or cancels cleanly) so the next take starts with zero
    /// PipeWire wake-up delay. `0` (default) closes the microphone immediately
    /// after every dictation. Clamped to `0..=120`.
    ///
    /// Note: desktop microphone privacy indicators stay active while the stream
    /// remains open during this window.
    #[serde(default)]
    pub warm_mic_secs: u64,

    /// Milliseconds of 16 kHz mono audio kept in an in-memory ring buffer while
    /// the microphone is warm (`warm_mic_secs > 0`) and prepended to the next
    /// take. Cold starts never include pre-roll. Clamped to `0..=2000`.
    #[serde(default = "default_pre_roll_ms")]
    pub pre_roll_ms: u32,

    /// Audio feedback settings
    #[serde(default)]
    pub feedback: AudioFeedbackConfig,

    /// Auto-stop an external-trigger (`voxtype record start`, e.g. from a
    /// wake-word integration) recording after this many seconds of
    /// silence. Unset (default) disables it — the recording only ends on
    /// an explicit `record stop`/`record toggle`, same as before this
    /// option existed. Never applies to hotkey-driven push-to-talk or
    /// toggle recordings, which already have an explicit user-driven stop;
    /// only sessions started via `record start` (SIGUSR1) arm this.
    #[serde(default)]
    pub external_trigger_silence_timeout_secs: Option<f32>,

    /// Peak level (dBFS) at or above which a frame counts as speech for
    /// `external_trigger_silence_timeout_secs`. Only meaningful when that
    /// option is set. -20 dBFS sits clearly above the ambient noise floor
    /// of typical laptop mics (measured here at ~-30 dBFS median) while
    /// still catching normal dictation speech; raise it (toward 0) on a
    /// noisier mic, lower it (more negative) if soft speech isn't resetting
    /// the silence timer. A single frame only counts as speech once a short
    /// burst sustains it (see `SPEECH_BURST_FRAMES`), so the exact value is
    /// not spike-sensitive.
    #[serde(default = "default_external_trigger_speech_threshold_dbfs")]
    pub external_trigger_speech_threshold_dbfs: f32,

    /// Shell command run whenever an external-trigger (`record start` /
    /// SIGUSR1) recording ends, for *any* reason: an explicit `record
    /// stop`/`record toggle`, `external_trigger_silence_timeout_secs`
    /// firing, or the `max_duration_secs` hard cap. Never fires for
    /// hotkey-driven push-to-talk/toggle recordings.
    ///
    /// External-trigger integrations (a wake-word daemon, a voice
    /// assistant plugin) typically start recording and then wait for
    /// *themselves* to be told to stop it — but silence-timeout means
    /// voxtype can now end the session on its own, with no way for the
    /// caller to know unless something tells it. Point this at whatever
    /// re-signals your integration (for OmaPilot's wake-word plugin:
    /// `omarchy-shell -q io.github.spencerbull.omapilot voiceToggle`,
    /// the same command a second wake word would send).
    #[serde(default)]
    pub external_trigger_stop_command: Option<String>,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            device: default_audio_device(),
            sample_rate: default_audio_sample_rate(),
            max_duration_secs: default_audio_max_duration_secs(),
            keep_failed_recordings: default_keep_failed_recordings(),
            stop_tail_ms: 0,
            pause_media: false,
            pause_media_ignored_players: Vec::new(),
            duck_media: false,
            duck_media_volume_percent: default_duck_media_volume_percent(),
            duck_media_fade_ms: default_duck_media_fade_ms(),
            wait_for_device: true,
            warm_mic_secs: 0,
            pre_roll_ms: default_pre_roll_ms(),
            feedback: AudioFeedbackConfig::default(),
            external_trigger_silence_timeout_secs: None,
            external_trigger_speech_threshold_dbfs: default_external_trigger_speech_threshold_dbfs(
            ),
            external_trigger_stop_command: None,
            dead_input: DeadInputConfig::default(),
        }
    }
}

fn default_audio_device() -> String {
    "default".to_string()
}

fn default_audio_sample_rate() -> u32 {
    16000
}

fn default_audio_max_duration_secs() -> u32 {
    60
}

fn default_keep_failed_recordings() -> bool {
    true
}

/// 34 rather than 70 because the value now means amplitude directly. Before
/// the cube-root correction the configured percentage was applied to
/// PulseAudio's own cubic scale, so the shipped default of 70 actually left
/// 0.70^3 = 0.343 of the amplitude. 34 reproduces that same audible depth
/// under the corrected meaning; keeping 70 would have quietly turned a -9.3 dB
/// duck into a -3.1 dB one for everyone on defaults.
fn default_duck_media_volume_percent() -> u8 {
    34
}

fn default_duck_media_fade_ms() -> u32 {
    150
}

fn default_pre_roll_ms() -> u32 {
    250
}

fn default_external_trigger_speech_threshold_dbfs() -> f32 {
    -20.0
}

/// Dead-input guard configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DeadInputConfig {
    /// Stop a recording that delivers no audible input.
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// How long to observe the capture after settling, in milliseconds.
    #[serde(default = "default_dead_input_window_ms")]
    pub window_ms: u32,

    /// Frame level required for the capture to count as live, in dBFS.
    #[serde(default = "default_dead_input_threshold_dbfs")]
    pub threshold_dbfs: f32,
}

fn default_dead_input_window_ms() -> u32 {
    5_000
}

fn default_dead_input_threshold_dbfs() -> f32 {
    -100.0
}

impl Default for DeadInputConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            window_ms: default_dead_input_window_ms(),
            threshold_dbfs: default_dead_input_threshold_dbfs(),
        }
    }
}

/// Audio feedback configuration for sound cues
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AudioFeedbackConfig {
    /// Enable audio feedback sounds
    #[serde(default)]
    pub enabled: bool,

    /// Sound theme: "default", "subtle", "mechanical", or path to custom theme directory
    #[serde(default = "default_sound_theme")]
    pub theme: String,

    /// Volume level (0.0 to 1.0)
    #[serde(default = "default_volume")]
    pub volume: f32,
}

fn default_sound_theme() -> String {
    "default".to_string()
}

fn default_volume() -> f32 {
    0.7
}

impl Default for AudioFeedbackConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            theme: default_sound_theme(),
            volume: default_volume(),
        }
    }
}

impl AudioConfig {
    /// Effective warm-microphone hold window in seconds, clamped to `0..=120`.
    pub fn effective_warm_mic_secs(&self) -> u64 {
        self.warm_mic_secs.min(MAX_WARM_MIC_SECS)
    }

    /// Effective warm-microphone pre-roll duration in milliseconds, clamped to
    /// `0..=2000`.
    pub fn effective_pre_roll_ms(&self) -> u32 {
        self.pre_roll_ms.min(MAX_PRE_ROLL_MS)
    }

    /// Apply `VOXTYPE_*` environment overrides to this section.
    pub(crate) fn apply_env(&mut self, env: &crate::config::load::Env) {
        if let Some(device) = env.var("VOXTYPE_AUDIO_DEVICE") {
            self.device = device;
        }
        if let Some(val) = env.var("VOXTYPE_MAX_DURATION_SECS") {
            if let Ok(n) = val.parse::<u32>() {
                self.max_duration_secs = n;
            }
        }
        if let Some(val) = env.var("VOXTYPE_AUDIO_FEEDBACK") {
            self.feedback.enabled = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_KEEP_FAILED_RECORDINGS") {
            self.keep_failed_recordings = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_WAIT_FOR_DEVICE") {
            self.wait_for_device = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_AUDIO_WARM_MIC_SECS") {
            if let Ok(secs) = val.parse::<u64>() {
                self.warm_mic_secs = secs.min(MAX_WARM_MIC_SECS);
            }
        }
        if let Some(val) = env.var("VOXTYPE_AUDIO_PRE_ROLL_MS") {
            if let Ok(ms) = val.parse::<u32>() {
                self.pre_roll_ms = ms.min(MAX_PRE_ROLL_MS);
            }
        }
        if let Some(val) = env.var("VOXTYPE_PAUSE_MEDIA") {
            self.pause_media = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_DUCK_MEDIA") {
            self.duck_media = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_DUCK_MEDIA_VOLUME_PERCENT") {
            if let Ok(n) = val.parse::<u8>() {
                self.duck_media_volume_percent = n.min(150);
            }
        }
        if let Some(val) = env.var("VOXTYPE_DUCK_MEDIA_FADE_MS") {
            if let Ok(n) = val.parse::<u32>() {
                self.duck_media_fade_ms = n;
            }
        }
        if let Some(val) = env.var("VOXTYPE_DEAD_INPUT_DETECTION") {
            self.dead_input.enabled = crate::config::load::parse_bool_env(&val);
        }
        if let Some(val) = env.var("VOXTYPE_DEAD_INPUT_WINDOW_MS") {
            if let Ok(window_ms) = val.parse::<u32>() {
                self.dead_input.window_ms = window_ms;
            }
        }
        if let Some(val) = env.var("VOXTYPE_DEAD_INPUT_THRESHOLD_DBFS") {
            if let Ok(threshold) = val.parse::<f32>() {
                self.dead_input.threshold_dbfs = threshold;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_for_device_defaults_to_true() {
        assert!(AudioConfig::default().wait_for_device);
        // Old configs without the field must keep the default
        let cfg: AudioConfig = toml::from_str("").unwrap();
        assert!(cfg.wait_for_device);
    }

    #[test]
    fn wait_for_device_can_be_disabled() {
        let cfg: AudioConfig = toml::from_str("wait_for_device = false").unwrap();
        assert!(!cfg.wait_for_device);
    }

    #[test]
    fn warm_mic_and_pre_roll_defaults_and_clamps() {
        let default = AudioConfig::default();
        assert_eq!(default.warm_mic_secs, 0);
        assert_eq!(default.pre_roll_ms, 250);
        assert_eq!(default.effective_warm_mic_secs(), 0);
        assert_eq!(default.effective_pre_roll_ms(), 250);

        let old_cfg: AudioConfig = toml::from_str("").unwrap();
        assert_eq!(old_cfg.warm_mic_secs, 0);
        assert_eq!(old_cfg.pre_roll_ms, 250);

        let huge: AudioConfig = toml::from_str("warm_mic_secs = 999\npre_roll_ms = 9999").unwrap();
        assert_eq!(huge.effective_warm_mic_secs(), MAX_WARM_MIC_SECS);
        assert_eq!(huge.effective_pre_roll_ms(), MAX_PRE_ROLL_MS);
    }
}
