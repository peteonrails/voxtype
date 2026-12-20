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
//!   speakers each hold at least [`SHARE`] of it and [`CROWD_SPK_MS`];
//! - **flag:** L2 raises its first fifth-voice flag while the shadow holds
//!   [`FLAG_N`] speakers with [`SHARE`] each. A flag the shadow does not
//!   back up changes nothing: a late extra voice in a 1:1 (a video playing)
//!   must not hand the call to ECAPA.
//!
//! On a switch every remote line, earlier ones included, takes its shadow
//! label (the meeting skips lines moved by hand), each shadow speaker named
//! after the L2 speaker it shares most lines with, one to one. L2 then
//! stops, and the shadow labels the rest of the meeting.
//!
//! From diar-eval's `L2-SPEC.md` section 11 (v2) and `l2/policy.py`.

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
/// Shadow speakers that must back up L2's fifth-voice flag.
pub const FLAG_N: usize = 3;

/// Version of the [`Snapshot`] format.
const SNAPSHOT_VERSION: u32 = 1;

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
    /// L2's first fifth-voice flag has been weighed.
    flag_seen: bool,
    #[serde(skip)]
    relabels: Vec<(u32, u32)>,
    #[serde(skip)]
    merges: Vec<(u32, u32)>,
    #[serde(skip)]
    notice: Option<String>,
}

impl State {
    /// Remote speech so far, and each shadow speaker's.
    fn shadow_ms(&self) -> (u64, HashMap<u32, u64>) {
        let mut per: HashMap<u32, u64> = HashMap::new();
        let mut total = 0;
        for l in &self.lines {
            total += l.ms;
            if let Some(s) = l.shadow {
                *per.entry(s).or_default() += l.ms;
            }
        }
        (total, per)
    }

    /// Shadow speakers holding at least `share` of the speech and `min_ms`.
    fn holders(&self, min_ms: u64) -> usize {
        let (total, per) = self.shadow_ms();
        per.values()
            .filter(|&&v| total > 0 && v as f64 >= SHARE * total as f64 && v >= min_ms)
            .count()
    }

    fn crowded(&self) -> bool {
        let (total, _) = self.shadow_ms();
        total >= CROWD_MIN_MS && self.holders(CROWD_SPK_MS) >= CROWD_N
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

    fn switch(&mut self, at_ms: u64, reason: Reason) {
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
        self.notice = Some(match reason {
            Reason::Crowd => "More than four remote voices: speaker labels now come from voice \
                              clustering, which tells this many apart better"
                .to_string(),
            Reason::Flag => "A fifth remote voice: speaker labels now come from voice clustering, \
                             which tells this many apart better"
                .to_string(),
        });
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
    /// `l2`: the Sortformer diarizer with slot identity; `shadow`: the
    /// fixed-ECAPA clusterer.
    pub fn new(l2: Box<dyn Diarizer>, shadow: Box<dyn Diarizer>) -> Self {
        Self {
            l2,
            shadow,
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
        let live = lock(&self.state).switched.is_none();
        // Before the switch L2 labels and the shadow listens; after it, L2
        // stops.
        let l2_out = live.then(|| {
            self.l2
                .diarize(samples, source, chunk_start_ms, transcript_segments)
        });
        let shadow_out = self
            .shadow
            .diarize(samples, source, chunk_start_ms, transcript_segments);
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

        let mut out = Vec::with_capacity(transcript_segments.len());
        for (i, seg) in transcript_segments.iter().enumerate() {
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
            let at = transcript_segments
                .last()
                .map_or(chunk_start_ms, |s| s.end_ms);
            if state.crowded() {
                state.switch(at, Reason::Crowd);
            } else if let Some(note) = flag {
                if !state.flag_seen {
                    state.flag_seen = true;
                    if state.holders(0) >= FLAG_N {
                        state.switch(at, Reason::Flag);
                    } else {
                        // Not backed by the shadow: only the notice.
                        state.notice = Some(note);
                    }
                }
            }
            // This chunk's lines were labelled before the switch; give them
            // the shadow's labels too.
            if state.switched.is_some() {
                let n = transcript_segments.len();
                let start = state.lines.len() - n;
                for (j, d) in out.iter_mut().enumerate() {
                    let shown = state.lines[start + j].shown;
                    d.speaker = shown.map(SpeakerId::Auto).unwrap_or(SpeakerId::Unknown);
                }
                let ids: Vec<u32> = transcript_segments.iter().map(|s| s.id).collect();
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
        match lock(&self.state).switched {
            None => self.l2.describe(),
            Some((_, Reason::Crowd)) => "ecapa after 5+ voices".to_string(),
            Some((_, Reason::Flag)) => "ecapa after a fifth voice".to_string(),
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

    /// Five chunks of six 5 s lines. L2 sees 4 speakers; the shadow sees
    /// `voices` (line i is voice i % voices).
    fn meeting(
        voices: u32,
        notice_after: Option<u32>,
    ) -> (CrowdPolicy, Arc<AtomicU32>, Vec<Vec<TranscriptSegment>>) {
        let chunks: Vec<Vec<TranscriptSegment>> = (0..5u32)
            .map(|c| {
                (0..6u32)
                    .map(|j| line(c * 6 + j, (c * 6 + j) as u64 * 5_000, 5_000))
                    .collect()
            })
            .collect();
        let l2: Vec<(u32, u32)> = (0..30).map(|i| (i, (i % voices).min(3))).collect();
        let shadow: Vec<(u32, u32)> = (0..30).map(|i| (i, i % voices + 10)).collect();
        let (l2, calls) = scripted(&l2, notice_after);
        let (shadow, _) = scripted(&shadow, None);
        (CrowdPolicy::new(l2, shadow), calls, chunks)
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
    fn five_voices_switch_and_relabel_every_earlier_line() {
        let (p, l2_calls, chunks) = meeting(5, None);
        let mut relabels = Vec::new();
        let mut switch_chunk = None;
        for (c, segs) in chunks.iter().enumerate() {
            let out = p.diarize(&[], AudioSource::Loopback, c as u64 * 30_000, segs);
            relabels.extend(p.take_line_relabels());
            if p.switched().is_some() && switch_chunk.is_none() {
                switch_chunk = Some(c);
                // The chunk that tipped it is labelled by the shadow too.
                // Line 19 is voice 4.
                assert_eq!(speakers(&out)[1], Some(4), "voice 4 gets a new number");
            }
        }
        // 120 s of remote speech is reached in the fourth chunk.
        assert_eq!(switch_chunk, Some(3));
        assert_eq!(p.switched(), Some(Reason::Crowd));
        assert_eq!(
            l2_calls.load(Ordering::SeqCst),
            4,
            "L2 stops after the switch"
        );
        // Earlier lines of voice 4 had L2's 3; they move to the new number.
        let moved: Vec<u32> = relabels
            .iter()
            .filter(|(_, s)| *s == SpeakerId::Auto(4))
            .map(|r| r.0)
            .collect();
        assert_eq!(moved, vec![4, 9, 14]);
        // Voices 0-3 keep their L2 names: the shadow's speaker 13 shares most
        // lines with L2's 3.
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
    fn a_flag_switches_only_when_the_shadow_backs_it() {
        // A 1:1 call whose L2 flags a fifth voice: the shadow holds only two.
        let chunks: Vec<Vec<TranscriptSegment>> = (0..3u32)
            .map(|c| {
                (0..6u32)
                    .map(|j| line(c * 6 + j, (c * 6 + j) as u64 * 5_000, 5_000))
                    .collect()
            })
            .collect();
        let two: Vec<(u32, u32)> = (0..18).map(|i| (i, i % 2)).collect();
        let (l2, _) = scripted(&two, Some(2));
        let (shadow, _) = scripted(&two, None);
        let p = CrowdPolicy::new(l2, shadow);
        for (c, segs) in chunks.iter().enumerate() {
            p.diarize(&[], AudioSource::Loopback, c as u64 * 30_000, segs);
        }
        assert_eq!(p.switched(), None);
        assert_eq!(
            p.take_notice().as_deref(),
            Some("fifth"),
            "the flag is still told"
        );

        // Three voices behind the flag: it switches.
        let (p, _, chunks) = meeting(3, Some(2));
        for (c, segs) in chunks.iter().enumerate().take(2) {
            p.diarize(&[], AudioSource::Loopback, c as u64 * 30_000, segs);
        }
        assert_eq!(p.switched(), Some(Reason::Flag));
        assert_eq!(p.describe(), "ecapa after a fifth voice");
    }

    #[test]
    fn snapshot_carries_the_switch() {
        let (p, _, chunks) = meeting(5, None);
        for (c, segs) in chunks.iter().enumerate().take(4) {
            p.diarize(&[], AudioSource::Loopback, c as u64 * 30_000, segs);
        }
        let (q, _, _) = meeting(5, None);
        q.restore(&p.snapshot().unwrap()).unwrap();
        assert_eq!(q.switched(), Some(Reason::Crowd));
        let out = q.diarize(&[], AudioSource::Loopback, 120_000, &chunks[4]);
        // Line 24 is voice 4, on its post-switch number.
        assert_eq!(speakers(&out)[0], Some(4));
    }
}
