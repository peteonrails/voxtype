//! Sortformer diarization: one continuous speaker stream over a track.
//!
//! Sortformer keeps a cache of each speaker's earlier frames, so a voice
//! keeps its slot for the whole meeting and a half-second reply is judged
//! with the context around it. This backend feeds each chunk of a track to
//! a [`TurnSource`] (the engine's diarize stream) in timeline order and
//! labels transcript lines from the slots active during them. It cannot
//! create speakers: the model has a fixed number of slots and fills them in
//! order of first speech, and slot `k` (from 1) is `SpeakerId::Auto(k - 1)`,
//! which [`super::hybrid::HybridDiarizer`] names `Remote k`.
//!
//! Two clocks:
//!
//! - the **stream clock**, the audio the model has been fed, which is
//!   where its turns are timed;
//! - the **meeting timeline**, where chunks and lines are timed.
//!
//! A gap between chunks (a pause, a dropped silent chunk, a restart) is not
//! fed as silence: the stream continues and the offset between the clocks
//! grows by the gap, so the model never sees a splice as speech and no
//! compute goes to silence. A chunk that starts before the stream's end (a
//! chunk re-fed after a restore) has its already-fed part skipped.

use super::{DiarizedSegment, Diarizer, SpeakerId};
use crate::meeting::data::AudioSource;
use crate::meeting::TranscriptSegment;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, MutexGuard};

/// Sortformer runs on 16 kHz mono.
pub const SAMPLE_RATE: u64 = 16_000;

/// A line with no active slot takes the slot active nearest in time, if
/// it is this close.
const NEAREST_MS: u64 = 1_000;

/// Turns this far before the chunk being labelled are dropped: lines are
/// labelled within their own chunk, plus [`NEAREST_MS`] of reach.
const KEEP_MS: u64 = 60_000;

/// Version of the [`Snapshot`] format.
const SNAPSHOT_VERSION: u32 = 1;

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
    /// Stream time through which turns are final.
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct State {
    /// Samples fed so far: the stream clock.
    fed: u64,
    /// The mapping from stream to meeting time, one entry per gap, oldest
    /// first. Empty until the first chunk.
    offsets: Vec<Offset>,
    /// Turns on the meeting timeline, by start.
    turns: Vec<Turn>,
    /// The slot the previous labelled line went to.
    last_slot: Option<u32>,
}

impl State {
    fn stream_ms(&self) -> u64 {
        self.fed * 1000 / SAMPLE_RATE
    }

    /// Meeting time of stream time `t`, where a span starts.
    fn to_meeting(&self, t: u64) -> u64 {
        self.map(t, |o| o.stream_ms <= t)
    }

    /// Meeting time of stream time `t` where a span ends: an end exactly at
    /// a splice belongs to the audio before it.
    fn end_to_meeting(&self, t: u64) -> u64 {
        self.map(t, |o| o.stream_ms < t)
    }

    fn map(&self, t: u64, applies: impl Fn(&Offset) -> bool) -> u64 {
        let o = self
            .offsets
            .iter()
            .rev()
            .find(|o| applies(o))
            .or(self.offsets.first());
        match o {
            Some(o) => (t + o.meeting_ms).saturating_sub(o.stream_ms),
            None => t,
        }
    }

    /// Where the stream's end sits on the meeting timeline.
    fn expected_meeting_ms(&self) -> Option<u64> {
        (!self.offsets.is_empty()).then(|| self.to_meeting(self.stream_ms()))
    }

    /// Line up a chunk starting at `chunk_start_ms` with the stream: a gap
    /// becomes offset, and returns how many leading samples were fed already.
    fn align(&mut self, chunk_start_ms: u64, len: usize) -> usize {
        let stream_ms = self.stream_ms();
        let Some(expected) = self.expected_meeting_ms() else {
            self.offsets.push(Offset {
                stream_ms,
                meeting_ms: chunk_start_ms,
            });
            return 0;
        };
        if chunk_start_ms > expected {
            self.offsets.push(Offset {
                stream_ms,
                meeting_ms: chunk_start_ms,
            });
            0
        } else {
            let overlap = (expected - chunk_start_ms) * SAMPLE_RATE / 1000;
            (overlap as usize).min(len)
        }
    }

    /// Take a feed's turns onto the meeting timeline.
    fn intake(&mut self, update: &StreamUpdate) {
        for turn in &update.turns {
            let mapped = Turn {
                slot: turn.slot,
                start_ms: self.to_meeting(turn.start_ms),
                end_ms: self.end_to_meeting(turn.end_ms.max(turn.start_ms)),
            };
            match self
                .turns
                .iter_mut()
                .find(|t| t.slot == mapped.slot && t.start_ms == mapped.start_ms)
            {
                Some(existing) => existing.end_ms = existing.end_ms.max(mapped.end_ms),
                None => self.turns.push(mapped),
            }
        }
        self.turns.sort_by_key(|t| (t.start_ms, t.slot));
    }

    fn forget_before(&mut self, ms: u64) {
        self.turns.retain(|t| t.end_ms >= ms);
    }
}

/// The slot a line from `start_ms` to `end_ms` goes to, and how sure.
///
/// The slot active longest inside the line wins (ties to the lower slot);
/// with none active, the slot active nearest in time within [`NEAREST_MS`];
/// else the previous line's. Never a slot no turn has used.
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

/// Sortformer over one track, labelling lines by slot.
pub struct SortformerDiarizer {
    source: Mutex<Box<dyn TurnSource>>,
    state: Mutex<State>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl SortformerDiarizer {
    pub fn new(source: Box<dyn TurnSource>) -> Self {
        Self {
            source: Mutex::new(source),
            state: Mutex::new(State::default()),
        }
    }
}

impl Diarizer for SortformerDiarizer {
    fn diarize(
        &self,
        samples: &[f32],
        _source: AudioSource,
        chunk_start_ms: u64,
        transcript_segments: &[TranscriptSegment],
    ) -> Vec<DiarizedSegment> {
        let mut source = lock(&self.source);
        let mut state = lock(&self.state);
        let skip = state.align(chunk_start_ms, samples.len());
        let pcm = &samples[skip..];
        if !pcm.is_empty() {
            match source.feed(pcm) {
                Ok(update) => {
                    state.fed += pcm.len() as u64;
                    state.intake(&update);
                }
                // Not fed: the stream clock stays put, so the next chunk is
                // a gap, and these lines get the nearest or previous slot.
                Err(e) => tracing::warn!("Sortformer could not take a chunk: {e}"),
            }
        }
        drop(source);
        state.forget_before(chunk_start_ms.saturating_sub(KEEP_MS));

        transcript_segments
            .iter()
            .map(|seg| {
                let (slot, confidence) =
                    label_line(&state.turns, seg.start_ms, seg.end_ms, state.last_slot);
                if slot.is_some() {
                    state.last_slot = slot;
                }
                DiarizedSegment {
                    speaker: slot.map(SpeakerId::Auto).unwrap_or(SpeakerId::Unknown),
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    text: seg.text.clone(),
                    confidence,
                }
            })
            .collect()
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
        serde_json::to_vec(&Snapshot {
            version: SNAPSHOT_VERSION,
            backend: self.name().to_string(),
            state: lock(&self.state).clone(),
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
        let stream = base64::engine::general_purpose::STANDARD
            .decode(parsed.stream)
            .map_err(|e| format!("unreadable Sortformer stream state: {e}"))?;
        let mut source = lock(&self.source);
        source.restore(&stream)?;
        *lock(&self.state) = parsed.state;
        Ok(())
    }

    /// The next chunk's later start already moves the offset; across a gap
    /// a silent line must not inherit the voice from before it.
    fn note_gap(&self, ms: u64) {
        if ms > 0 {
            lock(&self.state).last_slot = None;
        }
    }

    fn name(&self) -> &'static str {
        "sortformer"
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex as StdMutex};

    /// A scripted stream: speaker `slot` is active over each stream-time
    /// span in `script`. A feed returns the parts of those spans it covered,
    /// cut at the feed's end (mode A: everything fed is final), and records
    /// the stream time of every feed.
    pub(crate) struct FakeStream {
        script: Vec<Turn>,
        fed_ms: u64,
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
                feeds: Arc::default(),
                fail_next: false,
            }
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
            let turns = self
                .script
                .iter()
                .filter(|t| t.start_ms < to && t.end_ms > from)
                .map(|t| Turn {
                    slot: t.slot,
                    start_ms: t.start_ms,
                    end_ms: t.end_ms.min(to),
                })
                .collect();
            Ok(StreamUpdate {
                committed_ms: to,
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

    fn secs(s: f32) -> Vec<f32> {
        vec![0.0; (s * SAMPLE_RATE as f32) as usize]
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
    }

    #[test]
    fn a_turn_kept_open_across_a_gap_keeps_both_ends_in_place() {
        let stream = FakeStream::new(&[(0, 8_000, 12_000)]);
        let d = SortformerDiarizer::new(Box::new(stream));
        d.diarize(&secs(10.0), AudioSource::Loopback, 0, &[]);
        d.diarize(&secs(10.0), AudioSource::Loopback, 20_000, &[]);
        let state = d.state.lock().unwrap();
        assert_eq!(
            state.turns,
            vec![Turn {
                slot: 0,
                start_ms: 8_000,
                end_ms: 22_000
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
        let lines = [line(2, 22_500, 31_000)];
        let a = continuous.diarize(&secs(10.0), AudioSource::Loopback, 20_000, &lines);
        let b = resumed.diarize(&secs(10.0), AudioSource::Loopback, 22_000, &lines);
        assert_eq!(speakers(&a), vec![SpeakerId::Auto(0)]);
        assert_eq!(speakers(&b), vec![SpeakerId::Auto(0)]);
    }

    #[test]
    fn a_foreign_or_corrupt_snapshot_leaves_the_state_alone() {
        let d = SortformerDiarizer::new(Box::new(FakeStream::new(&[(0, 0, 5_000)])));
        d.diarize(&secs(5.0), AudioSource::Loopback, 0, &[]);
        let before = d.state.lock().unwrap().clone();
        assert!(d.restore(b"not json").is_err());
        let hybrid = br#"{"version":1,"backend":"hybrid","state":{"fed":0,"offsets":[],"turns":[],"last_slot":null},"stream":""}"#;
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
        let snap = hybrid
            .snapshot()
            .expect("hybrid carries the sortformer snapshot");
        assert!(String::from_utf8_lossy(&snap).contains("\"sortformer\""));
    }
}
