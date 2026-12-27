//! Deterministic prompted-phrase fixture test suite (#985, #990).
//!
//! Provides a fixed set of prompted phrases paired with deterministic synthetic
//! 16 kHz mono WAV audio buffers so calibration scoring, ranking, ties, memory
//! exclusions, hardware profiles, failure/skip/interruption handling, privacy
//! guarantees, and temporary file cleanup can be tested repeatably with zero
//! microphone, GPU, or network access.

use crate::calibration::phrases::{
    assess_take, default_phrases, CalibrationPhrase, RecordedPhrase, RecordingHarness, TakeOutcome,
    CALIBRATION_SAMPLE_RATE,
};
use std::io;

/// Generate a deterministic speech-like amplitude-modulated 16 kHz waveform of
/// `duration_secs` that passes take quality checks (non-silent, non-clipped).
pub fn synthetic_speech_waveform(seed: u32, duration_secs: f32) -> Vec<f32> {
    let total_samples = (CALIBRATION_SAMPLE_RATE as f32 * duration_secs) as usize;
    let base_freq = 160.0 + (seed % 7) as f32 * 25.0;
    (0..total_samples)
        .map(|i| {
            let t = i as f32 / CALIBRATION_SAMPLE_RATE as f32;
            // Syllable-rate envelope (~3.5 Hz) over a fundamental + harmonic.
            let env = 0.55 + 0.45 * (2.0 * std::f32::consts::PI * 3.5 * t).sin().abs();
            let carrier = 0.65 * (2.0 * std::f32::consts::PI * base_freq * t).sin()
                + 0.35 * (2.0 * std::f32::consts::PI * (base_freq * 2.1) * t).sin();
            (env * carrier * 0.28).clamp(-0.9, 0.9)
        })
        .collect()
}

/// Build the standard deterministic fixture takes (reference phrases + WAV-roundtripped
/// synthetic speech buffers).
pub fn standard_fixture_takes() -> Vec<RecordedPhrase> {
    let durations = [3.2f32, 3.6, 3.4];
    default_phrases()
        .into_iter()
        .enumerate()
        .map(|(i, phrase)| {
            let raw = synthetic_speech_waveform((i + 1) as u32, durations[i % durations.len()]);
            // Round-trip through 16-bit PCM WAV encoding so tests exercise real WAV I/O.
            let wav_bytes = crate::transcribe::audio::encode_wav_s16le(&raw)
                .expect("fixture WAV encoding must succeed");
            let reader = hound::WavReader::new(std::io::Cursor::new(wav_bytes))
                .expect("fixture WAV decoding must succeed");
            let samples: Vec<f32> = reader
                .into_samples::<i16>()
                .map(|s| s.expect("valid sample") as f32 / i16::MAX as f32)
                .collect();
            let assessment = assess_take(&samples, CALIBRATION_SAMPLE_RATE);
            RecordedPhrase {
                phrase,
                samples,
                sample_rate: CALIBRATION_SAMPLE_RATE,
                assessment,
                wav_path: None,
            }
        })
        .collect()
}

/// Deterministic [`RecordingHarness`] that replays scripted outcomes per phrase
/// for offline integration tests (normal takes, retries, skips, aborts).
pub struct FixtureRecordingHarness {
    script: std::collections::VecDeque<TakeOutcome>,
}

impl FixtureRecordingHarness {
    pub fn from_outcomes(outcomes: Vec<TakeOutcome>) -> Self {
        Self {
            script: outcomes.into(),
        }
    }

    pub fn from_standard_fixtures() -> Self {
        let outcomes = standard_fixture_takes()
            .into_iter()
            .map(|t| TakeOutcome::Recorded(t.samples))
            .collect();
        Self::from_outcomes(outcomes)
    }
}

#[async_trait::async_trait]
impl RecordingHarness for FixtureRecordingHarness {
    async fn capture_phrase(
        &mut self,
        _phrase: &CalibrationPhrase,
        _index: usize,
        _total: usize,
        _attempt: usize,
    ) -> io::Result<TakeOutcome> {
        Ok(self.script.pop_front().unwrap_or(TakeOutcome::Abort))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibration::evaluator::{
        evaluate_shortlist, filter_shortlist, CalibrationPolicy, CandidateSpec, MockBehavior,
        MockEvaluator,
    };
    use crate::calibration::phrases::{
        run_guided_recording, CalibrationSessionDir, RecordingSessionOutcome, TakeQuality,
    };
    use crate::calibration::scoring::{
        compare_candidates, ExclusionReason, HardwareBudget, ScoringWeights, SelectionOutcome,
    };
    use std::collections::HashMap;

    fn candidate(
        engine: &str,
        model: &str,
        size_mb: u64,
        mem_mb: u64,
        installed: bool,
        is_cloud: bool,
    ) -> CandidateSpec {
        CandidateSpec {
            engine: engine.into(),
            model: model.into(),
            display_name: format!("{engine} ({model})"),
            size_bytes: size_mb * 1_000_000,
            estimated_memory_mb: mem_mb,
            installed,
            is_cloud,
        }
    }

    fn exact_transcripts() -> HashMap<String, String> {
        default_phrases()
            .into_iter()
            .map(|p| (p.id, p.text))
            .collect()
    }

    #[test]
    fn standard_fixture_takes_are_valid_audio_and_deterministic() {
        let a = standard_fixture_takes();
        let b = standard_fixture_takes();
        assert_eq!(a.len(), 3);
        for (ta, tb) in a.iter().zip(b.iter()) {
            assert_eq!(ta.phrase, tb.phrase);
            assert_eq!(ta.samples, tb.samples);
            assert_eq!(ta.assessment.quality, TakeQuality::Ok);
            assert!(ta.duration_secs() > 2.5);
        }
    }

    #[test]
    fn deterministic_ranking_on_desktop_gpu_profile() {
        let takes = standard_fixture_takes();
        let desktop_gpu = HardwareBudget {
            available_ram_mb: 32_768,
            available_vram_mb: Some(12_288),
            has_gpu: true,
            max_candidates: 4,
            max_phrase_timeout_secs: 30,
        };

        let specs = vec![
            candidate(
                "parakeet",
                "parakeet-ultra-Q8_0.gguf",
                740,
                1_100,
                true,
                false,
            ),
            candidate("whisper", "large-v3-turbo", 1_600, 2_200, true, false),
            candidate("whisper", "tiny.en", 39, 256, true, false),
        ];

        let mut noisy = exact_transcripts();
        noisy.insert(
            "phonetic-balance".into(),
            "please deck the kettle for thirty at tree fifty".into(),
        );
        noisy.insert(
            "plosives-cadence".into(),
            "quick brown pockets travel back in fort over local ridge".into(),
        );

        let mut turbo = exact_transcripts();
        turbo.insert(
            "plosives-cadence".into(),
            "Quick brown packets travel back and fourth over the local bridge.".into(),
        );

        let eval = MockEvaluator::new()
            .with_candidate(
                "parakeet",
                "parakeet-ultra-Q8_0.gguf",
                MockBehavior::Succeed {
                    transcripts: exact_transcripts(),
                    latency_ms_per_phrase: 180,
                    memory_mb: 1_100,
                    load_ms: 420,
                    backend: Some("vulkan".into()),
                },
            )
            .with_candidate(
                "whisper",
                "large-v3-turbo",
                MockBehavior::Succeed {
                    transcripts: turbo,
                    latency_ms_per_phrase: 480,
                    memory_mb: 2_200,
                    load_ms: 800,
                    backend: Some("vulkan".into()),
                },
            )
            .with_candidate(
                "whisper",
                "tiny.en",
                MockBehavior::Succeed {
                    transcripts: noisy,
                    latency_ms_per_phrase: 90,
                    memory_mb: 256,
                    load_ms: 70,
                    backend: Some("vulkan".into()),
                },
            );

        let shortlist = filter_shortlist(specs, &desktop_gpu, CalibrationPolicy::default());
        let (measurements, excluded) = evaluate_shortlist(&shortlist, &takes, &desktop_gpu, &eval);
        let report1 = compare_candidates(
            measurements.clone(),
            excluded.clone(),
            &desktop_gpu,
            ScoringWeights::DEFAULT,
        );
        let report2 = compare_candidates(
            measurements,
            excluded,
            &desktop_gpu,
            ScoringWeights::DEFAULT,
        );

        assert_eq!(report1, report2, "selection must be 100% deterministic");
        assert!(report1.excluded.is_empty());
        assert_eq!(report1.ranked.len(), 3);
        match &report1.outcome {
            SelectionOutcome::Winner { engine, model, .. } => {
                assert_eq!(engine, "parakeet");
                assert_eq!(model, "parakeet-ultra-Q8_0.gguf");
            }
            other => panic!("expected parakeet winner, got {other:?}"),
        }
    }

    #[test]
    fn constrained_laptop_excludes_heavy_models_and_handles_slow_timeout() {
        let takes = standard_fixture_takes();
        let laptop = HardwareBudget {
            available_ram_mb: 4_096, // ceiling = 3072 MB
            available_vram_mb: None,
            has_gpu: false,
            max_candidates: 4,
            max_phrase_timeout_secs: 5,
        };

        let specs = vec![
            candidate("whisper", "large-v3", 3_100, 4_000, true, false),
            candidate("whisper", "medium.en", 1_500, 2_000, true, false),
            candidate("whisper", "small.en", 466, 700, true, false),
            candidate("whisper", "base.en", 142, 300, true, false),
        ];

        let eval = MockEvaluator::new()
            .with_candidate(
                "whisper",
                "medium.en",
                MockBehavior::Succeed {
                    transcripts: exact_transcripts(),
                    latency_ms_per_phrase: 9_000, // exceeds 5s timeout -> excluded
                    memory_mb: 2_000,
                    load_ms: 900,
                    backend: Some("cpu".into()),
                },
            )
            .with_candidate(
                "whisper",
                "small.en",
                MockBehavior::Fail(ExclusionReason::LoadFailed {
                    message: "corrupt weights".into(),
                }),
            )
            .with_candidate(
                "whisper",
                "base.en",
                MockBehavior::Succeed {
                    transcripts: exact_transcripts(),
                    latency_ms_per_phrase: 650,
                    memory_mb: 300,
                    load_ms: 140,
                    backend: Some("cpu".into()),
                },
            );

        let shortlist = filter_shortlist(specs, &laptop, CalibrationPolicy::default());
        let (measurements, excluded) = evaluate_shortlist(&shortlist, &takes, &laptop, &eval);
        let report = compare_candidates(measurements, excluded, &laptop, ScoringWeights::DEFAULT);

        assert_eq!(report.ranked.len(), 1);
        assert_eq!(report.ranked[0].model, "base.en");
        assert_eq!(report.excluded.len(), 3);
        assert!(report.excluded.iter().any(|e| e.model == "large-v3"
            && matches!(e.reason, ExclusionReason::InsufficientMemory { .. })));
        assert!(report.excluded.iter().any(
            |e| e.model == "medium.en" && matches!(e.reason, ExclusionReason::TimedOut { .. })
        ));
        assert!(report.excluded.iter().any(
            |e| e.model == "small.en" && matches!(e.reason, ExclusionReason::LoadFailed { .. })
        ));
    }

    #[test]
    fn empty_output_scores_worse_than_accurate_model() {
        let takes = standard_fixture_takes();
        let budget = HardwareBudget::default();
        let specs = vec![
            candidate("whisper", "tiny.en", 39, 200, true, false),
            candidate("whisper", "base.en", 142, 300, true, false),
        ];

        let eval = MockEvaluator::new()
            .with_candidate(
                "whisper",
                "tiny.en",
                MockBehavior::Succeed {
                    transcripts: HashMap::new(), // empty output on every phrase
                    latency_ms_per_phrase: 50,
                    memory_mb: 200,
                    load_ms: 40,
                    backend: Some("cpu".into()),
                },
            )
            .with_candidate(
                "whisper",
                "base.en",
                MockBehavior::Succeed {
                    transcripts: exact_transcripts(),
                    latency_ms_per_phrase: 400,
                    memory_mb: 300,
                    load_ms: 120,
                    backend: Some("cpu".into()),
                },
            );

        let shortlist = filter_shortlist(specs, &budget, CalibrationPolicy::default());
        let (measurements, excluded) = evaluate_shortlist(&shortlist, &takes, &budget, &eval);
        let report = compare_candidates(measurements, excluded, &budget, ScoringWeights::DEFAULT);

        assert_eq!(report.ranked[0].model, "base.en");
        assert_eq!(report.ranked[1].model, "tiny.en");
        assert!((report.ranked[1].normalized_wer - 1.0).abs() < 1e-9);
    }

    #[test]
    fn privacy_no_cloud_upload_and_no_download_without_consent() {
        let budget = HardwareBudget::default();
        let specs = vec![
            candidate("deepgram", "nova-3", 0, 0, true, true),
            candidate("soniox", "stt-rt-v3", 0, 0, true, true),
            candidate(
                "parakeet",
                "parakeet-ultra-Q8_0.gguf",
                740,
                1_000,
                false,
                false,
            ),
        ];

        let shortlist = filter_shortlist(specs, &budget, CalibrationPolicy::default());
        assert!(shortlist.eligible.is_empty());
        assert!(shortlist.needs_download.is_empty());
        assert_eq!(shortlist.excluded.len(), 3);
        assert!(
            shortlist
                .excluded
                .iter()
                .filter(|e| matches!(e.reason, ExclusionReason::CloudNotConsented))
                .count()
                == 2
        );
        assert!(shortlist
            .excluded
            .iter()
            .any(|e| matches!(e.reason, ExclusionReason::NotInstalled { .. })));
    }

    #[tokio::test]
    async fn guided_recording_handles_retry_skip_and_abort_with_temp_cleanup() {
        let phrases = default_phrases();
        let good = synthetic_speech_waveform(1, 2.0);
        let silent = vec![0.0f32; CALIBRATION_SAMPLE_RATE as usize * 2];

        // Phrase 1: silent first, then good on retry. Phrase 2: skipped. Phrase 3: good.
        let mut harness = FixtureRecordingHarness::from_outcomes(vec![
            TakeOutcome::Recorded(silent),
            TakeOutcome::Recorded(good.clone()),
            TakeOutcome::SkipPhrase,
            TakeOutcome::Recorded(good.clone()),
        ]);

        let wav_paths: Vec<std::path::PathBuf>;
        {
            let session_dir = CalibrationSessionDir::new(false).unwrap();
            let outcome = run_guided_recording(&phrases, &mut harness, &session_dir, 2)
                .await
                .unwrap();
            let RecordingSessionOutcome::Completed(takes) = outcome else {
                panic!("expected completed recording session");
            };
            assert_eq!(takes.len(), 2);
            wav_paths = takes.iter().filter_map(|t| t.wav_path.clone()).collect();
            assert_eq!(wav_paths.len(), 2);
            for p in &wav_paths {
                assert!(p.exists());
            }
        }
        // After session_dir drops, every temporary WAV file is gone.
        for p in &wav_paths {
            assert!(
                !p.exists(),
                "temp WAV {} should be deleted on drop",
                p.display()
            );
        }

        // Abort mid-session leaves nothing behind and returns Skipped.
        let mut abort_harness = FixtureRecordingHarness::from_outcomes(vec![
            TakeOutcome::Recorded(good),
            TakeOutcome::Abort,
        ]);
        let session_path: std::path::PathBuf;
        {
            let session_dir = CalibrationSessionDir::new(false).unwrap();
            session_path = session_dir.path().to_path_buf();
            let outcome = run_guided_recording(&phrases, &mut abort_harness, &session_dir, 2)
                .await
                .unwrap();
            assert!(matches!(outcome, RecordingSessionOutcome::Skipped));
        }
        assert!(
            !session_path.exists(),
            "aborted session directory must be removed"
        );
    }
}
