//! Naming lines as a meeting goes, from the events that have arrived.
//!
//! [`decide`] is the whole decision, pure: each line not decided before is
//! named by the line rule ([`mapping::name_line`]), and every key is named
//! from all the evidence so far ([`mapping::assign`]). A line keeps its
//! decision for the rest of the meeting; key names follow the evidence.
//!
//! [`Live`] holds what a running meeting needs between chunks: the file
//! being followed, the clock that maps the browser's wall time onto the
//! meeting's, every event read, and the decisions made.

use super::feed::{self, Feed, Record};
use super::mapping::{self, Assignment, Clock, Line, LineRule, Lit, Params, SpeakerEvent};
use super::roster::{self, Roster};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// A switch to a name this far before a line's start still counts as the
/// switch for that line: the indicator is shifted by a measured lag, which
/// is a median, not exact.
const SWITCH_SLACK_MS: i64 = 1000;

/// A name lit alone for this long, in total, is someone heard on the call.
const PERSON_LIT_MS: i64 = 3000;

/// The decision for the meeting so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decisions {
    /// Diarized speaker key to the name the events give it
    pub key_names: BTreeMap<String, String>,
    /// Segment ID to the name the line rule gave it, for every line it named
    pub line_names: BTreeMap<u32, String>,
    /// Names never given to anyone: the user, by any route
    pub excluded: BTreeSet<String>,
    /// Two or more people other than the user were seen talking, so the
    /// call is not the two-person meeting a title like "Pete <> Andrew"
    /// describes
    pub several_people: bool,
    /// What the roster says about who is on the call
    pub roster: Roster,
    pub lag_ms: i64,
}

/// The lines judged so far in a meeting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Memo {
    /// Segment ID to the name the line rule gave it
    pub names: BTreeMap<u32, String>,
    /// Every line judged, named or not, so no line is judged twice
    pub decided: HashSet<u32>,
}

/// Name the lines `undecided` accepts, and every key, from `events`.
///
/// `memo` holds the lines already judged and gains the new ones. A line whose key the events name differently moves only when
/// the indicator switched to the line's name around it, or the line
/// continues a turn that moved: a spotlight that stays on one person while
/// another talks (screen share, pinned video) never switches.
pub fn decide(
    lines: &[Line],
    events: &[SpeakerEvent],
    params: &Params,
    rule: &LineRule,
    exclude: &[String],
    memo: &mut Memo,
    undecided: impl Fn(&Line) -> bool,
) -> Decisions {
    let assignment = mapping::assign(lines, events, params, exclude);
    let lits = mapping::lit_intervals(&mapping::shift(events, assignment.lag_ms), params);
    let lit_starts = new_names(&lits);

    let mut order: Vec<&Line> = lines.iter().filter(|l| !l.mic).collect();
    order.sort_by_key(|l| (l.start_ms, l.id));
    let mut prev: Option<&Line> = None;
    for line in order {
        if !memo.decided.contains(&line.id) && undecided(line) {
            memo.decided.insert(line.id);
            if let Some(name) = mapping::name_line(line, &lits, &assignment.excluded, rule) {
                if accept(
                    line,
                    &name,
                    prev,
                    &assignment,
                    &lit_starts,
                    &memo.names,
                    params,
                ) {
                    memo.names.insert(line.id, name);
                }
            }
        }
        prev = Some(line);
    }

    let line_names = memo
        .names
        .iter()
        .filter(|(_, n)| !assignment.excluded.contains(*n))
        .map(|(id, n)| (*id, n.clone()))
        .collect();
    let mut key_names: BTreeMap<String, String> = assignment
        .names
        .iter()
        .filter(|(_, n)| !assignment.excluded.contains(*n))
        .map(|(k, n)| (k.clone(), n.clone()))
        .collect();
    let several_people = people(&lits, &assignment.excluded) >= 2;
    let roster = roster::read(events, &assignment.excluded);
    // A two-person call names every remote voice the indicator left
    // unnamed after the other person; the indicator's own names, and the
    // line rule's, come first.
    if let Some(other) = roster.other().filter(|_| !several_people) {
        if !assignment.excluded.contains(other) {
            for key in roster::keys_named(lines, &roster) {
                key_names.entry(key).or_insert_with(|| other.to_string());
            }
        }
    }
    Decisions {
        key_names,
        line_names,
        several_people,
        roster,
        lag_ms: assignment.lag_ms,
        excluded: assignment.excluded,
    }
}

fn accept(
    line: &Line,
    name: &str,
    prev: Option<&Line>,
    assignment: &Assignment,
    lit_starts: &[(i64, BTreeSet<String>)],
    memo: &BTreeMap<u32, String>,
    params: &Params,
) -> bool {
    let Some(key_name) = assignment.names.get(&line.key) else {
        return true;
    };
    if key_name == name {
        return true;
    }
    let switched = lit_starts.iter().any(|(t, names)| {
        *t >= line.start_ms - SWITCH_SLACK_MS && *t < line.end_ms && names.contains(name)
    });
    // The same voice still talking after a line that moved to `name`.
    let continues = prev.is_some_and(|p| {
        p.key == line.key
            && line.start_ms - p.end_ms < params.onset_gap_ms
            && memo.get(&p.id).is_some_and(|n| n == name)
    });
    switched || continues
}

/// When each name started being lit, after flicker is folded away.
fn new_names(lits: &[Lit]) -> Vec<(i64, BTreeSet<String>)> {
    let mut out = Vec::new();
    let mut before: Option<&Lit> = None;
    for lit in lits {
        let added: BTreeSet<String> = match before {
            Some(b) if b.end >= lit.start => lit.names.difference(&b.names).cloned().collect(),
            _ => lit.names.clone(),
        };
        if !added.is_empty() {
            out.push((lit.start, added));
        }
        before = Some(lit);
    }
    out
}

/// How many people other than the user were lit alone for long enough.
fn people(lits: &[Lit], excluded: &BTreeSet<String>) -> usize {
    let mut time: BTreeMap<&str, i64> = BTreeMap::new();
    for lit in lits.iter().filter(|l| l.names.len() == 1) {
        let name = lit.names.iter().next().unwrap();
        if !excluded.contains(name) {
            *time.entry(name).or_default() += lit.end - lit.start;
        }
    }
    time.values().filter(|&&t| t >= PERSON_LIT_MS).count()
}

/// What a running meeting keeps between chunks.
#[derive(Debug)]
pub struct Live {
    feed: Feed,
    clock: Clock,
    records: Vec<Record>,
    memo: Memo,
    exclude: Vec<String>,
    params: Params,
    rule: LineRule,
    /// The newest record heard and its source, for `meeting status`
    last_heard: Option<(f64, Option<String>, bool)>,
    named_people: usize,
    /// Where the events are appended as they are read, in the meeting's
    /// folder
    journal: Option<Journal>,
}

/// Appends a meeting's events and clock anchors to [`JOURNAL_FILE`] as they
/// arrive, so a meeting that never stopped cleanly (a crash, a killed
/// daemon) can still be named again by `meeting retranscribe`. Nothing is
/// written until the first event arrives, so a meeting without the
/// extension leaves no file.
#[derive(Debug)]
struct Journal {
    path: PathBuf,
    /// Anchors not written yet, in the order they were added
    anchors: Vec<(f64, i64)>,
    /// Records already written
    records: usize,
}

/// One journal line that is not a record: a clock anchor.
#[derive(Debug, Serialize, Deserialize)]
struct AnchorLine {
    anchor: (f64, i64),
}

impl Live {
    /// Follow `events_path` from its current end. `exclude` names the user.
    pub fn start(events_path: PathBuf, exclude: Vec<String>) -> Self {
        tracing::info!(
            "Speaker names: following {} for the browser extension's events",
            events_path.display()
        );
        Self {
            feed: Feed::from_end(events_path),
            clock: Clock::default(),
            records: Vec::new(),
            memo: Memo::default(),
            exclude,
            params: Params::default(),
            rule: LineRule::default(),
            last_heard: None,
            named_people: 0,
            journal: None,
        }
    }

    /// Append the events to [`JOURNAL_FILE`] in `folder` as they are read.
    pub fn keep_in(&mut self, folder: &Path) {
        self.journal = Some(Journal {
            path: folder.join(JOURNAL_FILE),
            anchors: self.clock.anchors().to_vec(),
            records: 0,
        });
        self.flush_journal();
    }

    /// The meeting was at `meeting_ms` at wall time `epoch_ms`.
    pub fn anchor(&mut self, epoch_ms: f64, meeting_ms: i64) {
        self.clock.add(epoch_ms, meeting_ms);
        if let Some(journal) = self.journal.as_mut() {
            journal.anchors.push((epoch_ms, meeting_ms));
        }
        self.flush_journal();
    }

    /// Append what the journal lacks, in one write to a file opened for
    /// appending, so a crash leaves at most a torn last line, which reading
    /// skips. A write that fails stops the journal (the meeting's stop
    /// still saves everything).
    fn flush_journal(&mut self) {
        let Some(journal) = self.journal.as_mut() else {
            return;
        };
        if self.records.is_empty() {
            return;
        }
        let mut text = String::new();
        for &anchor in &journal.anchors {
            if let Ok(line) = serde_json::to_string(&AnchorLine { anchor }) {
                text.push_str(&line);
                text.push('\n');
            }
        }
        for rec in &self.records[journal.records..] {
            if let Ok(line) = serde_json::to_string(rec) {
                text.push_str(&line);
                text.push('\n');
            }
        }
        if text.is_empty() {
            return;
        }
        match append_private(&journal.path, text.as_bytes()) {
            Ok(()) => {
                journal.anchors.clear();
                journal.records = self.records.len();
            }
            Err(e) => {
                tracing::warn!(
                    "Cannot keep speaker events in {}: {}; they are saved when the meeting stops",
                    journal.path.display(),
                    e
                );
                self.journal = None;
            }
        }
    }

    /// Read what the host appended since the last call.
    pub fn poll(&mut self) {
        let new = self.feed.read_new();
        if new.is_empty() {
            return;
        }
        let before = self.records.len();
        for line in new {
            let Some(rec) = Record::parse(&line) else {
                continue;
            };
            let kind = rec.kind.as_deref().unwrap_or("speaker");
            if rec.is_state() || kind == "hello" {
                if let Some(at) = rec.rt.or(rec.t) {
                    self.last_heard = Some((at, rec.source.clone(), kind == "bye"));
                }
            }
            if rec.is_state() {
                self.records.push(rec);
            }
        }
        if before == 0 && !self.records.is_empty() {
            tracing::info!("Speaker names: the browser extension is sending events");
        }
        if self.records.len() > before {
            self.flush_journal();
        }
    }

    /// Read new events, judge the lines `new_ids` names, and decide every
    /// key again.
    pub fn decide(&mut self, lines: &[Line], new_ids: &HashSet<u32>) -> Decisions {
        self.poll();
        let events = feed::load_events(&self.records, &self.clock);
        let d = decide(
            lines,
            &events,
            &self.params,
            &self.rule,
            &self.exclude,
            &mut self.memo,
            |l| new_ids.contains(&l.id),
        );
        let named: BTreeSet<&String> = d.key_names.values().chain(d.line_names.values()).collect();
        self.named_people = named.len();
        d
    }

    /// Whether any event has arrived since the meeting started.
    pub fn heard(&self) -> bool {
        self.last_heard.is_some()
    }

    pub fn status(&self) -> Status {
        let (last_event_ms, source, left) = match &self.last_heard {
            Some((at, source, left)) => (Some(*at as i64), source.clone(), *left),
            None => (None, None, false),
        };
        Status {
            state: if self.last_heard.is_some() {
                State::Connected
            } else {
                State::Waiting
            },
            source,
            last_event_ms,
            left,
            people: self.named_people,
            lines: self.memo.names.len(),
            events_path: Some(self.feed.path().to_path_buf()),
        }
    }

    /// The events this meeting heard and the clock to read them by, kept in
    /// the meeting's folder so naming can run again after the transcript
    /// changes (`meeting retranscribe`). `None` when nothing was heard.
    pub fn saved(&self) -> Option<SavedEvents> {
        (!self.records.is_empty()).then(|| SavedEvents {
            anchors: self.clock.anchors().to_vec(),
            records: self.records.clone(),
        })
    }
}

/// The file in a meeting's folder that holds its speaker events.
pub const SAVED_FILE: &str = "speaker-events.json";

/// The file a running meeting appends its speaker events to, one JSON
/// object per line: a record, or `{"anchor":[epoch_ms, meeting_ms]}`. Read
/// when [`SAVED_FILE`] is missing because the meeting never stopped.
pub const JOURNAL_FILE: &str = "speaker-events.ndjson";

/// Participants' names: readable by the user alone, like the host's own
/// file.
fn private_options() -> std::fs::OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).mode(0o600);
    options
}

fn append_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    private_options().append(true).open(path)?.write_all(bytes)
}

/// A meeting's speaker events, as kept in its folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedEvents {
    /// `(epoch_ms, meeting_ms)` pairs, see [`Clock`]
    pub anchors: Vec<(f64, i64)>,
    pub records: Vec<SavedRecord>,
}

/// [`Record`] as kept on disk.
pub type SavedRecord = Record;

impl Serialize for Record {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(None)?;
        let fields: [(&str, Option<serde_json::Value>); 15] = [
            ("kind", self.kind.clone().map(Into::into)),
            ("source", self.source.clone().map(Into::into)),
            ("t", self.t.map(Into::into)),
            ("rt", self.rt.map(Into::into)),
            ("active", self.active.clone().map(Into::into)),
            ("confidence", self.confidence.map(Into::into)),
            ("self", self.self_name.clone().map(Into::into)),
            ("meeting", self.meeting.clone()),
            ("tab", self.tab.clone()),
            ("frame", self.frame.clone()),
            ("share", self.share.map(Into::into)),
            ("pinned", self.pinned.map(Into::into)),
            ("suspect", self.suspect.map(Into::into)),
            ("follows", self.follows.map(Into::into)),
            ("roster", self.roster.clone().map(Into::into)),
        ];
        for (k, v) in fields {
            if let Some(v) = v {
                m.serialize_entry(k, &v)?;
            }
        }
        m.end()
    }
}

impl SavedEvents {
    /// Write [`SAVED_FILE`] whole (through a temporary file, so a crash
    /// never leaves half of it), then drop the journal it replaces.
    pub fn write(&self, folder: &Path) -> std::io::Result<()> {
        use std::io::Write;
        let path = folder.join(SAVED_FILE);
        let tmp = folder.join(format!("{SAVED_FILE}.tmp"));
        let json = serde_json::to_vec(self)?;
        {
            let mut file = private_options().write(true).truncate(true).open(&tmp)?;
            file.write_all(&json)?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp, &path)?;
        remove_journal(folder);
        Ok(())
    }

    /// The meeting's events: [`SAVED_FILE`], or the journal a meeting that
    /// never stopped left behind.
    pub fn read(folder: &Path) -> Option<Self> {
        match std::fs::read_to_string(folder.join(SAVED_FILE)) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| tracing::warn!("Ignoring {}: {}", SAVED_FILE, e))
                .ok(),
            Err(_) => Self::read_journal(folder),
        }
    }

    /// The events a running meeting appended to [`JOURNAL_FILE`]. Lines
    /// that do not parse (the torn end of a crash) are skipped. `None`
    /// when it holds no event.
    pub fn read_journal(folder: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(folder.join(JOURNAL_FILE)).ok()?;
        let mut saved = Self::default();
        for line in text.lines() {
            if let Ok(a) = serde_json::from_str::<AnchorLine>(line) {
                saved.anchors.push(a.anchor);
            } else if let Some(rec) = Record::parse(line).filter(Record::is_state) {
                saved.records.push(rec);
            }
        }
        (!saved.records.is_empty()).then_some(saved)
    }

    pub fn events(&self) -> Vec<SpeakerEvent> {
        feed::load_events(&self.records, &Clock::new(&self.anchors))
    }
}

/// Remove a meeting's journal once [`SAVED_FILE`] holds everything, or the
/// meeting heard nothing worth keeping.
pub fn remove_journal(folder: &Path) {
    let path = folder.join(JOURNAL_FILE);
    if let Err(e) = std::fs::remove_file(&path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::debug!("Cannot remove {}: {}", path.display(), e);
        }
    }
}

/// Whether speaker events are reaching the running meeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// `[meeting] speaker_names = "off"`
    Off,
    /// Nothing heard since the meeting started
    Waiting,
    /// Events have arrived
    Connected,
}

/// What `meeting status` shows about speaker names, written by the daemon
/// to [`STATUS_FILE`] in the runtime directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// When the newest event was made, epoch ms
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event_ms: Option<i64>,
    /// The newest event said the call's page went away
    #[serde(default)]
    pub left: bool,
    /// People named so far
    #[serde(default)]
    pub people: usize,
    /// Lines named one by one so far
    #[serde(default)]
    pub lines: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events_path: Option<PathBuf>,
}

/// A connected stream with no event for this long has gone quiet. The
/// extension sends a heartbeat every 30 s while it is in a meeting.
const QUIET_MS: i64 = 90_000;

pub const STATUS_FILE: &str = "meeting_speaker_names.json";

impl Status {
    pub fn off() -> Self {
        Self {
            state: State::Off,
            source: None,
            last_event_ms: None,
            left: false,
            people: 0,
            lines: 0,
            events_path: None,
        }
    }

    /// One line for `meeting status`, at wall time `now_ms`.
    pub fn describe(&self, now_ms: i64) -> String {
        match self.state {
            State::Off => "off ([meeting] speaker_names = \"off\")".to_string(),
            State::Waiting => format!(
                "waiting for the browser extension: no events{} since the meeting started \
                 (check: voxtype setup browser-extension --status)",
                self.events_path
                    .as_ref()
                    .map(|p| format!(" in {}", p.display()))
                    .unwrap_or_default()
            ),
            State::Connected => {
                let from = self.source.as_deref().unwrap_or("the browser extension");
                let ago = self
                    .last_event_ms
                    .map(|t| (now_ms - t).max(0))
                    .unwrap_or(i64::MAX);
                let named = match self.people {
                    0 => "nobody named yet".to_string(),
                    1 => "1 person named".to_string(),
                    n => format!("{n} people named"),
                };
                if self.left {
                    format!("{from} left the call {} ago; {named}", span(ago))
                } else if ago > QUIET_MS {
                    format!(
                        "{from} has sent nothing for {} (tab closed or extension stopped?); {named}",
                        span(ago)
                    )
                } else {
                    format!("connected to {from}, last event {} ago; {named}", span(ago))
                }
            }
        }
    }
}

fn span(ms: i64) -> String {
    let secs = ms / 1000;
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    }
}

pub fn write_status(runtime_dir: &Path, status: Option<&Status>) {
    let path = runtime_dir.join(STATUS_FILE);
    match status {
        Some(status) => {
            let Ok(json) = serde_json::to_string(status) else {
                return;
            };
            if let Err(e) =
                std::fs::create_dir_all(runtime_dir).and_then(|_| std::fs::write(&path, json))
            {
                tracing::debug!("Cannot write {}: {}", path.display(), e);
            }
        }
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
}

pub fn read_status(runtime_dir: &Path) -> Option<Status> {
    let text = std::fs::read_to_string(runtime_dir.join(STATUS_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meeting::speaker_names::mapping::tests::{
        alternating, conversation, indicator, keys,
    };

    fn run(lines: &[Line], events: &[SpeakerEvent]) -> Decisions {
        decide(
            lines,
            events,
            &Params::default(),
            &LineRule::default(),
            &[],
            &mut Memo::default(),
            |_| true,
        )
    }

    #[test]
    fn a_cluster_holding_several_people_is_named_line_by_line() {
        // Ana, Ben and Cleo all land in one diarized cluster.
        let turns = alternating(&["Ana", "Ben", "Cleo"], 12, 8000, 400);
        let lines = conversation(&turns, |_, _| "Remote 1".to_string());
        let d = run(&lines, &indicator(&turns, 640, 100, 5));
        assert!(d.key_names.is_empty(), "{:?}", d.key_names);
        // Every full 5 s line is named after whoever spoke it.
        let mut checked = 0;
        for line in lines.iter().filter(|l| l.duration() >= 1500) {
            let who = turns
                .iter()
                .find(|t| t.1 <= line.start_ms && line.start_ms < t.2)
                .unwrap()
                .0;
            assert_eq!(d.line_names.get(&line.id).map(String::as_str), Some(who));
            checked += 1;
        }
        assert!(checked > 20);
        assert!(d.several_people);
    }

    #[test]
    fn two_clusters_that_are_one_person_get_the_same_name() {
        let turns = alternating(&["Ana", "Ben"], 16, 8000, 400);
        let split = |p: &str, start: i64| match p {
            "Ben" if start >= 60_000 => "Remote 4".to_string(),
            _ => keys(p, start),
        };
        let lines = conversation(&turns, split);
        let d = run(&lines, &indicator(&turns, 600, 0, 1));
        for line in lines
            .iter()
            .filter(|l| l.key == "Remote 4" && l.duration() >= 1500)
        {
            assert_eq!(d.line_names.get(&line.id).map(String::as_str), Some("Ben"));
        }
    }

    #[test]
    fn a_sticky_spotlight_never_moves_a_named_speakers_lines() {
        // Ana and Ben are told apart by the indicator early on, then Zoom
        // holds Ana for the rest of the call while both keep talking.
        let turns = alternating(&["Ana", "Ben"], 16, 8000, 400);
        let lines = conversation(&turns, keys);
        let mut events = indicator(&turns[..12], 600, 0, 1);
        events.push(SpeakerEvent::new(turns[12].1 + 600, &["Ana"]));
        let d = run(&lines, &events);
        assert_eq!(d.key_names.get("Remote 2").map(String::as_str), Some("Ben"));
        for line in lines.iter().filter(|l| l.key == "Remote 2") {
            assert_ne!(d.line_names.get(&line.id).map(String::as_str), Some("Ana"));
        }
    }

    #[test]
    fn a_line_moves_when_the_indicator_switched_to_its_speaker() {
        // Remote 1 is clearly Ana, but one of its turns is Ben's, and the
        // indicator switched to Ben for it.
        let turns = alternating(&["Ana", "Cleo"], 12, 8000, 400);
        let mut lines = conversation(&turns, keys);
        let ben_turn = ("Ben", 200_000, 210_000);
        let mut extra = conversation(&[ben_turn], |_, _| "Remote 1".to_string());
        for (i, l) in extra.iter_mut().enumerate() {
            l.id = 1000 + i as u32;
        }
        lines.extend(extra.clone());
        let mut events = indicator(&turns, 600, 0, 1);
        events.push(SpeakerEvent::new(200_600, &["Ben"]));
        let d = run(&lines, &events);
        assert_eq!(d.key_names.get("Remote 1").map(String::as_str), Some("Ana"));
        for l in &extra {
            assert_eq!(
                d.line_names.get(&l.id).map(String::as_str),
                Some("Ben"),
                "{l:?}"
            );
        }
    }

    /// Indicator events as the extension sends them during a screen share,
    /// read back through the event file's parser.
    fn shared_records(turns: &[mapping::tests::Turn], follows: Option<bool>) -> Vec<SpeakerEvent> {
        let records: Vec<Record> = indicator(turns, 640, 100, 5)
            .iter()
            .map(|e| Record {
                kind: Some("speaker".into()),
                source: Some("zoom-web".into()),
                t: Some(1000.0 + e.t_ms as f64),
                active: Some(e.active.clone()),
                confidence: Some(0.55),
                share: Some(true),
                follows,
                ..Record::default()
            })
            .collect();
        feed::load_events(&records, &Clock::new(&[(1000.0, 0)]))
    }

    #[test]
    fn a_share_names_lines_only_from_an_indicator_that_follows_the_voice() {
        // Ana, Ben and Cleo land in one cluster while someone shares.
        let turns = alternating(&["Ana", "Ben", "Cleo"], 12, 8000, 400);
        let lines = conversation(&turns, |_, _| "Remote 1".to_string());

        // The strip's speaking class lit them: each full line is named.
        let d = run(&lines, &shared_records(&turns, Some(true)));
        let long: Vec<&Line> = lines.iter().filter(|l| l.duration() >= 1500).collect();
        for line in &long {
            let who = turns
                .iter()
                .find(|t| t.1 <= line.start_ms && line.start_ms < t.2)
                .unwrap()
                .0;
            assert_eq!(d.line_names.get(&line.id).map(String::as_str), Some(who));
        }

        // The same indicator without `follows` could be a frame the share
        // holds on one person: no line is named from it.
        for follows in [None, Some(false)] {
            let d = run(&lines, &shared_records(&turns, follows));
            assert!(d.line_names.is_empty(), "{:?}", d.line_names);
        }
    }

    #[test]
    fn lines_are_judged_once_and_keep_their_name() {
        let turns = alternating(&["Ana", "Ben"], 4, 8000, 400);
        let lines = conversation(&turns, |_, _| "Remote 1".to_string());
        let events = indicator(&turns, 600, 0, 1);
        let mut memo = Memo::default();
        let first = |l: &Line| l.start_ms < 10_000;
        let p = Params::default();
        let r = LineRule::default();
        decide(&lines, &[], &p, &r, &[], &mut memo, first);
        // Judged with no events, the early lines stay unnamed for good.
        let d = decide(&lines, &events, &p, &r, &[], &mut memo, |_| true);
        assert!(lines
            .iter()
            .filter(|l| l.start_ms < 10_000)
            .all(|l| !d.line_names.contains_key(&l.id)));
        assert!(lines
            .iter()
            .filter(|l| l.start_ms >= 10_000 && l.duration() >= 1500)
            .all(|l| d.line_names.contains_key(&l.id)));
    }

    #[test]
    fn the_user_is_never_named() {
        let turns = alternating(&["Ana", "Pete"], 8, 8000, 400);
        let lines = conversation(&turns, |_, _| "Remote 1".to_string());
        let events: Vec<SpeakerEvent> = indicator(&turns, 600, 0, 1)
            .into_iter()
            .map(|e| SpeakerEvent {
                self_name: Some("Pete".into()),
                ..e
            })
            .collect();
        let d = run(&lines, &events);
        assert!(!d.line_names.values().any(|n| n == "Pete"));
        assert!(!d.several_people);
    }

    /// A share holds the frame all call: nobody is ever lit, and every
    /// event carries `share`. Only the roster shows who is there.
    fn shared_call(
        roster_at: &[(i64, &[&str])],
        end_ms: i64,
        me: Option<&str>,
    ) -> Vec<SpeakerEvent> {
        let mut evs: Vec<SpeakerEvent> = (0..=end_ms)
            .step_by(30_000)
            .map(|t| SpeakerEvent {
                heartbeat: true,
                held: true,
                self_name: me.map(String::from),
                ..SpeakerEvent::new(t, &[])
            })
            .collect();
        for (t, names) in roster_at {
            let mut roster: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            roster.sort();
            evs.push(SpeakerEvent {
                held: true,
                roster: Some(roster),
                self_name: me.map(String::from),
                ..SpeakerEvent::new(*t, &[])
            });
        }
        evs.sort_by_key(|e| e.t_ms);
        evs
    }

    /// One remote voice the diarizer split four ways, a minute a key, and
    /// the user on the mic.
    fn split_voice() -> Vec<Line> {
        let mut lines = Vec::new();
        for i in 0..40u32 {
            let start = 5_000 + i as i64 * 15_000;
            let key = format!("Remote {}", 1 + (i / 10));
            lines.push(Line {
                id: i * 2,
                key,
                start_ms: start,
                end_ms: start + 6_000,
                mic: false,
            });
            lines.push(Line {
                id: i * 2 + 1,
                key: "You".into(),
                start_ms: start + 7_000,
                end_ms: start + 12_000,
                mic: true,
            });
        }
        lines
    }

    fn decide_with(lines: &[Line], events: &[SpeakerEvent], exclude: &[&str]) -> Decisions {
        let exclude: Vec<String> = exclude.iter().map(|n| n.to_string()).collect();
        decide(
            lines,
            events,
            &Params::default(),
            &LineRule::default(),
            &exclude,
            &mut Memo::default(),
            |_| true,
        )
    }

    fn all_named(d: &Decisions, name: &str) -> bool {
        (1..=4).all(|n| d.key_names.get(&format!("Remote {n}")).map(String::as_str) == Some(name))
    }

    #[test]
    fn a_two_person_roster_names_every_remote_key_under_a_share() {
        let lines = split_voice();
        let evs = shared_call(&[(0, &["Pete Jackson", "Ana Lee"])], 620_000, None);
        let d = decide_with(&lines, &evs, &["Pete Jackson"]);
        assert!(all_named(&d, "Ana Lee"), "{:?}", d.key_names);
        assert!(!d.key_names.contains_key("You"));
        assert!(d.line_names.is_empty());
        assert_eq!(d.roster.other(), Some("Ana Lee"));
    }

    /// The client's own mark is enough to find the user.
    #[test]
    fn the_user_is_found_by_the_clients_mark() {
        let lines = split_voice();
        let evs = shared_call(
            &[(0, &["Pete Jackson", "Ana Lee"])],
            620_000,
            Some("Pete Jackson"),
        );
        assert!(all_named(&decide_with(&lines, &evs, &[]), "Ana Lee"));
        // Without any way to find the user, nothing is named.
        let evs = shared_call(&[(0, &["Pete Jackson", "Ana Lee"])], 620_000, None);
        assert!(decide_with(&lines, &evs, &[]).key_names.is_empty());
    }

    #[test]
    fn a_third_person_names_only_the_keys_heard_before_they_joined() {
        let lines = split_voice();
        // Ben joins at 5 min: Remote 1 (0-2.5 min) and Remote 2 (2.5-5 min)
        // are before; Remote 3 and 4 after.
        let evs = shared_call(
            &[
                (0, &["Pete Jackson", "Ana Lee"]),
                (305_000, &["Pete Jackson", "Ana Lee", "Ben Ode"]),
            ],
            620_000,
            None,
        );
        let d = decide_with(&lines, &evs, &["Pete Jackson"]);
        assert_eq!(
            d.key_names.get("Remote 1").map(String::as_str),
            Some("Ana Lee")
        );
        assert_eq!(
            d.key_names.get("Remote 2").map(String::as_str),
            Some("Ana Lee")
        );
        assert!(!d.key_names.contains_key("Remote 3"));
        assert!(!d.key_names.contains_key("Remote 4"));
    }

    /// The line rule and the indicator outrank the roster: a line lit for
    /// someone else keeps that name, and a key the indicator named keeps
    /// its name.
    #[test]
    fn line_names_outrank_the_roster() {
        let mut lines = split_voice();
        let cleo = Line {
            id: 1000,
            key: "Remote 1".into(),
            start_ms: 700_000,
            end_ms: 706_000,
            mic: false,
        };
        lines.push(cleo.clone());
        let mut evs = shared_call(&[(0, &["Pete Jackson", "Ana Lee"])], 720_000, None);
        evs.push(SpeakerEvent::new(700_600, &["Cleo"]));
        evs.push(SpeakerEvent::new(706_600, &[]));
        evs.sort_by_key(|e| e.t_ms);
        let d = decide_with(&lines, &evs, &["Pete Jackson"]);
        assert_eq!(d.line_names.get(&cleo.id).map(String::as_str), Some("Cleo"));
        assert_eq!(
            d.key_names.get("Remote 2").map(String::as_str),
            Some("Ana Lee")
        );
    }

    /// Two people seen talking: the call is not a 1:1, whatever the roster
    /// showed when the events began.
    #[test]
    fn several_people_talking_stop_roster_naming() {
        let turns = alternating(&["Ana Lee", "Ben Ode"], 12, 8000, 400);
        let lines = conversation(&turns, |_, _| "Remote 1".to_string());
        let mut evs = indicator(&turns, 600, 0, 1);
        evs.push(SpeakerEvent {
            roster: Some(vec!["Ana Lee".into(), "Pete Jackson".into()]),
            ..SpeakerEvent::new(0, &[])
        });
        evs.sort_by_key(|e| e.t_ms);
        let d = decide_with(&lines, &evs, &["Pete Jackson"]);
        assert!(d.several_people);
        assert_eq!(
            d.roster.other(),
            Some("Ana Lee"),
            "the roster alone says 1:1"
        );
        assert_ne!(
            d.key_names.get("Remote 1").map(String::as_str),
            Some("Ana Lee")
        );
    }

    #[test]
    fn status_lines_say_what_is_happening() {
        let mut s = Status {
            state: State::Waiting,
            source: None,
            last_event_ms: None,
            left: false,
            people: 0,
            lines: 0,
            events_path: Some("/run/user/1000/voxtype/meeting-speakers.ndjson".into()),
        };
        assert!(s
            .describe(0)
            .starts_with("waiting for the browser extension"));
        s.state = State::Connected;
        s.source = Some("zoom-web".into());
        s.last_event_ms = Some(10_000);
        s.people = 3;
        assert_eq!(
            s.describe(14_000),
            "connected to zoom-web, last event 4s ago; 3 people named"
        );
        assert!(s.describe(10_000 + 300_000).contains("sent nothing for 5m"));
        s.left = true;
        assert!(s
            .describe(70_000)
            .starts_with("zoom-web left the call 1m ago"));
        assert!(Status::off().describe(0).starts_with("off"));
    }

    /// Events reach the meeting's folder as they are read, so a crash
    /// loses none, and a clean stop replaces the journal.
    #[test]
    fn events_are_kept_in_the_meeting_folder_as_they_arrive() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("events.ndjson");
        let folder = dir.path().join("meeting");
        std::fs::create_dir_all(&folder).unwrap();
        let journal = folder.join(JOURNAL_FILE);
        let mut live = Live::start(events.clone(), vec![]);
        live.keep_in(&folder);
        live.anchor(1000.0, 0);
        live.poll();
        assert!(!journal.exists(), "nothing heard, nothing written");

        append_private(
            &events,
            concat!(
                r#"{"kind":"speaker","source":"zoom-web","t":1500,"active":["Ana"],"meeting":"85173157171","tab":3}"#,
                "\n",
                r#"{"kind":"probe","source":"zoom-web","t":1600}"#,
                "\n",
            )
            .as_bytes(),
        )
        .unwrap();
        live.poll();
        live.anchor(31_000.0, 30_000);
        append_private(
            &events,
            concat!(
                r#"{"kind":"heartbeat","source":"zoom-web","t":32000,"active":["Ben"],"meeting":"85173157171","tab":3}"#,
                "\n"
            )
            .as_bytes(),
        )
        .unwrap();
        live.poll();
        assert_eq!(
            std::fs::metadata(&journal).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // A crash tears the last line; what came before reads back whole.
        append_private(&journal, br#"{"kind":"speak"#).unwrap();
        let back = SavedEvents::read(&folder).unwrap();
        assert_eq!(back, live.saved().unwrap());
        let evs = back.events();
        assert_eq!(evs.len(), 2);
        assert_eq!((evs[0].t_ms, evs[1].t_ms), (500, 31_000));

        live.saved().unwrap().write(&folder).unwrap();
        assert!(!journal.exists());
        assert!(!folder.join(format!("{SAVED_FILE}.tmp")).exists());
        assert_eq!(SavedEvents::read(&folder).unwrap(), live.saved().unwrap());
    }

    #[test]
    fn saved_events_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let rec = Record::parse(
            r#"{"kind":"speaker","source":"zoom-web","t":1500,"active":["Ana"],"self":"Pete","tab":3,"share":true}"#,
        )
        .unwrap();
        let saved = SavedEvents {
            anchors: vec![(1000.0, 0)],
            records: vec![rec],
        };
        saved.write(dir.path()).unwrap();
        let back = SavedEvents::read(dir.path()).unwrap();
        assert_eq!(back, saved);
        let evs = back.events();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].t_ms, 500);
        assert_eq!(evs[0].self_name.as_deref(), Some("Pete"));
    }
}
