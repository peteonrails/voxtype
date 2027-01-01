//! Crowded meetings: hand the remote labels to fixed ECAPA clustering.
//!
//! Sortformer has four slots, so on a call with five or more remote voices
//! some voices share a slot and L2 can only flag it. Fixed ECAPA clustering
//! (the `ml` backend) has no such cap and is about twice as accurate there,
//! but several times worse on 1:1 calls. So it runs from the start as a
//! hidden **shadow** beside L2: its labels are kept per line, not shown.
//!
//! The meeting switches to the shadow once, and never back, when either:
//!
//! - **crowd:** after [`CROWD_MIN_MS`] of remote speech, [`CROWD_N`] shadow
//!   speakers each hold at least [`SHARE`] of it and [`CROWD_SPK_MS`], at
//!   the end of [`CROWD_PERSIST`] chunks in a row;
//! - **flag:** from L2's first fifth-voice flag on, the shadow holds
//!   [`FLAG_N`] speakers with [`SHARE`] each at the end of
//!   [`FLAG_PERSIST`] chunks in a row. Until then the flag only shows its
//!   note: a late extra voice in a 1:1 (a video playing) must not hand the
//!   call to ECAPA.
//!
//! The persistence (v3) keeps a four-voice meeting that meets a rule for
//! one chunk, or raises one spurious flag, on L2.
//!
//! On a switch every remote line, earlier ones included, takes its shadow
//! label (the meeting skips lines moved by hand), each shadow speaker named
//! after the L2 speaker it shares most lines with, one to one. L2 then
//! stops, and the shadow labels the rest of the meeting.
//!
//! From diar-eval's `L2-SPEC.md` section 11 (v3) and `l2/trigger_rules.py`.

use super::{DiarizedSegment, Diarizer, SpeakerId};
use crate::meeting::data::AudioSource;
use crate::meeting::TranscriptSegment;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

/// Remote speech before the crowd trigger may fire.
pub const CROWD_MIN_MS: u64 = 120_000;
/// Shadow speakers that make a crowd.
pub const CROWD_N: usize = 5;
/// Each of them has said at least this much.
pub const CROWD_SPK_MS: u64 = 15_000;
/// ... and holds at least this share of the remote speech.
pub const SHARE: f64 = 0.05;
/// Chunks in a row the crowd condition must hold.
pub const CROWD_PERSIST: u32 = 3;
/// Shadow speakers that must back up L2's fifth-voice flag...
pub const FLAG_N: usize = 4;
/// ... for this many chunks in a row.
pub const FLAG_PERSIST: u32 = 2;

/// Version of the [`Snapshot`] format.
const SNAPSHOT_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    /// Five or more voices.
    Crowd,
    /// L2's fifth-voice flag, backed by the shadow.
    Flag,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Line {
    id: u32,
    start_ms: u64,
    ms: u64,
    /// L2's `Auto` number, following its renames and relabels.
    l2: Option<u32>,
    /// The shadow's, following its merges; an unlabelled line takes the
    /// previous line's, as the hybrid backend does.
    shadow: Option<u32>,
    /// What the meeting was given.
    shown: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct State {
    lines: Vec<Line>,
    /// When and why the shadow took over.
    switched: Option<(u64, Reason)>,
    /// After the switch: shadow speaker to the number shown.
    names: HashMap<u32, u32>,
    /// The next number for a shadow speaker with no L2 counterpart.
    next_number: u32,
    last_shadow: Option<u32>,
    #[serde(default)]
    triggers: Triggers,
    #[serde(skip)]
    relabels: Vec<(u32, u32)>,
    #[serde(skip)]
    merges: Vec<(u32, u32)>,
    #[serde(skip)]
    notice: Option<String>,
}

impl State {
    /// Each shadow speaker's line time so far, after its merges.
    fn shadow_ms(&self) -> HashMap<u32, u64> {
        let mut per: HashMap<u32, u64> = HashMap::new();
        for l in &self.lines {
            if let Some(s) = l.shadow {
                *per.entry(s).or_default() += l.ms;
            }
        }
        per
    }

    /// Name each shadow speaker after the L2 speaker it shares most lines
    /// with, one to one; the rest get new numbers.
    fn name_shadow_speakers(&mut self) {
        let mut shared: HashMap<(u32, u32), usize> = HashMap::new();
        let mut order: Vec<(u32, u32)> = Vec::new();
        for l in &self.lines {
            if let (Some(s), Some(n)) = (l.shadow, l.l2) {
                let c = shared.entry((s, n)).or_default();
                if *c == 0 {
                    order.push((s, n));
                }
                *c += 1;
            }
        }
        // Most shared first; ties in order of first appearance, as a
        // Counter's most_common gives them.
        let mut pairs: Vec<(usize, usize, (u32, u32))> = order
            .iter()
            .enumerate()
            .map(|(i, p)| (shared[p], i, *p))
            .collect();
        pairs.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut used = std::collections::HashSet::new();
        for (_, _, (s, n)) in pairs {
            if !self.names.contains_key(&s) && !used.contains(&n) {
                self.names.insert(s, n);
                used.insert(n);
            }
        }
        let top = self.lines.iter().filter_map(|l| l.l2).max();
        self.next_number = top.map_or(0, |t| t + 1).max(self.next_number);
    }

    /// The number shown for shadow speaker `s` after the switch.
    fn number(&mut self, s: u32) -> u32 {
        if let Some(&n) = self.names.get(&s) {
            return n;
        }
        let n = self.next_number;
        self.next_number += 1;
        self.names.insert(s, n);
        n
    }

    fn switch(&mut self, at_ms: u64, reason: Reason, max_slots: usize) {
        tracing::info!(
            "Remote speaker labels switch to ECAPA clustering at {} ms ({:?})",
            at_ms,
            reason
        );
        self.switched = Some((at_ms, reason));
        self.name_shadow_speakers();
        for i in 0..self.lines.len() {
            let Some(s) = self.lines[i].shadow else {
                continue;
            };
            let n = self.number(s);
            let line = &mut self.lines[i];
            if line.shown != Some(n) {
                line.shown = Some(n);
                self.relabels.push((line.id, n));
            }
        }
        self.notice = Some(match (reason, max_slots) {
            (Reason::Crowd, 4) => {
                "More than four remote voices: speaker labels now come from voice \
                              clustering, which tells this many apart better"
                    .to_string()
            }
            (Reason::Flag, 4) => {
                "A fifth remote voice: speaker labels now come from voice clustering, \
                             which tells this many apart better"
                    .to_string()
            }
            (Reason::Crowd, 8) => {
                "More than eight remote voices: speaker labels now come from voice \
                              clustering, which tells this many apart better"
                    .to_string()
            }
            (Reason::Flag, 8) => {
                "A ninth remote voice: speaker labels now come from voice clustering, \
                             which tells this many apart better"
                    .to_string()
            }
            (Reason::Crowd, n) => format!(
                "More than {n} remote voices: speaker labels now come from voice \
                 clustering, which tells this many apart better"
            ),
            (Reason::Flag, n) => format!(
                "More than {n} remote voices: speaker labels now come from voice clustering, \
                 which tells this many apart better"
            ),
        });
    }
}

/// The switch rules, stepped once per chunk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Triggers {
    crowd_run: u32,
    /// L2 has raised an overflow-voice flag.
    flag_armed: bool,
    flag_run: u32,
}

impl Triggers {
    /// One chunk for a 4-slot diarizer (Sortformer): `per_ms` is each shadow
    /// speaker's line time so far, `flagged` whether L2 raised a fifth-voice
    /// flag in it. Returns why to switch, if it is time.
    pub fn step(&mut self, per_ms: &[u64], flagged: bool) -> Option<Reason> {
        self.step_with_thresholds(per_ms, flagged, CROWD_N, FLAG_N)
    }

    /// One chunk with explicit speaker-count thresholds (`crowd_n = max_slots + 1`,
    /// `flag_n = max_slots`) so 8-slot Nemotron-3 keeps crowded 5–8 person
    /// meetings on neural diarization until a 9th voice appears.
    pub fn step_with_thresholds(
        &mut self,
        per_ms: &[u64],
        flagged: bool,
        crowd_n: usize,
        flag_n: usize,
    ) -> Option<Reason> {
        let total: u64 = per_ms.iter().sum();
        let holding = |floor: u64| {
            per_ms
                .iter()
                .filter(|&&v| total > 0 && v as f64 >= SHARE * total as f64 && v >= floor)
                .count()
        };
        let crowded = total >= CROWD_MIN_MS && holding(CROWD_SPK_MS) >= crowd_n;
        self.crowd_run = if crowded { self.crowd_run + 1 } else { 0 };
        self.flag_armed |= flagged;
        if self.flag_armed {
            self.flag_run = if holding(0) >= flag_n {
                self.flag_run + 1
            } else {
                0
            };
        }
        if self.crowd_run >= CROWD_PERSIST {
            Some(Reason::Crowd)
        } else if self.flag_run >= FLAG_PERSIST {
            Some(Reason::Flag)
        } else {
            None
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    backend: String,
    state: State,
    l2: Option<serde_json::Value>,
    shadow: Option<serde_json::Value>,
}

/// L2 with a fixed-ECAPA shadow that takes over in crowded meetings.
pub struct CrowdPolicy {
    l2: Box<dyn Diarizer>,
    shadow: Box<dyn Diarizer>,
    max_slots: usize,
    state: Mutex<State>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn auto(id: &SpeakerId) -> Option<u32> {
    match id {
        SpeakerId::Auto(n) => Some(*n),
        _ => None,
    }
}

impl CrowdPolicy {
    /// `l2`: the 4-slot Sortformer diarizer with slot identity; `shadow`: the
    /// fixed-ECAPA clusterer.
    pub fn new(l2: Box<dyn Diarizer>, shadow: Box<dyn Diarizer>) -> Self {
        Self::with_slots(l2, shadow, 4)
    }

    /// `l2`: a neural diarizer with `max_slots` speaker slots (4 for
    /// Sortformer, 8 for Nemotron-3); `shadow`: the fixed-ECAPA clusterer.
    pub fn with_slots(l2: Box<dyn Diarizer>, shadow: Box<dyn Diarizer>, max_slots: usize) -> Self {
        Self {
            l2,
            shadow,
            max_slots: max_slots.max(1),
            state: Mutex::new(State::default()),
        }
    }

    /// Whether and why the shadow has taken over.
    pub fn switched(&self) -> Option<Reason> {
        lock(&self.state).switched.map(|s| s.1)
    }
}

impl Diarizer for CrowdPolicy {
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
        source: AudioSource,
        chunk_start_ms: u64,
        segments: &mut Vec<TranscriptSegment>,
        next_segment_id: &mut u32,
    ) -> Vec<DiarizedSegment> {
        let live = lock(&self.state).switched.is_none();
        // Before the switch L2 labels (and may split lines at word-level
        // speaker changes) and the shadow listens on the resulting segments;
        // after the switch, L2 stops.
        let l2_out = live.then(|| {
            self.l2
                .diarize_segments(samples, source, chunk_start_ms, segments, next_segment_id)
        });
        let shadow_out = if live {
            self.shadow
                .diarize(samples, source, chunk_start_ms, segments)
        } else {
            self.shadow
                .diarize_segments(samples, source, chunk_start_ms, segments, next_segment_id)
        };
        let shadow_merges = self.shadow.merge_similar_speakers();

        let mut state = lock(&self.state);
        // L2's own changes apply to what is shown until the switch.
        if live {
            for (from, to) in self.l2.merge_similar_speakers() {
                if let (Some(f), Some(t)) = (auto(&from), auto(&to)) {
                    for l in &mut state.lines {
                        if l.l2 == Some(f) {
                            l.l2 = Some(t);
                        }
                        if l.shown == Some(f) {
                            l.shown = Some(t);
                        }
                    }
                    state.merges.push((f, t));
                }
            }
            for (id, to) in self.l2.take_line_relabels() {
                if let Some(t) = auto(&to) {
                    if let Some(l) = state.lines.iter_mut().find(|l| l.id == id) {
                        l.l2 = Some(t);
                        l.shown = Some(t);
                    }
                    state.relabels.push((id, t));
                }
            }
        }
        for (from, to) in &shadow_merges {
            if let (Some(f), Some(t)) = (auto(from), auto(to)) {
                for l in &mut state.lines {
                    if l.shadow == Some(f) {
                        l.shadow = Some(t);
                    }
                }
                if state.switched.is_some() {
                    match (state.names.get(&f).copied(), state.names.get(&t).copied()) {
                        (Some(a), Some(b)) if a != b => {
                            state.merges.push((a, b));
                            state.names.insert(f, b);
                            for l in &mut state.lines {
                                if l.shown == Some(a) {
                                    l.shown = Some(b);
                                }
                            }
                        }
                        (Some(a), None) => {
                            state.names.insert(t, a);
                        }
                        _ => {}
                    }
                }
            }
        }

        let mut out = Vec::with_capacity(segments.len());
        for (i, seg) in segments.iter().enumerate() {
            let l2 = l2_out
                .as_ref()
                .and_then(|o| o.get(i))
                .and_then(|d| auto(&d.speaker));
            let shadow = shadow_out
                .get(i)
                .and_then(|d| auto(&d.speaker))
                .or(state.last_shadow);
            if shadow.is_some() {
                state.last_shadow = shadow;
            }
            let shown = if live {
                l2
            } else {
                shadow.map(|s| state.number(s))
            };
            state.lines.push(Line {
                id: seg.id,
                start_ms: seg.start_ms,
                ms: seg.end_ms.saturating_sub(seg.start_ms),
                l2,
                shadow,
                shown,
            });
            let confidence = if live {
                l2_out
                    .as_ref()
                    .and_then(|o| o.get(i))
                    .map_or(0.0, |d| d.confidence)
            } else {
                shadow_out.get(i).map_or(0.0, |d| d.confidence)
            };
            out.push(DiarizedSegment {
                speaker: shown.map(SpeakerId::Auto).unwrap_or(SpeakerId::Unknown),
                start_ms: seg.start_ms,
                end_ms: seg.end_ms,
                text: seg.text.clone(),
                confidence,
            });
        }

        if live {
            let flag = self.l2.take_notice();
            let at = segments.last().map_or(chunk_start_ms, |s| s.end_ms);
            let flagged = flag.is_some();
            // Until a switch, a flag only shows its note.
            if let Some(note) = flag {
                state.notice = Some(note);
            }
            let per: Vec<u64> = state.shadow_ms().into_values().collect();
            if tracing::enabled!(tracing::Level::DEBUG) {
                let mut sorted = per.clone();
                sorted.sort_unstable_by(|a, b| b.cmp(a));
                tracing::debug!(
                    "crowd: chunk to {} ms, shadow speaker ms {:?}, fifth-voice flag {}",
                    at,
                    sorted,
                    flagged
                );
            }
            let crowd_n = self.max_slots + 1;
            let flag_n = self.max_slots;
            if let Some(reason) = state
                .triggers
                .step_with_thresholds(&per, flagged, crowd_n, flag_n)
            {
                state.switch(at, reason, self.max_slots);
            }
            // This chunk's lines were labelled before the switch; give them
            // the shadow's labels too.
            if state.switched.is_some() {
                let n = segments.len();
                let start = state.lines.len() - n;
                for (j, d) in out.iter_mut().enumerate() {
                    let shown = state.lines[start + j].shown;
                    d.speaker = shown.map(SpeakerId::Auto).unwrap_or(SpeakerId::Unknown);
                }
                let ids: Vec<u32> = segments.iter().map(|s| s.id).collect();
                state.relabels.retain(|(id, _)| !ids.contains(id));
            }
        }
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
        let json = |d: &dyn Diarizer| d.snapshot().and_then(|b| serde_json::from_slice(&b).ok());
        serde_json::to_vec(&Snapshot {
            version: SNAPSHOT_VERSION,
            backend: self.name().to_string(),
            state: lock(&self.state).clone(),
            l2: json(self.l2.as_ref()),
            shadow: json(self.shadow.as_ref()),
        })
        .ok()
    }

    fn restore(&self, snapshot: &[u8]) -> Result<(), String> {
        let parsed: Snapshot = serde_json::from_slice(snapshot)
            .map_err(|e| format!("unreadable speaker snapshot: {e}"))?;
        if parsed.backend != self.name() || parsed.version != SNAPSHOT_VERSION {
            return Err(format!(
                "snapshot is from {} v{}, not {} v{}",
                parsed.backend,
                parsed.version,
                self.name(),
                SNAPSHOT_VERSION
            ));
        }
        let blob = |v: &Option<serde_json::Value>| {
            v.as_ref()
                .map(|v| serde_json::to_vec(v).unwrap_or_default())
        };
        if let Some(b) = blob(&parsed.l2) {
            self.l2.restore(&b)?;
        }
        if let Some(b) = blob(&parsed.shadow) {
            self.shadow.restore(&b)?;
        }
        *lock(&self.state) = parsed.state;
        Ok(())
    }

    fn note_gap(&self, ms: u64) {
        self.l2.note_gap(ms);
        self.shadow.note_gap(ms);
        if ms > 0 {
            lock(&self.state).last_shadow = None;
        }
    }

    /// The labeller in charge: L2's description until the switch.
    fn describe(&self) -> String {
        match (lock(&self.state).switched, self.max_slots) {
            (None, _) => self.l2.describe(),
            (Some((_, Reason::Crowd)), 4) => "ecapa after 5+ voices".to_string(),
            (Some((_, Reason::Flag)), 4) => "ecapa after a fifth voice".to_string(),
            (Some((_, Reason::Crowd)), n) => format!("ecapa after {}+ voices", n + 1),
            (Some((_, Reason::Flag)), 8) => "ecapa after a ninth voice".to_string(),
            (Some((_, Reason::Flag)), n) => format!("ecapa after >{n} voices"),
        }
    }

    fn name(&self) -> &'static str {
        "sortformer-crowd"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    /// Labels lines by a script keyed on line id; optionally raises a
    /// notice after a given call.
    struct Scripted {
        labels: HashMap<u32, u32>,
        notice_after: Option<u32>,
        calls: Arc<AtomicU32>,
    }

    impl Diarizer for Scripted {
        fn diarize(
            &self,
            _: &[f32],
            _: AudioSource,
            _: u64,
            segs: &[TranscriptSegment],
        ) -> Vec<DiarizedSegment> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            segs.iter()
                .map(|s| DiarizedSegment {
                    speaker: self
                        .labels
                        .get(&s.id)
                        .map_or(SpeakerId::Unknown, |&n| SpeakerId::Auto(n)),
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    text: s.text.clone(),
                    confidence: 0.9,
                })
                .collect()
        }

        fn take_notice(&self) -> Option<String> {
            (Some(self.calls.load(Ordering::SeqCst)) == self.notice_after)
                .then(|| "fifth".to_string())
        }

        fn name(&self) -> &'static str {
            "scripted"
        }
    }

    fn scripted(
        labels: &[(u32, u32)],
        notice_after: Option<u32>,
    ) -> (Box<dyn Diarizer>, Arc<AtomicU32>) {
        let calls = Arc::new(AtomicU32::new(0));
        (
            Box::new(Scripted {
                labels: labels.iter().copied().collect(),
                notice_after,
                calls: calls.clone(),
            }),
            calls,
        )
    }

    fn line(id: u32, start_ms: u64, ms: u64) -> TranscriptSegment {
        let mut s = TranscriptSegment::new(id, start_ms, start_ms + ms, format!("line {id}"), 0);
        s.source = AudioSource::Loopback;
        s
    }

    fn speakers(out: &[DiarizedSegment]) -> Vec<Option<u32>> {
        out.iter().map(|d| auto(&d.speaker)).collect()
    }

    fn chunks_of(n: u32) -> Vec<Vec<TranscriptSegment>> {
        (0..n)
            .map(|c| {
                (0..6u32)
                    .map(|j| line(c * 6 + j, (c * 6 + j) as u64 * 5_000, 5_000))
                    .collect()
            })
            .collect()
    }

    /// Eight chunks of six 5 s lines. L2 sees at most 4 speakers; the
    /// shadow sees `voices` (line i is voice i % voices).
    fn meeting(
        voices: u32,
        notice_after: Option<u32>,
    ) -> (CrowdPolicy, Arc<AtomicU32>, Vec<Vec<TranscriptSegment>>) {
        let l2: Vec<(u32, u32)> = (0..48).map(|i| (i, (i % voices).min(3))).collect();
        let shadow: Vec<(u32, u32)> = (0..48).map(|i| (i, i % voices + 10)).collect();
        let (l2, calls) = scripted(&l2, notice_after);
        let (shadow, _) = scripted(&shadow, None);
        (CrowdPolicy::new(l2, shadow), calls, chunks_of(8))
    }

    fn run(p: &CrowdPolicy, chunks: &[Vec<TranscriptSegment>]) -> Option<usize> {
        let mut at = None;
        for (c, segs) in chunks.iter().enumerate() {
            p.diarize(&[], AudioSource::Loopback, c as u64 * 30_000, segs);
            if at.is_none() && p.switched().is_some() {
                at = Some(c);
            }
        }
        at
    }

    #[test]
    fn four_voices_never_switch() {
        let (p, _, chunks) = meeting(4, None);
        for (c, segs) in chunks.iter().enumerate() {
            let out = p.diarize(&[], AudioSource::Loopback, c as u64 * 30_000, segs);
            assert_eq!(
                speakers(&out),
                segs.iter()
                    .map(|s| Some((s.id % 4).min(3)))
                    .collect::<Vec<_>>()
            );
        }
        assert_eq!(p.switched(), None);
        assert!(p.take_line_relabels().is_empty());
        assert_eq!(p.describe(), "scripted");
    }

    #[test]
    fn five_voices_switch_after_three_crowded_chunks_and_relabel_earlier_lines() {
        let (p, l2_calls, chunks) = meeting(5, None);
        let mut relabels = Vec::new();
        let mut switch_chunk = None;
        for (c, segs) in chunks.iter().enumerate() {
            let out = p.diarize(&[], AudioSource::Loopback, c as u64 * 30_000, segs);
            relabels.extend(p.take_line_relabels());
            if p.switched().is_some() && switch_chunk.is_none() {
                switch_chunk = Some(c);
                // The chunk that tipped it is labelled by the shadow too:
                // line 34 is voice 4.
                assert_eq!(speakers(&out)[4], Some(4), "voice 4 gets a new number");
            }
        }
        // Crowded from the fourth chunk (120 s), for three chunks in a row.
        assert_eq!(switch_chunk, Some(5));
        assert_eq!(p.switched(), Some(Reason::Crowd));
        assert_eq!(
            l2_calls.load(Ordering::SeqCst),
            6,
            "L2 stops after the switch"
        );
        // Earlier lines of voice 4 had L2's 3; they move to the new number.
        let moved: Vec<u32> = relabels
            .iter()
            .filter(|(_, s)| *s == SpeakerId::Auto(4))
            .map(|r| r.0)
            .collect();
        assert_eq!(moved, vec![4, 9, 14, 19, 24, 29]);
        // Voices 0-3 keep their L2 names.
        assert!(
            relabels.iter().all(|(_, s)| *s == SpeakerId::Auto(4)),
            "{relabels:?}"
        );
        assert_eq!(p.describe(), "ecapa after 5+ voices");
        assert!(p
            .take_notice()
            .is_some_and(|n| n.contains("voice clustering")));
    }

    #[test]
    fn a_flag_needs_four_shadow_voices_for_two_chunks() {
        // A 1:1 call whose L2 flags a fifth voice: the shadow holds two.
        let two: Vec<(u32, u32)> = (0..48).map(|i| (i, i % 2)).collect();
        let (l2, _) = scripted(&two, Some(2));
        let (shadow, _) = scripted(&two, None);
        let p = CrowdPolicy::new(l2, shadow);
        assert_eq!(run(&p, &chunks_of(8)), None);
        assert_eq!(
            p.take_notice().as_deref(),
            Some("fifth"),
            "the flag is still told"
        );
        // Three shadow voices behind the flag (v2 switched): not enough.
        let (p, _, chunks) = meeting(3, Some(2));
        assert_eq!(run(&p, &chunks), None);
        // Four, flagged in the second chunk: switch at the end of the third.
        let (p, _, chunks) = meeting(4, Some(2));
        assert_eq!(run(&p, &chunks), Some(2));
        assert_eq!(p.switched(), Some(Reason::Flag));
        assert_eq!(p.describe(), "ecapa after a fifth voice");
    }

    #[test]
    fn an_unsupported_flag_stays_armed() {
        // Three shadow voices until a fourth starts talking in the fifth
        // chunk; the flag came in the second.
        let shadow: Vec<(u32, u32)> = (0..48)
            .map(|i| {
                let v = if i >= 24 && i % 2 == 1 {
                    13
                } else {
                    (i / 2) % 3 + 10
                };
                (i, v)
            })
            .collect();
        let l2: Vec<(u32, u32)> = (0..48).map(|i| (i, i % 3)).collect();
        let (l2, _) = scripted(&l2, Some(2));
        let (shadow, _) = scripted(&shadow, None);
        let p = CrowdPolicy::new(l2, shadow);
        assert_eq!(run(&p, &chunks_of(8)), Some(5));
        assert_eq!(p.switched(), Some(Reason::Flag));
    }

    #[test]
    fn triggers_need_their_runs_unbroken() {
        let five = [30_000u64; 5];
        let four = [30_000u64; 4];
        let mut t = Triggers::default();
        assert_eq!(t.step(&five, false), None);
        assert_eq!(t.step(&five, false), None);
        // A miss resets the crowd run.
        assert_eq!(t.step(&four, false), None);
        assert_eq!(t.step(&five, false), None);
        assert_eq!(t.step(&five, false), None);
        assert_eq!(t.step(&five, false), Some(Reason::Crowd));

        // Under 120 s of remote speech nothing is a crowd.
        let mut t = Triggers::default();
        for _ in 0..5 {
            assert_eq!(t.step(&[20_000; 5], false), None);
        }

        // Four voices before any flag count for nothing; after it, two
        // chunks in a row; a three-voice chunk resets the run.
        let mut t = Triggers::default();
        assert_eq!(t.step(&four, false), None);
        assert_eq!(t.step(&four, false), None);
        assert_eq!(t.step(&[30_000; 3], true), None);
        assert_eq!(t.step(&four, false), None);
        assert_eq!(t.step(&[30_000; 3], false), None);
        assert_eq!(t.step(&four, false), None);
        assert_eq!(t.step(&four, false), Some(Reason::Flag));
    }

    #[test]
    fn snapshot_carries_the_switch() {
        let (p, _, chunks) = meeting(5, None);
        assert_eq!(run(&p, &chunks[..6]), Some(5));
        let (q, _, _) = meeting(5, None);
        q.restore(&p.snapshot().unwrap()).unwrap();
        assert_eq!(q.switched(), Some(Reason::Crowd));
        let out = q.diarize(&[], AudioSource::Loopback, 180_000, &chunks[6]);
        // Line 39 is voice 4, on its post-switch number.
        assert_eq!(speakers(&out)[3], Some(4));
    }

    /// diar-eval's v3 switch times (`out/l2/trigger/v3-table.md`) on the
    /// live L2-plus-shadow dumps of the 31 public files and the eight
    /// private calls (read in place, never copied); the rest never switch.
    const V3_SWITCHES: &[(&str, u64)] = &[
        ("wwzsk", 440),
        ("wwvcs", 758),
        ("dkabn", 977),
        ("iiprr", 390),
        ("ryken", 1014),
        ("clfcg", 188),
        ("pgtkk", 202),
        ("nkqzr", 541),
        ("xtzoq", 173),
        ("gtnjb", 202),
        ("qeejz", 217),
        ("six1117", 229),
        ("five1118", 571),
    ];

    /// `VOXTYPE_CROWD_REPLAY=<dir>`: the live dumps (one JSONL per file:
    /// per-chunk shadow seconds and L2 events). Every file must switch, or
    /// not, at the chunk the reference does.
    #[test]
    #[ignore = "needs VOXTYPE_CROWD_REPLAY live dumps"]
    fn triggers_replay_the_live_dumps_like_the_reference() {
        let dir = std::env::var("VOXTYPE_CROWD_REPLAY").expect("VOXTYPE_CROWD_REPLAY");
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
            .collect();
        files.sort();
        let mut checked = 0;
        let mut failed = Vec::new();
        for path in files {
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            let mut t = Triggers::default();
            let mut at = None;
            for l in std::fs::read_to_string(&path).unwrap().lines() {
                let v: serde_json::Value = serde_json::from_str(l).unwrap();
                let Some(c1) = v["c1_ms"].as_u64() else {
                    continue;
                };
                let per: Vec<u64> = v["shadow"]
                    .as_object()
                    .unwrap()
                    .values()
                    .map(|s| (s.as_f64().unwrap() * 1000.0).round() as u64)
                    .collect();
                let flagged = v["l2_events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e.as_str().is_some_and(|e| e.contains("FifthVoice")));
                if t.step(&per, flagged).is_some() {
                    at = Some((c1 as f64 / 1000.0).round() as u64);
                    break;
                }
            }
            let want = V3_SWITCHES.iter().find(|w| w.0 == name).map(|w| w.1);
            println!("{name:10} switch {at:?} want {want:?}");
            if at != want {
                failed.push(format!("{name}: {at:?} vs {want:?}"));
            }
            checked += 1;
        }
        assert!(checked > 0);
        assert!(failed.is_empty(), "{failed:#?}");
    }
}
