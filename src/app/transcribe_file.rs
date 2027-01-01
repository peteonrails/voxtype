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
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use voxtype::text::vocabulary::Vocabulary;
use voxtype::text::TextProcessor;
use voxtype::{config, transcribe, vad, TranscribeFormat};

use super::dictate::{apply_post_processing, deliver_via_config};

const RESULT_JSON_SCHEMA_VERSION: u32 = 1;

/// Options controlling `voxtype transcribe` input decoding and output formatting.
#[derive(Debug, Clone, Default)]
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
    /// Optional path for writing a versioned structured JSON result file
    /// atomically (mode 0600, refuses overwrite, keeps transcript off stdout).
    pub result_json: Option<PathBuf>,
}

impl TranscribeOptions {
    /// True when stdout must stay reserved for structured or pure transcript
    /// output (or empty when `--output` or `--result-json` directs output
    /// elsewhere), so any diagnostic lines go to stderr.
    fn diagnostics_to_stderr(&self) -> bool {
        self.plain
            || self.quiet
            || self.output
            || self.format == TranscribeFormat::Json
            || self.result_json.is_some()
    }
}

/// One timed segment emitted by `voxtype transcribe --format json` and carried
/// in `--result-json`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct JsonSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Status field of `--result-json` output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ResultStatus {
    Ok,
    Empty,
}

/// Versioned structured JSON object written by `voxtype transcribe --result-json`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct TranscribeResultJson {
    pub schema_version: u32,
    pub status: ResultStatus,
    pub engine: String,
    pub raw_text: String,
    pub text: String,
    pub segments: Vec<JsonSegment>,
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

fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// Validate `--result-json <PATH>` before reading audio or loading a model:
/// refuse any pre-existing entry (including dangling symlinks and directories)
/// and require an existing parent directory.
fn validate_result_json_target(path: &Path) -> anyhow::Result<()> {
    if path.as_os_str().is_empty() || path.file_name().is_none() {
        bail!(
            "Invalid --result-json path (must name a file): {}",
            path.display()
        );
    }

    match std::fs::symlink_metadata(path) {
        Ok(_) => bail!(
            "Refusing to overwrite existing --result-json path: {}",
            path.display()
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(anyhow::Error::new(e).context(format!(
                "Cannot access --result-json path {}",
                path.display()
            )));
        }
    }

    let parent = parent_dir(path);
    let meta = std::fs::metadata(parent).with_context(|| {
        format!(
            "Parent directory for --result-json does not exist or is not accessible: {}",
            parent.display()
        )
    })?;
    if !meta.is_dir() {
        bail!(
            "Parent path for --result-json is not a directory: {}",
            parent.display()
        );
    }
    Ok(())
}

/// Removes a staged temp file on drop so no stray file is left on success or error.
struct TempFileGuard(Option<PathBuf>);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn create_private_temp_file(
    parent: &Path,
    file_name: &str,
) -> anyhow::Result<(std::fs::File, TempFileGuard)> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);

    for _ in 0..64 {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{file_name}.voxtype.{pid}.{nanos}.{seq}.tmp"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(file) => return Ok((file, TempFileGuard(Some(candidate)))),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(anyhow::Error::new(e).context(format!(
                    "Failed to create temporary file in {}",
                    parent.display()
                )));
            }
        }
    }
    bail!(
        "Failed to allocate a unique temporary file in {}",
        parent.display()
    );
}

fn hard_link_unsupported(err: &std::io::Error, target: &Path) -> bool {
    if err.kind() == std::io::ErrorKind::Unsupported {
        return true;
    }
    #[cfg(unix)]
    {
        matches!(
            err.raw_os_error(),
            Some(libc::EOPNOTSUPP | libc::ENOSYS | libc::EMLINK)
        ) || (err.raw_os_error() == Some(libc::EPERM)
            && std::fs::symlink_metadata(target)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
    }
    #[cfg(not(unix))]
    {
        let _ = target;
        false
    }
}

fn write_exclusive_direct(path: &Path, payload: &[u8]) -> anyhow::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = match opts.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => bail!(
            "Refusing to overwrite existing --result-json path: {}",
            path.display()
        ),
        Err(e) => {
            return Err(anyhow::Error::new(e).context(format!(
                "Failed to create --result-json file {}",
                path.display()
            )));
        }
    };
    let write_res = (|| -> std::io::Result<()> {
        file.write_all(payload)?;
        file.flush()?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    })();
    if let Err(e) = write_res {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(anyhow::Error::new(e).context(format!(
            "Failed to write --result-json file {}",
            path.display()
        )));
    }
    Ok(())
}

/// Write `result` atomically to `path` with owner-only `0o600` permissions,
/// refusing to clobber any existing file or symlink and cleaning up the staged
/// temp file on both success and failure.
fn write_result_json_atomic(path: &Path, result: &TranscribeResultJson) -> anyhow::Result<()> {
    let mut payload = serde_json::to_string_pretty(result)
        .context("Failed to serialize --result-json payload")?;
    payload.push('\n');

    let parent = parent_dir(path);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow::anyhow!("Invalid --result-json path: {}", path.display()))?;

    let (mut tmp_file, tmp_guard) = create_private_temp_file(parent, file_name)?;
    let tmp_path = tmp_guard.0.as_ref().expect("temp path present").clone();

    tmp_file
        .write_all(payload.as_bytes())
        .and_then(|()| tmp_file.flush())
        .and_then(|()| tmp_file.sync_all())
        .with_context(|| format!("Failed to write staged temp file {}", tmp_path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp_file
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .with_context(|| {
                format!(
                    "Failed to set 0600 permissions on staged temp file {}",
                    tmp_path.display()
                )
            })?;
    }
    drop(tmp_file);

    // `hard_link` atomically creates `path` pointing to the complete, 0600
    // inode and fails with `AlreadyExists` without following symlinks if
    // anything appeared at `path` concurrently. `tmp_guard` always unlinks
    // `tmp_path` on return.
    match std::fs::hard_link(&tmp_path, path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => bail!(
            "Refusing to overwrite existing --result-json path: {}",
            path.display()
        ),
        Err(e) if hard_link_unsupported(&e, path) => {
            write_exclusive_direct(path, payload.as_bytes())
        }
        Err(e) => Err(anyhow::Error::new(e).context(format!(
            "Failed to commit --result-json file {}",
            path.display()
        ))),
    }
}

fn emit_empty_outcome(config: &config::Config, opts: &TranscribeOptions) -> anyhow::Result<()> {
    if let Some(ref result_path) = opts.result_json {
        let result = TranscribeResultJson {
            schema_version: RESULT_JSON_SCHEMA_VERSION,
            status: ResultStatus::Empty,
            engine: config.engine.name().to_string(),
            raw_text: String::new(),
            text: String::new(),
            segments: Vec::new(),
        };
        write_result_json_atomic(result_path, &result)?;
        return Ok(());
    }
    if opts.format == TranscribeFormat::Json && !opts.output {
        write_stdout_line("[]")?;
    }
    Ok(())
}

fn emit_diag(opts: &TranscribeOptions, msg: &str) {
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
    opts: &TranscribeOptions,
) -> anyhow::Result<()> {
    if let Some(ref result_path) = opts.result_json {
        validate_result_json_target(result_path)?;
    }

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
        return emit_empty_outcome(config, opts);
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
                    return emit_empty_outcome(config, opts);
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

    if opts.format == TranscribeFormat::Json || opts.result_json.is_some() {
        let duration_secs = final_samples.len() as f32 / 16000.0;
        let (raw_text, processed_text, mut segments, vocabulary) =
            tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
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
                let segments = build_json_segments(
                    &raw_segments,
                    duration_secs,
                    &pipeline.text_processor,
                    pipeline.vocabulary.as_ref(),
                    detected_lang.as_deref(),
                    Some(&processed_text),
                );
                Ok((raw_text, processed_text, segments, pipeline.vocabulary))
            })
            .await
            .context("Transcription task panicked")??;

        if let Some(ref result_path) = opts.result_json {
            let final_text =
                apply_post_processing(config, None, &processed_text, vocabulary.as_ref()).await;
            if final_text.trim().is_empty() {
                segments.clear();
            } else if segments.is_empty() {
                segments.push(JsonSegment {
                    start: 0.0,
                    end: round_secs(duration_secs),
                    text: final_text.trim().to_string(),
                });
            } else if segments.len() == 1 && final_text != processed_text {
                segments[0].text = final_text.trim().to_string();
            }

            if opts.output && !final_text.trim().is_empty() {
                let delivery_payload = if opts.format == TranscribeFormat::Json {
                    serde_json::to_string_pretty(&segments)
                        .context("Failed to serialize JSON segments")?
                } else {
                    final_text.clone()
                };
                deliver_via_config(config, &delivery_payload).await?;
            }

            let status = if final_text.trim().is_empty() {
                ResultStatus::Empty
            } else {
                ResultStatus::Ok
            };
            let result = TranscribeResultJson {
                schema_version: RESULT_JSON_SCHEMA_VERSION,
                status,
                engine: config.engine.name().to_string(),
                raw_text,
                text: final_text,
                segments,
            };
            write_result_json_atomic(result_path, &result)?;
            return Ok(());
        }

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
                words: Vec::new(),
            },
            transcribe::TimedSegment {
                start_secs: 2.4,
                end_secs: 4.2,
                text: "   ".into(),
                words: Vec::new(),
            },
            transcribe::TimedSegment {
                start_secs: 2.4,
                end_secs: 4.2,
                text: "how are you question mark".into(),
                words: Vec::new(),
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

    #[test]
    fn cli_parses_result_json_flag_alone_and_with_format_json() {
        let cli = Cli::try_parse_from([
            "voxtype",
            "transcribe",
            "--result-json",
            "/tmp/out.json",
            "clip.wav",
        ])
        .unwrap();
        match cli.command {
            Some(Commands::Transcribe {
                result_json,
                format,
                ..
            }) => {
                assert_eq!(result_json.as_deref(), Some(Path::new("/tmp/out.json")));
                assert_eq!(format, TranscribeFormat::Text);
            }
            _ => panic!("expected Transcribe command"),
        }

        let both = Cli::try_parse_from([
            "voxtype",
            "transcribe",
            "--format",
            "json",
            "--result-json",
            "/tmp/out.json",
            "clip.wav",
        ])
        .unwrap();
        match both.command {
            Some(Commands::Transcribe {
                result_json,
                format,
                ..
            }) => {
                assert_eq!(result_json.as_deref(), Some(Path::new("/tmp/out.json")));
                assert_eq!(format, TranscribeFormat::Json);
            }
            _ => panic!("expected Transcribe command"),
        }
    }

    #[test]
    fn validate_result_json_target_rejects_existing_entries_and_missing_parent() {
        let dir = tempfile::TempDir::new().unwrap();

        let fresh = dir.path().join("result.json");
        assert!(validate_result_json_target(&fresh).is_ok());

        let existing = dir.path().join("existing.json");
        std::fs::write(&existing, "keep me").unwrap();
        let err = validate_result_json_target(&existing).unwrap_err();
        assert!(err.to_string().contains("overwrite"), "{err}");

        // Existing directory must be refused.
        assert!(validate_result_json_target(dir.path()).is_err());

        // Missing parent directory must be refused.
        let missing_parent = dir.path().join("does-not-exist/result.json");
        let err = validate_result_json_target(&missing_parent).unwrap_err();
        assert!(err.to_string().contains("Parent directory"), "{err}");

        // Dangling symlink must be refused (symlink_metadata catches it even
        // though Path::exists() would return false).
        #[cfg(unix)]
        {
            let dangling = dir.path().join("dangling.json");
            std::os::unix::fs::symlink(dir.path().join("nowhere.json"), &dangling).unwrap();
            let err = validate_result_json_target(&dangling).unwrap_err();
            assert!(err.to_string().contains("overwrite"), "{err}");
        }
    }

    #[test]
    fn write_result_json_atomic_creates_0600_file_refuses_overwrite_and_leaves_no_temp() {
        let dir = tempfile::TempDir::new().unwrap();
        let target = dir.path().join("result.json");
        let payload = TranscribeResultJson {
            schema_version: RESULT_JSON_SCHEMA_VERSION,
            status: ResultStatus::Ok,
            engine: "whisper".into(),
            raw_text: "hello vox type".into(),
            text: "hello voxtype".into(),
            segments: vec![JsonSegment {
                start: 0.0,
                end: 1.5,
                text: "hello voxtype".into(),
            }],
        };

        write_result_json_atomic(&target, &payload).unwrap();

        // Only `result.json` should exist in the directory (no leftover temp files).
        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("result.json")]);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "expected 0600 permissions, got {:o}", mode);
        }

        let parsed: TranscribeResultJson =
            serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(parsed, payload);

        // Concurrent/atomic overwrite refusal: calling write_result_json_atomic
        // again on an existing target fails without modifying the file or
        // leaving a stray temp file behind.
        let modified = TranscribeResultJson {
            text: "SHOULD NOT OVERWRITE".into(),
            ..payload.clone()
        };
        let err = write_result_json_atomic(&target, &modified).unwrap_err();
        assert!(err.to_string().contains("overwrite"), "{err}");

        let still: TranscribeResultJson =
            serde_json::from_str(&std::fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(still, payload);

        let entries_after: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(entries_after, vec![std::ffi::OsString::from("result.json")]);

        // Dangling symlink at target must also fail atomically without creating
        // the symlink's target or leaving a stray temp file.
        #[cfg(unix)]
        {
            let link_target = dir.path().join("outside-target.json");
            let link_path = dir.path().join("symlink.json");
            std::os::unix::fs::symlink(&link_target, &link_path).unwrap();
            let err = write_result_json_atomic(&link_path, &payload).unwrap_err();
            assert!(err.to_string().contains("overwrite"), "{err}");
            assert!(!link_target.exists(), "must never follow symlink target");
            let names: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert!(
                !names.iter().any(|n| n.ends_with(".tmp")),
                "stray temp file left behind: {names:?}"
            );
        }
    }
}
