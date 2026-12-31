//! Quiet-boundary segmentation shared by the Cohere ONNX and GGUF runtimes.

use crate::config::CohereConfig;
use crate::error::TranscribeError;
use std::ops::Range;

const SAMPLE_RATE: usize = 16_000;
const HALF_WINDOW: usize = SAMPLE_RATE / 20; // 50 ms on each side
const FRAME_SAMPLES: usize = SAMPLE_RATE / 50; // 20 ms
const SUSTAINED_FRAMES: usize = 5; // 100 ms consecutive run
const MIN_DB: f32 = -120.0;
const MUTE_DB: f32 = -105.0;
const MIN_SPEECH_DB: f32 = -90.0;
const MIN_DYNAMIC_RANGE_DB: f32 = 10.0;
const MAX_FLOOR_MARGIN_DB: f32 = 20.0;
const MAX_SPEECH_DROP_DB: f32 = 35.0;
const FLOOR_PERCENTILE: f32 = 0.20;
const SPEECH_LEVEL_RANK: usize = 10; // ~280 ms of sustained speech

#[derive(Clone, Copy)]
pub struct CohereChunking {
    max_samples: usize,
    search_samples: usize,
}

impl CohereChunking {
    pub fn with_limits(max_chunk_secs: u32, boundary_search_secs: f32) -> Self {
        Self {
            max_samples: max_chunk_secs as usize * SAMPLE_RATE,
            search_samples: (boundary_search_secs.max(0.0) * SAMPLE_RATE as f32) as usize,
        }
    }

    pub fn new(config: &CohereConfig) -> Result<Self, TranscribeError> {
        if !(5..=35).contains(&config.max_chunk_secs) {
            return Err(TranscribeError::ConfigError(
                "cohere.max_chunk_secs must be between 5 and 35".into(),
            ));
        }
        if !config.boundary_search_secs.is_finite()
            || !(0.0..=5.0).contains(&config.boundary_search_secs)
        {
            return Err(TranscribeError::ConfigError(
                "cohere.boundary_search_secs must be between 0 and 5".into(),
            ));
        }
        Ok(Self::with_limits(
            config.max_chunk_secs,
            config.boundary_search_secs,
        ))
    }

    /// Quiet-boundary chunk ranges that contain sustained audio energy.
    ///
    /// Clips that already fit within `max_samples` are returned untouched as a
    /// single `0..samples.len()` range so short recordings keep their exact
    /// single-pass behavior. Multi-chunk recordings drop pure-silence /
    /// room-tone-only chunks while preserving every kept chunk's original
    /// sample offset in `samples`.
    pub fn active_ranges(self, samples: &[f32]) -> Vec<Range<usize>> {
        let ranges = self.ranges(samples);
        if ranges.len() <= 1 {
            return ranges;
        }
        let active = active_chunks(samples, &ranges);
        ranges
            .into_iter()
            .zip(active)
            .filter_map(|(range, is_active)| is_active.then_some(range))
            .collect()
    }

    pub fn ranges(self, samples: &[f32]) -> Vec<Range<usize>> {
        if samples.is_empty() {
            return Vec::new();
        }
        let mut ranges = Vec::new();
        let mut start = 0;
        while samples.len() - start > self.max_samples {
            let remaining = samples.len() - start;
            let chunks = remaining.div_ceil(self.max_samples);
            let target = start + remaining.div_ceil(chunks);
            let low = target.saturating_sub(self.search_samples).max(start + 1);
            let high = target
                .saturating_add(self.search_samples)
                .min(start + self.max_samples)
                .min(samples.len() - 1);
            let cut = if self.search_samples == 0 {
                target
            } else {
                quietest_cut(samples, low, high, target)
            };
            ranges.push(start..cut);
            start = cut;
        }
        ranges.push(start..samples.len());
        ranges
    }

    pub fn transcribe<F>(self, samples: &[f32], mut infer: F) -> Result<String, TranscribeError>
    where
        F: FnMut(&[f32]) -> Result<String, TranscribeError>,
    {
        let ranges = self.active_ranges(samples);
        if ranges.len() <= 1 {
            let Some(range) = ranges.into_iter().next() else {
                return Ok(String::new());
            };
            return Ok(infer(&samples[range])?.trim().to_owned());
        }
        let mut parts = Vec::new();
        for range in ranges {
            let text = infer(&samples[range])?;
            if !text.trim().is_empty() {
                parts.push(text.trim().to_owned());
            }
        }
        Ok(parts.join(" "))
    }
}

fn active_chunks(samples: &[f32], ranges: &[Range<usize>]) -> Vec<bool> {
    let chunk_dbs: Vec<Vec<f32>> = ranges
        .iter()
        .map(|range| frame_dbs(&samples[range.clone()]))
        .collect();
    // When unmuted frames lack dynamic range (e.g. steady speech separated by
    // pure digital silence, whose <= MUTE_DB frames were excluded from the
    // noise-floor estimate), still drop chunks that sit below MIN_SPEECH_DB.
    let threshold = speech_threshold_db(&chunk_dbs).unwrap_or(MIN_SPEECH_DB);
    chunk_dbs
        .iter()
        .map(|dbs| sustained_windows(dbs).fold(MIN_DB, f32::max) >= threshold)
        .collect()
}

fn frame_dbs(samples: &[f32]) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let to_db = |frame: &[f32]| -> f32 {
        let len = frame.len() as f32;
        let mean = frame.iter().copied().sum::<f32>() / len;
        let power = frame
            .iter()
            .map(|&s| {
                let centered = s - mean;
                centered * centered
            })
            .sum::<f32>()
            / len;
        let db = 10.0 * (power + 1e-12).log10();
        if db.is_finite() {
            db.clamp(MIN_DB, 0.0)
        } else {
            MIN_DB
        }
    };
    if samples.len() < FRAME_SAMPLES {
        return vec![to_db(samples)];
    }
    samples
        .as_chunks::<FRAME_SAMPLES>()
        .0
        .iter()
        .map(|frame| to_db(frame))
        .collect()
}

fn sustained_windows(dbs: &[f32]) -> impl Iterator<Item = f32> + '_ {
    let window = dbs.len().clamp(1, SUSTAINED_FRAMES);
    dbs.windows(window)
        .map(|w| w.iter().copied().fold(f32::INFINITY, f32::min))
}

// Cohere applies per-chunk CMVN, so a chunk holding only room tone gets
// normalized to speech variance and loops until the 512-token cap.
fn speech_threshold_db(chunk_dbs: &[Vec<f32>]) -> Option<f32> {
    let mut unmuted_dbs: Vec<f32> = chunk_dbs
        .iter()
        .flat_map(|c| c.iter().copied())
        .filter(|&db| db > MUTE_DB)
        .collect();
    if unmuted_dbs.is_empty() {
        return Some(MIN_SPEECH_DB);
    }
    let floor_idx = ((unmuted_dbs.len() - 1) as f32 * FLOOR_PERCENTILE) as usize;
    let (_, &mut floor, _) = unmuted_dbs.select_nth_unstable_by(floor_idx, f32::total_cmp);

    let mut sustained: Vec<f32> = chunk_dbs
        .iter()
        .flat_map(|c| sustained_windows(c))
        .collect();
    let rank_idx = sustained.len().saturating_sub(SPEECH_LEVEL_RANK);
    let (_, &mut speech, _) = sustained.select_nth_unstable_by(rank_idx, f32::total_cmp);

    if speech < MIN_SPEECH_DB {
        return Some(MIN_SPEECH_DB);
    }
    if speech - floor < MIN_DYNAMIC_RANGE_DB {
        return None;
    }
    let midpoint = floor + 0.5 * (speech - floor);
    Some(
        midpoint
            .min(floor + MAX_FLOOR_MARGIN_DB)
            .max(speech - MAX_SPEECH_DROP_DB),
    )
}

pub(crate) fn quietest_cut(samples: &[f32], low: usize, high: usize, target: usize) -> usize {
    let mut left = low.saturating_sub(HALF_WINDOW);
    let mut right = (low + HALF_WINDOW).min(samples.len());
    let mut sum: f64 = samples[left..right]
        .iter()
        .map(|sample| sample.abs() as f64)
        .sum();
    let mut best = low;
    let mut best_average = sum / (right - left) as f64;
    for cut in low + 1..=high {
        let next_left = cut.saturating_sub(HALF_WINDOW);
        let next_right = (cut + HALF_WINDOW).min(samples.len());
        while left < next_left {
            sum -= samples[left].abs() as f64;
            left += 1;
        }
        while right < next_right {
            sum += samples[right].abs() as f64;
            right += 1;
        }
        let average = sum / (right - left) as f64;
        if average < best_average
            || (average == best_average && cut.abs_diff(target) < best.abs_diff(target))
        {
            best = cut;
            best_average = average;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partitions_every_sample_once_within_limit() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        for len in [
            0,
            1,
            35 * SAMPLE_RATE,
            35 * SAMPLE_RATE + 1,
            60 * SAMPLE_RATE,
            120 * SAMPLE_RATE,
        ] {
            let samples = vec![0.5; len];
            let ranges = chunking.ranges(&samples);
            let mut next = 0;
            for range in ranges {
                assert_eq!(range.start, next);
                assert!(range.end > range.start);
                assert!(range.len() <= chunking.max_samples);
                next = range.end;
            }
            assert_eq!(next, len);
        }
    }

    #[test]
    fn prefers_quiet_boundary_near_balanced_split() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let mut samples = vec![0.5; 60 * SAMPLE_RATE];
        samples[31 * SAMPLE_RATE - HALF_WINDOW..31 * SAMPLE_RATE + HALF_WINDOW].fill(0.0);
        let ranges = chunking.ranges(&samples);
        assert_eq!(ranges[0].end, 31 * SAMPLE_RATE);
    }

    #[test]
    fn rejects_invalid_settings() {
        let over_window = CohereConfig {
            max_chunk_secs: 36,
            ..Default::default()
        };
        assert!(CohereChunking::new(&over_window).is_err());

        let not_a_number = CohereConfig {
            max_chunk_secs: 35,
            boundary_search_secs: f32::NAN,
            ..Default::default()
        };
        assert!(CohereChunking::new(&not_a_number).is_err());
    }

    fn room_noise(len: usize, amplitude: f32, seed: u32) -> Vec<f32> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * amplitude
            })
            .collect()
    }

    fn add_tone(audio: &mut [f32], start_secs: f32, dur_secs: f32, amplitude: f32) {
        let start = (start_secs * SAMPLE_RATE as f32) as usize;
        let len = (dur_secs * SAMPLE_RATE as f32) as usize;
        for (i, sample) in audio[start..start + len].iter_mut().enumerate() {
            let phase = i as f32 * 220.0 * std::f32::consts::TAU / SAMPLE_RATE as f32;
            *sample += phase.sin() * amplitude;
        }
    }

    fn transcribed_chunks(chunking: CohereChunking, samples: &[f32]) -> Vec<usize> {
        let ranges = chunking.ranges(samples);
        let base = samples.as_ptr() as usize;
        let mut called = Vec::new();
        chunking
            .transcribe(samples, |chunk| {
                let offset = (chunk.as_ptr() as usize - base) / std::mem::size_of::<f32>();
                let idx = ranges
                    .iter()
                    .position(|r| r.start == offset && r.len() == chunk.len())
                    .expect("chunk must match a planned range");
                called.push(idx);
                Ok(format!("c{idx}"))
            })
            .unwrap();
        called
    }

    #[test]
    fn skips_silent_middle_chunk_with_click() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let mut samples = room_noise(100 * SAMPLE_RATE, 0.001, 7);
        add_tone(&mut samples, 2.0, 10.0, 0.05);
        add_tone(&mut samples, 50.0, 0.04, 0.04);
        add_tone(&mut samples, 80.0, 10.0, 0.05);

        assert_eq!(transcribed_chunks(chunking, &samples), vec![0, 2]);
        let mut idx = 0;
        let text = chunking
            .transcribe(&samples, |_| {
                idx += 1;
                Ok(format!("part{idx}"))
            })
            .unwrap();
        assert_eq!(text, "part1 part2");
    }

    #[test]
    fn skips_digital_silence() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let silence = vec![0.0; 90 * SAMPLE_RATE];

        assert_eq!(transcribed_chunks(chunking, &silence), Vec::<usize>::new());
        assert!(chunking
            .transcribe(&silence, |_| Ok("hallucination".into()))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn keeps_continuous_speech() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let mut continuous = vec![0.0; 90 * SAMPLE_RATE];
        add_tone(&mut continuous, 0.0, 90.0, 0.2);

        assert_eq!(transcribed_chunks(chunking, &continuous), vec![0, 1, 2]);
    }

    #[test]
    fn skips_silence_with_dc_offset() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let mut samples = room_noise(100 * SAMPLE_RATE, 0.001, 23);
        add_tone(&mut samples, 2.0, 10.0, 0.05);
        add_tone(&mut samples, 80.0, 10.0, 0.05);
        for s in &mut samples {
            *s += 0.2;
        }

        assert_eq!(transcribed_chunks(chunking, &samples), vec![0, 2]);
    }

    #[test]
    fn keeps_single_chunk_recording() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let short = vec![0.0; 5 * SAMPLE_RATE];

        assert_eq!(transcribed_chunks(chunking, &short), vec![0]);
    }

    #[test]
    fn keeps_quiet_speech_after_loud_speech() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let mut samples = room_noise(100 * SAMPLE_RATE, 0.0003, 31);
        // -20 dB speech in chunk 0, -48 dB quiet speech in chunk 2 over -75 dB floor.
        add_tone(&mut samples, 2.0, 8.0, 0.14);
        add_tone(&mut samples, 80.0, 8.0, 0.0056);

        assert_eq!(transcribed_chunks(chunking, &samples), vec![0, 2]);
    }

    #[test]
    fn keeps_speech_despite_loud_transients() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let mut samples = room_noise(100 * SAMPLE_RATE, 0.0005, 19);
        add_tone(&mut samples, 2.0, 8.0, 0.04);
        for offset in [12.0, 14.0, 16.0, 18.0] {
            add_tone(&mut samples, offset, 0.15, 0.8);
        }
        add_tone(&mut samples, 80.0, 8.0, 0.04);

        assert_eq!(transcribed_chunks(chunking, &samples), vec![0, 2]);
    }

    #[test]
    fn skips_room_tone_after_muted_chunk() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let mut samples = room_noise(130 * SAMPLE_RATE, 0.001, 11);
        add_tone(&mut samples, 2.0, 10.0, 0.05);
        samples[35 * SAMPLE_RATE..70 * SAMPLE_RATE].fill(0.0);
        add_tone(&mut samples, 110.0, 10.0, 0.05);

        assert_eq!(transcribed_chunks(chunking, &samples), vec![0, 3]);
    }

    #[test]
    fn keeps_very_quiet_speech() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let mut samples = room_noise(90 * SAMPLE_RATE, 0.0001, 41);
        // -65 dB speech over ~-85 dB floor (+20 dB SNR).
        add_tone(&mut samples, 2.0, 6.0, 0.0008);
        add_tone(&mut samples, 75.0, 6.0, 0.0008);

        assert_eq!(transcribed_chunks(chunking, &samples), vec![0, 2]);
    }

    fn load_vad_fixture(name: &str) -> Vec<f32> {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let path = [
            manifest.join("tests/fixtures/vad").join(name),
            manifest.join("../../tests/fixtures/vad").join(name),
        ]
        .into_iter()
        .find(|p| p.exists())
        .unwrap_or_else(|| panic!("missing test fixture {name}"));
        let mut reader = hound::WavReader::open(&path).unwrap();
        reader
            .samples::<i16>()
            .map(|s| s.unwrap() as f32 / 32768.0)
            .collect()
    }

    #[test]
    fn keeps_speech_fixtures_across_pause() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let hello = load_vad_fixture("speech_hello.wav");
        let quiet = load_vad_fixture("speech_quiet.wav");
        let noise = load_vad_fixture("low_noise.wav");

        let mut samples: Vec<f32> = noise
            .iter()
            .copied()
            .cycle()
            .take(90 * SAMPLE_RATE)
            .collect();
        samples[2 * SAMPLE_RATE..2 * SAMPLE_RATE + hello.len()].copy_from_slice(&hello);
        samples[75 * SAMPLE_RATE..75 * SAMPLE_RATE + quiet.len()].copy_from_slice(&quiet);

        assert_eq!(transcribed_chunks(chunking, &samples), vec![0, 2]);
    }

    #[test]
    fn keeps_modulated_speech_at_mixed_volumes() {
        let chunking = CohereChunking::new(&CohereConfig::default()).unwrap();
        let mut samples = room_noise(90 * SAMPLE_RATE, 0.0003, 53);
        let add_syllables = |buf: &mut [f32], start_secs: f32, amplitude: f32| {
            for k in 0..8 {
                let start = ((start_secs + k as f32 * 0.35) * SAMPLE_RATE as f32) as usize;
                let len = SAMPLE_RATE / 5;
                for (i, sample) in buf[start..start + len].iter_mut().enumerate() {
                    let env = (std::f32::consts::PI * i as f32 / len as f32).sin();
                    let carrier = (i as f32 * 220.0 * std::f32::consts::TAU / SAMPLE_RATE as f32)
                        .sin()
                        + 0.4
                            * (i as f32 * 660.0 * std::f32::consts::TAU / SAMPLE_RATE as f32).sin();
                    *sample += env * carrier * amplitude;
                }
            }
        };
        add_syllables(&mut samples, 2.0, 0.12);
        add_syllables(&mut samples, 75.0, 0.008);

        assert_eq!(transcribed_chunks(chunking, &samples), vec![0, 2]);
    }
}
