//! What the native OSD learns from the voxtype daemon, and the rules that
//! decide what it shows.
//!
//! The daemon publishes its state in files under its runtime directory
//! (`$XDG_RUNTIME_DIR/voxtype`): `state` (one word), `recording.json` (the
//! session in flight: start, limit, engine, model), `outcome.json` (how the
//! last session ended) and the `osd_suppressed` marker of a `--no-osd`
//! recording. They are watched with inotify, so nothing is polled. Audio
//! levels come from `audio.sock` in 16-byte frames at 100 Hz; the socket is
//! only open while the OSD is on screen, and is read when a frame is drawn,
//! so audio adds no wake-ups of its own.
//!
//! [`Ui`] holds the visibility and result-card rules of
//! quickshell/OsdSurface.qml (`shown`, `onDaemonStateChanged`,
//! `_showOutcome`, the model chip) so both frontends behave the same.

use std::ffi::CString;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use voxtype::audio::levels::{AudioFrame, FRAME_BYTES};
use voxtype::osd::session::now_unix_ms;

use crate::levels::Levels;

const SESSION_FILE: &str = "recording.json";
const OUTCOME_FILE: &str = "outcome.json";
const SUPPRESSED_FILE: &str = "osd_suppressed";

/// How long the engine and model show when a session starts.
pub const CHIP_SECS: f32 = 1.8;
/// An outcome older than this when it is read is history, not news.
const OUTCOME_FRESH_MS: u64 = 3000;

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub started_at_ms: u64,
    pub max_secs: u64,
    pub engine: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub kind: String,
    pub at_ms: u64,
    pub session_started_at_ms: u64,
    /// `None` from daemons that predate the field: never replayed.
    pub suppressed: Option<bool>,
    pub chars: u64,
    pub limit: bool,
}

fn parse_session(text: &str) -> Option<Session> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    Some(Session {
        started_at_ms: v.get("started_at_ms")?.as_u64()?,
        max_secs: v
            .get("max_duration_secs")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        engine: v
            .get("engine")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        model: v
            .get("model")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
    })
}

fn parse_outcome(text: &str) -> Option<Outcome> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    Some(Outcome {
        kind: v.get("outcome")?.as_str()?.to_string(),
        at_ms: v.get("at_ms")?.as_u64()?,
        session_started_at_ms: v
            .get("session_started_at_ms")
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        suppressed: v.get("suppressed").and_then(|x| x.as_bool()),
        chars: v.get("chars").and_then(|x| x.as_u64()).unwrap_or(0),
        limit: v
            .get("limit_reached")
            .and_then(|x| x.as_bool())
            .unwrap_or(false),
    })
}

/// A snapshot of the daemon's runtime files.
pub struct Snapshot {
    pub state: String,
    pub suppressed: bool,
    pub session: Option<Session>,
    pub outcome: Option<Outcome>,
}

/// The daemon's runtime directory and audio socket.
pub struct Daemon {
    dir: PathBuf,
    state_file: PathBuf,
    socket: PathBuf,
    inotify: OwnedFd,
    /// Watching the directory itself (else its parent, until it appears).
    watching_dir: bool,
    audio: Option<UnixStream>,
    audio_buf: Vec<u8>,
    audio_tried: Option<Instant>,
}

impl Daemon {
    /// `dir` holds the runtime files; `state_file` and `socket` may be
    /// elsewhere (a preview points them at a private directory).
    pub fn open(dir: PathBuf, state_file: PathBuf, socket: PathBuf) -> std::io::Result<Daemon> {
        // SAFETY: inotify_init1 has no preconditions; the fd is owned below.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `fd` is a fresh descriptor nothing else owns.
        let inotify = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut d = Daemon {
            dir,
            state_file,
            socket,
            inotify,
            watching_dir: false,
            audio: None,
            audio_buf: Vec::new(),
            audio_tried: None,
        };
        d.watch();
        if let Some(parent) = d.state_file.parent().filter(|p| *p != d.dir) {
            add_watch(d.inotify.as_raw_fd(), parent);
        }
        Ok(d)
    }

    pub fn fd(&self) -> i32 {
        self.inotify.as_raw_fd()
    }

    fn watch(&mut self) {
        self.watching_dir = add_watch(self.inotify.as_raw_fd(), &self.dir);
        if !self.watching_dir {
            if let Some(parent) = self.dir.parent() {
                add_watch(self.inotify.as_raw_fd(), parent);
            }
        }
    }

    /// Empty the inotify queue; true if something the OSD reads changed.
    pub fn drain(&mut self) -> bool {
        let mut buf = [0u8; 4096];
        let mut relevant = false;
        let mut rewatch = false;
        let dir_name = self
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        let state_name = self
            .state_file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        loop {
            // SAFETY: reads into a local buffer of the given length.
            let n = unsafe { libc::read(self.fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
            let mut at = 0usize;
            while at + 16 <= n as usize {
                let mask = u32::from_ne_bytes([buf[at + 4], buf[at + 5], buf[at + 6], buf[at + 7]]);
                let len =
                    u32::from_ne_bytes([buf[at + 12], buf[at + 13], buf[at + 14], buf[at + 15]])
                        as usize;
                let end = (at + 16 + len).min(n as usize);
                let name = String::from_utf8_lossy(&buf[at + 16..end]);
                let name = name.trim_end_matches('\0');
                if mask & (libc::IN_IGNORED | libc::IN_DELETE_SELF) != 0 {
                    rewatch = true;
                }
                if !self.watching_dir && Some(name) == dir_name.as_deref() {
                    rewatch = true;
                }
                if matches!(name, SESSION_FILE | OUTCOME_FILE | SUPPRESSED_FILE)
                    || Some(name) == state_name.as_deref()
                {
                    relevant = true;
                }
                at += 16 + len;
            }
        }
        if rewatch {
            self.watch();
            relevant = true;
        }
        relevant
    }

    fn read(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            state: self
                .read(&self.state_file)
                .map(|s| s.trim().to_string())
                .unwrap_or_default(),
            suppressed: self.dir.join(SUPPRESSED_FILE).exists(),
            session: self
                .read(&self.dir.join(SESSION_FILE))
                .and_then(|t| parse_session(&t)),
            outcome: self.latest_outcome(),
        }
    }

    pub fn latest_outcome(&self) -> Option<Outcome> {
        self.read(&self.dir.join(OUTCOME_FILE))
            .and_then(|t| parse_outcome(&t))
    }

    pub fn audio_connected(&self) -> bool {
        self.audio.is_some()
    }

    pub fn close_audio(&mut self) {
        self.audio = None;
        self.audio_buf.clear();
        self.audio_tried = None;
    }

    /// Feed every level frame that has arrived. Never blocks; connects
    /// (at most once a second) when not connected.
    pub fn pump(&mut self, levels: &mut Levels) {
        if self.audio.is_none()
            && self
                .audio_tried
                .is_none_or(|t| t.elapsed() > Duration::from_secs(1))
        {
            self.audio_tried = Some(Instant::now());
            if let Ok(s) = UnixStream::connect(&self.socket) {
                if s.set_nonblocking(true).is_ok() {
                    self.audio = Some(s);
                    self.audio_buf.clear();
                }
            }
        }
        let Some(stream) = &mut self.audio else {
            return;
        };
        let mut chunk = [0u8; 4096];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => {
                    self.audio = None;
                    break;
                }
                Ok(n) => self.audio_buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    self.audio = None;
                    break;
                }
            }
        }
        let whole = self.audio_buf.len() / FRAME_BYTES * FRAME_BYTES;
        for bytes in self.audio_buf[..whole].as_chunks::<FRAME_BYTES>().0 {
            let frame = AudioFrame::from_bytes(bytes);
            levels.push(frame.min, frame.max, frame.peak_dbfs);
        }
        self.audio_buf.drain(..whole);
    }
}

fn add_watch(fd: i32, dir: &Path) -> bool {
    let Ok(path) = CString::new(dir.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    let mask = libc::IN_CLOSE_WRITE
        | libc::IN_MOVED_TO
        | libc::IN_CREATE
        | libc::IN_DELETE
        | libc::IN_DELETE_SELF;
    // SAFETY: a valid inotify fd and a NUL-terminated path.
    unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) >= 0 }
}

/// A result being shown.
pub struct Flash {
    pub kind: String,
    pub chars: u64,
    pub limit: bool,
    pub until: Instant,
}

/// OsdSurface.qml's state, fed from [`Snapshot`]s.
pub struct Ui {
    pub state: String,
    /// The state the card shows: the daemon's while shown, the last busy
    /// one while the exit animation plays.
    pub shown_state: String,
    pub suppressed: bool,
    session_suppressed: bool,
    pub session: Option<Session>,
    pub flash: Option<Flash>,
    last_outcome_at: u64,
    /// The newest session start seen, which keys the model chip.
    pub chip_session: u64,
    pub chip_until: Option<Instant>,
}

impl Ui {
    pub fn new() -> Ui {
        Ui {
            state: "idle".into(),
            shown_state: "recording".into(),
            suppressed: false,
            session_suppressed: false,
            session: None,
            flash: None,
            last_outcome_at: 0,
            chip_session: 0,
            chip_until: None,
        }
    }

    /// Treat outcomes up to and including this one as already seen.
    pub fn skip_outcome(&mut self, outcome: Option<&Outcome>) {
        if let Some(o) = outcome {
            self.last_outcome_at = o.at_ms;
        }
    }

    pub fn live(&self) -> bool {
        self.state == "recording" || self.state == "streaming"
    }

    pub fn busy(&self) -> bool {
        self.state != "idle" && !self.state.is_empty()
    }

    pub fn shown(&self) -> bool {
        !self.suppressed && (self.busy() || self.flash.is_some())
    }

    /// `_sessionLive`: a session with a start time, recording or streaming.
    pub fn session_live(&self) -> bool {
        self.live() && self.session.as_ref().is_some_and(|s| s.started_at_ms > 0)
    }

    /// Whether the model chip should be showing now.
    pub fn chip_on(&self, now: Instant) -> bool {
        self.session_live() && self.chip_until.is_some_and(|t| now < t)
    }

    /// "engine · model", or empty when the session names no model.
    pub fn chip_text(&self) -> String {
        match &self.session {
            Some(s) if !s.model.is_empty() => {
                if s.engine.is_empty() {
                    s.model.clone()
                } else {
                    format!("{} · {}", s.engine, s.model)
                }
            }
            _ => String::new(),
        }
    }

    /// Apply a snapshot. Returns true when the levels should be reset.
    pub fn apply(&mut self, snap: Snapshot, now: Instant) -> bool {
        self.suppressed = snap.suppressed;
        // A --no-osd session stays hidden through its result too; the
        // marker is cleared on idle, before the outcome is read.
        if snap.suppressed {
            self.session_suppressed = true;
        }
        if let Some(s) = &snap.session {
            if s.started_at_ms > 0 && s.started_at_ms != self.chip_session {
                self.chip_session = s.started_at_ms;
                self.chip_until = Some(now + Duration::from_secs_f32(CHIP_SECS));
            }
        }
        self.session = snap.session;
        let reset = self.set_state(&snap.state);
        if !self.busy() {
            if let Some(o) = &snap.outcome {
                self.show_outcome(o, now);
            }
        }
        reset
    }

    fn set_state(&mut self, state: &str) -> bool {
        if state == self.state {
            return false;
        }
        self.state = state.to_string();
        if !self.busy() {
            return true;
        }
        if self.live() {
            let was_live = self.shown_state == "recording" || self.shown_state == "streaming";
            if !was_live || self.flash.is_some() {
                // A new session: drop the previous one's result.
                self.flash = None;
            }
            if !self.suppressed {
                self.session_suppressed = false;
            }
        }
        self.shown_state = state.to_string();
        false
    }

    fn show_outcome(&mut self, o: &Outcome, now: Instant) {
        if o.at_ms == 0
            || now_unix_ms().saturating_sub(o.at_ms) > OUTCOME_FRESH_MS
            || o.suppressed != Some(false)
            || o.session_started_at_ms == 0
            || o.at_ms == self.last_outcome_at
            || self.live()
            || o.session_started_at_ms < self.chip_session
        {
            return;
        }
        let shown = [
            "ok",
            "no_speech",
            "no_input",
            "empty",
            "error",
            "output_failed",
            "copied_no_text_field",
            "copied_password_field",
            "copied_window_changed",
        ];
        if !shown.contains(&o.kind.as_str()) || self.session_suppressed {
            return;
        }
        self.last_outcome_at = o.at_ms;
        let secs = if o.kind == "ok" && !o.limit { 1.0 } else { 2.6 };
        self.flash = Some(Flash {
            kind: o.kind.clone(),
            chars: o.chars,
            limit: o.limit,
            until: now + Duration::from_secs_f32(secs),
        });
    }

    /// The result's text (OsdSurface.qml `flashText`).
    pub fn flash_text(f: &Flash) -> String {
        let text = match f.kind.as_str() {
            "ok" if f.chars == 1 => "1 character".to_string(),
            "ok" => format!("{} characters", f.chars),
            "no_speech" => "No speech detected".into(),
            "no_input" => "Microphone silent".into(),
            "empty" => "Nothing transcribed".into(),
            "output_failed" => "Couldn't type the text".into(),
            kind if kind.starts_with("copied_") => "Copied to clipboard".into(),
            _ => "Transcription failed".into(),
        };
        if f.limit {
            format!("Time limit reached · {text}")
        } else {
            text
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(state: &str, session: Option<Session>, outcome: Option<Outcome>) -> Snapshot {
        Snapshot {
            state: state.into(),
            suppressed: false,
            session,
            outcome,
        }
    }

    fn session(start: u64) -> Session {
        Session {
            started_at_ms: start,
            max_secs: 60,
            engine: "whisper".into(),
            model: "base.en".into(),
        }
    }

    fn outcome(start: u64, kind: &str, suppressed: bool) -> Outcome {
        Outcome {
            kind: kind.into(),
            at_ms: now_unix_ms(),
            session_started_at_ms: start,
            suppressed: Some(suppressed),
            chars: 12,
            limit: false,
        }
    }

    #[test]
    fn parses_the_daemon_files() {
        let s = parse_session(
            r#"{"mode":"recording","started_at_ms":5,"max_duration_secs":60,"engine":"whisper","model":"base"}"#,
        )
        .unwrap();
        assert_eq!(
            (s.started_at_ms, s.max_secs, s.model.as_str()),
            (5, 60, "base")
        );
        let o = parse_outcome(
            r#"{"outcome":"no_speech","session_started_at_ms":5,"suppressed":false,"chars":0,"limit_reached":false,"at_ms":9}"#,
        )
        .unwrap();
        assert_eq!((o.kind.as_str(), o.suppressed), ("no_speech", Some(false)));
        assert!(parse_session("{}").is_none());
    }

    #[test]
    fn a_session_shows_its_model_then_its_result() {
        let now = Instant::now();
        let mut ui = Ui::new();
        ui.apply(snap("recording", Some(session(100)), None), now);
        assert!(ui.shown() && ui.chip_on(now));
        assert_eq!(ui.chip_text(), "whisper · base.en");
        assert!(!ui.chip_on(now + Duration::from_secs(2)));
        ui.apply(snap("transcribing", None, None), now);
        assert!(ui.shown() && !ui.chip_on(now));
        ui.apply(snap("idle", None, Some(outcome(100, "ok", false))), now);
        let flash = ui.flash.as_ref().expect("result shows");
        assert_eq!(Ui::flash_text(flash), "12 characters");
        assert!(ui.shown());
    }

    #[test]
    fn a_no_osd_session_stays_hidden_through_its_result() {
        let now = Instant::now();
        let mut ui = Ui::new();
        let mut s = snap("recording", Some(session(100)), None);
        s.suppressed = true;
        ui.apply(s, now);
        assert!(!ui.shown());
        ui.apply(snap("idle", None, Some(outcome(100, "ok", false))), now);
        assert!(ui.flash.is_none() && !ui.shown());
    }

    #[test]
    fn stale_and_suppressed_outcomes_are_not_shown() {
        let now = Instant::now();
        let mut ui = Ui::new();
        let mut old = outcome(100, "ok", false);
        old.at_ms -= 10_000;
        ui.apply(snap("idle", None, Some(old)), now);
        assert!(ui.flash.is_none());
        ui.apply(snap("idle", None, Some(outcome(100, "ok", true))), now);
        assert!(ui.flash.is_none());
    }

    #[test]
    fn copied_outcomes_show_copied_to_clipboard() {
        let now = Instant::now();
        for kind in [
            "copied_no_text_field",
            "copied_password_field",
            "copied_window_changed",
        ] {
            let mut ui = Ui::new();
            ui.apply(snap("recording", Some(session(100)), None), now);
            ui.apply(snap("idle", None, Some(outcome(100, kind, false))), now);
            let flash = ui.flash.as_ref().expect(kind);
            assert_eq!(Ui::flash_text(flash), "Copied to clipboard");
            assert!(ui.shown());
        }
    }
}
