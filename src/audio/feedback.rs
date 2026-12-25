//! Audio feedback module
//!
//! Provides audio cues (beeps/sounds) for recording start/stop events.
//! Supports multiple sound themes and custom sound files.

use crate::config::AudioFeedbackConfig;
use rodio::{Decoder, OutputStream, Sink, Source};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

type Cue = rodio::source::Amplify<Decoder<Cursor<Vec<u8>>>>;

const DRAIN_GRACE: Duration = Duration::from_millis(150);
const STALE_AFTER: Duration = Duration::from_secs(1);

/// Sound event types
#[derive(Debug, Clone, Copy)]
pub enum SoundEvent {
    /// Recording started
    RecordingStart,
    /// Recording stopped
    RecordingStop,
    /// Transcription completed and text output successfully
    TranscriptionComplete,
    /// Recording/transcription cancelled
    Cancelled,
    /// Error occurred
    Error,
}

/// Audio feedback player
pub struct AudioFeedback {
    config: AudioFeedbackConfig,
    theme: SoundTheme,
    cues: mpsc::Sender<(Instant, Cue)>,
}

/// A sound theme containing audio data for different events
struct SoundTheme {
    start: Vec<u8>,
    stop: Vec<u8>,
    complete: Vec<u8>,
    cancel: Vec<u8>,
    error: Vec<u8>,
}

impl AudioFeedback {
    /// Create a new audio feedback player
    pub fn new(config: &AudioFeedbackConfig) -> Result<Self, String> {
        if !config.enabled {
            return Err("Audio feedback is disabled".to_string());
        }

        let theme = load_theme(&config.theme)?;

        let (cues, rx) = mpsc::channel::<(Instant, Cue)>();
        std::thread::Builder::new()
            .name("audio-feedback".into())
            .spawn(move || run_player(rx, play_cue))
            .map_err(|e| format!("Failed to start audio feedback thread: {}", e))?;

        Ok(Self {
            config: config.clone(),
            theme,
            cues,
        })
    }

    /// Play a sound for the given event
    pub fn play(&self, event: SoundEvent) {
        let sound_data = match event {
            SoundEvent::RecordingStart => &self.theme.start,
            SoundEvent::RecordingStop => &self.theme.stop,
            SoundEvent::TranscriptionComplete => &self.theme.complete,
            SoundEvent::Cancelled => &self.theme.cancel,
            SoundEvent::Error => &self.theme.error,
        };

        if sound_data.is_empty() {
            return;
        }

        if let Err(e) = self.play_wav(sound_data) {
            tracing::warn!("Failed to play feedback sound: {}", e);
        }
    }

    fn play_wav(&self, data: &[u8]) -> Result<(), String> {
        let cursor = Cursor::new(data.to_vec());
        let source = Decoder::new(cursor).map_err(|e| format!("Failed to decode audio: {}", e))?;

        // Apply volume control
        let source = source.amplify(self.config.volume);

        self.cues
            .send((Instant::now(), source))
            .map_err(|_| "Audio feedback thread has stopped".to_string())
    }
}

/// Play queued cues one at a time, in order. A cue that waited longer than
/// [`STALE_AFTER`] behind a slow device is dropped rather than played late.
fn run_player<T>(rx: mpsc::Receiver<(Instant, T)>, mut play: impl FnMut(T)) {
    for (queued, cue) in rx {
        if queued.elapsed() < STALE_AFTER {
            play(cue);
        } else {
            tracing::warn!("Skipping stale feedback cue");
        }
    }
}

/// Poll `is_empty` until it reports true or `deadline` passes. Returns
/// whether the sink drained, so a wedged device cannot hold the stream open.
fn wait_until_drained(is_empty: impl Fn() -> bool, deadline: Instant, poll: Duration) -> bool {
    while !is_empty() && Instant::now() < deadline {
        std::thread::sleep(poll);
    }
    is_empty()
}

fn play_cue(source: Cue) {
    let timeout = source.total_duration().unwrap_or_default() + Duration::from_secs(1);
    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (_stream, stream_handle) = match OutputStream::try_default() {
            Ok(stream) => stream,
            Err(e) => {
                tracing::warn!("Failed to open audio output: {}", e);
                return;
            }
        };
        match Sink::try_new(&stream_handle) {
            Ok(sink) => {
                let deadline = Instant::now() + timeout;
                sink.append(source);
                if wait_until_drained(|| sink.empty(), deadline, Duration::from_millis(10)) {
                    std::thread::sleep(DRAIN_GRACE);
                } else {
                    tracing::warn!("Audio output stalled, feedback cue abandoned");
                }
            }
            Err(e) => tracing::warn!("Failed to create audio sink: {}", e),
        }
        let _ = done_tx.send(());
    });
    let _ = done_rx.recv_timeout(timeout + DRAIN_GRACE + Duration::from_secs(1));
}

/// Load a sound theme by name or path
fn load_theme(theme_name: &str) -> Result<SoundTheme, String> {
    match theme_name {
        "default" => Ok(generate_default_theme()),
        "subtle" => Ok(generate_subtle_theme()),
        "mechanical" => Ok(generate_mechanical_theme()),
        path => load_custom_theme(path),
    }
}

/// Load a custom theme from a directory
fn load_custom_theme(path: &str) -> Result<SoundTheme, String> {
    let dir = PathBuf::from(path);
    if !dir.is_dir() {
        return Err(format!("Theme directory not found: {}", path));
    }

    let load_file = |name: &str| -> Vec<u8> {
        let file_path = dir.join(name);
        std::fs::read(&file_path).unwrap_or_default()
    };

    Ok(SoundTheme {
        start: load_file("start.wav"),
        stop: load_file("stop.wav"),
        complete: load_file("complete.wav"),
        cancel: load_file("cancel.wav"),
        error: load_file("error.wav"),
    })
}

// === Sound Generation ===
// Generate simple WAV sounds programmatically to avoid shipping binary assets

/// Generate a simple WAV file with a sine wave tone
fn generate_tone_wav(frequency: f32, duration_ms: u32, fade_ms: u32) -> Vec<u8> {
    let sample_rate = 44100u32;
    let num_samples = (sample_rate * duration_ms / 1000) as usize;
    let fade_samples = (sample_rate * fade_ms / 1000) as usize;

    let mut samples: Vec<i16> = Vec::with_capacity(num_samples);

    for i in 0..num_samples {
        let t = i as f32 / sample_rate as f32;
        let mut amplitude = (2.0 * std::f32::consts::PI * frequency * t).sin();

        // Apply fade in/out envelope
        if i < fade_samples {
            amplitude *= i as f32 / fade_samples as f32;
        } else if i >= num_samples - fade_samples {
            amplitude *= (num_samples - i) as f32 / fade_samples as f32;
        }

        samples.push((amplitude * 16000.0) as i16);
    }

    encode_wav(&samples, sample_rate)
}

/// Generate a two-tone sound (rising or falling)
fn generate_two_tone_wav(freq1: f32, freq2: f32, duration_ms: u32, fade_ms: u32) -> Vec<u8> {
    let sample_rate = 44100u32;
    let num_samples = (sample_rate * duration_ms / 1000) as usize;
    let fade_samples = (sample_rate * fade_ms / 1000) as usize;
    let half_samples = num_samples / 2;

    let mut samples: Vec<i16> = Vec::with_capacity(num_samples);

    for i in 0..num_samples {
        let t = i as f32 / sample_rate as f32;
        let freq = if i < half_samples { freq1 } else { freq2 };
        let mut amplitude = (2.0 * std::f32::consts::PI * freq * t).sin();

        // Apply fade in/out envelope
        if i < fade_samples {
            amplitude *= i as f32 / fade_samples as f32;
        } else if i >= num_samples - fade_samples {
            amplitude *= (num_samples - i) as f32 / fade_samples as f32;
        }

        samples.push((amplitude * 16000.0) as i16);
    }

    encode_wav(&samples, sample_rate)
}

/// Generate a mechanical key-click sound (crisp transient + audible body resonance).
///
/// Uses a deterministic broadband transient mixed with damped resonant tones
/// in the audible range rather than an alternating Nyquist (+/-1) wave, which
/// sits at 22.05 kHz and is filtered out by speakers and resamplers (#1246).
fn generate_click_wav(duration_ms: u32) -> Vec<u8> {
    let sample_rate = 44100u32;
    let num_samples = (sample_rate * duration_ms / 1000).max(1) as usize;

    let mut samples: Vec<i16> = Vec::with_capacity(num_samples);
    let mut state: u32 = 0x1234_5678;

    for i in 0..num_samples {
        let t = i as f32 / sample_rate as f32;
        let frac = i as f32 / num_samples as f32;

        // Sharp initial key-switch click transient + slightly longer woody body
        let click_env = (-14.0 * frac).exp();
        let body_env = (-6.0 * frac).exp();

        // Deterministic xorshift32 noise in [-1.0, 1.0]
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let noise = ((state as f32) / (u32::MAX as f32)) * 2.0 - 1.0;

        let click = (2.0 * std::f32::consts::PI * 2600.0 * t).sin() * 0.55 + noise * 0.45;
        let body = (2.0 * std::f32::consts::PI * 620.0 * t).sin();

        let signal = (click * click_env * 0.65 + body * body_env * 0.55).clamp(-1.0, 1.0);
        samples.push((signal * 24000.0) as i16);
    }

    encode_wav(&samples, sample_rate)
}

/// Encode samples as WAV format
fn encode_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let mut wav = Vec::new();

    // RIFF header
    wav.extend_from_slice(b"RIFF");
    let file_size = (36 + samples.len() * 2) as u32;
    wav.extend_from_slice(&file_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");

    // fmt chunk
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample

    // data chunk
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&((samples.len() * 2) as u32).to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }

    wav
}

// === Built-in Themes ===

/// Default theme: Clear, pleasant tones
fn generate_default_theme() -> SoundTheme {
    SoundTheme {
        // Rising two-tone: 440Hz -> 880Hz (musical, energizing)
        start: generate_two_tone_wav(440.0, 880.0, 150, 20),
        // Falling two-tone: 880Hz -> 440Hz (completion)
        stop: generate_two_tone_wav(880.0, 440.0, 150, 20),
        // High ping: short 1200Hz tone (distinct from start/stop two-tones)
        complete: generate_tone_wav(1200.0, 80, 15),
        // Quick descending triple-beep for cancel (distinct from stop)
        cancel: generate_tone_wav(600.0, 80, 10),
        // Low warning tone
        error: generate_two_tone_wav(300.0, 200.0, 200, 30),
    }
}

/// Subtle theme: Quiet, unobtrusive clicks
fn generate_subtle_theme() -> SoundTheme {
    SoundTheme {
        // Soft high click
        start: generate_tone_wav(1200.0, 50, 10),
        // Soft low click
        stop: generate_tone_wav(800.0, 50, 10),
        // Gentle rising two-tone pip
        complete: generate_two_tone_wav(900.0, 1100.0, 60, 10),
        // Quick mid-tone for cancel
        cancel: generate_tone_wav(600.0, 40, 8),
        // Double low click
        error: generate_two_tone_wav(400.0, 300.0, 100, 15),
    }
}

/// Mechanical theme: Typewriter/keyboard-like sounds
fn generate_mechanical_theme() -> SoundTheme {
    SoundTheme {
        // Sharp click
        start: generate_click_wav(30),
        // Softer click
        stop: generate_click_wav(20),
        // Carriage return bell
        complete: generate_tone_wav(2000.0, 40, 8),
        // Double click for cancel
        cancel: generate_click_wav(15),
        // Buzzer
        error: generate_tone_wav(150.0, 150, 20),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The tests below drive the player with fakes. Nothing here may call
    // `AudioFeedback::play` or `play_cue`: those open a real output device.

    #[test]
    fn player_plays_cues_in_order_and_skips_stale_ones() {
        let (tx, rx) = mpsc::channel();
        let stale = Instant::now()
            .checked_sub(STALE_AFTER + Duration::from_millis(500))
            .expect("clock far enough past boot");
        tx.send((stale, "stale")).unwrap();
        tx.send((Instant::now(), "start")).unwrap();
        tx.send((Instant::now(), "stop")).unwrap();
        drop(tx);

        let mut played = Vec::new();
        run_player(rx, |cue| played.push(cue));
        assert_eq!(played, ["start", "stop"]);
    }

    #[test]
    fn drain_wait_returns_once_the_sink_empties() {
        let polls = std::cell::Cell::new(0);
        let drained = wait_until_drained(
            || {
                polls.set(polls.get() + 1);
                polls.get() > 3
            },
            Instant::now() + Duration::from_secs(5),
            Duration::from_millis(1),
        );
        assert!(drained);
    }

    /// #859: a device that stops consuming samples must not hold the stream
    /// (and its POLLERR-spinning thread) open forever.
    #[test]
    fn drain_wait_gives_up_on_a_stalled_sink() {
        let start = Instant::now();
        let drained = wait_until_drained(
            || false,
            start + Duration::from_millis(30),
            Duration::from_millis(5),
        );
        assert!(!drained);
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn test_generate_tone_wav() {
        let wav = generate_tone_wav(440.0, 100, 10);
        // Check WAV header
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert!(!wav.is_empty());
    }

    #[test]
    fn test_generate_themes() {
        let default = generate_default_theme();
        assert!(!default.start.is_empty());
        assert!(!default.stop.is_empty());
        assert!(!default.complete.is_empty());
        assert!(!default.cancel.is_empty());
        assert!(!default.error.is_empty());

        let subtle = generate_subtle_theme();
        assert!(!subtle.start.is_empty());
        assert!(!subtle.complete.is_empty());
        assert!(!subtle.cancel.is_empty());

        let mechanical = generate_mechanical_theme();
        assert!(!mechanical.start.is_empty());
        assert!(!mechanical.complete.is_empty());
        assert!(!mechanical.cancel.is_empty());

        // #1246: mechanical clicks must carry audible low/mid-band energy
        // rather than a 22.05 kHz Nyquist +/-1 alternating wave.
        let pcm: Vec<i16> = mechanical.start[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| i16::from_le_bytes(b))
            .collect();
        let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        assert!(peak > 10_000, "mechanical click peak too quiet: {peak}");
        // Moving average of pairs cancels a Nyquist (+/-1) wave to ~0; an
        // audible transient retains substantial energy after pair-averaging.
        let lowpass_peak = pcm
            .windows(2)
            .map(|w| ((w[0] as i32 + w[1] as i32) / 2).unsigned_abs())
            .max()
            .unwrap_or(0);
        assert!(
            lowpass_peak > 8_000,
            "mechanical click lacks audible energy below Nyquist: {lowpass_peak}"
        );
    }
}
