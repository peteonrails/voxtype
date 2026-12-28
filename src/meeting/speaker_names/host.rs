//! The native messaging host for the voxtype browser extension.
//!
//! Chromium starts the host when the extension connects and talks to it
//! over stdin and stdout: each message is a 32-bit length in native byte
//! order followed by that many bytes of UTF-8 JSON. The host appends every
//! message it receives as one line of NDJSON, adding `rt`, its own receive
//! time in epoch milliseconds, so lag between the page and the host can be
//! measured. Stdout carries the protocol and nothing else; diagnostics go
//! to stderr, which Chromium shows in its own log.
//!
//! The host never talks to the daemon, and the daemon never talks to the
//! browser: the daemon reads the file (see [`super::feed`]).

use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// The name the extension connects to (`chrome.runtime.connectNative`),
/// and the host manifest's file name without `.json`.
pub const HOST_NAME: &str = "io.voxtype.meeting_speaker";

/// Chromium allows 1 MiB from the host and 64 MiB to it; nothing the
/// extension sends comes near this.
const MAX_MESSAGE: u32 = 8 * 1024 * 1024;

/// The file is renamed to `<name>.1` when it grows past this, so a browser
/// left open for weeks never fills the runtime directory.
const ROTATE_AT: u64 = 10 * 1024 * 1024;

#[derive(Debug)]
enum Frame {
    Message(serde_json::Value),
    /// A message that was not JSON; the stream is still in step
    Bad(String),
    /// The stream can't be trusted past this point
    Broken(String),
    End,
}

fn read_frame(input: &mut impl Read) -> Frame {
    let mut header = [0u8; 4];
    if read_full(input, &mut header).is_err() {
        return Frame::End;
    }
    let length = u32::from_ne_bytes(header);
    if length > MAX_MESSAGE {
        return Frame::Broken(format!("message of {length} bytes is too large"));
    }
    let mut body = vec![0u8; length as usize];
    if read_full(input, &mut body).is_err() {
        return Frame::End;
    }
    match serde_json::from_slice(&body) {
        Ok(value) => Frame::Message(value),
        Err(e) => Frame::Bad(e.to_string()),
    }
}

fn read_full(input: &mut impl Read, buf: &mut [u8]) -> io::Result<()> {
    input.read_exact(buf)
}

/// Send one message to the extension.
pub fn write_message(output: &mut impl Write, value: &serde_json::Value) -> io::Result<()> {
    let body = serde_json::to_vec(value)?;
    output.write_all(&(body.len() as u32).to_ne_bytes())?;
    output.write_all(&body)?;
    output.flush()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Appends lines to the event file, rotating it when it grows too large.
struct Log {
    path: PathBuf,
    file: std::fs::File,
}

impl Log {
    fn open(path: &Path) -> io::Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            // Participants' names: the directory is the user's alone when
            // the host makes it.
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        let file = Self::open_file(path)?;
        let mut log = Self {
            path: path.to_path_buf(),
            file,
        };
        log.rotate_if_large()?;
        Ok(log)
    }

    fn open_file(path: &Path) -> io::Result<std::fs::File> {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)
    }

    fn rotate_if_large(&mut self) -> io::Result<()> {
        if self.file.metadata()?.len() >= ROTATE_AT {
            std::fs::rename(&self.path, super::feed::rotated_path(&self.path))?;
            self.file = Self::open_file(&self.path)?;
        }
        Ok(())
    }

    fn append(&mut self, value: &serde_json::Value) -> io::Result<()> {
        self.rotate_if_large()?;
        let mut line = serde_json::to_vec(value)?;
        line.push(b'\n');
        // One write per line: lines from two hosts (two browsers) never
        // interleave in an O_APPEND file.
        self.file.write_all(&line)
    }
}

/// Run the host until the extension disconnects. `origin` is the calling
/// extension's origin, `chrome-extension://<id>/`, as Chromium passes it.
pub fn run(
    origin: Option<&str>,
    mut input: impl Read,
    mut output: impl Write,
    mut errors: impl Write,
    path: &Path,
) -> io::Result<()> {
    let mut log = Log::open(path)?;
    log.append(&serde_json::json!({
        "kind": "host-start",
        "rt": now_ms(),
        "origin": origin,
    }))?;
    write_message(&mut output, &serde_json::json!({ "ready": true }))?;
    loop {
        match read_frame(&mut input) {
            Frame::Message(serde_json::Value::Object(mut msg)) => {
                msg.insert("rt".into(), now_ms().into());
                if let Err(e) = log.append(&serde_json::Value::Object(msg)) {
                    let _ = writeln!(
                        errors,
                        "voxtype meeting speaker-host: cannot write {}: {e}",
                        path.display()
                    );
                }
            }
            Frame::Message(_) => {}
            Frame::Bad(e) => {
                let _ = writeln!(
                    errors,
                    "voxtype meeting speaker-host: dropping a bad message: {e}"
                );
            }
            Frame::Broken(e) => {
                let _ = writeln!(errors, "voxtype meeting speaker-host: {e}; closing");
                break;
            }
            Frame::End => break,
        }
    }
    log.append(&serde_json::json!({ "kind": "host-exit", "rt": now_ms() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn frame(body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32).to_ne_bytes().to_vec();
        out.extend_from_slice(body);
        out
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("sub").join("events.ndjson");
        let mut input = Vec::new();
        input.extend(frame(
            r#"{"kind":"speaker","t":1,"active":["Zo\u00eb"]}"#.as_bytes(),
        ));
        input.extend(frame(b"{not json"));
        input.extend(frame(b"[1,2]"));
        input.extend(frame(br#"{"kind":"heartbeat","t":2}"#));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(
            Some("chrome-extension://x/"),
            input.as_slice(),
            &mut out,
            &mut err,
            &log,
        )
        .unwrap();

        let n = u32::from_ne_bytes(out[..4].try_into().unwrap()) as usize;
        let ready: serde_json::Value = serde_json::from_slice(&out[4..4 + n]).unwrap();
        assert_eq!(ready, serde_json::json!({"ready": true}));
        assert_eq!(out.len(), 4 + n, "stdout carries the protocol only");

        let lines: Vec<serde_json::Value> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let kinds: Vec<&str> = lines.iter().map(|l| l["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["host-start", "speaker", "heartbeat", "host-exit"]);
        assert_eq!(lines[1]["active"][0], "Zoë");
        assert!(lines[1]["rt"].is_i64());
        assert_eq!(lines[0]["origin"], "chrome-extension://x/");
        assert!(std::fs::read_to_string(&log).unwrap().contains("Zoë"));
        assert_eq!(mode(&log), 0o600);
        assert_eq!(mode(log.parent().unwrap()), 0o700);
        assert!(String::from_utf8(err).unwrap().contains("bad message"));
    }

    #[test]
    fn oversized_frame_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("events.ndjson");
        let input = (64u32 * 1024 * 1024).to_ne_bytes();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(None, input.as_slice(), &mut out, &mut err, &log).unwrap();
        assert!(String::from_utf8(err).unwrap().contains("too large"));
        let kinds: Vec<String> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|l| {
                serde_json::from_str::<serde_json::Value>(l).unwrap()["kind"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        assert_eq!(kinds, ["host-start", "host-exit"]);
    }

    #[test]
    fn a_truncated_message_ends_the_session_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("events.ndjson");
        let mut input = frame(br#"{"kind":"speaker"}"#);
        input.extend_from_slice(&100u32.to_ne_bytes());
        input.extend_from_slice(b"{\"kind\"");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(None, input.as_slice(), &mut out, &mut err, &log).unwrap();
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(text.lines().count(), 3);
    }

    #[test]
    fn a_large_file_is_rotated() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("events.ndjson");
        std::fs::write(&log, vec![b'x'; ROTATE_AT as usize]).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(None, &[][..], &mut out, &mut err, &log).unwrap();
        assert_eq!(
            std::fs::metadata(super::super::feed::rotated_path(&log))
                .unwrap()
                .len(),
            ROTATE_AT
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 2);
    }
}
