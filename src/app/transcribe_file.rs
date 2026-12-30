//! `voxtype transcribe <file | ->` — one-shot transcription of an audio file or stdin.
//!
//! Supports WAV files and WAV streams on `-` (auto-detected via RIFF/WAVE
//! header), plus raw 16 kHz mono signed 16-bit little-endian PCM when `--raw`
//! is passed (so `pw-record --raw --rate=16000 --channels=1 --format=s16 - |
//! voxtype transcribe --raw --plain -` works out of the box). When reading from
//! stdin, model and `TextProcessor` loading run concurrently on a background
//! thread while audio streams in.

use anyhow::{bail, Context};
use std::io::{Cursor, Read, Write};
use std::path::Path;
use voxtype::text::vocabulary::Vocabulary;
use voxtype::text::TextProcessor;
use voxtype::{config, transcribe, vad, TranscribeFormat};

use super::dictate::{apply_post_processing, deliver_via_config};

/// Options controlling `voxtype transcribe` input decoding and output formatting.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TranscribeOptions {
    /// Interpret input as raw 16 kHz mono s16le PCM instead of WAV.
    pub raw: bool,
    /// Print only the final transcript to stdout; route diagnostics to stderr.
    pub plain: bool,
    /// Suppress non-error diagnostics (from top-level `-q` / `--quiet`).
    pub quiet: bool,
    /// Route the finished transcript through Voxtype's configured `[output]`
    /// driver chain instead of printing to stdout.
    pub output: bool,
    /// Output format (`text` or `json`).
    pub format: TranscribeFormat,
}

impl TranscribeOptions {
    /// True when stdout must stay reserved for structured or pure transcript
    /// output (or empty when `--output` delivers elsewhere), so any diagnostic
    /// lines go to stderr.
    fn diagnostics_to_stderr(self) -> bool {
        self.plain || self.quiet || self.output || self.format == TranscribeFormat::Json
    }
}

/// One timed segment emitted by `voxtype transcribe --format json`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct JsonSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Round seconds (`f32`) to millisecond precision in `f64` so JSON output
/// preserves ms-level engine timestamps (Whisper centiseconds, VoxASR ms)
/// without `f32`-to-`f64` representation noise (e.g. `4.199999809265137`).
fn round_secs(secs: f32) -> f64 {
    if !secs.is_finite() {
        return 0.0;
    }
    ((secs.max(0.0) as f64) * 1000.0).round() / 1000.0
}

fn join_segment_texts<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    texts
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Apply `TextProcessor` to timed segments and normalize timestamps to finite,
/// monotonic float seconds. When `raw_segments` yields no non-empty segments
/// while `fallback_text` is non-empty, degrades cleanly to one segment spanning
/// `[0.0, duration_secs]`.
fn build_json_segments(
    raw_segments: &[transcribe::TimedSegment],
    duration_secs: f32,
    text_processor: &TextProcessor,
    vocabulary: Option<&Vocabulary>,
    detected_lang: Option<&str>,
    fallback_text: Option<&str>,
) -> Vec<JsonSegment> {
    let mut out = Vec::with_capacity(raw_segments.len());
    for seg in raw_segments {
        let processed = text_processor.process_recording_with_detected_language(
            &seg.text,
            vocabulary,
            true,
            detected_lang,
        );
        let text = processed.trim();
        if text.is_empty() {
            continue;
        }
        let start = round_secs(seg.start_secs);
        let end = round_secs(seg.end_secs).max(start);
        out.push(JsonSegment {
            start,
            end,
            text: text.to_string(),
        });
    }
    if out.is_empty() {
        if let Some(text) = fallback_text.map(str::trim).filter(|t| !t.is_empty()) {
            out.push(JsonSegment {
                start: 0.0,
                end: round_secs(duration_secs),
                text: text.to_string(),
            });
        }
    }
    out
}

fn write_stdout_line(line: &str) -> anyhow::Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()?;
    Ok(())
}

fn emit_empty_json_if_needed(opts: TranscribeOptions) -> anyhow::Result<()> {
    if opts.format == TranscribeFormat::Json && !opts.output {
        write_stdout_line("[]")?;
    }
    Ok(())
}

fn emit_diag(opts: TranscribeOptions, msg: &str) {
    if opts.quiet {
        tracing::debug!("{msg}");
    } else if opts.diagnostics_to_stderr() {
        if opts.plain {
            tracing::info!("{msg}");
        } else {
            eprintln!("{msg}");
        }
    } else {
        println!("{msg}");
    }
}

/// Returns true if `bytes` begins with a RIFF/WAVE header.
pub(crate) fn looks_like_wav(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
}

/// Decode raw 16 kHz mono signed 16-bit little-endian PCM bytes into normalized
/// `f32` samples in `[-1.0, 1.0)`.
pub(crate) fn decode_raw_s16le(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&chunk| i16::from_le_bytes(chunk) as f32 / 32768.0)
        .collect()
}

/// Decode a WAV byte slice into 16 kHz mono `f32` samples, returning the
/// samples plus a short format summary for diagnostics.
pub(crate) fn decode_wav_bytes(bytes: &[u8]) -> anyhow::Result<(Vec<f32>, String)> {
    use hound::WavReader;

    let reader = WavReader::new(Cursor::new(bytes)).context("Failed to parse WAV audio")?;
    let spec = reader.spec();
    let format_desc = format!(
        "Audio format: {} Hz, {} channel(s), {:?}",
        spec.sample_rate, spec.channels, spec.sample_format
    );

    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => {
            let shift = spec.bits_per_sample.saturating_sub(1).min(31);
            let max_val = (1u64 << shift) as f32;
            reader
                .into_samples::<i32>()
                .filter_map(|s| s.ok())
                .map(|s| s as f32 / max_val)
                .collect()
        }
        hound::SampleFormat::Float => reader
            .into_samples::<f32>()
            .filter_map(|s| s.ok())
            .collect(),
    };

    let mono_samples: Vec<f32> = if spec.channels > 1 {
        samples
            .chunks(spec.channels as usize)
            .map(|chunk| chunk.iter().sum::<f32>() / chunk.len() as f32)
            .collect()
    } else {
        samples
    };

    let final_samples = if spec.sample_rate != 16000 {
        voxtype::audio::resampler::resample_buffer(&mono_samples, spec.sample_rate, 16000)
    } else {
        mono_samples
    };

    Ok((final_samples, format_desc))
}

/// Decode raw bytes from a file or stdin according to `raw` flag and header
/// auto-detection.
pub(crate) fn decode_audio_bytes(
    bytes: &[u8],
    raw: bool,
    from_stdin: bool,
) -> anyhow::Result<(Vec<f32>, Option<String>)> {
    if bytes.is_empty() {
        return Ok((Vec::new(), None));
    }

    if raw {
        let samples = decode_raw_s16le(bytes);
        return Ok((
            samples,
            Some("Audio format: 16000 Hz, 1 channel, raw s16le PCM".to_string()),
        ));
    }

    if from_stdin && !looks_like_wav(bytes) {
        bail!(
            "stdin does not look like a WAV stream (missing RIFF/WAVE header). \
             Pass --raw for 16 kHz mono s16le PCM."
        );
    }

    let (samples, desc) = decode_wav_bytes(bytes)?;
    Ok((samples, Some(desc)))
}

struct TranscribePipeline {
    transcriber: Box<dyn transcribe::Transcriber>,
    text_processor: TextProcessor,
    vocabulary: Option<Vocabulary>,
}

fn load_transcribe_pipeline(config: &config::Config) -> anyhow::Result<TranscribePipeline> {
    let vocabulary = Vocabulary::global(&config.vocabulary);
    let transcriber = transcribe::create_transcriber(config)?;
    if let Some(ref vocab) = vocabulary {
        transcriber.set_vocabulary(&vocab.terms().map(str::to_string).collect::<Vec<_>>());
    }
    let text_processor =
        TextProcessor::new_for_config(&config.text, config.text_language(), config);
    Ok(TranscribePipeline {
        transcriber,
        text_processor,
        vocabulary,
    })
}

/// Transcribe an audio file or stdin (`-`).
pub(crate) async fn transcribe_file(
    config: &config::Config,
    path: &Path,
    opts: TranscribeOptions,
) -> anyhow::Result<()> {
    let from_stdin = path.as_os_str() == "-";

    if from_stdin {
        emit_diag(opts, "Reading audio from stdin...");
    } else {
        emit_diag(opts, &format!("Loading audio file: {:?}", path));
    }

    // For stdin streams (such as `pw-record --raw ... - | voxtype transcribe --raw --plain -`),
    // overlap model + TextProcessor loading with reading stdin so the model is
    // already warm by the time EOF arrives.
    let loader_handle = if from_stdin {
        let cfg = config.clone();
        Some(tokio::task::spawn_blocking(move || {
            load_transcribe_pipeline(&cfg)
        }))
    } else {
        None
    };

    // Read input bytes on a blocking thread so the Tokio runtime stays responsive.
    let path_owned = path.to_path_buf();
    let bytes = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
        if from_stdin {
            let mut buf = Vec::new();
            std::io::stdin()
                .read_to_end(&mut buf)
                .context("Failed to read audio from stdin")?;
            Ok(buf)
        } else {
            std::fs::read(&path_owned)
                .with_context(|| format!("Failed to read audio file {:?}", path_owned))
        }
    })
    .await
    .context("Audio reader task panicked")??;

    let (mut final_samples, format_desc) = decode_audio_bytes(&bytes, opts.raw, from_stdin)?;
    if let Some(desc) = format_desc {
        emit_diag(opts, &desc);
    }

    if final_samples.is_empty() {
        emit_diag(opts, "Empty audio input, skipping transcription.");
        return emit_empty_json_if_needed(opts);
    }

    emit_diag(
        opts,
        &format!(
            "Processing {} samples ({:.2}s)...",
            final_samples.len(),
            final_samples.len() as f32 / 16000.0
        ),
    );

    // Run VAD if enabled in config.
    let vad_init = vad::create_vad(config).unwrap_or_else(|e| {
        eprintln!("{}", vad::unavailable_notice(&config.vad, &e).1);
        None
    });
    if let Some(vad_init) = vad_init {
        emit_diag(opts, &format!("VAD backend: {:?}", vad_init.backend));
        match vad_init.detector.detect(&final_samples) {
            Ok(result) => {
                emit_diag(
                    opts,
                    &format!(
                        "VAD: {:.2}s speech ({:.1}% of audio)",
                        result.speech_duration_secs,
                        result.speech_ratio * 100.0
                    ),
                );
                if !result.has_speech {
                    emit_diag(opts, "No speech detected, skipping transcription.");
                    return emit_empty_json_if_needed(opts);
                }
                vad::trim_trailing_silence(&mut final_samples, &result);
            }
            Err(e) => {
                eprintln!("VAD warning: {e}");
            }
        }
    }

    // Retrieve the overlapped loader (stdin) or load the pipeline now (file).
    let pipeline = match loader_handle {
        Some(handle) => handle.await.context("Model loader task panicked")??,
        None => {
            let cfg = config.clone();
            tokio::task::spawn_blocking(move || load_transcribe_pipeline(&cfg))
                .await
                .context("Model loader task panicked")??
        }
    };

    if opts.format == TranscribeFormat::Json {
        let duration_secs = final_samples.len() as f32 / 16000.0;
        let segments = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<JsonSegment>> {
            let raw_segments = pipeline.transcriber.transcribe_timed(&final_samples)?;
            let detected_lang = pipeline.transcriber.last_detected_language();
            let raw_text = join_segment_texts(raw_segments.iter().map(|s| s.text.as_str()));
            let processed_text = pipeline
                .text_processor
                .process_recording_with_detected_language(
                    &raw_text,
                    pipeline.vocabulary.as_ref(),
                    true,
                    detected_lang.as_deref(),
                );
            Ok(build_json_segments(
                &raw_segments,
                duration_secs,
                &pipeline.text_processor,
                pipeline.vocabulary.as_ref(),
                detected_lang.as_deref(),
                Some(&processed_text),
            ))
        })
        .await
        .context("Transcription task panicked")??;

        let rendered =
            serde_json::to_string_pretty(&segments).context("Failed to serialize JSON segments")?;
        if opts.output {
            if !segments.is_empty() {
                deliver_via_config(config, &rendered).await?;
            }
            return Ok(());
        }
        write_stdout_line(&rendered)?;
        return Ok(());
    }

    let (processed, vocabulary) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
        let raw_text = pipeline.transcriber.transcribe(&final_samples)?;
        let detected_lang = pipeline.transcriber.last_detected_language();
        let processed = pipeline
            .text_processor
            .process_recording_with_detected_language(
                &raw_text,
                pipeline.vocabulary.as_ref(),
                true,
                detected_lang.as_deref(),
            );
        Ok((processed, pipeline.vocabulary))
    })
    .await
    .context("Transcription task panicked")??;

    if opts.output {
        let final_text = apply_post_processing(config, None, &processed, vocabulary.as_ref()).await;
        if !final_text.trim().is_empty() {
            deliver_via_config(config, &final_text).await?;
        }
        return Ok(());
    }

    if opts.plain {
        if !processed.trim().is_empty() {
            write_stdout_line(&processed)?;
        }
    } else if opts.quiet {
        if !processed.trim().is_empty() {
            println!("{processed}");
        }
    } else {
        println!("\n{processed}");
    }

    Ok(())
}

/// Apply the configured text pipeline (vocabulary, replacements, spoken
/// punctuation, filler filtering) to the finished transcript — the same
/// treatment the daemon gives a batch dictation before output. `voxtype
/// transcribe` shipped without this, so a config that worked for dictation
/// silently did nothing here (#581).
#[cfg(test)]
fn process_transcript(
    config: &config::Config,
    vocabulary: Option<&Vocabulary>,
    text: &str,
) -> String {
    TextProcessor::new_for_config(&config.text, config.text_language(), config)
        .process_with_vocabulary(text, vocabulary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use voxtype::{Cli, Commands};

    /// #581: `voxtype transcribe <file>` must honor [text] replacements and
    /// spoken punctuation like the daemon does.
    #[test]
    fn transcript_gets_replacements_and_spoken_punctuation() {
        let mut config = config::Config::default();
        config
            .text
            .replacements
            .insert("vox type".to_string(), "voxtype".to_string());
        config.text.spoken_punctuation = true;

        assert_eq!(
            process_transcript(&config, None, "I use vox type period"),
            "I use voxtype."
        );
    }

    /// The top-level [vocabulary] corrects the transcript as it does a
    /// dictation without a profile.
    #[test]
    fn transcript_gets_the_global_vocabulary() {
        let config: config::Config = toml::from_str("[vocabulary]\nterms = [\"Voxtype\"]").unwrap();
        let vocabulary = Vocabulary::global(&config.vocabulary);

        assert_eq!(
            process_transcript(&config, vocabulary.as_ref(), "I use vox type"),
            "I use Voxtype"
        );
    }

    #[test]
    fn raw_s16le_decoder_handles_signed_values_and_trailing_byte() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0i16.to_le_bytes());
        bytes.extend_from_slice(&16384i16.to_le_bytes());
        bytes.extend_from_slice(&(-16384i16).to_le_bytes());
        bytes.push(0xFF); // odd trailing byte ignored cleanly

        let samples = decode_raw_s16le(&bytes);
        assert_eq!(samples.len(), 3);
        assert!((samples[0] - 0.0).abs() < 1e-6);
        assert!((samples[1] - 0.5).abs() < 1e-6);
        assert!((samples[2] + 0.5).abs() < 1e-6);
    }

    #[test]
    fn stdin_auto_detects_wav_and_rejects_raw_without_flag() {
        // Build an in-memory 16kHz mono WAV
        let mut wav_bytes = Vec::new();
        {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: 16000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::new(Cursor::new(&mut wav_bytes), spec).unwrap();
            writer.write_sample(0i16).unwrap();
            writer.write_sample(16384i16).unwrap();
            writer.finalize().unwrap();
        }
        assert!(looks_like_wav(&wav_bytes));
        let (samples, _) = decode_audio_bytes(&wav_bytes, false, true).unwrap();
        assert_eq!(samples.len(), 2);
        assert!((samples[1] - 0.5).abs() < 1e-4);

        // Non-WAV raw bytes on stdin without --raw must fail with a helpful hint
        let raw_pcm = vec![0u8; 64];
        assert!(!looks_like_wav(&raw_pcm));
        let err = decode_audio_bytes(&raw_pcm, false, true).unwrap_err();
        assert!(
            err.to_string().contains("--raw"),
            "error should mention --raw: {err}"
        );

        // Same bytes with --raw decode cleanly
        let (raw_samples, _) = decode_audio_bytes(&raw_pcm, true, true).unwrap();
        assert_eq!(raw_samples.len(), 32);
    }

    #[test]
    fn cli_parses_pipeable_transcribe_flags() {
        let cli =
            Cli::try_parse_from(["voxtype", "transcribe", "--raw", "--plain", "--output", "-"])
                .unwrap();
        match cli.command {
            Some(Commands::Transcribe {
                file,
                raw,
                plain,
                output,
                format,
                ..
            }) => {
                assert_eq!(file.as_os_str(), "-");
                assert!(raw);
                assert!(plain);
                assert!(output);
                assert_eq!(format, TranscribeFormat::Text);
            }
            _ => panic!("expected Transcribe command"),
        }
    }

    #[test]
    fn cli_parses_transcribe_format_flag() {
        let default_cli = Cli::try_parse_from(["voxtype", "transcribe", "clip.wav"]).unwrap();
        assert!(matches!(
            default_cli.command,
            Some(Commands::Transcribe {
                format: TranscribeFormat::Text,
                ..
            })
        ));

        let json_cli =
            Cli::try_parse_from(["voxtype", "transcribe", "--format", "json", "clip.wav"]).unwrap();
        assert!(matches!(
            json_cli.command,
            Some(Commands::Transcribe {
                format: TranscribeFormat::Json,
                ..
            })
        ));

        let text_cli =
            Cli::try_parse_from(["voxtype", "transcribe", "--format", "text", "clip.wav"]).unwrap();
        assert!(matches!(
            text_cli.command,
            Some(Commands::Transcribe {
                format: TranscribeFormat::Text,
                ..
            })
        ));

        assert!(
            Cli::try_parse_from(["voxtype", "transcribe", "--format", "xml", "clip.wav"]).is_err()
        );
    }

    #[test]
    fn build_json_segments_applies_text_processing_and_clean_floats() {
        let mut config = config::Config::default();
        config
            .text
            .replacements
            .insert("vox type".to_string(), "voxtype".to_string());
        config.text.spoken_punctuation = true;
        let tp = TextProcessor::new_for_config(&config.text, config.text_language(), &config);

        let raw = vec![
            transcribe::TimedSegment {
                start_secs: 0.0,
                end_secs: 2.1,
                text: "Hello vox type".into(),
            },
            transcribe::TimedSegment {
                start_secs: 2.4,
                end_secs: 4.2,
                text: "   ".into(),
            },
            transcribe::TimedSegment {
                start_secs: 2.4,
                end_secs: 4.2,
                text: "how are you question mark".into(),
            },
        ];

        let segments = build_json_segments(&raw, 4.2, &tp, None, Some("en"), None);
        assert_eq!(
            segments,
            vec![
                JsonSegment {
                    start: 0.0,
                    end: 2.1,
                    text: "Hello voxtype".into(),
                },
                JsonSegment {
                    start: 2.4,
                    end: 4.2,
                    text: "how are you?".into(),
                },
            ]
        );
        // Verify JSON shape and clean float serialization (no 4.1999998 noise).
        let json = serde_json::to_string(&segments).unwrap();
        assert_eq!(
            json,
            r#"[{"start":0.0,"end":2.1,"text":"Hello voxtype"},{"start":2.4,"end":4.2,"text":"how are you?"}]"#
        );
    }

    #[test]
    fn build_json_segments_degrades_when_segments_empty_and_returns_empty_when_no_text() {
        let config = config::Config::default();
        let tp = TextProcessor::new_for_config(&config.text, config.text_language(), &config);

        let degraded = build_json_segments(&[], 3.75, &tp, None, None, Some("  fallback text  "));
        assert_eq!(
            degraded,
            vec![JsonSegment {
                start: 0.0,
                end: 3.75,
                text: "fallback text".into(),
            }]
        );

        assert!(build_json_segments(&[], 3.75, &tp, None, None, Some("   ")).is_empty());
        assert!(build_json_segments(&[], 3.75, &tp, None, None, None).is_empty());
    }

    #[test]
    fn round_secs_clamps_non_finite_and_negative_values() {
        assert_eq!(round_secs(0.0), 0.0);
        assert_eq!(round_secs(4.2), 4.2);
        assert_eq!(round_secs(1.234), 1.234);
        assert_eq!(round_secs(-0.5), 0.0);
        assert_eq!(round_secs(f32::NAN), 0.0);
        assert_eq!(round_secs(f32::INFINITY), 0.0);
    }
}
