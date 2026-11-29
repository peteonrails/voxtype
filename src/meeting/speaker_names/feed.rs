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
    /// Zoom's numeric meeting ID or Meet's code, from the page's URL
    #[serde(default)]
    pub meeting: Option<serde_json::Value>,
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
    /// Under a share or pin: the layer that decided `active` still tracks
    /// the voice there (a speaking icon or class, not a frame that holds one
    /// person), so the time is not held
    #[serde(default)]
    pub follows: Option<bool>,
    /// Everyone the page shows in the call: participant list and tiles
    #[serde(default)]
    pub roster: Option<Vec<String>>,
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

    /// The page that sent the record: one frame of one tab.
    fn page(&self) -> Page {
        (self.source.clone(), id_of(&self.tab), id_of(&self.frame))
    }

    fn tab_of(&self) -> (Option<String>, String) {
        (self.source.clone(), id_of(&self.tab))
    }

    /// The meeting's ID or code, when the page's URL showed one.
    pub fn meeting_code(&self) -> Option<String> {
        match self.meeting.as_ref()? {
            serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    }

    /// When the record was made, epoch ms: the page's time when it has one.
    pub fn when(&self) -> Option<f64> {
        self.t.or(self.rt)
    }
}

fn id_of(v: &Option<serde_json::Value>) -> String {
    v.as_ref().map(|v| v.to_string()).unwrap_or_default()
}

/// One frame of one tab: source, tab, frame.
type Page = (Option<String>, String, String);

/// What a record is grouped by: the call it belongs to, or, when no page of
/// its tab ever showed a meeting code, the page alone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Stream {
    Call(Option<String>, String),
    Page(Page),
}

/// The call each state record belongs to. A record carries its page's
/// meeting code when the URL showed one. One without (a frame whose URL has
/// none, or a page before its URL settled) takes the code its frame, else
/// its tab, last showed, or failing that the first one either shows later.
fn streams(states: &[&Record]) -> Vec<Stream> {
    use std::collections::HashMap;
    let mut first_page: HashMap<Page, String> = HashMap::new();
    let mut first_tab: HashMap<(Option<String>, String), String> = HashMap::new();
    for rec in states {
        if let Some(code) = rec.meeting_code() {
            first_page.entry(rec.page()).or_insert_with(|| code.clone());
            first_tab.entry(rec.tab_of()).or_insert(code);
        }
    }
    let mut last_page: HashMap<Page, String> = HashMap::new();
    let mut last_tab: HashMap<(Option<String>, String), String> = HashMap::new();
    states
        .iter()
        .map(|rec| {
            let code = match rec.meeting_code() {
                Some(code) => {
                    last_page.insert(rec.page(), code.clone());
                    last_tab.insert(rec.tab_of(), code.clone());
                    Some(code)
                }
                None => last_page
                    .get(&rec.page())
                    .or_else(|| last_tab.get(&rec.tab_of()))
                    .or_else(|| first_page.get(&rec.page()))
                    .or_else(|| first_tab.get(&rec.tab_of()))
                    .cloned(),
            };
            match code {
                Some(code) => Stream::Call(rec.source.clone(), code),
                None => Stream::Page(rec.page()),
            }
        })
        .collect()
}

/// The records of the stream that is the meeting, in time order.
///
/// Records are grouped by call (source and meeting code), so a page reloaded
/// into a new tab or frame mid-call carries on the same stream. When
/// several calls (or pages with no code) report, the one with the most lit
/// events wins, ties going to the first heard.
///
/// Within the call, pages that report at the same time do not mix: a
/// second frame or a forgotten tab that sees nothing lit would otherwise
/// clear the indicator between the real page's events. The page with the
/// most lit events owns the time from its first record to its last; each
/// other page, in the same order, fills only the time no page took before
/// it. Probes and diagnostics are skipped.
pub fn meeting_stream(records: &[Record]) -> Vec<&Record> {
    let states: Vec<&Record> = records.iter().filter(|r| r.is_state()).collect();
    let keys = streams(&states);

    let mut calls: Vec<(Stream, Vec<&Record>)> = Vec::new();
    for (rec, key) in states.iter().zip(keys) {
        match calls.iter_mut().find(|(k, _)| *k == key) {
            Some((_, recs)) => recs.push(rec),
            None => calls.push((key, vec![rec])),
        }
    }
    let lit = |recs: &[&Record]| recs.iter().filter(|r| r.lit()).count();
    let mut best: Option<&Vec<&Record>> = None;
    let mut best_lit = 0;
    for (_, recs) in &calls {
        let n = lit(recs);
        if best.is_none() || n > best_lit {
            best = Some(recs);
            best_lit = n;
        }
    }
    let Some(call) = best else {
        return Vec::new();
    };

    let mut pages: Vec<(Page, Vec<&Record>)> = Vec::new();
    for rec in call {
        match pages.iter_mut().find(|(p, _)| *p == rec.page()) {
            Some((_, recs)) => recs.push(rec),
            None => pages.push((rec.page(), vec![rec])),
        }
    }
    // Most lit first; the sort is stable, so ties keep the first heard.
    pages.sort_by_key(|(_, recs)| std::cmp::Reverse(lit(recs)));
    let mut taken: Vec<(f64, f64)> = Vec::new();
    let mut out: Vec<&Record> = Vec::new();
    for (_, recs) in pages {
        let free: Vec<&Record> = recs
            .into_iter()
            .filter(|r| {
                r.when()
                    .is_none_or(|t| !taken.iter().any(|&(a, b)| a <= t && t <= b))
            })
            .collect();
        let times = free.iter().filter_map(|r| r.when());
        if let (Some(a), Some(b)) = (times.clone().reduce(f64::min), times.reduce(f64::max)) {
            taken.push((a, b));
        }
        out.extend(free);
    }
    out.sort_by(|a, b| {
        let t = |r: &Record| r.when().unwrap_or(f64::INFINITY);
        t(a).total_cmp(&t(b))
    });
    out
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
            let active = names(rec.active.clone().filter(|_| !doubted).unwrap_or_default());
            Some(SpeakerEvent {
                t_ms: t,
                active,
                confidence: rec.confidence.unwrap_or(1.0),
                self_name: rec.self_name.as_deref().and_then(clean_name),
                heartbeat: rec.kind() == "heartbeat",
                held: (rec.share == Some(true) || rec.pinned == Some(true))
                    && rec.follows != Some(true),
                roster: rec.roster.clone().map(names),
            })
        })
        .collect();
    out.sort_by_key(|e| e.t_ms);
    out
}

/// Names as the call shows them, cleaned, sorted and without repeats.
fn names(raw: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = raw.iter().filter_map(|n| clean_name(n)).collect();
    out.sort();
    out.dedup();
    out
}

/// A display name without the pronouns Zoom appends to it ("Ana Smith
/// (she/her)"), so one person carries one name whichever part of the page
/// reported it. `None` when nothing is left.
pub fn clean_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    let name = match name.strip_suffix(')').and_then(|n| n.rsplit_once('(')) {
        Some((before, inside)) if pronouns(inside) => before.trim_end(),
        _ => name,
    };
    (!name.is_empty()).then(|| name.to_string())
}

/// "she/her", "they/them/theirs", "he/him/his": short words split by
/// slashes.
fn pronouns(inside: &str) -> bool {
    let words: Vec<&str> = inside.split('/').map(str::trim).collect();
    words.len() >= 2
        && words
            .iter()
            .all(|w| (1..=6).contains(&w.len()) && w.chars().all(char::is_alphabetic))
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

    /// The roster comes through cleaned, and only on the events that carry
    /// one; a heartbeat without it leaves the roster unsaid.
    #[test]
    fn the_roster_is_read_and_pronouns_are_dropped() {
        let c = Clock::new(&[(1000.0, 0)]);
        let records: Vec<Record> = [
            r#"{"kind":"speaker","source":"zoom-web","t":2000,"active":["Ana Lee (she/her)"],"roster":["Pete Jackson","Ana Lee (she/her)"," Ana Lee "],"self":"Pete Jackson (he/him/his)"}"#,
            r#"{"kind":"heartbeat","source":"zoom-web","t":3000,"active":[],"share":true}"#,
        ]
        .iter()
        .filter_map(|l| Record::parse(l))
        .collect();
        let evs = load_events(&records, &c);
        assert_eq!(evs[0].active, vec!["Ana Lee".to_string()]);
        assert_eq!(
            evs[0].roster,
            Some(vec!["Ana Lee".to_string(), "Pete Jackson".to_string()])
        );
        assert_eq!(evs[0].self_name.as_deref(), Some("Pete Jackson"));
        assert_eq!(evs[1].roster, None);
        assert!(evs[1].held);
    }

    #[test]
    fn only_pronouns_are_cut_from_a_name() {
        assert_eq!(clean_name("Ana (she/they)").as_deref(), Some("Ana"));
        assert_eq!(clean_name("Ana (Sales)").as_deref(), Some("Ana (Sales)"));
        assert_eq!(
            clean_name("Ana (a/very-long)").as_deref(),
            Some("Ana (a/very-long)")
        );
        assert_eq!(clean_name("  "), None);
        assert_eq!(clean_name("(he/him)"), None);
    }

    fn parse_all(lines: &[String]) -> Vec<Record> {
        lines.iter().filter_map(|l| Record::parse(l)).collect()
    }

    /// An event as the host writes it, from `tab`/`frame` showing `meeting`.
    fn ev(kind: &str, t: f64, active: &[&str], tab: u32, frame: u32, meeting: &str) -> String {
        let meeting = match meeting {
            "" => serde_json::Value::Null,
            m => m.into(),
        };
        serde_json::json!({
            "kind": kind, "source": "zoom-web", "t": t, "active": active,
            "tab": tab, "frame": frame, "meeting": meeting,
        })
        .to_string()
    }

    fn timeline(records: &[Record]) -> Vec<(i64, Vec<String>)> {
        load_events(records, &Clock::new(&[(0.0, 0)]))
            .into_iter()
            .map(|e| (e.t_ms, e.active))
            .collect()
    }

    fn names(active: &[&str]) -> Vec<String> {
        active.iter().map(|s| s.to_string()).collect()
    }

    /// Zoom reloaded mid-call into a new tab and frame: the new page's
    /// events carry on the same call, before and after its URL shows the
    /// meeting ID, though the old page had more lit events.
    #[test]
    fn a_reload_into_a_new_tab_keeps_the_call() {
        let m = "85173157171";
        let records = parse_all(&[
            ev("speaker", 1000.0, &["Ana"], 4, 0, m),
            ev("speaker", 2000.0, &["Ben"], 4, 0, m),
            ev("speaker", 3000.0, &["Ana"], 4, 0, m),
            ev("bye", 3500.0, &[], 4, 0, m),
            // The reloaded page, before its URL settled.
            ev("speaker", 5000.0, &["Cleo"], 9, 2, ""),
            ev("speaker", 6000.0, &["Ben"], 9, 2, m),
            ev("heartbeat", 7000.0, &["Ben"], 9, 2, m),
        ]);
        assert_eq!(
            timeline(&records),
            vec![
                (1000, names(&["Ana"])),
                (2000, names(&["Ben"])),
                (3000, names(&["Ana"])),
                (3500, vec![]),
                (5000, names(&["Cleo"])),
                (6000, names(&["Ben"])),
                (7000, names(&["Ben"])),
            ]
        );
    }

    /// Two pages of one call reporting at once (a second frame, a tab left
    /// open): the one with the most lit events holds its time, so the
    /// other's empty heartbeats never clear the speaker between its events.
    #[test]
    fn pages_of_one_call_reporting_at_once_do_not_mix() {
        let m = "abc-defg-hij";
        let records = parse_all(&[
            ev("heartbeat", 500.0, &[], 1, 3, m),
            ev("speaker", 1000.0, &["Ana"], 1, 0, m),
            ev("heartbeat", 1500.0, &[], 1, 3, m),
            ev("speaker", 2000.0, &["Ben"], 1, 0, m),
            ev("heartbeat", 2500.0, &[], 1, 3, m),
            ev("speaker", 3000.0, &["Ana"], 1, 0, m),
            ev("heartbeat", 4000.0, &[], 1, 3, m),
        ]);
        assert_eq!(
            timeline(&records),
            vec![
                (500, vec![]),
                (1000, names(&["Ana"])),
                (2000, names(&["Ben"])),
                (3000, names(&["Ana"])),
                (4000, vec![]),
            ]
        );
    }

    /// Two different meetings: the one with more lit events is the call,
    /// and on a tie the first heard.
    #[test]
    fn of_two_meetings_the_busier_one_wins_then_the_first_heard() {
        let records = parse_all(&[
            ev("speaker", 1000.0, &["Old"], 1, 0, "111111111"),
            ev("speaker", 2000.0, &["Ana"], 2, 0, "222222222"),
            ev("speaker", 3000.0, &["Ben"], 2, 0, "222222222"),
            // No code on the page now, but it showed the old meeting's.
            ev("speaker", 3500.0, &["Old"], 1, 0, ""),
            ev("speaker", 4000.0, &["Ana"], 2, 0, "222222222"),
        ]);
        assert_eq!(
            timeline(&records),
            vec![
                (2000, names(&["Ana"])),
                (3000, names(&["Ben"])),
                (4000, names(&["Ana"]))
            ]
        );
        let tie = parse_all(&[
            ev("speaker", 1000.0, &["Ana"], 1, 0, "111111111"),
            ev("speaker", 2000.0, &["Zed"], 2, 0, "222222222"),
        ]);
        assert_eq!(timeline(&tie), vec![(1000, names(&["Ana"]))]);
    }

    #[test]
    fn a_numeric_meeting_id_counts_as_its_code() {
        let a = Record::parse(r#"{"source":"zoom-web","meeting":85173157171}"#).unwrap();
        let b = Record::parse(r#"{"source":"zoom-web","meeting":"85173157171"}"#).unwrap();
        assert_eq!(a.meeting_code(), b.meeting_code());
        let none = Record::parse(r#"{"source":"zoom-web","meeting":null}"#).unwrap();
        assert_eq!(none.meeting_code(), None);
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
    fn a_share_whose_indicator_follows_the_voice_is_not_held() {
        let c = Clock::new(&[(0.0, 0)]);
        let records: Vec<Record> = [
            r#"{"kind":"speaker","source":"zoom-web","t":10,"active":["Ana"],"share":true,"follows":true,"layer":"strip"}"#,
            r#"{"kind":"heartbeat","source":"zoom-web","t":20,"active":["Ana"],"pinned":true,"follows":true}"#,
            r#"{"kind":"speaker","source":"zoom-web","t":30,"active":["Ben"],"share":true,"follows":false}"#,
            r#"{"kind":"speaker","source":"zoom-web","t":40,"active":["Cleo"],"share":true,"follows":true,"suspect":true}"#,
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
                (vec!["Ana".to_string()], false),
                (vec!["Ana".to_string()], false),
                (vec!["Ben".to_string()], true),
                // A doubted state still lights nobody.
                (vec![], false),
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
