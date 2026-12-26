//! Cohere Transcribe feature extractor.
//!
//! Matches the `CohereAsrFeatureExtractor` shipped in HuggingFace's
//! `processor_config.json` for `CohereLabs/cohere-transcribe-03-2026`:
//!
//! - 16 kHz input
//! - Pre-emphasis 0.97 applied to the time-domain signal up front
//! - Hann window, length 400 (25 ms), hop 160 (10 ms)
//! - n_fft = 512, 128 mel bins (Slaney scale, fmin=0, fmax=8000)
//! - Power spectrum (`|X|^2`)
//! - Log mel
//! - Per-utterance, per-feature mean/std normalization
//!
//! Notes vs the SenseVoice/Paraformer fbank:
//! - No `* 32768.0` Kaldi scale (NeMo works in [-1, 1]).
//! - Hann not Hamming.
//! - Normalization is per-feature mean/std computed across this clip's
//!   frames, not pre-baked CMVN constants.
//!
//! The output layout is `[frames, 128]`, ready to be unsqueezed to a
//! `[1, frames, 128]` batch tensor for the encoder.

use ndarray::Array2;
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

const SAMPLE_RATE: usize = 16000;
const FFT_SIZE: usize = 512;
const NUM_MELS: usize = 128;
const FRAME_LENGTH: usize = 400;
const FRAME_SHIFT: usize = 160;
const PREEMPH: f32 = 0.97;
const LOG_ZERO_GUARD: f32 = 1.0 / 16_777_216.0;
const NORM_EPS: f32 = 1.0e-5;
const WIN_OFFSET: usize = (FFT_SIZE - FRAME_LENGTH) / 2;

/// Pre-computed mel filterbank shared across calls. 128 banks × 257 FFT bins.
pub struct CohereFbank {
    mel_filterbank: Vec<Vec<f32>>,
    hann: Vec<f32>,
}

impl Default for CohereFbank {
    fn default() -> Self {
        Self::new()
    }
}

impl CohereFbank {
    pub fn new() -> Self {
        let mel_filterbank = compute_mel_filterbank(NUM_MELS, FFT_SIZE, SAMPLE_RATE as f32);
        // Periodic Hann (HF/NeMo convention, matches torch.hann_window default
        // periodic=True and what librosa/STFT uses).
        let hann: Vec<f32> = (0..FRAME_LENGTH)
            .map(|n| {
                0.5 - 0.5 * (2.0 * std::f32::consts::PI * n as f32 / FRAME_LENGTH as f32).cos()
            })
            .collect();
        Self {
            mel_filterbank,
            hann,
        }
    }

    pub fn num_mels(&self) -> usize {
        NUM_MELS
    }

    pub fn extract(&self, samples: &[f32]) -> Array2<f32> {
        if samples.is_empty() {
            return Array2::zeros((0, NUM_MELS));
        }

        let pad = FFT_SIZE / 2;
        let mut padded = vec![0.0_f32; samples.len() + FFT_SIZE];
        padded[pad] = samples[0];
        for i in 1..samples.len() {
            padded[pad + i] = samples[i] - PREEMPH * samples[i - 1];
        }

        let num_frames = samples.len() / FRAME_SHIFT + 1;

        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let num_bins = FFT_SIZE / 2 + 1;

        let mut features = Array2::<f32>::zeros((num_frames, NUM_MELS));
        let mut fft_buf: Vec<Complex<f32>> = vec![Complex::new(0.0, 0.0); FFT_SIZE];
        let mut power = vec![0.0_f32; num_bins];

        for frame_idx in 0..num_frames {
            let start = frame_idx * FRAME_SHIFT;

            fft_buf[..WIN_OFFSET].fill(Complex::new(0.0, 0.0));
            for i in 0..FRAME_LENGTH {
                fft_buf[WIN_OFFSET + i] =
                    Complex::new(padded[start + WIN_OFFSET + i] * self.hann[i], 0.0);
            }
            fft_buf[WIN_OFFSET + FRAME_LENGTH..].fill(Complex::new(0.0, 0.0));
            fft.process(&mut fft_buf);

            for (p, c) in power.iter_mut().zip(fft_buf.iter().take(num_bins)) {
                *p = c.norm_sqr();
            }

            for mel_idx in 0..NUM_MELS {
                let mut energy = 0.0_f32;
                let bank = &self.mel_filterbank[mel_idx];
                for (&w, &p) in bank.iter().zip(power.iter()) {
                    if w != 0.0 {
                        energy += w * p;
                    }
                }
                features[[frame_idx, mel_idx]] = (energy + LOG_ZERO_GUARD).ln();
            }
        }

        per_feature_normalize(&mut features);
        features
    }
}

/// In-place per-utterance, per-feature mean/std normalization.
///
/// For each mel bin, compute mean and std across all frames, then
/// `(x - mean) / (std + eps)`. Matches NeMo's `normalize="per_feature"`.
fn per_feature_normalize(features: &mut Array2<f32>) {
    let num_frames = features.nrows();
    let num_mels = features.ncols();
    if num_frames == 0 {
        return;
    }
    let n = num_frames as f32;
    for mel in 0..num_mels {
        // Constant mel bins can acquire tiny nonzero variance from f32 rounding
        // during two-pass CMVN, which amplifies normalization artifacts.
        // Detect identical columns early and emit zeros directly.
        let first = features[[0, mel]];
        if (1..num_frames).all(|f| features[[f, mel]] == first) {
            for frame in 0..num_frames {
                features[[frame, mel]] = 0.0;
            }
            continue;
        }
        let mut sum = 0.0_f32;
        for frame in 0..num_frames {
            sum += features[[frame, mel]];
        }
        let mean = sum / n;
        let mut var_sum = 0.0_f32;
        for frame in 0..num_frames {
            let d = features[[frame, mel]] - mean;
            var_sum += d * d;
        }
        let std = if num_frames > 1 {
            (var_sum / (n - 1.0)).sqrt()
        } else {
            0.0
        };
        let inv = 1.0 / (std + NORM_EPS);
        for frame in 0..num_frames {
            features[[frame, mel]] = (features[[frame, mel]] - mean) * inv;
        }
    }
}

fn compute_mel_filterbank(num_mels: usize, fft_size: usize, sample_rate: f32) -> Vec<Vec<f32>> {
    let num_bins = fft_size / 2 + 1;
    let sr = sample_rate as f64;
    let fmin = 0.0_f64;
    let fmax = sr / 2.0;

    const F_SP: f64 = 200.0 / 3.0;
    const MIN_LOG_HZ: f64 = 1000.0;
    const MIN_LOG_MEL: f64 = MIN_LOG_HZ / F_SP;
    let logstep = 6.4_f64.ln() / 27.0;

    let hz_to_mel = |hz: f64| -> f64 {
        if hz < MIN_LOG_HZ {
            hz / F_SP
        } else {
            MIN_LOG_MEL + (hz / MIN_LOG_HZ).ln() / logstep
        }
    };
    let mel_to_hz = |mel: f64| -> f64 {
        if mel < MIN_LOG_MEL {
            F_SP * mel
        } else {
            MIN_LOG_HZ * (logstep * (mel - MIN_LOG_MEL)).exp()
        }
    };

    let mel_min = hz_to_mel(fmin);
    let mel_max = hz_to_mel(fmax);

    let hz_points: Vec<f64> = (0..=num_mels + 1)
        .map(|i| mel_to_hz(mel_min + (mel_max - mel_min) * i as f64 / (num_mels + 1) as f64))
        .collect();

    let bin_freq: Vec<f64> = (0..num_bins)
        .map(|b| sr * b as f64 / fft_size as f64)
        .collect();

    let mut banks = vec![vec![0.0_f32; num_bins]; num_mels];
    for m in 0..num_mels {
        let f_left = hz_points[m];
        let f_center = hz_points[m + 1];
        let f_right = hz_points[m + 2];
        let enorm = 2.0 / (f_right - f_left);
        for (b, &f) in bin_freq.iter().enumerate() {
            let lower = (f - f_left) / (f_center - f_left);
            let upper = (f_right - f) / (f_right - f_center);
            let weight = lower.min(upper).max(0.0) * enorm;
            banks[m][b] = weight as f32;
        }
    }
    banks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fbank_shape_one_second() {
        let extractor = CohereFbank::new();
        let samples = vec![0.0_f32; SAMPLE_RATE];
        let f = extractor.extract(&samples);
        assert_eq!(f.ncols(), NUM_MELS);
        assert_eq!(f.nrows(), SAMPLE_RATE / FRAME_SHIFT + 1);
    }

    #[test]
    fn fbank_handles_empty_and_short_inputs() {
        let extractor = CohereFbank::new();
        assert_eq!(extractor.extract(&[]).nrows(), 0);
        let short = vec![0.01_f32; 100];
        let f = extractor.extract(&short);
        assert_eq!(f.nrows(), 1);
        assert_eq!(f.ncols(), NUM_MELS);
    }

    #[test]
    fn mel_filterbank_uses_slaney_scale_and_area_normalization() {
        let banks = compute_mel_filterbank(NUM_MELS, FFT_SIZE, SAMPLE_RATE as f32);
        let bin_hz = SAMPLE_RATE as f32 / FFT_SIZE as f32;

        // Slaney puts 1000 Hz at mel 15.0 / 45.24 ≈ bin 42 (HTK puts it at ~45).
        let peak_bin = |m: usize| -> usize {
            banks[m]
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap()
                .0
        };
        let hz_at_42 = peak_bin(42) as f32 * bin_hz;
        assert!(
            (hz_at_42 - 1000.0).abs() <= bin_hz * 1.5,
            "mel 42 peak should sit near 1000 Hz on Slaney scale, got {hz_at_42} Hz"
        );

        // Slaney area normalization scales every triangle to ~unit area in Hz.
        for (m, bank) in banks.iter().enumerate().take(NUM_MELS - 2).skip(40) {
            let area: f32 = bank.iter().sum::<f32>() * bin_hz;
            assert!(
                (area - 1.0).abs() < 0.25,
                "mel {m} area {area} not Slaney-normalized"
            );
        }
    }

    #[test]
    fn fbank_normalization_zero_mean_unit_std() {
        // Deterministic noise should give per-feature mean ~0, std ~1 after CMVN.
        let extractor = CohereFbank::new();
        let mut samples = vec![0.0_f32; SAMPLE_RATE];
        let mut rng = 0x12345_u32;
        for s in samples.iter_mut() {
            rng = rng.wrapping_mul(1103515245).wrapping_add(12345);
            *s = (rng as f32 / u32::MAX as f32 - 0.5) * 0.1;
        }
        let f = extractor.extract(&samples);
        let n = f.nrows() as f32;
        for mel in 0..NUM_MELS {
            let mean: f32 = (0..f.nrows()).map(|r| f[[r, mel]]).sum::<f32>() / n;
            let var: f32 = (0..f.nrows())
                .map(|r| (f[[r, mel]] - mean).powi(2))
                .sum::<f32>()
                / n;
            let std = var.sqrt();
            assert!(mean.abs() < 1e-3, "mel {mel} mean {mean}");
            assert!(
                (std - 1.0).abs() < 1e-2 || std < 1e-2,
                "mel {mel} std {std}"
            );
        }
    }
}
