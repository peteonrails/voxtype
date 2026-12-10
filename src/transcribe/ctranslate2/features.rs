//! Whisper's 16 kHz, centered 400-point STFT and Slaney-normalized mel bank.
//! Unlike the Kaldi-style fbank, this uses a periodic Hann window, reflection
//! padding, base-10 logarithms and one global dynamic-range floor per window.
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::sync::Arc;
const FFT: usize = 400;
const HOP: usize = 160;
const FRAMES: usize = 3000;

struct MelFilter {
    start: usize,
    weights: Vec<f32>,
}

pub(super) struct WhisperFeatures {
    filters: Vec<MelFilter>,
    hann: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
}
impl WhisperFeatures {
    pub(super) fn new(n_mels: usize) -> Result<Self, String> {
        if !matches!(n_mels, 80 | 128) {
            return Err(format!("Unsupported Whisper mel dimension {n_mels}"));
        }
        // Slaney's piecewise-linear/logarithmic mel scale, as used by librosa.
        let hz_to_mel = |hz: f64| {
            if hz < 1000.0 {
                hz / (200.0 / 3.0)
            } else {
                15.0 + (hz / 1000.0).ln() / (6.4_f64.ln() / 27.0)
            }
        };
        let mel_to_hz = |mel: f64| {
            if mel < 15.0 {
                mel * (200.0 / 3.0)
            } else {
                1000.0 * ((mel - 15.0) * (6.4_f64.ln() / 27.0)).exp()
            }
        };
        let max = hz_to_mel(8000.0);
        let edges: Vec<f64> = (0..n_mels + 2)
            .map(|i| mel_to_hz(max * i as f64 / (n_mels + 1) as f64))
            .collect();
        let filters = (0..n_mels)
            .map(|m| {
                let full: Vec<f32> = (0..=FFT / 2)
                    .map(|bin| {
                        let hz = bin as f64 * 16000.0 / FFT as f64;
                        let triangle = ((hz - edges[m]) / (edges[m + 1] - edges[m]))
                            .min((edges[m + 2] - hz) / (edges[m + 2] - edges[m + 1]))
                            .max(0.0);
                        (triangle * 2.0 / (edges[m + 2] - edges[m])) as f32
                    })
                    .collect();
                match (
                    full.iter().position(|&w| w > 0.0),
                    full.iter().rposition(|&w| w > 0.0),
                ) {
                    (Some(first), Some(last)) => MelFilter {
                        start: first,
                        weights: full[first..=last].to_vec(),
                    },
                    _ => MelFilter {
                        start: 0,
                        weights: Vec::new(),
                    },
                }
            })
            .collect();
        let hann = (0..FFT)
            .map(|n| {
                (0.5 - 0.5 * (2.0 * std::f64::consts::PI * n as f64 / FFT as f64).cos()) as f32
            })
            .collect();
        Ok(Self {
            filters,
            hann,
            fft: FftPlanner::new().plan_fft_forward(FFT),
        })
    }
    pub(super) fn extract(&self, samples: &[f32]) -> Vec<f32> {
        // Pad/truncate to one 30-second window, then reflect-pad the STFT.
        let mut audio = vec![0.0; FRAMES * HOP];
        let length = samples.len().min(audio.len());
        audio[..length].copy_from_slice(&samples[..length]);
        let mut output = vec![-10.0_f32; self.filters.len() * FRAMES];
        let mut buffer = vec![Complex::default(); FFT];
        let mut scratch = vec![Complex::default(); self.fft.get_inplace_scratch_len()];
        let mut power = vec![0.0; FFT / 2 + 1];
        let active_frames = if length == 0 {
            0
        } else {
            (length + FFT / 2).div_ceil(HOP)
        }
        .min(FRAMES);
        for frame in 0..active_frames {
            for (n, value) in buffer.iter_mut().enumerate() {
                let index = frame as isize * HOP as isize + n as isize - (FFT / 2) as isize;
                let reflected = if index < 0 {
                    -index
                } else if index >= audio.len() as isize {
                    2 * audio.len() as isize - 2 - index
                } else {
                    index
                } as usize;
                *value = Complex::new(audio[reflected] * self.hann[n], 0.0);
            }
            self.fft.process_with_scratch(&mut buffer, &mut scratch);
            for (power, value) in power.iter_mut().zip(&buffer) {
                *power = value.norm_sqr();
            }
            for (mel, filter) in self.filters.iter().enumerate() {
                let energy: f32 = filter
                    .weights
                    .iter()
                    .zip(&power[filter.start..filter.start + filter.weights.len()])
                    .map(|(weight, power)| weight * power)
                    .sum();
                output[mel * FRAMES + frame] = energy.max(1.0e-10).log10();
            }
        }
        let floor = output.iter().copied().fold(f32::NEG_INFINITY, f32::max) - 8.0;
        for value in &mut output {
            *value = (value.max(floor) + 4.0) / 4.0;
        }
        output
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silence_has_whisper_floor_and_expected_layout() {
        for mels in [80, 128] {
            let output = WhisperFeatures::new(mels).unwrap().extract(&[0.0; 160]);
            assert_eq!(output.len(), mels * FRAMES);
            assert!(output.iter().all(|value| (*value + 1.5).abs() < 1e-6));
        }
    }

    #[test]
    fn full_30s_audio_exercises_right_edge_reflection_cleanly() {
        let samples: Vec<f32> = (0..FRAMES * HOP)
            .map(|i| 0.1 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16000.0).sin())
            .collect();
        for mels in [80, 128] {
            let output = WhisperFeatures::new(mels).unwrap().extract(&samples);
            assert_eq!(output.len(), mels * FRAMES);
            assert!(output.iter().all(|v| v.is_finite()));
        }
    }
}

#[cfg(test)]
mod reference_tests {
    use super::*;
    #[test]
    fn matches_independent_numpy_whisper_features() {
        let reference: serde_json::Value =
            serde_json::from_str(include_str!("features_reference.json")).unwrap();
        let samples: Vec<f32> = (0..1600)
            .map(|i| {
                let t = i as f64 / 16000.0;
                (0.2 * (2.0 * std::f64::consts::PI * 1000.0 * t).sin()
                    + 0.1 * (2.0 * std::f64::consts::PI * 330.0 * t).sin()) as f32
            })
            .collect();
        for mels in [80, 128] {
            let features = WhisperFeatures::new(mels).unwrap().extract(&samples);
            for point in reference[mels.to_string()].as_array().unwrap() {
                let mel = point[0].as_u64().unwrap() as usize;
                let frame = point[1].as_u64().unwrap() as usize;
                let expected = point[2].as_f64().unwrap() as f32;
                let actual = features[mel * FRAMES + frame];
                assert!(
                    (actual - expected).abs() < 2e-4,
                    "mels={mels}, mel={mel}, frame={frame}: {actual} != {expected}"
                );
            }
        }
    }
}
