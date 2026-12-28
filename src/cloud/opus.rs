//! Ogg-Opus encoding for uploads, through an ffmpeg subprocess.
//!
//! Opus at 24 kb/s is about a tenth the size of 16 kHz PCM WAV, which cuts
//! upload time on slow links and keeps a long dictation under the service's
//! body limit. The service accepts a single-stream Ogg-Opus file with
//! CRC-checked pages, an OpusHead and OpusTags page and an EOS page, and it
//! derives the duration from the packets itself; ffmpeg's ogg muxer writes
//! exactly that. ffmpeg is a runtime dependency only when it is there:
//! without it, uploads fall back to WAV.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// The arguments after `ffmpeg`: 16 kHz mono s16le on stdin, Ogg-Opus on
/// stdout, no metadata or encoder tag.
pub const FFMPEG_ARGS: &[&str] = &[
    "-hide_banner",
    "-loglevel",
    "error",
    "-f",
    "s16le",
    "-ar",
    "16000",
    "-ac",
    "1",
    "-i",
    "pipe:0",
    "-map_metadata",
    "-1",
    "-fflags",
    "+bitexact",
    "-c:a",
    "libopus",
    "-b:a",
    "24k",
    "-application",
    "voip",
    "-f",
    "ogg",
    "pipe:1",
];

/// Longest an encode may take before ffmpeg is killed and WAV is sent.
const ENCODE_TIMEOUT: Duration = Duration::from_secs(30);

/// ffmpeg on PATH, if any.
pub fn find_ffmpeg() -> Option<PathBuf> {
    which::which("ffmpeg").ok()
}

/// Encode 16 kHz mono f32 samples as Ogg-Opus with `ffmpeg`.
pub fn encode(ffmpeg: &Path, samples: &[f32]) -> Result<Vec<u8>, String> {
    let pcm: Vec<u8> = samples
        .iter()
        .flat_map(|&s| ((s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16).to_le_bytes())
        .collect();
    let mut child = Command::new(ffmpeg)
        .args(FFMPEG_ARGS)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run {}: {e}", ffmpeg.display()))?;
    let mut stdin = child.stdin.take().ok_or("ffmpeg has no stdin")?;
    let mut stdout = child.stdout.take().ok_or("ffmpeg has no stdout")?;
    let mut stderr = child.stderr.take().ok_or("ffmpeg has no stderr")?;
    let writer = std::thread::spawn(move || {
        let result = stdin.write_all(&pcm);
        drop(stdin);
        result
    });
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        stdout.read_to_end(&mut out).map(|_| out)
    });
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        text
    });

    // Wait on a thread so a hung ffmpeg can be killed.
    let (done_tx, done_rx) = mpsc::channel();
    let pid = child.id();
    let waiter = std::thread::spawn(move || {
        let status = child.wait();
        let _ = done_tx.send(());
        status
    });
    if done_rx.recv_timeout(ENCODE_TIMEOUT).is_err() {
        // SAFETY: kill on a pid we spawned and have not reaped yet.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGKILL);
        }
    }
    let status = waiter
        .join()
        .map_err(|_| "ffmpeg waiter panicked".to_string())?
        .map_err(|e| format!("ffmpeg did not finish: {e}"))?;
    let write = writer
        .join()
        .map_err(|_| "ffmpeg writer panicked".to_string())?;
    let output = reader
        .join()
        .map_err(|_| "ffmpeg reader panicked".to_string())?
        .map_err(|e| format!("reading ffmpeg output: {e}"))?;
    let stderr = errors.join().unwrap_or_default();
    if !status.success() {
        return Err(format!(
            "ffmpeg exited with {status}: {}",
            stderr.lines().last().unwrap_or("no message")
        ));
    }
    write.map_err(|e| format!("writing audio to ffmpeg: {e}"))?;
    if !is_ogg(&output) {
        return Err("ffmpeg wrote no Ogg stream".into());
    }
    Ok(output)
}

/// Whether `bytes` starts like an Ogg stream, the way the service sniffs it.
pub fn is_ogg(bytes: &[u8]) -> bool {
    bytes.starts_with(b"OggS")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f32) -> Vec<f32> {
        (0..(16_000.0 * seconds) as usize)
            .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 16_000.0).sin() * 0.3)
            .collect()
    }

    #[test]
    fn encodes_a_single_ogg_opus_stream_much_smaller_than_wav() {
        let Some(ffmpeg) = find_ffmpeg() else {
            eprintln!("ffmpeg not on PATH; skipping");
            return;
        };
        let samples = tone(2.0);
        let ogg = encode(&ffmpeg, &samples).unwrap();
        assert!(is_ogg(&ogg));
        assert!(
            ogg.windows(8).any(|w| w == b"OpusHead"),
            "an OpusHead header"
        );
        assert!(
            ogg.windows(8).any(|w| w == b"OpusTags"),
            "an OpusTags header"
        );
        assert!(
            !ogg.windows(6).any(|w| w == b"Lavf6" || w == b"Lavc6"),
            "no encoder tag"
        );
        assert!(ogg.len() * 5 < samples.len() * 2, "{} bytes", ogg.len());
        // When asked, keep a copy for the server's parser test.
        if let Ok(out) = std::env::var("VOXTYPE_WRITE_OPUS_FIXTURE") {
            std::fs::write(out, &ogg).unwrap();
        }
    }

    #[test]
    fn a_missing_encoder_is_an_error_not_a_panic() {
        let err = encode(Path::new("/nonexistent/ffmpeg"), &tone(0.1)).unwrap_err();
        assert!(err.contains("cannot run"), "{err}");
    }
}
