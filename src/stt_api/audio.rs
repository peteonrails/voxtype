//! Uploaded audio to 16 kHz mono f32, the input every engine takes.
//!
//! WAV is decoded in-process, as `voxtype transcribe` does. Everything else
//! (mp3, m4a, ogg/opus, webm, flac) goes through `ffmpeg` when it is on
//! PATH, as meeting mode does for its Opus tracks. Without ffmpeg, those
//! formats get a 400 that says to install it.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;

use super::ApiError;
use crate::audio::resampler::resample_buffer;

const SAMPLE_RATE: u32 = 16_000;

/// OpenAI's floor: shorter audio is rejected rather than transcribed.
const MIN_AUDIO_SECS: f32 = 0.1;

/// An ffmpeg run that takes longer than this is killed.
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(120);

/// The formats the docs promise with ffmpeg installed.
const FFMPEG_FORMATS: &str = "flac, m4a, mp3, mp4, mpeg, mpga, oga, ogg, opus, wav, webm";

/// Decode an upload. `ffmpeg` is the binary to fall back to, if any.
pub async fn decode(
    file: Bytes,
    max_secs: u32,
    ffmpeg: Option<PathBuf>,
) -> Result<Vec<f32>, ApiError> {
    let samples = if is_wav(&file) {
        let wav = file.clone();
        match tokio::task::spawn_blocking(move || decode_wav(&wav, max_secs))
            .await
            .map_err(|_| decode_failed())?
        {
            Ok(samples) => samples,
            // A WAV hound cannot read (A-law, ADPCM) may still be one ffmpeg can.
            Err(WavError::Unreadable(_)) if ffmpeg.is_some() => {
                decode_with_ffmpeg(&file, max_secs, ffmpeg.as_deref().unwrap()).await?
            }
            Err(WavError::Unreadable(reason)) => {
                return Err(ApiError::invalid(
                    Some("file"),
                    "invalid_file_format",
                    format!("Could not read the WAV file: {}.", reason),
                ))
            }
            Err(WavError::TooLong(secs)) => return Err(too_long(secs, max_secs)),
        }
    } else {
        let Some(ffmpeg) = ffmpeg else {
            return Err(ApiError::invalid(
                Some("file"),
                "unsupported_file_format",
                format!(
                    "This server decodes WAV only. Install ffmpeg on the machine running voxtype \
                     to accept {}.",
                    FFMPEG_FORMATS
                ),
            ));
        };
        decode_with_ffmpeg(&file, max_secs, &ffmpeg).await?
    };

    let secs = samples.len() as f32 / SAMPLE_RATE as f32;
    if secs > max_secs as f32 {
        return Err(too_long(secs, max_secs));
    }
    if secs < MIN_AUDIO_SECS {
        return Err(ApiError::invalid(
            Some("file"),
            "audio_too_short",
            "Audio file is too short. Minimum audio length is 0.1 seconds.",
        ));
    }
    Ok(samples)
}

fn is_wav(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
}

enum WavError {
    Unreadable(String),
    TooLong(f32),
}

fn decode_wav(bytes: &[u8], max_secs: u32) -> Result<Vec<f32>, WavError> {
    let reader = hound::WavReader::new(Cursor::new(bytes))
        .map_err(|e| WavError::Unreadable(e.to_string()))?;
    let spec = reader.spec();
    if spec.channels == 0 || spec.sample_rate == 0 {
        return Err(WavError::Unreadable("no channels or no sample rate".into()));
    }
    let secs = reader.duration() as f32 / spec.sample_rate as f32;
    if secs > max_secs as f32 {
        return Err(WavError::TooLong(secs));
    }

    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => {
            if !(1..=32).contains(&spec.bits_per_sample) {
                return Err(WavError::Unreadable(format!(
                    "{} bits per sample",
                    spec.bits_per_sample
                )));
            }
            let scale = (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .into_samples::<i32>()
                .map(|s| s.map(|s| s as f32 / scale))
                .collect::<Result<_, _>>()
                .map_err(|e| WavError::Unreadable(e.to_string()))?
        }
        hound::SampleFormat::Float => reader
            .into_samples::<f32>()
            .collect::<Result<_, _>>()
            .map_err(|e| WavError::Unreadable(e.to_string()))?,
    };

    let mono: Vec<f32> = if spec.channels > 1 {
        samples
            .chunks(spec.channels as usize)
            .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
            .collect()
    } else {
        samples
    };
    Ok(resample_buffer(&mono, spec.sample_rate, SAMPLE_RATE))
}

async fn decode_with_ffmpeg(
    file: &[u8],
    max_secs: u32,
    ffmpeg: &Path,
) -> Result<Vec<f32>, ApiError> {
    // A file rather than stdin: MP4 and M4A keep their index at the end,
    // which ffmpeg can only reach by seeking.
    let upload = tempfile::Builder::new()
        .prefix("voxtype-api-")
        .tempfile()
        .map_err(|e| {
            ApiError::server(
                hyper::StatusCode::INTERNAL_SERVER_ERROR,
                "decode_failed",
                format!("Could not stage the upload for decoding: {}", e),
            )
        })?;
    tokio::fs::write(upload.path(), file)
        .await
        .map_err(|_| decode_failed())?;

    // One second past the limit is enough to know the audio is too long,
    // without decoding an hour of it.
    let limit = (max_secs + 1).to_string();
    let mut command = tokio::process::Command::new(ffmpeg);
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(upload.path())
        .args([
            "-t", &limit, "-vn", "-f", "s16le", "-ac", "1", "-ar", "16000", "pipe:1",
        ])
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = match tokio::time::timeout(FFMPEG_TIMEOUT, command.output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => {
            tracing::warn!("Could not run ffmpeg for an API upload: {}", e);
            return Err(decode_failed());
        }
        Err(_) => {
            tracing::warn!(
                "ffmpeg took over {}s decoding an API upload",
                FFMPEG_TIMEOUT.as_secs()
            );
            return Err(decode_failed());
        }
    };
    if !output.status.success() {
        tracing::debug!(
            "ffmpeg could not decode an API upload: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        return Err(ApiError::invalid(
            Some("file"),
            "invalid_file_format",
            format!(
                "Could not decode the audio file. Supported formats: {}.",
                FFMPEG_FORMATS
            ),
        ));
    }
    Ok(output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| i16::from_le_bytes(b) as f32 / 32768.0)
        .collect())
}

fn too_long(secs: f32, max_secs: u32) -> ApiError {
    ApiError::invalid(
        Some("file"),
        "audio_too_long",
        format!(
            "The audio is longer than this server accepts ({} s). Raise [api] max_audio_secs to allow \
             it{}.",
            max_secs,
            if secs > max_secs as f32 + 0.5 {
                format!("; this file is {:.0} s", secs)
            } else {
                String::new()
            }
        ),
    )
}

fn decode_failed() -> ApiError {
    ApiError::server(
        hyper::StatusCode::INTERNAL_SERVER_ERROR,
        "decode_failed",
        "The server could not decode the audio file.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: u16, samples: &[i16]) -> Bytes {
        let mut cursor = Cursor::new(Vec::new());
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
        for s in samples {
            writer.write_sample(*s).unwrap();
        }
        writer.finalize().unwrap();
        Bytes::from(cursor.into_inner())
    }

    #[tokio::test]
    async fn wav_is_mixed_to_mono_and_resampled() {
        // One second of 48 kHz stereo, left at half scale, right silent.
        let frames: Vec<i16> = (0..48_000).flat_map(|_| [16_384, 0]).collect();
        let samples = decode(wav(48_000, 2, &frames), 60, None).await.unwrap();
        assert!(
            (samples.len() as i64 - 16_000).abs() < 400,
            "{}",
            samples.len()
        );
        let mid = samples[8_000];
        assert!((mid - 0.25).abs() < 0.02, "{mid}");
    }

    #[tokio::test]
    async fn wav_over_the_limit_is_refused_before_decoding() {
        let err = decode(wav(16_000, 1, &vec![0; 16_000 * 3]), 2, None)
            .await
            .unwrap_err();
        assert_eq!(err.code, "audio_too_long");
    }

    #[tokio::test]
    async fn short_audio_is_refused() {
        let err = decode(wav(16_000, 1, &[0; 100]), 60, None)
            .await
            .unwrap_err();
        assert_eq!(err.code, "audio_too_short");
    }

    #[tokio::test]
    async fn non_wav_without_ffmpeg_says_to_install_it() {
        let err = decode(Bytes::from_static(b"ID3\x04\0\0\0\0\0\0junk"), 60, None)
            .await
            .unwrap_err();
        assert_eq!(err.code, "unsupported_file_format");
        assert!(err.message.contains("ffmpeg"));
    }

    #[tokio::test]
    async fn ffmpeg_failure_is_a_format_error() {
        let Ok(ffmpeg) = which::which("ffmpeg") else {
            eprintln!("ffmpeg not installed, skipping");
            return;
        };
        let err = decode(Bytes::from_static(b"not audio at all"), 60, Some(ffmpeg))
            .await
            .unwrap_err();
        assert_eq!(err.code, "invalid_file_format");
    }

    #[tokio::test]
    async fn ffmpeg_decodes_flac() {
        let Ok(ffmpeg) = which::which("ffmpeg") else {
            eprintln!("ffmpeg not installed, skipping");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("in.wav");
        std::fs::write(&src, wav(16_000, 1, &vec![1000; 16_000])).unwrap();
        let flac = dir.path().join("out.flac");
        let ok = std::process::Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(&src)
            .arg(&flac)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let bytes = Bytes::from(std::fs::read(&flac).unwrap());
        let samples = decode(bytes, 60, Some(ffmpeg)).await.unwrap();
        assert!(
            (samples.len() as i64 - 16_000).abs() < 10,
            "{}",
            samples.len()
        );
    }
}
