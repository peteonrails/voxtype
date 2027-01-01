//! Sortformer diarization: one continuous speaker stream over a track.
//!
//! Sortformer keeps a cache of each speaker's earlier frames, so a voice
//! keeps its slot for the whole meeting and a half-second reply is judged
//! with the context around it. This backend feeds each chunk of a track to
//! a [`TurnSource`] (the engine's diarize stream) in timeline order and
//! labels transcript lines from the speech active during them. It cannot
//! create speakers: the model has a fixed number of slots.
//!
//! Without an embedder, slot `k` (from 0) is `SpeakerId::Auto(k)`. With one,
//! the [`l2`](super::l2) layer decides who each slot is: speakers that sound
//! alike merge (reported as renames), a slot whose voice changes to another
//! known speaker is rebound (reported as relabels of its recent lines), and
//! a fifth voice is reported as a notice. Speakers are then `Auto(n)` in
//! order of first label. [`super::hybrid::HybridDiarizer`] names either
//! `Remote n+1`.
//!
//! Two clocks:
//!
//! - the **stream clock**, the audio the model has been fed, which is where
//!   turns, L2 and everything kept here are timed;
//! - the **meeting timeline**, where chunks and lines are timed.
//!
//! A gap between chunks (a pause, a dropped silent chunk, a restart) is not
//! fed as silence: the stream continues and the offset between the clocks
//! grows by the gap, so the model never sees a splice as speech and no
//! compute goes to silence. A chunk that starts before the stream's end (a
//! chunk re-fed after a restore) has its already-fed part skipped.

use super::l2::{Event as L2Event, SpeakerEmbedder, L2};
use super::{DiarizedSegment, Diarizer, SpeakerId};
use crate::meeting::data::AudioSource;
use crate::meeting::TranscriptSegment;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard};

/// Sortformer runs on 16 kHz mono.
pub const SAMPLE_RATE: u64 = 16_000;

/// A line with no active speaker takes the one active nearest in time, if
/// it is this close.
const NEAREST_MS: u64 = 1_000;

/// How far back a rebind or an establishment may relabel lines: the ring's
/// span plus a chunk.
const RELABEL_MS: u64 = 150_000;

/// Turns kept: enough to relabel lines [`RELABEL_MS`] back.
const KEEP_MS: u64 = RELABEL_MS + NEAREST_MS + 30_000;

/// Shown once when a 4-slot Sortformer stream holds more voices than L2 can place.
pub const FIFTH_VOICE_NOTICE: &str =
    "More than four remote voices: some speakers may share a label";

/// Shown once when an 8-slot Nemotron-3 stream holds more voices than L2 can place.
pub const NINTH_VOICE_NOTICE: &str =
    "More than eight remote voices: some speakers may share a label";

fn overflow_notice_for(max_slots: usize) -> String {
    match max_slots {
        4 => FIFTH_VOICE_NOTICE.to_string(),
        8 => NINTH_VOICE_NOTICE.to_string(),
        n => format!("More than {n} remote voices: some speakers may share a label"),
    }
}

/// Version of the [`Snapshot`] format.
const SNAPSHOT_VERSION: u32 = 3;

/// One speaker's activity, from the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    /// Slot index from 0: Sortformer's speaker `k` is slot `k - 1`.
    pub slot: u32,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// What a feed returns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StreamUpdate {
    /// Stream time through which turns are final. It may trail the audio
    /// fed; the rest commits with the next feed.
    pub committed_ms: u64,
    /// Turns added or extended by this call, on the stream clock. A turn
    /// with the slot and start of one returned earlier replaces it.
    pub turns: Vec<Turn>,
}

/// A diarize stream: speaker turns from audio fed in order.
pub trait TurnSource: Send {
    /// Feed 16 kHz mono audio that continues the stream.
    fn feed(&mut self, pcm: &[f32]) -> Result<StreamUpdate, String>;
    /// The stream's state (speaker cache and carried audio), for a restart.
    fn snapshot(&self) -> Result<Vec<u8>, String>;
    /// Replace the state with one from [`TurnSource::snapshot`]. On error
    /// the state is unchanged.
    fn restore(&mut self, state: &[u8]) -> Result<(), String>;
}

/// Where the meeting timeline is relative to the stream clock, from
/// `stream_ms` on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Offset {
    stream_ms: u64,
    meeting_ms: u64,
}

/// A line labelled in the last [`RELABEL_MS`], on the stream clock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct RecentLine {
    id: u32,
    start_ms: u64,
    end_ms: u64,
    /// What labelled it: the slot, or with L2 the speaker.
    key: Option<u32>,
    /// The `Auto` number it was given.
    label: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Samples fed so far: the stream clock.
    fed: u64,
    /// The mapping from stream to meeting time, one entry per gap, oldest
    /// first. Empty until the first chunk.
    offsets: Vec<Offset>,
    /// Turns on the stream clock, by start.
    turns: Vec<Turn>,
    committed_ms: u64,
    /// Slot identity, with an embedder.
    l2: Option<L2>,
    /// Stream time through which L2 has run.
    l2_ms: u64,
    /// L2 speakers by `Auto` number, in order of first label; `None` for a
    /// number merged into another.
    auto: Vec<Option<usize>>,
    /// What labelled the previous line.
    last_key: Option<u32>,
    recent: VecDeque<RecentLine>,
    /// Audio from `l2_ms` on, for L2's embeddings. Never saved.
    #[serde(skip)]
    pcm: Vec<f32>,
    #[serde(skip)]
    relabels: Vec<(u32, u32)>,
    #[serde(skip)]
    merges: Vec<(u32, u32)>,
    #[serde(skip)]
    notice: Option<String>,
}

impl State {
    fn stream_ms(&self) -> u64 {
        self.fed * 1000 / SAMPLE_RATE
    }

    /// Meeting time of stream time `t`.
    fn to_meeting(&self, t: u64) -> u64 {
        let o = self
            .offsets
            .iter()
            .rev()
            .find(|o| o.stream_ms <= t)
            .or(self.offsets.first());
        match o {
            Some(o) => (t + o.meeting_ms).saturating_sub(o.stream_ms),
            None => t,
        }
    }

    /// Stream time of meeting time `m`. Meeting time inside a gap, which
    /// the stream never heard, lands on the splice.
    fn to_stream(&self, m: u64) -> u64 {
        let mut at = match self.offsets.first() {
            Some(o) => o,
            None => return m,
        };
        let mut next = None;
        for (i, o) in self.offsets.iter().enumerate() {
            if o.meeting_ms <= m {
                at = o;
                next = self.offsets.get(i + 1);
            }
        }
        let s = at.stream_ms + m.saturating_sub(at.meeting_ms);
        next.map_or(s, |n| s.min(n.stream_ms))
    }

    /// Line up a chunk starting at `chunk_start_ms` with the stream: a gap
    /// becomes offset, and returns how many leading samples were fed already.
    fn align(&mut self, chunk_start_ms: u64, len: usize) -> usize {
        let stream_ms = self.stream_ms();
        if self.offsets.is_empty() || chunk_start_ms > self.to_meeting(stream_ms) {
            self.offsets.push(Offset {
                stream_ms,
                meeting_ms: chunk_start_ms,
            });
            return 0;
        }
        let overlap = (self.to_meeting(stream_ms) - chunk_start_ms) * SAMPLE_RATE / 1000;
        (overlap as usize).min(len)
    }

    fn intake(&mut self, update: &StreamUpdate) {
        for turn in &update.turns {
            let end = turn.end_ms.max(turn.start_ms);
            match self
                .turns
                .iter_mut()
                .find(|t| t.slot == turn.slot && t.start_ms == turn.start_ms)
            {
                Some(existing) => existing.end_ms = existing.end_ms.max(end),
                None => self.turns.push(Turn {
                    end_ms: end,
                    ..*turn
                }),
            }
        }
        self.turns.sort_by_key(|t| (t.start_ms, t.slot));
        self.committed_ms = self.committed_ms.max(update.committed_ms);
    }

    /// Speech by label key near `[s, e)`: slots, or with L2 the speaker
    /// each slot was at the time (only once visible).
    fn activity(&self, s: u64, e: u64) -> Vec<Turn> {
        let near = |t: &Turn| t.end_ms + NEAREST_MS >= s && t.start_ms <= e + NEAREST_MS;
        let Some(l2) = &self.l2 else {
            return self.turns.iter().copied().filter(near).collect();
        };
        let mut out = Vec::new();
        for t in self.turns.iter().filter(|t| near(t)) {
            let mut edges = vec![t.start_ms];
            edges.extend(l2.rebinds_within(t.slot, t.start_ms, t.end_ms));
            edges.push(t.end_ms);
            for w in edges.windows(2) {
                if let Some(speaker) = l2.speaker_at(t.slot, w[0]) {
                    out.push(Turn {
                        slot: speaker as u32,
                        start_ms: w[0],
                        end_ms: w[1],
                    });
                }
            }
        }
        out
    }

    /// The previous line's key, after merges.
    fn resolve(&self, key: Option<u32>) -> Option<u32> {
        match (&self.l2, key) {
            (Some(l2), Some(k)) => Some(l2.resolve(k as usize) as u32),
            _ => key,
        }
    }

    /// The `Auto` number for a key, giving the next one to a new speaker.
    fn number(&mut self, key: u32) -> u32 {
        if self.l2.is_none() {
            return key;
        }
        let speaker = key as usize;
        match self.auto.iter().position(|&a| a == Some(speaker)) {
            Some(i) => i as u32,
            None => {
                self.auto.push(Some(speaker));
                (self.auto.len() - 1) as u32
            }
        }
    }

    /// Label a line on the stream clock: its key and how sure.
    fn label(&self, s: u64, e: u64, last: Option<u32>) -> (Option<u32>, f32) {
        label_line(&self.activity(s, e), s, e, self.resolve(last))
    }

    /// Apply what L2 found in the last stretch.
    fn apply(&mut self, events: Vec<L2Event>, backend_name: &str, max_slots: usize) {
        let mut relabel_from: Option<u64> = None;
        for e in events {
            match e {
                L2Event::Merge { drop, keep, sim } => {
                    tracing::info!(
                        "{backend_name} speakers {drop} and {keep} are one voice ({sim:.2})"
                    );
                    let d = self.auto.iter().position(|&a| a == Some(drop));
                    let k = self.auto.iter().position(|&a| a == Some(keep));
                    match (d, k) {
                        (Some(d), Some(k)) => {
                            self.auto[d] = None;
                            self.merges.push((d as u32, k as u32));
                            for line in &mut self.recent {
                                if line.label == Some(d as u32) {
                                    line.label = Some(k as u32);
                                }
                            }
                        }
                        // Only the dropped one was ever shown: it keeps its number.
                        (Some(d), None) => self.auto[d] = Some(keep),
                        _ => {}
                    }
                }
                L2Event::Rebind {
                    slot, from_ms, to, ..
                } => {
                    tracing::info!("{backend_name} slot {slot} is speaker {to} from {from_ms} ms");
                    relabel_from = Some(relabel_from.map_or(from_ms, |f| f.min(from_ms)));
                }
                L2Event::Establish { from_ms, .. } => {
                    relabel_from = Some(relabel_from.map_or(from_ms, |f| f.min(from_ms)));
                }
                L2Event::FifthVoice { slot, at_ms } => {
                    tracing::warn!(
                        "An extra remote voice shares {backend_name} slot {slot} from {at_ms} ms"
                    );
                    self.notice = Some(overflow_notice_for(max_slots));
                }
            }
        }
        if let Some(from) = relabel_from {
            self.relabel_since(from);
        }
    }

    /// Label again the recent lines that end after `from`.
    fn relabel_since(&mut self, from: u64) {
        let Some(first) = self.recent.iter().position(|l| l.end_ms > from) else {
            return;
        };
        let mut prev = first.checked_sub(1).and_then(|i| self.recent[i].key);
        for i in first..self.recent.len() {
            let (s, e) = (self.recent[i].start_ms, self.recent[i].end_ms);
            let (key, _) = self.label(s, e, prev);
            let label = key.map(|k| self.number(k));
            let line = &mut self.recent[i];
            if let Some(new) = label.filter(|_| label != line.label) {
                line.label = label;
                self.relabels.push((line.id, new));
            }
            line.key = key.or(line.key);
            prev = line.key;
        }
    }

    fn forget_before(&mut self, ms: u64) {
        self.turns.retain(|t| t.end_ms >= ms);
        while self
            .recent
            .front()
            .is_some_and(|l| l.end_ms + RELABEL_MS < self.stream_ms())
        {
            self.recent.pop_front();
        }
    }
}

/// Minimum overlap duration (ms) for an isolated single-word speaker change
/// sandwiched between two runs of the same speaker (`A -> B -> A`) to survive
/// as its own line when speaker `A` is not overlapping it.
const MIN_ISLAND_WORD_MS: u64 = 400;

/// Minimum overlap duration (ms) for a single-word boundary turn (`[B, A...]`
/// or `[...A, B]`) to split when the neighboring speaker `A` also overlaps
/// that word.
const MIN_BOUNDARY_OVERLAP_WORD_MS: u64 = 200;

/// Contiguous slice of a segment's words belonging to one speaker key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WordRun {
    key: u32,
    start_idx: usize,
    end_idx: usize,
}

fn overlap_for_slot(turns: &[Turn], slot: u32, start_ms: u64, end_ms: u64) -> u64 {
    let end_ms = end_ms.max(start_ms);
    turns
        .iter()
        .filter(|t| t.slot == slot)
        .map(|t| {
            t.end_ms
                .min(end_ms)
                .saturating_sub(t.start_ms.max(start_ms))
        })
        .sum()
}

fn dominant_overlap(turns: &[Turn], start_ms: u64, end_ms: u64) -> Option<(u32, u64)> {
    let end_ms = end_ms.max(start_ms);
    if end_ms == start_ms {
        return turns
            .iter()
            .filter(|t| t.start_ms <= start_ms && start_ms <= t.end_ms)
            .map(|t| t.slot)
            .min()
            .map(|slot| (slot, 0));
    }
    let mut active: Vec<(u32, u64)> = Vec::new();
    for t in turns {
        let overlap = t
            .end_ms
            .min(end_ms)
            .saturating_sub(t.start_ms.max(start_ms));
        if overlap == 0 {
            continue;
        }
        match active.iter_mut().find(|(s, _)| *s == t.slot) {
            Some((_, total)) => *total += overlap,
            None => active.push((t.slot, overlap)),
        }
    }
    active
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
}

fn distance_to_slot(turns: &[Turn], slot: u32, start_ms: u64, end_ms: u64) -> Option<u64> {
    let end_ms = end_ms.max(start_ms);
    turns
        .iter()
        .filter(|t| t.slot == slot)
        .map(|t| {
            if t.end_ms <= start_ms {
                start_ms - t.end_ms
            } else {
                t.start_ms.saturating_sub(end_ms)
            }
        })
        .min()
}

/// Partition a line's words into speaker runs when frame-level turns show a
/// real speaker change inside the line (#1300).
///
/// Each element of `word_spans` is `(stream_start_ms, stream_end_ms, wordless)`
/// where `wordless` is true for punctuation-only tokens that must stay attached
/// to their adjacent word. Returns `None` when no split should happen (fewer
/// than two words, fewer than two active speakers, or all switches were
/// suppressed as single-word jitter), leaving callers on the exact line-level
/// path.
fn word_speaker_runs(turns: &[Turn], word_spans: &[(u64, u64, bool)]) -> Option<Vec<WordRun>> {
    if word_spans.len() < 2 || turns.is_empty() {
        return None;
    }

    // Step 1: direct turn overlap per alphanumeric word.
    let direct: Vec<Option<u32>> = word_spans
        .iter()
        .map(|&(ws, we, wordless)| {
            if wordless {
                None
            } else {
                dominant_overlap(turns, ws, we).map(|(slot, _)| slot)
            }
        })
        .collect();

    // Step 2: only split when at least two distinct speakers have direct overlap.
    let mut first_spk: Option<u32> = None;
    let mut has_change = false;
    for &spk in &direct {
        if let Some(k) = spk {
            match first_spk {
                None => first_spk = Some(k),
                Some(first) if first != k => {
                    has_change = true;
                    break;
                }
                _ => {}
            }
        }
    }
    if !has_change {
        return None;
    }

    // Step 3: attribute unassigned words (pauses/dips) and punctuation tokens
    // cleanly to their nearest active speaker or neighbor.
    let mut assigned: Vec<u32> = Vec::with_capacity(word_spans.len());
    for i in 0..word_spans.len() {
        if let Some(k) = direct[i] {
            assigned.push(k);
            continue;
        }
        let left_k = direct[..i].iter().rev().flatten().copied().next();
        let right_k = direct[i + 1..].iter().flatten().copied().next();
        let (ws, we, wordless) = word_spans[i];
        let chosen = if wordless {
            left_k.or(right_k)
        } else {
            match (left_k, right_k) {
                (Some(l), Some(r)) if l == r => Some(l),
                (Some(l), None) => Some(l),
                (None, Some(r)) => Some(r),
                (Some(l), Some(r)) => {
                    let dl = distance_to_slot(turns, l, ws, we).unwrap_or(u64::MAX);
                    let dr = distance_to_slot(turns, r, ws, we).unwrap_or(u64::MAX);
                    match dl.cmp(&dr) {
                        std::cmp::Ordering::Less => Some(l),
                        std::cmp::Ordering::Greater => Some(r),
                        std::cmp::Ordering::Equal => {
                            let gap_left = i
                                .checked_sub(1)
                                .map_or(u64::MAX, |p| ws.saturating_sub(word_spans[p].1));
                            let gap_right = word_spans
                                .get(i + 1)
                                .map_or(u64::MAX, |n| n.0.saturating_sub(we));
                            if gap_right < gap_left {
                                Some(r)
                            } else {
                                Some(l)
                            }
                        }
                    }
                }
                (None, None) => None,
            }
        };
        assigned.push(chosen?);
    }

    // Step 4: coalesce adjacent words with the same speaker into runs.
    let mut runs: Vec<WordRun> = Vec::new();
    for (idx, &key) in assigned.iter().enumerate() {
        if let Some(last) = runs.last_mut().filter(|r| r.key == key) {
            last.end_idx = idx + 1;
        } else {
            runs.push(WordRun {
                key,
                start_idx: idx,
                end_idx: idx + 1,
            });
        }
    }

    // Step 5: suppress pathological single-word micro-jitter and boundary bleed.
    let coalesce = |runs: &mut Vec<WordRun>| {
        let mut merged: Vec<WordRun> = Vec::with_capacity(runs.len());
        for run in runs.drain(..) {
            if let Some(prev) = merged.last_mut().filter(|p| p.key == run.key) {
                prev.end_idx = run.end_idx;
            } else {
                merged.push(run);
            }
        }
        *runs = merged;
    };

    loop {
        let mut changed = false;
        for idx in 0..runs.len() {
            let run = runs[idx];
            let alnum_count = (run.start_idx..run.end_idx)
                .filter(|&w| !word_spans[w].2)
                .count();
            if alnum_count == 0 && runs.len() > 1 {
                let target = if idx > 0 { idx - 1 } else { idx + 1 };
                runs[idx].key = runs[target].key;
                changed = true;
                break;
            }
            if alnum_count != 1 || runs.len() < 2 {
                continue;
            }
            let rs = word_spans[run.start_idx].0;
            let re = word_spans[run.end_idx - 1].1.max(rs);
            if idx > 0 && idx + 1 < runs.len() && runs[idx - 1].key == runs[idx + 1].key {
                let outer_key = runs[idx - 1].key;
                let outer_overlap = overlap_for_slot(turns, outer_key, rs, re);
                let inner_overlap = overlap_for_slot(turns, run.key, rs, re);
                if outer_overlap > 0 || inner_overlap < MIN_ISLAND_WORD_MS {
                    runs[idx].key = outer_key;
                    changed = true;
                    break;
                }
            } else if idx == 0 || idx + 1 == runs.len() {
                let neighbor_idx = if idx == 0 { 1 } else { idx - 1 };
                let neighbor_key = runs[neighbor_idx].key;
                let neighbor_overlap = overlap_for_slot(turns, neighbor_key, rs, re);
                let this_overlap = overlap_for_slot(turns, run.key, rs, re);
                if neighbor_overlap > 0 && this_overlap < MIN_BOUNDARY_OVERLAP_WORD_MS {
                    runs[idx].key = neighbor_key;
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
        coalesce(&mut runs);
    }

    (runs.len() >= 2).then_some(runs)
}

/// The key a line from `start_ms` to `end_ms` goes to, and how sure.
///
/// The key active longest inside the line wins (ties to the lower key);
/// with none active, the key active nearest in time within [`NEAREST_MS`];
/// else the previous line's. Never a key no turn has used.
fn label_line(turns: &[Turn], start_ms: u64, end_ms: u64, last: Option<u32>) -> (Option<u32>, f32) {
    let end_ms = end_ms.max(start_ms);
    let mut active: Vec<(u32, u64)> = Vec::new();
    for t in turns {
        let overlap = t
            .end_ms
            .min(end_ms)
            .saturating_sub(t.start_ms.max(start_ms));
        if overlap == 0 {
            continue;
        }
        match active.iter_mut().find(|(s, _)| *s == t.slot) {
            Some((_, total)) => *total += overlap,
            None => active.push((t.slot, overlap)),
        }
    }
    if let Some(&(slot, total)) = active
        .iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
    {
        let span = (end_ms - start_ms).max(1);
        return (Some(slot), (total as f32 / span as f32).clamp(0.0, 1.0));
    }
    let distance = |t: &Turn| {
        if t.end_ms <= start_ms {
            start_ms - t.end_ms
        } else {
            t.start_ms.saturating_sub(end_ms)
        }
    };
    if let Some(t) = turns
        .iter()
        .filter(|t| distance(t) <= NEAREST_MS)
        .min_by_key(|t| (distance(t), t.slot))
    {
        return (Some(t.slot), 0.5);
    }
    (last, if last.is_some() { 0.3 } else { 0.0 })
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    backend: String,
    state: State,
    /// The stream's own state, base64.
    stream: String,
}

/// Streaming neural diarizer (Sortformer or Nemotron-3) over one track,
/// labelling lines by slot or, with an embedder, by speaker.
pub struct SortformerDiarizer {
    source: Mutex<Box<dyn TurnSource>>,
    embedder: Option<Mutex<Box<dyn SpeakerEmbedder>>>,
    /// Whether snapshots may hold L2's pooled fragments, which are raw
    /// audio: only when the meeting keeps its audio anyway.
    snapshot_audio: bool,
    backend_name: &'static str,
    max_slots: usize,
    state: Mutex<State>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl SortformerDiarizer {
    /// Slots as speakers, without slot identity (Sortformer, 4 slots).
    pub fn new(source: Box<dyn TurnSource>) -> Self {
        Self::new_for(source, "sortformer", 4)
    }

    /// Slots as speakers for a named neural diarizer (`"sortformer"` or `"nemotron3"`).
    pub fn new_for(
        source: Box<dyn TurnSource>,
        backend_name: &'static str,
        max_slots: usize,
    ) -> Self {
        Self {
            source: Mutex::new(source),
            embedder: None,
            snapshot_audio: false,
            backend_name,
            max_slots,
            state: Mutex::new(State::default()),
        }
    }

    /// With L2 slot identity on `embedder` (Sortformer, 4 slots).
    /// `snapshot_audio`: the meeting keeps its audio, so snapshots may carry
    /// pooled fragments too.
    pub fn with_identity(
        source: Box<dyn TurnSource>,
        embedder: Box<dyn SpeakerEmbedder>,
        snapshot_audio: bool,
    ) -> Self {
        Self::with_identity_for(source, embedder, snapshot_audio, "sortformer", 4)
    }

    /// With L2 slot identity on `embedder` for a named neural diarizer
    /// (`"sortformer"` or `"nemotron3"`) and speaker slot capacity.
    pub fn with_identity_for(
        source: Box<dyn TurnSource>,
        embedder: Box<dyn SpeakerEmbedder>,
        snapshot_audio: bool,
        backend_name: &'static str,
        max_slots: usize,
    ) -> Self {
        Self {
            source: Mutex::new(source),
            embedder: Some(Mutex::new(embedder)),
            snapshot_audio,
            backend_name,
            max_slots,
            state: Mutex::new(State {
                l2: Some(L2::default()),
                ..Default::default()
            }),
        }
    }

    /// Run L2 over what the stream committed since it last ran.
    fn identify(&self, state: &mut State) {
        let (Some(embedder), true) = (&self.embedder, state.l2.is_some()) else {
            return;
        };
        let (c0, c1) = (state.l2_ms, state.committed_ms);
        if c1 <= c0 {
            return;
        }
        let activity: Vec<(u32, u64, u64)> = state
            .turns
            .iter()
            .filter(|t| t.end_ms > c0 && t.start_ms < c1)
            .map(|t| (t.slot, t.start_ms.max(c0), t.end_ms.min(c1)))
            .collect();
        let n = (((c1 - c0) * SAMPLE_RATE / 1000) as usize).min(state.pcm.len());
        let pcm: Vec<f32> = state.pcm.drain(..n).collect();
        let mut embedder = lock(embedder);
        let l2 = state.l2.as_mut().expect("checked");
        let events = l2.chunk(c0, c1, &activity, &pcm, embedder.as_mut());
        state.l2_ms = c1;
        state.apply(events, self.backend_name, self.max_slots);
    }
}

impl Diarizer for SortformerDiarizer {
    fn diarize(
        &self,
        samples: &[f32],
        source: AudioSource,
        chunk_start_ms: u64,
        transcript_segments: &[TranscriptSegment],
    ) -> Vec<DiarizedSegment> {
        let mut segs = transcript_segments.to_vec();
        let mut next_id = segs
            .iter()
            .map(|s| s.id)
            .max()
            .map_or(0, |m| m.saturating_add(1));
        self.diarize_segments(samples, source, chunk_start_ms, &mut segs, &mut next_id)
    }

    fn diarize_segments(
        &self,
        samples: &[f32],
        _source: AudioSource,
        chunk_start_ms: u64,
        segments: &mut Vec<TranscriptSegment>,
        next_segment_id: &mut u32,
    ) -> Vec<DiarizedSegment> {
        let mut source = lock(&self.source);
        let mut state = lock(&self.state);
        let skip = state.align(chunk_start_ms, samples.len());
        let pcm = &samples[skip..];
        if !pcm.is_empty() {
            match source.feed(pcm) {
                Ok(update) => {
                    state.fed += pcm.len() as u64;
                    if state.l2.is_some() {
                        state.pcm.extend_from_slice(pcm);
                    }
                    state.intake(&update);
                }
                // Not fed: the stream clock stays put, so the next chunk is
                // a gap, and these lines get the nearest or previous voice.
                Err(e) => tracing::warn!("Sortformer could not take a chunk: {e}"),
            }
        }
        drop(source);
        self.identify(&mut state);

        let mut updated = Vec::with_capacity(segments.len());
        let mut out = Vec::with_capacity(segments.len());

        for seg in segments.iter() {
            let (s, e) = (state.to_stream(seg.start_ms), state.to_stream(seg.end_ms));
            let word_spans: Vec<(u64, u64, bool)> = seg
                .words
                .iter()
                .map(|w| {
                    let ws = state.to_stream(w.start_ms);
                    let we = state.to_stream(w.end_ms).max(ws);
                    let wordless = !w.text.chars().any(char::is_alphanumeric);
                    (ws, we, wordless)
                })
                .collect();
            let turns_s = word_spans
                .iter()
                .map(|w| w.0)
                .min()
                .map_or(s, |ws| ws.min(s));
            let turns_e = word_spans
                .iter()
                .map(|w| w.1)
                .max()
                .map_or(e, |we| we.max(e));
            let turns = state.activity(turns_s, turns_e);

            if let Some(runs) = word_speaker_runs(&turns, &word_spans) {
                for (run_idx, run) in runs.into_iter().enumerate() {
                    let sub_words = seg.words[run.start_idx..run.end_idx].to_vec();
                    let sub_text = crate::transcribe::lines::join_words(
                        sub_words.iter().map(|w| w.text.as_str()),
                    );
                    let sub_start_ms = sub_words.first().map_or(seg.start_ms, |w| w.start_ms);
                    let sub_end_ms = sub_words
                        .last()
                        .map_or(seg.end_ms, |w| w.end_ms)
                        .max(sub_start_ms);
                    let sub_id = if run_idx == 0 {
                        seg.id
                    } else {
                        let id = *next_segment_id;
                        *next_segment_id = next_segment_id.saturating_add(1);
                        id
                    };
                    let sub_s = state.to_stream(sub_start_ms);
                    let sub_e = state.to_stream(sub_end_ms).max(sub_s);
                    let key = run.key;
                    state.last_key = Some(key);
                    let label = state.number(key);
                    let span = (sub_e - sub_s).max(1);
                    let overlap = overlap_for_slot(&turns, key, sub_s, sub_e);
                    let confidence = if overlap > 0 {
                        (overlap as f32 / span as f32).clamp(0.0, 1.0)
                    } else {
                        0.5
                    };
                    state.recent.push_back(RecentLine {
                        id: sub_id,
                        start_ms: sub_s,
                        end_ms: sub_e,
                        key: Some(key),
                        label: Some(label),
                    });
                    let mut sub_seg = TranscriptSegment::new(
                        sub_id,
                        sub_start_ms,
                        sub_end_ms,
                        sub_text.clone(),
                        seg.chunk_id,
                    );
                    sub_seg.source = seg.source;
                    sub_seg.words = sub_words;
                    updated.push(sub_seg);
                    out.push(DiarizedSegment {
                        speaker: SpeakerId::Auto(label),
                        start_ms: sub_start_ms,
                        end_ms: sub_end_ms,
                        text: sub_text,
                        confidence,
                    });
                }
                continue;
            }

            let last = state.last_key;
            let (key, confidence) = label_line(&turns, s, e, state.resolve(last));
            if key.is_some() {
                state.last_key = key;
            }
            let label = key.map(|k| state.number(k));
            state.recent.push_back(RecentLine {
                id: seg.id,
                start_ms: s,
                end_ms: e,
                key,
                label,
            });
            updated.push(seg.clone());
            out.push(DiarizedSegment {
                speaker: label.map(SpeakerId::Auto).unwrap_or(SpeakerId::Unknown),
                start_ms: seg.start_ms,
                end_ms: seg.end_ms,
                text: seg.text.clone(),
                confidence,
            });
        }

        *segments = updated;
        let now = state.stream_ms();
        state.forget_before(now.saturating_sub(KEEP_MS));
        out
    }

    fn merge_similar_speakers(&self) -> Vec<(SpeakerId, SpeakerId)> {
        std::mem::take(&mut lock(&self.state).merges)
            .into_iter()
            .map(|(a, b)| (SpeakerId::Auto(a), SpeakerId::Auto(b)))
            .collect()
    }

    fn take_line_relabels(&self) -> Vec<(u32, SpeakerId)> {
        std::mem::take(&mut lock(&self.state).relabels)
            .into_iter()
            .map(|(id, n)| (id, SpeakerId::Auto(n)))
            .collect()
    }

    fn take_notice(&self) -> Option<String> {
        lock(&self.state).notice.take()
    }

    fn snapshot(&self) -> Option<Vec<u8>> {
        let source = lock(&self.source);
        let stream = match source.snapshot() {
            Ok(bytes) => base64::engine::general_purpose::STANDARD.encode(bytes),
            Err(e) => {
                tracing::warn!("Sortformer stream state not saved: {e}");
                return None;
            }
        };
        let mut state = lock(&self.state).clone();
        if !self.snapshot_audio {
            if let Some(l2) = state.l2.as_mut() {
                l2.forget_audio();
            }
        }
        serde_json::to_vec(&Snapshot {
            version: SNAPSHOT_VERSION,
            backend: self.name().to_string(),
            state,
            stream,
        })
        .ok()
    }

    fn restore(&self, snapshot: &[u8]) -> Result<(), String> {
        let parsed: Snapshot = serde_json::from_slice(snapshot)
            .map_err(|e| format!("unreadable speaker snapshot: {e}"))?;
        if parsed.backend != self.name() {
            return Err(format!(
                "snapshot is from the {} diarizer, not {}",
                parsed.backend,
                self.name()
            ));
        }
        if parsed.version != SNAPSHOT_VERSION {
            return Err(format!(
                "snapshot version {} is not {}",
                parsed.version, SNAPSHOT_VERSION
            ));
        }
        if parsed.state.l2.is_some() != self.embedder.is_some() {
            return Err("snapshot was taken with slot identity set differently".to_string());
        }
        let stream = base64::engine::general_purpose::STANDARD
            .decode(parsed.stream)
            .map_err(|e| format!("unreadable Sortformer stream state: {e}"))?;
        let mut source = lock(&self.source);
        source.restore(&stream)?;
        let mut state = parsed.state;
        // The audio after the last commit was not saved: L2 resumes there.
        state.l2_ms = state.l2_ms.max(state.committed_ms);
        *lock(&self.state) = state;
        Ok(())
    }

    /// The next chunk's later start already moves the offset; across a gap
    /// a silent line must not inherit the voice from before it.
    fn note_gap(&self, ms: u64) {
        if ms > 0 {
            lock(&self.state).last_key = None;
        }
    }

    fn describe(&self) -> String {
        if self.embedder.is_some() {
            self.backend_name.to_string()
        } else {
            format!("{}-slots", self.backend_name)
        }
    }

    fn name(&self) -> &'static str {
        self.backend_name
    }
}

/// The default Sortformer GGUF filename in the models directory (4 speakers, 80 ms).
pub const DEFAULT_MODEL: &str = "diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf";

/// The default Nemotron-3-Diarization GGUF filename in the models directory (8 speakers, 10 ms).
pub const DEFAULT_NEMOTRON3_MODEL: &str = "Nemotron-3-Diarization-Q8_0.gguf";

/// Neural streaming diarizer (Sortformer or Nemotron-3-Diarization) on voxasr.
///
/// After every feed it keeps the stream's state. A feed that fails (a lost
/// GPU, an engine error) loses that call's partial results, so the stream
/// is rebuilt from the kept state, on the CPU if the device was lost, and
/// the same audio is fed again.
pub struct NativeStream {
    path: String,
    choice: voxasr::device::Choice,
    threads: usize,
    params: voxasr::DiarizeParams,
    stream: voxasr::DiarizeStream,
    last_good: Vec<u8>,
}

impl NativeStream {
    /// Mode A, committing as much of each feed as the model's context
    /// allows. Works identically for Sortformer (4 speakers, 80 ms) and
    /// Nemotron-3-Diarization (8 speakers, 10 ms).
    pub fn open(
        path: &str,
        choice: voxasr::device::Choice,
        threads: usize,
    ) -> Result<Self, String> {
        let params = voxasr::DiarizeParams {
            mode: voxasr::DiarizeMode::OnFeed { min_chunk_ms: 0 },
            ..Default::default()
        };
        let model = crate::transcribe::native::shared_model(path, &choice, threads)?;
        if !model.is_diarizer() {
            return Err(format!(
                "{path} is not a neural diarization model (Sortformer or Nemotron-3)"
            ));
        }
        let stream = model.diarizer(params).map_err(|e| e.to_string())?;
        let last_good = stream.snapshot();
        tracing::info!(
            "Neural diarizer loaded on {} ({} speakers, {} ms frames)",
            model.device,
            stream.n_speakers(),
            stream.frame_ms()
        );
        Ok(Self {
            path: path.to_string(),
            choice,
            threads,
            params,
            stream,
            last_good,
        })
    }

    /// Number of speaker slots exposed by the loaded model (4 for Sortformer,
    /// 8 for Nemotron-3-Diarization).
    pub fn n_speakers(&self) -> usize {
        self.stream.n_speakers()
    }

    fn rebuild(&mut self, lost: bool) -> Result<(), String> {
        let choice = if lost {
            voxasr::device::Choice::Cpu
        } else {
            self.choice.clone()
        };
        let model = crate::transcribe::native::shared_model(&self.path, &choice, self.threads)?;
        let mut stream = model.diarizer(self.params).map_err(|e| e.to_string())?;
        stream.restore(&self.last_good).map_err(|e| e.to_string())?;
        self.stream = stream;
        Ok(())
    }
}

fn update_from(up: voxasr::DiarUpdate) -> StreamUpdate {
    StreamUpdate {
        committed_ms: up.committed_ms.max(0) as u64,
        turns: up
            .turns
            .into_iter()
            .map(|t| Turn {
                slot: t.slot,
                start_ms: t.t0_ms.max(0) as u64,
                end_ms: t.t1_ms.max(t.t0_ms).max(0) as u64,
            })
            .collect(),
    }
}

impl TurnSource for NativeStream {
    fn feed(&mut self, pcm: &[f32]) -> Result<StreamUpdate, String> {
        let up = match self.stream.feed(pcm) {
            Ok(up) => up,
            Err(e) => {
                let lost = e.device_lost() || self.stream.model().is_lost();
                tracing::warn!(
                    "Sortformer feed failed ({e}); feeding the chunk again on a fresh stream"
                );
                self.rebuild(lost)?;
                self.stream.feed(pcm).map_err(|e| e.to_string())?
            }
        };
        self.last_good = self.stream.snapshot();
        Ok(update_from(up))
    }

    fn snapshot(&self) -> Result<Vec<u8>, String> {
        Ok(self.stream.snapshot())
    }

    fn restore(&mut self, state: &[u8]) -> Result<(), String> {
        self.stream.restore(state).map_err(|e| e.to_string())?;
        self.last_good = state.to_vec();
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex as StdMutex};

    /// A scripted stream: speaker `slot` is active over each stream-time
    /// span in `script`. A feed commits all it was given less `lag_ms`
    /// (the model's right context), returns the scripted turns cut at that
    /// point, and records the stream time of every feed.
    pub(crate) struct FakeStream {
        script: Vec<Turn>,
        fed_ms: u64,
        lag_ms: u64,
        pub(crate) feeds: Arc<StdMutex<Vec<(u64, u64)>>>,
        fail_next: bool,
    }

    impl FakeStream {
        pub(crate) fn new(script: &[(u32, u64, u64)]) -> Self {
            Self {
                script: script
                    .iter()
                    .map(|&(slot, start_ms, end_ms)| Turn {
                        slot,
                        start_ms,
                        end_ms,
                    })
                    .collect(),
                fed_ms: 0,
                lag_ms: 0,
                feeds: Arc::default(),
                fail_next: false,
            }
        }

        fn lagging(mut self, lag_ms: u64) -> Self {
            self.lag_ms = lag_ms;
            self
        }
    }

    impl TurnSource for FakeStream {
        fn feed(&mut self, pcm: &[f32]) -> Result<StreamUpdate, String> {
            if std::mem::take(&mut self.fail_next) {
                return Err("device lost".into());
            }
            let from = self.fed_ms;
            let to = from + pcm.len() as u64 * 1000 / SAMPLE_RATE;
            self.feeds.lock().unwrap().push((from, to));
            self.fed_ms = to;
            let committed = to.saturating_sub(self.lag_ms);
            let turns = self
                .script
                .iter()
                .filter(|t| t.start_ms < committed && t.end_ms > from.saturating_sub(self.lag_ms))
                .map(|t| Turn {
                    slot: t.slot,
                    start_ms: t.start_ms,
                    end_ms: t.end_ms.min(committed),
                })
                .collect();
            Ok(StreamUpdate {
                committed_ms: committed,
                turns,
            })
        }

        fn snapshot(&self) -> Result<Vec<u8>, String> {
            Ok(self.fed_ms.to_le_bytes().to_vec())
        }

        fn restore(&mut self, state: &[u8]) -> Result<(), String> {
            let bytes: [u8; 8] = state.try_into().map_err(|_| "bad fake state".to_string())?;
            self.fed_ms = u64::from_le_bytes(bytes);
            Ok(())
        }
    }

    /// Voices by sample value: audio of value k/10 is voice `k`, an axis.
    struct Voices;

    impl SpeakerEmbedder for Voices {
        fn embed(&mut self, pcm: &[f32]) -> Result<Vec<f32>, String> {
            let k = (pcm.iter().sum::<f32>() / pcm.len().max(1) as f32 * 10.0).round() as usize;
            let mut v = vec![0.0; 8];
            v[k.min(7)] = 1.0;
            Ok(v)
        }
    }

    fn secs(s: f32) -> Vec<f32> {
        vec![0.0; (s * SAMPLE_RATE as f32) as usize]
    }

    /// Audio where voice `k` fills each `(k, from_ms, to_ms)` span.
    fn voiced(ms: u64, spans: &[(usize, u64, u64)]) -> Vec<f32> {
        let mut pcm = vec![0.0; (ms * SAMPLE_RATE / 1000) as usize];
        for &(k, a, b) in spans {
            for s in &mut pcm[(a * 16) as usize..(b * 16) as usize] {
                *s = k as f32 / 10.0;
            }
        }
        pcm
    }

    fn line(id: u32, start_ms: u64, end_ms: u64) -> TranscriptSegment {
        let mut seg = TranscriptSegment::new(id, start_ms, end_ms, format!("line {id}"), 0);
        seg.source = AudioSource::Loopback;
        seg
    }

    fn speakers(out: &[DiarizedSegment]) -> Vec<SpeakerId> {
        out.iter().map(|d| d.speaker.clone()).collect()
    }

    #[test]
    fn slots_become_auto_speakers_by_dominant_activity() {
        let stream = FakeStream::new(&[(0, 0, 4_000), (1, 3_500, 9_000), (0, 9_500, 10_000)]);
        let d = SortformerDiarizer::new(Box::new(stream));
        let out = d.diarize(
            &secs(10.0),
            AudioSource::Loopback,
            0,
            &[
                line(0, 200, 3_900),
                line(1, 3_600, 8_000),
                line(2, 9_400, 9_900),
            ],
        );
        assert_eq!(
            speakers(&out),
            vec![SpeakerId::Auto(0), SpeakerId::Auto(1), SpeakerId::Auto(0)]
        );
        assert!(out[1].confidence > 0.9, "{}", out[1].confidence);
    }

    #[test]
    fn a_line_with_no_activity_takes_the_nearest_slot_then_the_previous() {
        let turns = [
            Turn {
                slot: 2,
                start_ms: 1_000,
                end_ms: 2_000,
            },
            Turn {
                slot: 1,
                start_ms: 5_000,
                end_ms: 6_000,
            },
        ];
        assert_eq!(label_line(&turns, 2_500, 2_800, None).0, Some(2));
        assert_eq!(label_line(&turns, 4_200, 4_500, None).0, Some(1));
        // Over a second from anything: the previous line's slot.
        assert_eq!(label_line(&turns, 3_200, 3_400, Some(0)), (Some(0), 0.3));
        assert_eq!(label_line(&[], 0, 100, None), (None, 0.0));
    }

    #[test]
    fn gaps_become_offset_and_are_not_fed() {
        // The stream hears 10 s, then 10 s more; the meeting had a 30 s
        // gap between them.
        let stream = FakeStream::new(&[(0, 0, 10_000), (1, 10_000, 20_000)]);
        let feeds = stream.feeds.clone();
        let d = SortformerDiarizer::new(Box::new(stream));
        d.diarize(&secs(10.0), AudioSource::Loopback, 5_000, &[]);
        let out = d.diarize(
            &secs(10.0),
            AudioSource::Loopback,
            45_000,
            &[line(1, 46_000, 54_000)],
        );
        assert_eq!(speakers(&out), vec![SpeakerId::Auto(1)]);
        assert_eq!(*feeds.lock().unwrap(), vec![(0, 10_000), (10_000, 20_000)]);
        let state = d.state.lock().unwrap();
        assert_eq!(state.to_meeting(12_000), 47_000);
        assert_eq!(state.to_meeting(3_000), 8_000);
        assert_eq!(state.to_stream(47_000), 12_000);
        // Inside the gap: on the splice.
        assert_eq!(state.to_stream(30_000), 10_000);
    }

    #[test]
    fn a_turn_kept_open_across_a_gap_is_one_turn_on_the_stream() {
        let stream = FakeStream::new(&[(0, 8_000, 12_000)]);
        let d = SortformerDiarizer::new(Box::new(stream));
        d.diarize(&secs(10.0), AudioSource::Loopback, 0, &[]);
        let out = d.diarize(
            &secs(10.0),
            AudioSource::Loopback,
            20_000,
            &[line(0, 20_500, 21_500)],
        );
        assert_eq!(speakers(&out), vec![SpeakerId::Auto(0)]);
        let state = d.state.lock().unwrap();
        assert_eq!(
            state.turns,
            vec![Turn {
                slot: 0,
                start_ms: 8_000,
                end_ms: 12_000
            }]
        );
    }

    #[test]
    fn a_refed_chunk_feeds_only_what_is_new() {
        let stream = FakeStream::new(&[]);
        let feeds = stream.feeds.clone();
        let d = SortformerDiarizer::new(Box::new(stream));
        d.diarize(&secs(10.0), AudioSource::Loopback, 0, &[]);
        d.diarize(&secs(10.0), AudioSource::Loopback, 5_000, &[]);
        d.diarize(&secs(4.0), AudioSource::Loopback, 10_000, &[]);
        assert_eq!(*feeds.lock().unwrap(), vec![(0, 10_000), (10_000, 15_000)]);
    }

    #[test]
    fn a_failed_feed_is_a_gap_not_a_shifted_clock() {
        let script = [(0, 0, 5_000), (1, 5_000, 10_000)];
        let d = SortformerDiarizer::new(Box::new(FakeStream::new(&script)));
        d.diarize(&secs(5.0), AudioSource::Loopback, 0, &[]);
        {
            // Swap in a stream at the same clock whose next feed fails.
            let mut src = d.source.lock().unwrap();
            let mut fake = FakeStream::new(&script);
            fake.restore(&src.snapshot().unwrap()).unwrap();
            fake.fail_next = true;
            *src = Box::new(fake);
        }
        let lost = d.diarize(
            &secs(5.0),
            AudioSource::Loopback,
            5_000,
            &[line(0, 5_500, 6_000)],
        );
        // Nothing new heard: the previous voice is carried, not invented.
        assert_eq!(speakers(&lost), vec![SpeakerId::Auto(0)]);
        // The next chunk lands on stream time 5 s, at meeting time 10 s.
        let out = d.diarize(
            &secs(5.0),
            AudioSource::Loopback,
            10_000,
            &[line(1, 10_500, 14_000)],
        );
        assert_eq!(speakers(&out), vec![SpeakerId::Auto(1)]);
        assert_eq!(d.state.lock().unwrap().to_meeting(5_000), 10_000);
    }

    #[test]
    fn snapshot_and_restore_carry_on_with_the_same_slots() {
        let script = [(0, 0, 10_000), (1, 10_000, 20_000), (0, 20_000, 30_000)];
        let continuous = SortformerDiarizer::new(Box::new(FakeStream::new(&script)));
        let first = SortformerDiarizer::new(Box::new(FakeStream::new(&script)));
        for d in [&continuous, &first] {
            d.diarize(
                &secs(10.0),
                AudioSource::Loopback,
                0,
                &[line(0, 1_000, 9_000)],
            );
            d.diarize(
                &secs(10.0),
                AudioSource::Loopback,
                10_000,
                &[line(1, 11_000, 19_000)],
            );
        }
        let blob = first.snapshot().unwrap();

        let resumed = SortformerDiarizer::new(Box::new(FakeStream::new(&script)));
        resumed.restore(&blob).unwrap();
        // The restart lost 2 s of meeting time.
        resumed.note_gap(2_000);
        let a = continuous.diarize(
            &secs(10.0),
            AudioSource::Loopback,
            20_000,
            &[line(2, 20_500, 29_000)],
        );
        let b = resumed.diarize(
            &secs(10.0),
            AudioSource::Loopback,
            22_000,
            &[line(2, 22_500, 31_000)],
        );
        assert_eq!(speakers(&a), vec![SpeakerId::Auto(0)]);
        assert_eq!(speakers(&b), vec![SpeakerId::Auto(0)]);
    }

    #[test]
    fn a_foreign_or_corrupt_snapshot_leaves_the_state_alone() {
        let d = SortformerDiarizer::new(Box::new(FakeStream::new(&[(0, 0, 5_000)])));
        d.diarize(&secs(5.0), AudioSource::Loopback, 0, &[]);
        let before = d.state.lock().unwrap().clone();
        assert!(d.restore(b"not json").is_err());
        let hybrid = br#"{"version":2,"backend":"hybrid","state":{},"stream":""}"#;
        assert!(d.restore(hybrid).unwrap_err().contains("hybrid"));
        assert_eq!(*d.state.lock().unwrap(), before);
    }

    #[test]
    fn hybrid_names_the_slots_remote_k() {
        let stream = FakeStream::new(&[(0, 0, 5_000), (1, 5_000, 10_000)]);
        let hybrid = super::super::hybrid::HybridDiarizer::new(Box::new(SortformerDiarizer::new(
            Box::new(stream),
        )));
        let out = hybrid.diarize(
            &secs(10.0),
            AudioSource::Loopback,
            0,
            &[line(0, 500, 4_500), line(1, 5_500, 9_500)],
        );
        let names: Vec<String> = out.iter().map(|d| d.speaker.display_name()).collect();
        assert_eq!(names, vec!["Remote 1", "Remote 2"]);
        // Status names what runs: Sortformer without voice identity here.
        assert_eq!(hybrid.describe(), "hybrid+sortformer-slots");
        let snap = hybrid
            .snapshot()
            .expect("hybrid carries the sortformer snapshot");
        assert!(String::from_utf8_lossy(&snap).contains("\"sortformer\""));
    }

    // ---- with L2 -----------------------------------------------------------

    /// 30 s chunks of a call where voice A is in slot 0 and voice B in
    /// slot 1, each talking 10 s per chunk.
    /// A scripted stream's spans and each chunk's audio.
    type Call = (Vec<(u32, u64, u64)>, Vec<Vec<f32>>);

    fn two_voices(chunks: u64) -> Call {
        let mut script = Vec::new();
        let mut pcm = Vec::new();
        for c in 0..chunks {
            let c0 = c * 30_000;
            script.push((0, c0 + 1_000, c0 + 11_000));
            script.push((1, c0 + 15_000, c0 + 25_000));
            pcm.push(voiced(30_000, &[(1, 1_000, 11_000), (2, 15_000, 25_000)]));
        }
        (script, pcm)
    }

    #[test]
    fn with_identity_slots_stay_hidden_until_embedded_then_relabel_back() {
        let (script, pcm) = two_voices(2);
        let d = SortformerDiarizer::with_identity(
            Box::new(FakeStream::new(&script)),
            Box::new(Voices),
            false,
        );
        assert_eq!(d.describe(), "sortformer");
        let out = d.diarize(
            &pcm[0],
            AudioSource::Loopback,
            0,
            &[line(0, 1_500, 10_000), line(1, 16_000, 24_000)],
        );
        // Both slots were embedded in this chunk: established at once.
        assert_eq!(speakers(&out), vec![SpeakerId::Auto(0), SpeakerId::Auto(1)]);
        let out = d.diarize(
            &pcm[1],
            AudioSource::Loopback,
            30_000,
            &[line(2, 31_500, 40_000), line(3, 46_000, 54_000)],
        );
        assert_eq!(speakers(&out), vec![SpeakerId::Auto(0), SpeakerId::Auto(1)]);
        assert!(d.take_line_relabels().is_empty());
        assert!(d.merge_similar_speakers().is_empty());
    }

    #[test]
    fn with_identity_turns_commit_late_and_l2_keys_on_committed_time() {
        let (script, pcm) = two_voices(2);
        let stream = FakeStream::new(&script).lagging(160);
        let d = SortformerDiarizer::with_identity(Box::new(stream), Box::new(Voices), false);
        d.diarize(&pcm[0], AudioSource::Loopback, 0, &[line(0, 1_500, 10_000)]);
        assert_eq!(d.state.lock().unwrap().l2_ms, 29_840);
        d.diarize(&pcm[1], AudioSource::Loopback, 30_000, &[]);
        let state = d.state.lock().unwrap();
        assert_eq!(state.l2_ms, 59_840);
        // L2 kept only the audio it has not run over.
        assert_eq!(state.pcm.len(), 160 * 16);
    }

    #[test]
    fn one_voice_moved_to_a_second_slot_is_merged_back_as_a_rename() {
        // Voice A speaks in slot 0 for two chunks, then Sortformer moves it
        // to slot 1 for two more.
        let mut script = Vec::new();
        let mut pcm = Vec::new();
        for c in 0..4u64 {
            let c0 = c * 30_000;
            let slot = if c < 2 { 0 } else { 1 };
            script.push((slot, c0 + 1_000, c0 + 11_000));
            // In its first chunk the new slot speaks once: shown, not merged.
            if c != 2 {
                script.push((slot, c0 + 15_000, c0 + 25_000));
            }
            pcm.push(voiced(30_000, &[(1, 1_000, 11_000), (1, 15_000, 25_000)]));
        }
        let d = SortformerDiarizer::with_identity(
            Box::new(FakeStream::new(&script)),
            Box::new(Voices),
            false,
        );
        let mut labels = Vec::new();
        let mut merges = Vec::new();
        for (c, chunk) in pcm.iter().enumerate() {
            let c0 = c as u64 * 30_000;
            labels.extend(speakers(&d.diarize(
                chunk,
                AudioSource::Loopback,
                c0,
                &[line(c as u32, c0 + 2_000, c0 + 10_000)],
            )));
            merges.extend(d.merge_similar_speakers());
        }
        // Slot 1 shows as a second speaker until it has two observations,
        // then merges into the first; the rename covers its lines.
        assert_eq!(
            labels[..3],
            [SpeakerId::Auto(0), SpeakerId::Auto(0), SpeakerId::Auto(1)]
        );
        assert_eq!(merges, vec![(SpeakerId::Auto(1), SpeakerId::Auto(0))]);
        assert_eq!(labels[3], SpeakerId::Auto(0));
    }

    #[test]
    fn a_rebound_slot_relabels_its_recent_lines() {
        // A in slot 0, B in slot 1 for four chunks; then slot 1 carries A.
        let mut script = Vec::new();
        let mut pcm = Vec::new();
        for c in 0..6u64 {
            let c0 = c * 30_000;
            if c < 4 {
                script.push((0, c0 + 1_000, c0 + 11_000));
                script.push((1, c0 + 15_000, c0 + 25_000));
                pcm.push(voiced(30_000, &[(1, 1_000, 11_000), (2, 15_000, 25_000)]));
            } else {
                script.push((1, c0 + 1_000, c0 + 11_000));
                script.push((1, c0 + 15_000, c0 + 25_000));
                pcm.push(voiced(30_000, &[(1, 1_000, 11_000), (1, 15_000, 25_000)]));
            }
        }
        let d = SortformerDiarizer::with_identity(
            Box::new(FakeStream::new(&script)),
            Box::new(Voices),
            false,
        );
        let mut relabels = Vec::new();
        let mut last = Vec::new();
        for (c, chunk) in pcm.iter().enumerate() {
            let c0 = c as u64 * 30_000;
            last = speakers(&d.diarize(
                chunk,
                AudioSource::Loopback,
                c0,
                &[line(c as u32, c0 + 2_000, c0 + 10_000)],
            ));
            relabels.extend(d.take_line_relabels());
        }
        // The line from chunk 4 was B's slot when labelled; L2 then found
        // A's voice there and gave it back to A.
        assert_eq!(relabels, vec![(4, SpeakerId::Auto(0))]);
        assert_eq!(last, vec![SpeakerId::Auto(0)]);
    }

    #[test]
    fn a_fifth_voice_raises_one_notice() {
        let mut script = Vec::new();
        let mut pcm = Vec::new();
        for c in 0..7u64 {
            let c0 = c * 30_000;
            script.push((0, c0 + 1_000, c0 + 11_000));
            script.push((1, c0 + 15_000, c0 + 25_000));
            let a = if c < 4 { 1 } else { 5 };
            pcm.push(voiced(30_000, &[(a, 1_000, 11_000), (2, 15_000, 25_000)]));
        }
        let d = SortformerDiarizer::with_identity(
            Box::new(FakeStream::new(&script)),
            Box::new(Voices),
            false,
        );
        let mut notices = Vec::new();
        for (c, chunk) in pcm.iter().enumerate() {
            d.diarize(chunk, AudioSource::Loopback, c as u64 * 30_000, &[]);
            notices.extend(d.take_notice());
        }
        assert_eq!(notices, vec![FIFTH_VOICE_NOTICE.to_string()]);
    }

    #[test]
    fn snapshots_keep_pooled_audio_only_when_the_meeting_keeps_audio() {
        // A slot that only ever speaks in short fragments: its pool holds audio.
        let script = [(0, 1_000, 1_500), (0, 5_000, 5_600)];
        let pcm = voiced(30_000, &[(3, 1_000, 1_500), (3, 5_000, 5_600)]);
        for keep in [false, true] {
            let d = SortformerDiarizer::with_identity(
                Box::new(FakeStream::new(&script)),
                Box::new(Voices),
                keep,
            );
            d.diarize(&pcm, AudioSource::Loopback, 0, &[]);
            let snap = String::from_utf8(d.snapshot().unwrap()).unwrap();
            let v: serde_json::Value = serde_json::from_str(&snap).unwrap();
            let pool = &v["state"]["l2"]["pools"]["0"]["pcm"];
            assert_eq!(
                pool.as_array().is_some_and(|a| !a.is_empty()),
                keep,
                "{keep}: {pool}"
            );
        }
    }

    #[test]
    fn with_identity_snapshot_and_restore_match_a_continuous_run() {
        let (script, pcm) = two_voices(4);
        let continuous = SortformerDiarizer::with_identity(
            Box::new(FakeStream::new(&script)),
            Box::new(Voices),
            true,
        );
        let first = SortformerDiarizer::with_identity(
            Box::new(FakeStream::new(&script)),
            Box::new(Voices),
            true,
        );
        let lines = |c: u64| {
            [
                line(c as u32 * 2, c * 30_000 + 2_000, c * 30_000 + 10_000),
                line(c as u32 * 2 + 1, c * 30_000 + 16_000, c * 30_000 + 24_000),
            ]
        };
        for c in 0..2u64 {
            continuous.diarize(
                &pcm[c as usize],
                AudioSource::Loopback,
                c * 30_000,
                &lines(c),
            );
            first.diarize(
                &pcm[c as usize],
                AudioSource::Loopback,
                c * 30_000,
                &lines(c),
            );
        }
        let resumed = SortformerDiarizer::with_identity(
            Box::new(FakeStream::new(&script)),
            Box::new(Voices),
            true,
        );
        resumed.restore(&first.snapshot().unwrap()).unwrap();
        for c in 2..4u64 {
            let a = continuous.diarize(
                &pcm[c as usize],
                AudioSource::Loopback,
                c * 30_000,
                &lines(c),
            );
            let b = resumed.diarize(
                &pcm[c as usize],
                AudioSource::Loopback,
                c * 30_000,
                &lines(c),
            );
            assert_eq!(speakers(&a), speakers(&b));
        }
        assert_eq!(
            continuous.state.lock().unwrap().l2,
            resumed.state.lock().unwrap().l2
        );
    }

    #[test]
    fn nemotron3_supports_eight_speaker_slots_distinct_identity_and_crowd_threshold() {
        let script: Vec<(u32, u64, u64)> = (0..8u32)
            .map(|slot| (slot, slot as u64 * 1_000, (slot as u64 + 1) * 1_000))
            .collect();
        let lines: Vec<TranscriptSegment> = (0..8u32)
            .map(|slot| {
                line(
                    slot,
                    slot as u64 * 1_000 + 100,
                    (slot as u64 + 1) * 1_000 - 100,
                )
            })
            .collect();

        let n3 = SortformerDiarizer::new_for(Box::new(FakeStream::new(&script)), "nemotron3", 8);
        assert_eq!(n3.name(), "nemotron3");
        assert_eq!(n3.describe(), "nemotron3-slots");

        let out = n3.diarize(&secs(8.0), AudioSource::Loopback, 0, &lines);
        assert_eq!(
            speakers(&out),
            (0..8).map(SpeakerId::Auto).collect::<Vec<_>>()
        );

        // Snapshot isolation: a nemotron3 snapshot must not restore into sortformer.
        let snap = n3.snapshot().expect("nemotron3 snapshot");
        let sf = SortformerDiarizer::new(Box::new(FakeStream::new(&script)));
        assert!(sf.restore(&snap).unwrap_err().contains("nemotron3"));

        // Hybrid wrapper reports hybrid+nemotron3-slots.
        let hybrid = super::super::hybrid::HybridDiarizer::new(Box::new(
            SortformerDiarizer::new_for(Box::new(FakeStream::new(&script)), "nemotron3", 8),
        ));
        assert_eq!(hybrid.describe(), "hybrid+nemotron3-slots");

        // Crowd triggers for 8-slot Nemotron-3 keep 5..=8 speakers on neural
        // diarization and only switch to ECAPA once 9+ voices persist.
        let mut triggers = super::super::crowd::Triggers::default();
        let eight_speakers = vec![20_000u64; 8];
        for _ in 0..5 {
            assert_eq!(
                triggers.step_with_thresholds(&eight_speakers, false, 9, 8),
                None
            );
        }
        let nine_speakers = vec![20_000u64; 9];
        assert_eq!(
            triggers.step_with_thresholds(&nine_speakers, false, 9, 8),
            None
        );
        assert_eq!(
            triggers.step_with_thresholds(&nine_speakers, false, 9, 8),
            None
        );
        assert_eq!(
            triggers.step_with_thresholds(&nine_speakers, false, 9, 8),
            Some(super::super::crowd::Reason::Crowd)
        );
    }

    // ---- word-level speaker change splitting (#1300) -----------------------

    fn timed_line(id: u32, words: &[(&str, u64, u64)]) -> TranscriptSegment {
        use crate::meeting::data::SegmentWord;
        let start_ms = words.first().map_or(0, |w| w.1);
        let end_ms = words.last().map_or(0, |w| w.2);
        let text = crate::transcribe::lines::join_words(words.iter().map(|w| w.0));
        let mut seg = TranscriptSegment::new(id, start_ms, end_ms, text, 0);
        seg.source = AudioSource::Loopback;
        seg.words = words
            .iter()
            .map(|&(t, s, e)| SegmentWord {
                text: t.to_string(),
                start_ms: s,
                end_ms: e,
            })
            .collect();
        seg
    }

    /// Issue #1300: two remote speakers inside one unpunctuated line with a
    /// < 500 ms pause split cleanly at the speaker boundary, preserving every
    /// word once in order with accurate timestamps; without word timings the
    /// exact same input stays a single line-level segment.
    #[test]
    fn unpunctuated_speaker_handoff_splits_when_word_timings_are_present() {
        let script = [(0, 0, 2_000), (1, 2_100, 3_500)];
        let handoff_words = [
            ("Can", 100, 400),
            ("you", 420, 680),
            ("deploy", 700, 1_200),
            ("today", 1_220, 1_900),
            ("yes", 2_150, 2_500),
            ("I", 2_520, 2_700),
            ("can", 2_720, 3_200),
        ];

        // With word timings: splits into two correctly labelled lines.
        let d = SortformerDiarizer::new(Box::new(FakeStream::new(&script)));
        let mut segs = vec![timed_line(4, &handoff_words)];
        let mut next_id = 5;
        let out = d.diarize_segments(
            &secs(4.0),
            AudioSource::Loopback,
            0,
            &mut segs,
            &mut next_id,
        );

        assert_eq!(out.len(), 2);
        assert_eq!(segs.len(), 2);
        assert_eq!(next_id, 6);
        assert_eq!(
            out.iter()
                .map(|s| (s.speaker.clone(), s.text.as_str(), s.start_ms, s.end_ms))
                .collect::<Vec<_>>(),
            vec![
                (SpeakerId::Auto(0), "Can you deploy today", 100, 1_900),
                (SpeakerId::Auto(1), "yes I can", 2_150, 3_200),
            ]
        );
        assert_eq!(segs[0].id, 4);
        assert_eq!(segs[1].id, 5);
        // Every word survives once, in order.
        let surviving: Vec<&str> = out.iter().flat_map(|s| s.text.split_whitespace()).collect();
        let expected: Vec<&str> = handoff_words.iter().map(|w| w.0).collect();
        assert_eq!(surviving, expected);

        // Without word timings: existing line-level behavior preserved verbatim.
        let d_plain = SortformerDiarizer::new(Box::new(FakeStream::new(&script)));
        let mut plain_seg = timed_line(4, &handoff_words);
        plain_seg.words.clear();
        let plain_out = d_plain.diarize(&secs(4.0), AudioSource::Loopback, 0, &[plain_seg]);
        assert_eq!(plain_out.len(), 1);
        assert_eq!(plain_out[0].speaker, SpeakerId::Auto(0));
        assert_eq!(plain_out[0].text, "Can you deploy today yes I can");
        assert_eq!(plain_out[0].start_ms, 100);
        assert_eq!(plain_out[0].end_ms, 3_200);
    }

    /// Standalone punctuation stays attached to the preceding word and gap
    /// words without direct turn overlap attach to the closer speaker turn.
    #[test]
    fn gap_words_and_punctuation_stay_with_their_speaker() {
        let script = [(0, 0, 1_500), (1, 2_200, 3_400)];
        let d = SortformerDiarizer::new(Box::new(FakeStream::new(&script)));
        let seg = timed_line(
            0,
            &[
                ("Can", 100, 400),
                ("you", 420, 700),
                ("deploy", 720, 1_400),
                // Falls in the dip after slot 0 ends (50 ms away vs 400 ms from slot 1).
                ("today", 1_550, 1_800),
                (",", 1_800, 1_820),
                ("yes", 2_200, 2_550),
                ("sure", 2_580, 3_100),
            ],
        );
        let out = d.diarize(&secs(4.0), AudioSource::Loopback, 0, &[seg]);
        assert_eq!(
            out.iter()
                .map(|s| (s.speaker.clone(), s.text.as_str(), s.start_ms, s.end_ms))
                .collect::<Vec<_>>(),
            vec![
                (SpeakerId::Auto(0), "Can you deploy today,", 100, 1_820),
                (SpeakerId::Auto(1), "yes sure", 2_200, 3_100),
            ]
        );
    }

    /// Brief single-word micro-jitter inside a speaker's sentence and tiny
    /// boundary bleed do not shatter a single turn into fragments, while a
    /// clean single-word reply at the end of a line still splits.
    #[test]
    fn micro_jitter_is_suppressed_while_clean_short_reply_splits() {
        // Mid-sentence 1-word flicker (180 ms blip in slot 1 while slot 0 dips).
        let jitter_script = [(0, 0, 980), (1, 1_000, 1_180), (0, 1_220, 2_500)];
        let d_jitter = SortformerDiarizer::new(Box::new(FakeStream::new(&jitter_script)));
        let jitter_seg = timed_line(
            0,
            &[
                ("We", 100, 400),
                ("should", 420, 900),
                ("ship", 1_000, 1_180),
                ("it", 1_220, 1_500),
                ("today", 1_520, 2_200),
            ],
        );
        let out = d_jitter.diarize(&secs(3.0), AudioSource::Loopback, 0, &[jitter_seg]);
        assert_eq!(out.len(), 1, "1-word flicker should stay one line: {out:?}");
        assert_eq!(out[0].speaker, SpeakerId::Auto(0));
        assert_eq!(out[0].text, "We should ship it today");

        // Tiny trailing boundary bleed (slot 0 still overlaps "today", slot 1 < 200 ms).
        let bleed_script = [(0, 0, 1_900), (1, 1_900, 2_500)];
        let d_bleed = SortformerDiarizer::new(Box::new(FakeStream::new(&bleed_script)));
        let bleed_seg = timed_line(
            0,
            &[
                ("Can", 100, 400),
                ("you", 420, 700),
                ("deploy", 720, 1_400),
                ("today", 1_820, 2_020),
            ],
        );
        let out = d_bleed.diarize(&secs(3.0), AudioSource::Loopback, 0, &[bleed_seg]);
        assert_eq!(
            out.len(),
            1,
            "tiny boundary bleed should not split: {out:?}"
        );
        assert_eq!(out[0].speaker, SpeakerId::Auto(0));

        // Clean single-word reply with no overlap from the first speaker splits.
        let reply_script = [(0, 0, 1_800), (1, 2_000, 2_500)];
        let d_reply = SortformerDiarizer::new(Box::new(FakeStream::new(&reply_script)));
        let reply_seg = timed_line(
            0,
            &[
                ("Ready", 200, 700),
                ("to", 720, 900),
                ("go", 950, 1_600),
                ("yes", 2_000, 2_400),
            ],
        );
        let out = d_reply.diarize(&secs(3.0), AudioSource::Loopback, 0, &[reply_seg]);
        assert_eq!(
            out.iter()
                .map(|s| (s.speaker.clone(), s.text.as_str()))
                .collect::<Vec<_>>(),
            vec![
                (SpeakerId::Auto(0), "Ready to go"),
                (SpeakerId::Auto(1), "yes"),
            ]
        );
    }

    /// Hybrid + CrowdPolicy + Sortformer keeps split lines aligned with unique
    /// IDs on loopback and never splits microphone lines.
    #[test]
    fn hybrid_and_crowd_preserve_split_remote_lines_and_unique_ids() {
        let script = [(0, 0, 2_000), (1, 2_100, 3_500)];
        let l2 = Box::new(SortformerDiarizer::new(Box::new(FakeStream::new(&script))));
        let shadow = Box::new(super::super::simple::SimpleDiarizer::new());
        let crowd = Box::new(super::super::crowd::CrowdPolicy::new(l2, shadow));
        let hybrid = super::super::hybrid::HybridDiarizer::new(crowd);

        let handoff = timed_line(
            10,
            &[
                ("Can", 100, 400),
                ("you", 420, 680),
                ("deploy", 700, 1_200),
                ("today", 1_220, 1_900),
                ("yes", 2_150, 2_500),
                ("I", 2_520, 2_700),
                ("can", 2_720, 3_200),
            ],
        );
        let mut segs = vec![handoff.clone()];
        let mut next_id = 11;
        let out = hybrid.diarize_segments(
            &secs(4.0),
            AudioSource::Loopback,
            0,
            &mut segs,
            &mut next_id,
        );
        assert_eq!(next_id, 12);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].id, 10);
        assert_eq!(segs[1].id, 11);
        assert_eq!(
            out.iter()
                .map(|d| (d.speaker.display_name(), d.text.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("Remote 1".to_string(), "Can you deploy today"),
                ("Remote 2".to_string(), "yes I can"),
            ]
        );

        // Microphone track is always "You" and never splits.
        let mut mic_seg = handoff;
        mic_seg.source = AudioSource::Microphone;
        let mut mic_segs = vec![mic_seg];
        let mut mic_next = 20;
        let mic_out = hybrid.diarize_segments(
            &secs(4.0),
            AudioSource::Microphone,
            0,
            &mut mic_segs,
            &mut mic_next,
        );
        assert_eq!(mic_out.len(), 1);
        assert_eq!(mic_segs.len(), 1);
        assert_eq!(mic_next, 20);
        assert_eq!(mic_out[0].speaker, SpeakerId::You);
    }
}
