//! Reading the browser extension's events.
//!
//! The native messaging host (`voxtype meeting speaker-host`) appends one
//! JSON object per line to a file in the runtime directory. The daemon
//! notes the file's length when a meeting starts and reads what is added
//! after that, so the browser side works whether or not the daemon is
//! running, and neither talks to the other.
//!
//! The file may not exist (the extension was never installed), may be
//! rotated by the host (renamed to `<name>.1` at 10 MB), or truncated by
//! hand. Each case is handled: a missing file reads as nothing, a rotation
//! finishes the old file before starting the new one, and a truncation
//! starts over from the top.

use super::mapping::{Clock, SpeakerEvent};
use serde::Deserialize;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Meeting clients whose events name speakers. Anything else in the file
/// (a future client, a probe) is skipped.
pub const SOURCES: &[&str] = &["zoom-web", "google-meet"];

/// Event kinds that carry the indicator's state.
const STATE_KINDS: &[&str] = &["speaker", "heartbeat", "bye"];

/// Lines longer than this are not events; a probe can be large, but it is
/// skipped anyway.
const MAX_LINE: usize = 1024 * 1024;

/// One line of the event file, as far as the daemon reads it.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Record {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    /// When the page changed, epoch ms
    #[serde(default)]
    pub t: Option<f64>,
    /// When the host wrote the line, epoch ms
    #[serde(default)]
    pub rt: Option<f64>,
    #[serde(default)]
    pub active: Option<Vec<String>>,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default, rename = "self")]
    pub self_name: Option<String>,
    #[serde(default)]
    pub tab: Option<serde_json::Value>,
    #[serde(default)]
    pub frame: Option<serde_json::Value>,
    /// A screen share is on screen
    #[serde(default)]
    pub share: Option<bool>,
    /// The user pinned or spotlit a tile
    #[serde(default)]
    pub pinned: Option<bool>,
    /// The extension thinks the selector that decided `active` misfired
    #[serde(default)]
    pub suspect: Option<bool>,
}

impl Record {
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.is_empty() || line.len() > MAX_LINE {
            return None;
        }
        serde_json::from_str(line).ok()
    }

    fn kind(&self) -> &str {
        self.kind.as_deref().unwrap_or("speaker")
    }

    /// Whether this record says what the indicator shows.
    pub fn is_state(&self) -> bool {
        STATE_KINDS.contains(&self.kind())
            && self.source.as_deref().is_some_and(|s| SOURCES.contains(&s))
    }

    fn lit(&self) -> bool {
        self.active.as_ref().is_some_and(|a| !a.is_empty())
    }

    fn stream(&self) -> (Option<String>, String, String) {
        let id =
            |v: &Option<serde_json::Value>| v.as_ref().map(|v| v.to_string()).unwrap_or_default();
        (self.source.clone(), id(&self.tab), id(&self.frame))
    }

    /// When the record was made, epoch ms: the page's time when it has one.
    pub fn when(&self) -> Option<f64> {
        self.t.or(self.rt)
    }
}

/// The records of the stream that is the meeting: several tabs or frames
/// may report, and the one with the most lit events wins (ties go to the
/// first heard). Probes and diagnostics are skipped.
pub fn meeting_stream(records: &[Record]) -> Vec<&Record> {
    let mut order: Vec<(Option<String>, String, String)> = Vec::new();
    let mut streams: std::collections::HashMap<(Option<String>, String, String), Vec<&Record>> =
        Default::default();
    for rec in records.iter().filter(|r| r.is_state()) {
        let key = rec.stream();
        if !streams.contains_key(&key) {
            order.push(key.clone());
        }
        streams.entry(key).or_default().push(rec);
    }
    let mut best: Option<&Vec<&Record>> = None;
    let mut best_lit = 0;
    for key in &order {
        let recs = &streams[key];
        let lit = recs.iter().filter(|r| r.lit()).count();
        if best.is_none() || lit > best_lit {
            best = Some(recs);
            best_lit = lit;
        }
    }
    best.cloned().unwrap_or_default()
}

/// The meeting stream's records as indicator events on the meeting clock,
/// sorted by time. Records before the meeting's first anchor are dropped.
pub fn load_events(records: &[Record], clock: &Clock) -> Vec<SpeakerEvent> {
    let mut out: Vec<SpeakerEvent> = meeting_stream(records)
        .into_iter()
        .filter_map(|rec| {
            let t = clock.to_meeting_ms(rec.t?)?;
            // A state the extension itself doubts lights nobody.
            let doubted = rec.suspect == Some(true);
            let mut active: Vec<String> = rec
                .active
                .clone()
                .filter(|_| !doubted)
                .unwrap_or_default()
                .into_iter()
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty())
                .collect();
            active.sort();
            active.dedup();
            Some(SpeakerEvent {
                t_ms: t,
                active,
                confidence: rec.confidence.unwrap_or(1.0),
                self_name: rec
                    .self_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .map(String::from),
                heartbeat: rec.kind() == "heartbeat",
                held: rec.share == Some(true) || rec.pinned == Some(true),
            })
        })
        .collect();
    out.sort_by_key(|e| e.t_ms);
    out
}

/// Where the host writes events unless configured otherwise:
/// `$XDG_RUNTIME_DIR/voxtype/meeting-speakers.ndjson`.
pub fn default_path() -> PathBuf {
    crate::config::Config::runtime_dir().join("meeting-speakers.ndjson")
}

/// The host's previous file, after it rotated.
pub fn rotated_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".1");
    PathBuf::from(name)
}

/// Follows the event file from where it stood when the meeting started.
#[derive(Debug)]
pub struct Feed {
    path: PathBuf,
    /// Bytes of the current file already read
    offset: u64,
    /// The current file's inode, to notice a rotation
    inode: Option<u64>,
    /// A line the host has not finished writing
    partial: Vec<u8>,
}

impl Feed {
    /// Start following `path` from its current end, so events from before
    /// the meeting are never read.
    pub fn from_end(path: PathBuf) -> Self {
        let (offset, inode) = match std::fs::metadata(&path) {
            Ok(m) => (m.len(), Some(m.ino())),
            Err(_) => (0, None),
        };
        Self {
            path,
            offset,
            inode,
            partial: Vec::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The complete lines added since the last call.
    pub fn read_new(&mut self) -> Vec<String> {
        let mut bytes = Vec::new();
        match std::fs::metadata(&self.path) {
            Ok(meta) => {
                let rotated = self.inode.is_some_and(|ino| ino != meta.ino());
                if rotated {
                    // Finish the old file, which the host renamed, then
                    // read the new one from the top.
                    let old = rotated_path(&self.path);
                    if std::fs::metadata(&old).is_ok_and(|m| Some(m.ino()) == self.inode) {
                        read_from(&old, self.offset, &mut bytes);
                    }
                    self.partial_line_lost(&bytes);
                    self.offset = 0;
                } else if meta.len() < self.offset {
                    tracing::info!(
                        "Speaker events file {} was truncated; reading it from the top",
                        self.path.display()
                    );
                    self.partial.clear();
                    self.offset = 0;
                }
                self.inode = Some(meta.ino());
                self.offset += read_from(&self.path, self.offset, &mut bytes);
            }
            Err(_) => {
                // No file yet: whatever appears later is read from its start.
                self.inode = None;
                self.offset = 0;
            }
        }
        self.split(bytes)
    }

    /// After a rotation the old file's unfinished line can't be finished.
    fn partial_line_lost(&mut self, old_tail: &[u8]) {
        if !old_tail.ends_with(b"\n") && !old_tail.is_empty() {
            self.partial.extend_from_slice(old_tail);
            self.partial.push(b'\n');
        }
    }

    fn split(&mut self, bytes: Vec<u8>) -> Vec<String> {
        let mut data = std::mem::take(&mut self.partial);
        data.extend(bytes);
        let complete = match data.iter().rposition(|&b| b == b'\n') {
            Some(i) => i + 1,
            None => {
                if data.len() <= MAX_LINE {
                    self.partial = data;
                }
                return Vec::new();
            }
        };
        let rest = data.split_off(complete);
        if rest.len() <= MAX_LINE {
            self.partial = rest;
        }
        data.split(|&b| b == b'\n')
            .filter(|l| !l.is_empty())
            .map(|l| String::from_utf8_lossy(l).into_owned())
            .collect()
    }
}

/// Append what `path` holds past `offset` to `out`; returns the bytes read.
fn read_from(path: &Path, offset: u64, out: &mut Vec<u8>) -> u64 {
    let Ok(mut file) = std::fs::File::open(path) else {
        return 0;
    };
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return 0;
    }
    let before = out.len();
    if let Err(e) = file.read_to_end(out) {
        tracing::debug!("Cannot read speaker events from {}: {}", path.display(), e);
        out.truncate(before);
        return 0;
    }
    (out.len() - before) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn append(path: &Path, text: &str) {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        f.write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn load_events_picks_the_meeting_stream() {
        let c = Clock::new(&[(1000.0, 0)]);
        let lines = [
            r#"{"kind":"hello","source":"zoom-web","t":1000}"#,
            r#"{"kind":"speaker","source":"zoom-web","t":2000,"tab":1,"frame":0,"active":[],"roster":[]}"#,
            r#"{"kind":"speaker","source":"zoom-web","t":3000,"tab":1,"frame":5,"active":["Ana"],"roster":["Ana"],"confidence":0.8,"self":"Pete"}"#,
            r#"{"kind":"probe","source":"zoom-web","t":3500,"tab":1,"frame":5}"#,
            r#"{"kind":"heartbeat","source":"zoom-web","t":4000,"tab":1,"frame":5,"active":["Ana"]}"#,
            "not json",
            r#"{"kind":"speaker","source":"zoom-web","t":500,"tab":1,"frame":5,"active":["Early"]}"#,
        ];
        let records: Vec<Record> = lines.iter().filter_map(|l| Record::parse(l)).collect();
        let evs = load_events(&records, &c);
        let got: Vec<(i64, Vec<String>)> = evs.iter().map(|e| (e.t_ms, e.active.clone())).collect();
        assert_eq!(
            got,
            vec![
                (2000, vec!["Ana".to_string()]),
                (3000, vec!["Ana".to_string()])
            ]
        );
        assert_eq!(evs[0].self_name.as_deref(), Some("Pete"));
        assert!((evs[0].confidence - 0.8).abs() < 1e-9);
        assert!(evs[1].heartbeat);
    }

    #[test]
    fn google_meet_counts_and_unknown_sources_do_not() {
        let c = Clock::new(&[(0.0, 0)]);
        let records: Vec<Record> = [
            r#"{"kind":"speaker","source":"google-meet","t":10,"active":["Ana"]}"#,
            r#"{"kind":"speaker","source":"teams-web","t":20,"active":["Ben"],"tab":9}"#,
            r#"{"source":"google-meet","t":30,"active":["Ana"]}"#,
        ]
        .iter()
        .filter_map(|l| Record::parse(l))
        .collect();
        let evs = load_events(&records, &c);
        assert_eq!(evs.len(), 2);
        assert!(evs.iter().all(|e| e.active == vec!["Ana".to_string()]));
    }

    #[test]
    fn doubted_shared_and_pinned_states_are_marked() {
        let c = Clock::new(&[(0.0, 0)]);
        let records: Vec<Record> = [
            r#"{"kind":"speaker","source":"zoom-web","t":10,"active":["Ana"],"share":true,"matched":["class:.x"]}"#,
            r#"{"kind":"speaker","source":"zoom-web","t":20,"active":["Ben"],"pinned":true}"#,
            r#"{"kind":"speaker","source":"zoom-web","t":30,"active":["Cleo"],"suspect":true}"#,
            r#"{"kind":"heartbeat","source":"zoom-web","t":40,"active":["Ana"],"stats":{"selectors":{},"suspect":0}}"#,
        ]
        .iter()
        .filter_map(|l| Record::parse(l))
        .collect();
        let evs = load_events(&records, &c);
        let got: Vec<(Vec<String>, bool)> =
            evs.iter().map(|e| (e.active.clone(), e.held)).collect();
        assert_eq!(
            got,
            vec![
                (vec!["Ana".to_string()], true),
                (vec!["Ben".to_string()], true),
                (vec![], false),
                (vec!["Ana".to_string()], false),
            ]
        );
    }

    #[test]
    fn a_bye_clears_the_indicator() {
        let c = Clock::new(&[(0.0, 0)]);
        let records: Vec<Record> = [
            r#"{"kind":"speaker","source":"zoom-web","t":10,"active":["Ana"]}"#,
            r#"{"kind":"bye","source":"zoom-web","t":20}"#,
        ]
        .iter()
        .filter_map(|l| Record::parse(l))
        .collect();
        let evs = load_events(&records, &c);
        assert_eq!(evs[1].active, Vec::<String>::new());
    }

    #[test]
    fn the_feed_reads_only_what_was_added_after_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.ndjson");
        append(&path, "{\"before\":1}\n");
        let mut feed = Feed::from_end(path.clone());
        assert!(feed.read_new().is_empty());
        append(&path, "{\"a\":1}\n{\"b\":");
        assert_eq!(feed.read_new(), vec!["{\"a\":1}"]);
        // The rest of a half-written line arrives later.
        append(&path, "2}\n");
        assert_eq!(feed.read_new(), vec!["{\"b\":2}"]);
        assert!(feed.read_new().is_empty());
    }

    #[test]
    fn the_feed_tolerates_a_missing_file_that_appears_later() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("events.ndjson");
        let mut feed = Feed::from_end(path.clone());
        assert!(feed.read_new().is_empty());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        append(&path, "{\"a\":1}\n");
        assert_eq!(feed.read_new(), vec!["{\"a\":1}"]);
    }

    #[test]
    fn the_feed_starts_over_after_a_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.ndjson");
        append(&path, "{\"old\":1}\n{\"old\":2}\n");
        let mut feed = Feed::from_end(path.clone());
        std::fs::write(&path, "{\"new\":1}\n").unwrap();
        assert_eq!(feed.read_new(), vec!["{\"new\":1}"]);
    }

    #[test]
    fn the_feed_finishes_a_rotated_file_before_the_new_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.ndjson");
        append(&path, "{\"old\":1}\n");
        let mut feed = Feed::from_end(path.clone());
        append(&path, "{\"late\":1}\n");
        std::fs::rename(&path, rotated_path(&path)).unwrap();
        append(&path, "{\"new\":1}\n");
        assert_eq!(feed.read_new(), vec!["{\"late\":1}", "{\"new\":1}"]);
        append(&path, "{\"new\":2}\n");
        assert_eq!(feed.read_new(), vec!["{\"new\":2}"]);
    }
}
