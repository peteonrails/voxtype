//! L2: who each Sortformer slot is.
//!
//! Sortformer decides when someone speaks and in which of its four slots.
//! This layer keeps one ECAPA centroid per speaker, binds every slot to a
//! speaker, and changes the binding when the evidence says so:
//!
//! - **Merge**: two speakers that sound like one person become one (the
//!   later into the earlier), which voxtype applies as a speaker rename.
//! - **Drift**: a slot's recent observations sound like another known
//!   speaker, so the slot is rebound to it from the first of them on.
//! - **Fifth voice**: long turns in a slot that match no known speaker mean
//!   an extra voice shares the slot. Only flagged, never split.
//!
//! A slot becomes a visible speaker once it has been embedded (a 1.5 s
//! turn, or 2 s of pooled fragments), so short clips never start one.
//!
//! The specification, its thresholds and the evidence behind each are in
//! diar-eval's `L2-SPEC.md`; this is a port of its reference
//! implementation and is checked against it by a replay test. All times
//! are on the Sortformer stream's own clock, in milliseconds.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Resolution for exclusivity: Sortformer's own is 80 ms.
pub const GRID_MS: u64 = 10;
/// Exclusive speech for a turn observation (= `ml.rs`'s minimum mint).
pub const MIN_TURN_MS: u64 = 1_500;
/// Silence (no slot active) a turn may span.
pub const BRIDGE_MS: u64 = 400;
/// Shortest fragment worth pooling.
pub const FRAG_MIN_MS: u64 = 300;
/// Pooled fragment speech that makes one observation.
pub const POOL_MS: u64 = 2_000;
/// A turn is cut into `max(1, round(span / WIN))` equal windows.
pub const WIN_MS: u64 = 5_000;
/// Below this: not this speaker.
pub const MATCH_SIM: f64 = 0.25;
/// A backchannel speaker joins a turn speaker at or above this.
pub const BC_JOIN_SIM: f64 = 0.25;
/// Recent observations must reach this with another speaker to drift.
pub const DRIFT_SIM: f64 = 0.5;
/// Two turn speakers merge at or above this.
pub const MERGE_SIM: f64 = 0.7;
pub const MERGE_MIN_N: u32 = 2;
/// v2: one pooled observation joined a quiet real speaker to someone else.
pub const BC_MIN_N: u32 = 2;
/// Turn merges (v2): a turn "sounds like" the other side at or above this...
pub const AGREE_SIM: f64 = 0.4;
/// ... and this share of each side's recent turns must.
pub const AGREE_FRAC: f64 = 0.7;
/// Recent turn vectors kept per speaker for that test.
pub const AGREE_KEEP: usize = 16;
/// A speaker whose pooled speech is at least this share of what it absorbed
/// is a backchannel speaker.
pub const BC_FRAC: f64 = 0.8;
pub const RING: usize = 4;
pub const RING_MS: u64 = 120_000;
pub const DRIFT_MIN: usize = 2;
pub const DRIFT_MARGIN: f64 = 0.10;
pub const DRIFT_MIN_BASE: u32 = 3;
pub const FIFTH_MS: u64 = 3_000;
pub const FIFTH_MIN_N: u32 = 3;
pub const FIFTH_EXCL_N: u32 = 5;
pub const FIFTH_TURNS: usize = 2;
pub const FIFTH_WINDOW_MS: u64 = 600_000;
/// How far back an establishment may relabel.
pub const RETRO_MS: u64 = 120_000;

const SAMPLES_PER_MS: u64 = 16;

/// Embeddings come from here; scale does not matter, L2 normalises.
pub use super::embedder::SpeakerEmbedder;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ObsKind {
    /// One exclusive turn of at least [`MIN_TURN_MS`]
    Turn,
    /// Short fragments pooled to [`POOL_MS`]
    Pool,
}

/// One embedding of a slot's exclusive speech.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub slot: u32,
    pub t0_ms: u64,
    pub t1_ms: u64,
    /// Exclusive active time it covers
    pub speech_ms: u64,
    pub kind: ObsKind,
    /// Unit vector
    pub vec: Vec<f32>,
}

/// What changed, for the diarizer to apply.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Speaker `drop` is speaker `keep`: rename it everywhere.
    Merge { drop: usize, keep: usize, sim: f64 },
    /// `slot` is `to` from `from_ms` on.
    Rebind {
        slot: u32,
        from_ms: u64,
        from: usize,
        to: usize,
    },
    /// `slot` is visible from now on, and for its lines since `from_ms`.
    Establish { slot: u32, from_ms: u64 },
    /// More voices than slots: `slot` holds a voice L2 cannot place.
    FifthVoice { slot: u32, at_ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Speaker {
    sum: Vec<f64>,
    n: u32,
    turn_ms: u64,
    pool_ms: u64,
    parent: usize,
    first_ms: u64,
    /// The last [`AGREE_KEEP`] turn vectors absorbed, by observation id.
    #[serde(default)]
    turns: VecDeque<(u64, Vec<f32>)>,
}

impl Speaker {
    fn keep_turn(&mut self, turn: (u64, Vec<f32>)) {
        self.turns.push_back(turn);
        while self.turns.len() > AGREE_KEEP {
            self.turns.pop_front();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct RingObs {
    obs: Observation,
    absorbed_by: usize,
    /// Which absorbed observation this is, for moving its turn vector.
    #[serde(default)]
    id: u64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct SlotState {
    /// (from_ms, speaker): the slot's bindings, oldest first.
    binds: Vec<(u64, usize)>,
    /// Start of the chunk in which the slot was first embedded.
    established_ms: Option<u64>,
    ring: VecDeque<RingObs>,
    outliers: Vec<(u64, Vec<f32>)>,
    flagged: bool,
}

/// Fragments waiting to add up to [`POOL_MS`]. Raw audio: private.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct Pool {
    pcm: Vec<i16>,
    first_ms: u64,
    last_ms: u64,
    speech_ms: u64,
}

/// The L2 state for one meeting stream.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct L2 {
    speakers: Vec<Speaker>,
    slots: BTreeMap<u32, SlotState>,
    /// Slots in the order they were first heard: drift and establishment
    /// visit them in this order, as the reference does.
    order: Vec<u32>,
    pools: BTreeMap<u32, Pool>,
    /// Observations absorbed so far: the next one's id.
    #[serde(default)]
    next_obs: u64,
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Cosine similarity; 0 when either side is zero.
fn cos(a: &[f64], b: &[f64]) -> f64 {
    let (na, nb) = (dot(a, a).sqrt(), dot(b, b).sqrt());
    if na > 0.0 && nb > 0.0 {
        dot(a, b) / (na * nb)
    } else {
        0.0
    }
}

fn widen(v: &[f32]) -> Vec<f64> {
    v.iter().map(|&x| x as f64).collect()
}

fn add(acc: &mut [f64], v: &[f64], sign: f64) {
    for (a, x) in acc.iter_mut().zip(v) {
        *a += sign * x;
    }
}

/// Unit vector, or `None` for a zero or non-finite one.
fn unit(v: &[f64]) -> Option<Vec<f32>> {
    let n = dot(v, v).sqrt();
    (n > 0.0 && n.is_finite()).then(|| v.iter().map(|x| (x / n) as f32).collect())
}

impl L2 {
    fn root(&self, mut i: usize) -> usize {
        while self.speakers[i].parent != i {
            i = self.speakers[i].parent;
        }
        i
    }

    fn roots(&self) -> Vec<usize> {
        (0..self.speakers.len())
            .filter(|&i| self.speakers[i].parent == i)
            .collect()
    }

    fn bound(&self, slot: u32) -> Option<usize> {
        let s = self.slots.get(&slot)?;
        Some(self.root(s.binds.last()?.1))
    }

    fn is_backchannel(&self, i: usize) -> bool {
        let s = &self.speakers[i];
        let total = (s.pool_ms + s.turn_ms) as f64;
        total > 0.0 && s.pool_ms as f64 >= BC_FRAC * total
    }

    /// Number of speakers ever created (at most one per slot).
    pub fn speaker_count(&self) -> usize {
        self.speakers.len()
    }

    /// The live speaker for `speaker` after merges.
    pub fn resolve(&self, speaker: usize) -> usize {
        self.root(speaker)
    }

    /// Who `slot` was at `t_ms`, if that is visible yet: the slot is
    /// established, `t_ms` is at most [`RETRO_MS`] before that, and the
    /// speaker has been embedded.
    pub fn speaker_at(&self, slot: u32, t_ms: u64) -> Option<usize> {
        let s = self.slots.get(&slot)?;
        let est = s.established_ms?;
        if t_ms + RETRO_MS < est {
            return None;
        }
        let mut b = s.binds.first()?.1;
        for &(from, sp) in &s.binds {
            if from <= t_ms {
                b = sp;
            }
        }
        let r = self.root(b);
        (self.speakers[r].n > 0).then_some(r)
    }

    /// Times inside `[t0, t1)` where `slot`'s binding changes.
    pub fn rebinds_within(&self, slot: u32, t0: u64, t1: u64) -> Vec<u64> {
        self.slots
            .get(&slot)
            .map(|s| {
                s.binds
                    .iter()
                    .map(|&(from, _)| from)
                    .filter(|&f| t0 < f && f < t1)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Drop pending pooled fragments: raw audio, kept out of a snapshot
    /// when the meeting does not keep its audio. At most 2 s per slot is
    /// lost if the meeting resumes from it.
    pub fn forget_audio(&mut self) {
        self.pools.clear();
    }

    /// Whether any slot has raised the fifth-voice flag.
    pub fn fifth_voice(&self) -> bool {
        self.slots.values().any(|s| s.flagged)
    }

    /// One committed stretch `[c0, c1)` of the stream: `activity` is its
    /// slot activity `(slot, t0, t1)` and `pcm` its audio from `c0`.
    pub fn chunk(
        &mut self,
        c0: u64,
        c1: u64,
        activity: &[(u32, u64, u64)],
        pcm: &[f32],
        embedder: &mut dyn SpeakerEmbedder,
    ) -> Vec<Event> {
        let obs = self.observe(c0, c1, activity, pcm, embedder);
        self.step(c0, c1, activity, obs)
    }

    /// Steps 4.2 of the spec: exclusive runs on a 10 ms grid become turn
    /// observations, or fragments pooled per slot across chunks.
    pub fn observe(
        &mut self,
        c0: u64,
        c1: u64,
        activity: &[(u32, u64, u64)],
        pcm: &[f32],
        embedder: &mut dyn SpeakerEmbedder,
    ) -> Vec<Observation> {
        let frames = (c1.saturating_sub(c0) / GRID_MS) as usize;
        let mut slots: Vec<u32> = activity.iter().map(|a| a.0).collect();
        slots.sort_unstable();
        slots.dedup();
        if frames == 0 || slots.is_empty() {
            return Vec::new();
        }
        let frame =
            |t: u64| ((t.saturating_sub(c0) as f64 / GRID_MS as f64).round() as usize).min(frames);
        let mut active = vec![vec![false; frames]; slots.len()];
        for &(slot, t0, t1) in activity {
            let k = slots.binary_search(&slot).expect("collected above");
            let (i0, i1) = (frame(t0.max(c0)), frame(t1.min(c1)));
            for a in active[k].iter_mut().take(i1).skip(i0) {
                *a = true;
            }
        }
        // Exclusive owner of each frame: Some(k), None for silence, and an
        // overlap counts as neither.
        let mut excl: Vec<Option<usize>> = vec![None; frames];
        let mut silent = vec![true; frames];
        for (i, e) in excl.iter_mut().enumerate() {
            let on: Vec<usize> = (0..slots.len()).filter(|&k| active[k][i]).collect();
            silent[i] = on.is_empty();
            if on.len() == 1 {
                *e = Some(on[0]);
            }
        }
        // (k, first frame, end frame, exclusive frames)
        let bridge = (BRIDGE_MS / GRID_MS) as usize;
        let mut runs: Vec<(usize, usize, usize, usize)> = Vec::new();
        let mut cur: Option<(usize, usize, usize, usize)> = None;
        let mut gap = 0;
        for i in 0..frames {
            match excl[i] {
                Some(k) => match cur.as_mut() {
                    Some(c) if c.0 == k => {
                        c.2 = i + 1;
                        c.3 += 1;
                        gap = 0;
                    }
                    _ => {
                        runs.extend(cur.take());
                        cur = Some((k, i, i + 1, 1));
                        gap = 0;
                    }
                },
                None if cur.is_some() && silent[i] && gap < bridge => gap += 1,
                None => {
                    runs.extend(cur.take());
                    gap = 0;
                }
            }
        }
        runs.extend(cur);

        let ms = |i: usize| c0 + i as u64 * GRID_MS;
        let samples = |t0: u64, t1: u64| {
            let s0 = ((t0 - c0) * SAMPLES_PER_MS) as usize;
            let s1 = (((t1 - c0) * SAMPLES_PER_MS) as usize).min(pcm.len());
            &pcm[s0.min(s1)..s1]
        };
        let mut out = Vec::new();
        for (k, i0, i1, speech) in runs {
            let slot = slots[k];
            let speech_ms = speech as u64 * GRID_MS;
            let (t0, t1) = (ms(i0), ms(i1));
            if speech_ms >= MIN_TURN_MS {
                let clip = samples(t0, t1);
                let windows = ((clip.len() as f64 / 16_000.0 / (WIN_MS as f64 / 1000.0))
                    .round_ties_even() as usize)
                    .max(1);
                let mut acc: Vec<f64> = Vec::new();
                let mut ok = true;
                for w in 0..windows {
                    let a = clip.len() * w / windows;
                    let b = clip.len() * (w + 1) / windows;
                    match embedder
                        .embed(&clip[a..b])
                        .ok()
                        .and_then(|v| unit(&widen(&v)))
                    {
                        Some(v) => {
                            if acc.is_empty() {
                                acc = vec![0.0; v.len()];
                            }
                            add(&mut acc, &widen(&v), 1.0);
                        }
                        None => ok = false,
                    }
                }
                if let (true, Some(vec)) = (ok, unit(&acc)) {
                    out.push(Observation {
                        slot,
                        t0_ms: t0,
                        t1_ms: t1,
                        speech_ms,
                        kind: ObsKind::Turn,
                        vec,
                    });
                } else {
                    tracing::warn!("L2: could not embed a turn of slot {slot}");
                }
            } else if speech_ms >= FRAG_MIN_MS {
                let pool = self.pools.entry(slot).or_default();
                if pool.pcm.is_empty() {
                    pool.first_ms = t0;
                }
                pool.last_ms = t1;
                pool.speech_ms += speech_ms;
                pool.pcm.extend(
                    samples(t0, t1)
                        .iter()
                        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16),
                );
                if pool.speech_ms >= POOL_MS {
                    let pool = std::mem::take(pool);
                    let pcm: Vec<f32> = pool.pcm.iter().map(|&s| s as f32 / 32767.0).collect();
                    match embedder.embed(&pcm).ok().and_then(|v| unit(&widen(&v))) {
                        Some(vec) => out.push(Observation {
                            slot,
                            t0_ms: pool.first_ms,
                            t1_ms: pool.last_ms,
                            speech_ms: pool.speech_ms,
                            kind: ObsKind::Pool,
                            vec,
                        }),
                        None => {
                            tracing::warn!("L2: could not embed pooled fragments of slot {slot}")
                        }
                    }
                }
            }
        }
        out.sort_by_key(|o| o.t1_ms);
        out
    }

    /// Steps 4.1 and 4.3-4.6 of the spec for one chunk: new slots, absorb
    /// `obs` (in order of their end), drift, merge, establish.
    pub fn step(
        &mut self,
        c0: u64,
        c1: u64,
        activity: &[(u32, u64, u64)],
        mut obs: Vec<Observation>,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        // 4.1 New slots, in order of first activity in the chunk.
        let mut seen: Vec<(u64, u64, u32)> = activity
            .iter()
            .filter(|a| a.2 > c0 && a.1 < c1)
            .map(|&(s, t0, t1)| (t0.max(c0), t1.min(c1), s))
            .collect();
        seen.sort_unstable();
        for (t0, _, slot) in seen {
            if !self.slots.contains_key(&slot) {
                let i = self.speakers.len();
                self.speakers.push(Speaker {
                    sum: Vec::new(),
                    n: 0,
                    turn_ms: 0,
                    pool_ms: 0,
                    parent: i,
                    first_ms: t0,
                    turns: VecDeque::new(),
                });
                self.slots.insert(
                    slot,
                    SlotState {
                        binds: vec![(t0, i)],
                        ..Default::default()
                    },
                );
                self.order.push(slot);
            }
        }

        // 4.3 Absorb.
        obs.sort_by_key(|o| o.t1_ms);
        for o in obs {
            if let Some(e) = self.absorb(o) {
                events.push(e);
            }
        }
        // 4.4 Drift.
        let slots = self.order.clone();
        for slot in slots {
            if let Some(e) = self.drift(slot) {
                events.push(e);
            }
        }
        // 4.5 Merge.
        while let Some((sim, x, y)) = self.best_merge() {
            let (mut keep, mut drop) = (x, y);
            if self.speakers[drop].first_ms < self.speakers[keep].first_ms {
                std::mem::swap(&mut keep, &mut drop);
            }
            let d = self.speakers[drop].clone();
            let k = &mut self.speakers[keep];
            add(&mut k.sum, &d.sum, 1.0);
            k.n += d.n;
            k.turn_ms += d.turn_ms;
            k.pool_ms += d.pool_ms;
            for t in d.turns {
                k.keep_turn(t);
            }
            self.speakers[drop].parent = keep;
            events.push(Event::Merge { drop, keep, sim });
        }
        // 4.6 Establish.
        let slots = self.order.clone();
        for slot in slots {
            let r = self.bound(slot).expect("bound at creation");
            let s = self.slots.get_mut(&slot).expect("listed");
            if s.established_ms.is_none() && self.speakers[r].n > 0 {
                s.established_ms = Some(c0);
                events.push(Event::Establish {
                    slot,
                    from_ms: c0.saturating_sub(RETRO_MS),
                });
            }
        }
        events
    }

    fn absorb(&mut self, o: Observation) -> Option<Event> {
        let x = self.bound(o.slot)?;
        let v = widen(&o.vec);
        let mut event = None;
        let n = self.speakers[x].n;
        if o.kind == ObsKind::Turn
            && o.speech_ms >= FIFTH_MS
            && n >= FIFTH_MIN_N
            && cos(&v, &self.speakers[x].sum) < MATCH_SIM
        {
            let best = self
                .roots()
                .into_iter()
                .filter(|&r| r != x && self.speakers[r].n > 0)
                .map(|r| cos(&v, &self.speakers[r].sum))
                .fold(-1.0f64, f64::max);
            if best < MERGE_SIM {
                let s = self.slots.get_mut(&o.slot).expect("bound");
                s.outliers.retain(|(t, _)| *t + FIFTH_WINDOW_MS > o.t0_ms);
                s.outliers.push((o.t0_ms, o.vec.clone()));
                if s.outliers.len() >= FIFTH_TURNS && !s.flagged {
                    s.flagged = true;
                    event = Some(Event::FifthVoice {
                        slot: o.slot,
                        at_ms: o.t0_ms,
                    });
                }
                if n >= FIFTH_EXCL_N {
                    return event;
                }
            }
        }
        let id = self.next_obs;
        self.next_obs += 1;
        let sp = &mut self.speakers[x];
        if sp.sum.is_empty() {
            sp.sum = vec![0.0; v.len()];
        }
        add(&mut sp.sum, &v, 1.0);
        sp.n += 1;
        match o.kind {
            ObsKind::Turn => {
                sp.turn_ms += o.speech_ms;
                sp.keep_turn((id, o.vec.clone()));
            }
            ObsKind::Pool => sp.pool_ms += o.speech_ms,
        }
        let t0 = o.t0_ms;
        let s = self.slots.get_mut(&o.slot).expect("bound");
        s.ring.push_back(RingObs {
            obs: o,
            absorbed_by: x,
            id,
        });
        while s.ring.len() > RING || s.ring.front().is_some_and(|f| f.obs.t0_ms + RING_MS < t0) {
            s.ring.pop_front();
        }
        event
    }

    fn drift(&mut self, slot: u32) -> Option<Event> {
        let x = self.bound(slot)?;
        let ring: Vec<RingObs> = self.slots[&slot]
            .ring
            .iter()
            .filter(|r| self.root(r.absorbed_by) == x)
            .cloned()
            .collect();
        if ring.len() < DRIFT_MIN {
            return None;
        }
        let dim = self.speakers[x].sum.len();
        let mut m = vec![0.0; dim];
        for r in &ring {
            add(&mut m, &widen(&r.obs.vec), 1.0);
        }
        let mut base = self.speakers[x].sum.clone();
        add(&mut base, &m, -1.0);
        if (self.speakers[x].n as usize) < ring.len() + DRIFT_MIN_BASE as usize {
            return None;
        }
        let own = cos(&m, &base);
        // The best other speaker; ties go to the higher index, as the
        // reference sorts (similarity, index) descending.
        let (s_y, y) = self
            .roots()
            .into_iter()
            .filter(|&r| r != x && self.speakers[r].n > 0)
            .map(|r| (cos(&m, &self.speakers[r].sum), r))
            .fold(None, |best: Option<(f64, usize)>, c| match best {
                Some(b) if (b.0, b.1) >= (c.0, c.1) => Some(b),
                _ => Some(c),
            })?;
        if s_y < DRIFT_SIM || s_y - own < DRIFT_MARGIN {
            return None;
        }
        let y_sum = self.speakers[y].sum.clone();
        let first = ring
            .iter()
            .position(|r| {
                let v = widen(&r.obs.vec);
                cos(&v, &y_sum) > cos(&v, &base)
            })
            .unwrap_or(0);
        for r in &ring[first..] {
            let v = widen(&r.obs.vec);
            add(&mut self.speakers[x].sum, &v, -1.0);
            self.speakers[x].n -= 1;
            add(&mut self.speakers[y].sum, &v, 1.0);
            self.speakers[y].n += 1;
            let speech = r.obs.speech_ms;
            match r.obs.kind {
                ObsKind::Turn => {
                    self.speakers[x].turn_ms -= speech;
                    self.speakers[y].turn_ms += speech;
                    self.speakers[x].turns.retain(|(id, _)| *id != r.id);
                    self.speakers[y].keep_turn((r.id, r.obs.vec.clone()));
                }
                ObsKind::Pool => {
                    self.speakers[x].pool_ms -= speech;
                    self.speakers[y].pool_ms += speech;
                }
            }
        }
        let from_ms = ring[first].obs.t0_ms;
        let s = self.slots.get_mut(&slot).expect("bound");
        s.binds.push((from_ms, y));
        s.ring.clear();
        Some(Event::Rebind {
            slot,
            from_ms,
            from: x,
            to: y,
        })
    }

    /// v2 turn-merge guard: at least [`AGREE_FRAC`] of `p`'s recent turns
    /// sound like `q`'s centroid. A slot holding two people fails this even
    /// when its centroid resembles one of them. No turns: passes.
    fn agrees(&self, p: usize, q: usize) -> bool {
        let turns = &self.speakers[p].turns;
        if turns.is_empty() {
            return true;
        }
        let close = turns
            .iter()
            .filter(|(_, v)| cos(&widen(v), &self.speakers[q].sum) >= AGREE_SIM)
            .count();
        close as f64 >= AGREE_FRAC * turns.len() as f64
    }

    /// The most similar pair of live speakers that may merge.
    fn best_merge(&self) -> Option<(f64, usize, usize)> {
        let roots = self.roots();
        let mut best: Option<(f64, usize, usize)> = None;
        for (i, &x) in roots.iter().enumerate() {
            for &y in &roots[i + 1..] {
                let (bx, by) = (self.is_backchannel(x), self.is_backchannel(y));
                let min_n = |bc: bool| if bc { BC_MIN_N } else { MERGE_MIN_N };
                if self.speakers[x].n < min_n(bx) || self.speakers[y].n < min_n(by) {
                    continue;
                }
                let need = if bx != by { BC_JOIN_SIM } else { MERGE_SIM };
                if bx == by && !(self.agrees(x, y) && self.agrees(y, x)) {
                    continue;
                }
                let sim = cos(&self.speakers[x].sum, &self.speakers[y].sum);
                if sim >= need && best.is_none_or(|b| sim > b.0) {
                    best = Some((sim, x, y));
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An embedder that returns the vector its audio "is": the clip's
    /// first sample picks a voice from `voices`.
    struct Voices(Vec<Vec<f32>>);

    impl SpeakerEmbedder for Voices {
        fn embed(&mut self, pcm: &[f32]) -> Result<Vec<f32>, String> {
            let k = (pcm.first().copied().unwrap_or(0.0) * 10.0).round() as usize;
            self.0.get(k).cloned().ok_or_else(|| "no voice".to_string())
        }
    }

    fn axis(i: usize) -> Vec<f32> {
        let mut v = vec![0.0; 8];
        v[i] = 1.0;
        v
    }

    fn obs(slot: u32, t0: u64, t1: u64, kind: ObsKind, vec: Vec<f32>) -> Observation {
        Observation {
            slot,
            t0_ms: t0,
            t1_ms: t1,
            speech_ms: t1 - t0,
            kind,
            vec,
        }
    }

    /// Audio of `secs` seconds in which voice `k` speaks.
    fn voice(k: usize, ms: u64) -> Vec<f32> {
        vec![k as f32 / 10.0; (ms * SAMPLES_PER_MS) as usize]
    }

    #[test]
    fn turns_and_pooled_fragments_become_observations() {
        let mut l2 = L2::default();
        let mut e = Voices(vec![axis(0), axis(1), axis(2)]);
        // Slot 0 speaks 6 s (two windows), slot 1 two 1 s fragments, then
        // a 0.2 s one (ignored) and overlap with slot 0 (not exclusive).
        let mut pcm = voice(1, 30_000);
        pcm[..6_000 * 16].copy_from_slice(&voice(0, 6_000));
        let act = [
            (0, 0, 6_000),
            (1, 7_000, 8_000),
            (1, 9_000, 10_200),
            (1, 12_000, 12_200),
            (0, 14_000, 16_000),
            (1, 15_000, 16_000),
        ];
        let o = l2.observe(0, 30_000, &act, &pcm, &mut e);
        assert_eq!(o.len(), 2, "{o:?}");
        assert_eq!(
            (o[0].slot, o[0].kind, o[0].t0_ms, o[0].t1_ms),
            (0, ObsKind::Turn, 0, 6_000)
        );
        assert_eq!(o[0].vec, axis(0));
        // The two fragments are bridged? No: 1 s of silence is over 0.4 s.
        assert_eq!(
            (o[1].slot, o[1].kind, o[1].t0_ms, o[1].t1_ms, o[1].speech_ms),
            (1, ObsKind::Pool, 7_000, 10_200, 2_200)
        );
        assert_eq!(o[1].vec, axis(1));
        assert!(l2.pools.get(&1).is_none_or(|p| p.pcm.is_empty()));
    }

    #[test]
    fn a_short_silence_is_bridged_and_a_chunk_end_closes_a_run() {
        let mut l2 = L2::default();
        let mut e = Voices(vec![axis(0)]);
        let pcm = voice(0, 30_000);
        let o = l2.observe(
            0,
            30_000,
            &[(0, 0, 800), (0, 1_100, 1_900), (0, 29_000, 30_000)],
            &pcm,
            &mut e,
        );
        // 0.8 + 0.8 s with a 0.3 s gap: one 1.6 s turn spanning 1.9 s. The
        // last second is a fragment cut by the chunk end, so it pools.
        assert_eq!(o.len(), 1, "{o:?}");
        assert_eq!((o[0].t0_ms, o[0].t1_ms, o[0].speech_ms), (0, 1_900, 1_600));
        assert_eq!(l2.pools[&0].speech_ms, 1_000);
    }

    #[test]
    fn slots_get_speakers_and_become_visible_once_embedded() {
        let mut l2 = L2::default();
        let ev = l2.step(0, 30_000, &[(1, 500, 1_000), (0, 2_000, 9_000)], vec![]);
        assert!(ev.is_empty());
        assert_eq!(l2.speaker_count(), 2);
        assert_eq!(l2.speaker_at(0, 3_000), None, "not established");
        let ev = l2.step(
            30_000,
            60_000,
            &[(0, 30_000, 40_000)],
            vec![obs(0, 30_000, 40_000, ObsKind::Turn, axis(0))],
        );
        assert_eq!(
            ev,
            vec![Event::Establish {
                slot: 0,
                from_ms: 0
            }]
        );
        // Slot 0 was created second (its first activity is later).
        assert_eq!(l2.speaker_at(0, 3_000), Some(1));
        assert_eq!(l2.speaker_at(1, 600), None);
    }

    #[test]
    fn one_voice_in_two_slots_merges_into_the_earlier() {
        let mut l2 = L2::default();
        let mut ev = Vec::new();
        for c in 0..2u64 {
            let c0 = c * 30_000;
            ev.extend(l2.step(
                c0,
                c0 + 30_000,
                &[(0, c0, c0 + 10_000), (1, c0 + 15_000, c0 + 25_000)],
                vec![
                    obs(0, c0, c0 + 10_000, ObsKind::Turn, axis(0)),
                    obs(1, c0 + 15_000, c0 + 25_000, ObsKind::Turn, axis(0)),
                ],
            ));
        }
        assert!(
            ev.contains(&Event::Merge {
                drop: 1,
                keep: 0,
                sim: 1.0
            }),
            "{ev:?}"
        );
        assert_eq!(l2.speaker_at(1, 50_000), Some(0));
    }

    #[test]
    fn a_backchannel_slot_joins_at_the_low_threshold() {
        let mut l2 = L2::default();
        let mut hum = axis(0);
        hum[1] = 2.0; // cos 0.45 with axis(0): under 0.7, over 0.25
        let hum: Vec<f32> = unit(&widen(&hum)).unwrap();
        l2.step(
            0,
            30_000,
            &[(0, 0, 10_000), (1, 12_000, 14_000)],
            vec![
                obs(0, 0, 10_000, ObsKind::Turn, axis(0)),
                obs(0, 20_000, 28_000, ObsKind::Turn, axis(0)),
                obs(1, 12_000, 14_000, ObsKind::Pool, hum.clone()),
            ],
        );
        // v2: one pooled observation is not enough to join.
        assert_eq!(l2.resolve(1), 1);
        l2.step(
            30_000,
            60_000,
            &[(1, 42_000, 44_000)],
            vec![obs(1, 42_000, 44_000, ObsKind::Pool, hum)],
        );
        assert_eq!(l2.resolve(1), 0, "the hums are the talker's");
    }

    #[test]
    fn a_slot_holding_two_people_does_not_merge_with_one_of_them() {
        // Slot 0 holds voice A three times and voice B twice: its centroid
        // leans to A. Slot 1 is A alone. The centroids are close enough to
        // merge, but two of slot 0's five turns sound nothing like A.
        let mut l2 = L2::default();
        let mut a = axis(0);
        a[1] = 0.3;
        let a = unit(&widen(&a)).unwrap();
        let b = axis(2);
        let turns0 = [a.clone(), a.clone(), a.clone(), b.clone(), b];
        let mut o: Vec<Observation> = turns0
            .iter()
            .enumerate()
            .map(|(i, v)| {
                obs(
                    0,
                    i as u64 * 5_000,
                    i as u64 * 5_000 + 4_000,
                    ObsKind::Turn,
                    v.clone(),
                )
            })
            .collect();
        o.push(obs(1, 26_000, 28_000, ObsKind::Turn, a.clone()));
        o.push(obs(1, 28_000, 29_900, ObsKind::Turn, a));
        let ev = l2.step(0, 30_000, &[(0, 0, 25_000), (1, 26_000, 30_000)], o);
        let sim = cos(&l2.speakers[0].sum, &l2.speakers[1].sum);
        assert!(sim >= MERGE_SIM, "centroids close enough to merge: {sim}");
        assert!(
            !ev.iter().any(|e| matches!(e, Event::Merge { .. })),
            "{ev:?}"
        );
        assert_eq!((l2.resolve(0), l2.resolve(1)), (0, 1));
    }

    #[test]
    fn two_people_stay_apart() {
        let mut l2 = L2::default();
        for c in 0..4u64 {
            let c0 = c * 30_000;
            l2.step(
                c0,
                c0 + 30_000,
                &[(0, c0, c0 + 10_000), (1, c0 + 15_000, c0 + 25_000)],
                vec![
                    obs(0, c0, c0 + 10_000, ObsKind::Turn, axis(0)),
                    obs(1, c0 + 15_000, c0 + 25_000, ObsKind::Turn, axis(1)),
                ],
            );
        }
        assert_eq!((l2.resolve(0), l2.resolve(1)), (0, 1));
        assert!(!l2.fifth_voice());
    }

    #[test]
    fn a_slot_whose_voice_changes_to_a_known_speaker_is_rebound() {
        let mut l2 = L2::default();
        let mut ev = Vec::new();
        // Slots 0 (voice A) and 1 (voice B) for four chunks; then slot 1
        // starts carrying A, while slot 0 is silent.
        for c in 0..6u64 {
            let c0 = c * 30_000;
            let (act, o) = if c < 4 {
                (
                    vec![(0, c0, c0 + 10_000), (1, c0 + 15_000, c0 + 25_000)],
                    vec![
                        obs(0, c0, c0 + 10_000, ObsKind::Turn, axis(0)),
                        obs(1, c0 + 15_000, c0 + 25_000, ObsKind::Turn, axis(1)),
                    ],
                )
            } else {
                (
                    vec![(1, c0, c0 + 25_000)],
                    vec![
                        obs(1, c0, c0 + 10_000, ObsKind::Turn, axis(0)),
                        obs(1, c0 + 12_000, c0 + 22_000, ObsKind::Turn, axis(0)),
                    ],
                )
            };
            ev.extend(l2.step(c0, c0 + 30_000, &act, o));
        }
        assert!(
            ev.contains(&Event::Rebind {
                slot: 1,
                from_ms: 120_000,
                from: 1,
                to: 0
            }),
            "{ev:?}"
        );
        assert_eq!(
            l2.speaker_at(1, 100_000),
            Some(1),
            "earlier lines keep their label"
        );
        assert_eq!(l2.speaker_at(1, 125_000), Some(0));
        assert_eq!(l2.rebinds_within(1, 20_000, 200_000), vec![120_000]);
    }

    #[test]
    fn long_turns_matching_no_one_raise_the_fifth_voice_flag() {
        let mut l2 = L2::default();
        let mut ev = Vec::new();
        for c in 0..6u64 {
            let c0 = c * 30_000;
            let v = if c < 4 { axis(0) } else { axis(5) };
            ev.extend(l2.step(
                c0,
                c0 + 30_000,
                &[(0, c0, c0 + 10_000), (1, c0 + 15_000, c0 + 25_000)],
                vec![
                    obs(0, c0, c0 + 10_000, ObsKind::Turn, v),
                    obs(1, c0 + 15_000, c0 + 25_000, ObsKind::Turn, axis(1)),
                ],
            ));
        }
        assert!(
            ev.contains(&Event::FifthVoice {
                slot: 0,
                at_ms: 150_000
            }),
            "{ev:?}"
        );
        assert!(l2.fifth_voice());
        // Four observations is under FIFTH_EXCL_N: the first outlier was
        // still absorbed; at five the second is kept out.
        assert_eq!(l2.speakers[0].n, 5);
    }

    #[test]
    fn state_round_trips_through_json() {
        let mut l2 = L2::default();
        let mut e = Voices(vec![axis(0)]);
        l2.chunk(0, 30_000, &[(0, 0, 1_000)], &voice(0, 30_000), &mut e);
        let back: L2 = serde_json::from_str(&serde_json::to_string(&l2).unwrap()).unwrap();
        assert_eq!(back, l2);
    }

    // ---- replay against diar-eval's reference -------------------------

    #[derive(Deserialize)]
    struct Fixture {
        name: String,
        slots: Vec<String>,
        segs: Vec<(f64, f64, String)>,
        obs: Vec<(f64, f64, String, f64, u8, Vec<f32>)>,
        #[serde(default)]
        bounds: Option<Vec<f64>>,
        events: Vec<serde_json::Value>,
        flags: Vec<serde_json::Value>,
        labels: Vec<(f64, f64, String)>,
    }

    fn ms(s: f64) -> u64 {
        (s * 1000.0).round() as u64
    }

    /// Run a fixture through `step` in 30 s chunks; return events, flags
    /// and the relabelled segments, as l2.py writes them.
    /// Events, fifth-voice flags and relabelled segments.
    type Replayed = (Vec<String>, Vec<String>, Vec<(u64, u64, usize)>);

    fn replay(f: &Fixture) -> Replayed {
        let slot = |n: &str| f.slots.iter().position(|s| s == n).expect("slot") as u32;
        let segs: Vec<(u32, u64, u64)> = f
            .segs
            .iter()
            .map(|(a, b, s)| (slot(s), ms(*a), ms(*b)))
            .collect();
        let mut obs: Vec<Observation> = f
            .obs
            .iter()
            .map(|(t0, t1, s, sp, kind, v)| Observation {
                slot: slot(s),
                t0_ms: ms(*t0),
                t1_ms: ms(*t1),
                speech_ms: ms(*sp),
                kind: if *kind == 0 {
                    ObsKind::Turn
                } else {
                    ObsKind::Pool
                },
                vec: v.clone(),
            })
            .collect();
        obs.sort_by_key(|o| o.t1_ms);
        let end = segs.iter().map(|s| s.2).max().unwrap_or(0);
        let mut l2 = L2::default();
        let (mut events, mut flags) = (Vec::new(), Vec::new());
        let mut next = 0;
        // The stream's own commit times when the fixture has them (a live
        // run), else every 30 s; as l2.py, the last ends at the last turn.
        let mut ends: Vec<u64> = match &f.bounds {
            Some(b) => b.iter().map(|&t| ms(t)).collect(),
            None => (1..=end.div_ceil(30_000)).map(|c| c * 30_000).collect(),
        };
        if ends.last().is_some_and(|&e| e < end) {
            ends.push(end);
        }
        let mut c0 = 0;
        for &c1 in &ends {
            let c0_here = c0;
            c0 = c1;
            let c0 = c0_here;
            let act: Vec<(u32, u64, u64)> = segs
                .iter()
                .copied()
                .filter(|s| s.2 > c0 && s.1 < c1)
                .collect();
            let mut batch = Vec::new();
            while next < obs.len() && obs[next].t1_ms <= c1 {
                batch.push(obs[next].clone());
                next += 1;
            }
            for e in l2.step(c0, c1, &act, batch) {
                match e {
                    Event::Merge { drop, keep, .. } => events.push(format!("merge {drop}->{keep}")),
                    Event::Rebind {
                        slot,
                        from_ms,
                        from,
                        to,
                    } => events.push(format!(
                        "drift {} {from}->{to} @{}",
                        f.slots[slot as usize],
                        (from_ms as f64 / 100.0).round()
                    )),
                    Event::FifthVoice { slot, at_ms } => flags.push(format!(
                        "{} @{}",
                        f.slots[slot as usize],
                        (at_ms as f64 / 100.0).round()
                    )),
                    Event::Establish { .. } => {}
                }
            }
        }
        // Final labels, as l2.py's output section.
        let mut order: Vec<usize> = Vec::new();
        let mut out = Vec::new();
        for &(s, t0, t1) in &segs {
            let st = &l2.slots[&s];
            let Some(est) = st.established_ms else {
                continue;
            };
            if t1 + RETRO_MS <= est {
                continue;
            }
            let t0 = t0.max(est.saturating_sub(RETRO_MS));
            let mut edges = vec![t0];
            edges.extend(l2.rebinds_within(s, t0, t1));
            edges.push(t1);
            for w in edges.windows(2) {
                let mut b = st.binds[0].1;
                for &(from, sp) in &st.binds {
                    if from <= w[0] {
                        b = sp;
                    }
                }
                let r = l2.root(b);
                if l2.speakers[r].n == 0 {
                    continue;
                }
                let lab = match order.iter().position(|&x| x == r) {
                    Some(i) => i + 1,
                    None => {
                        order.push(r);
                        order.len()
                    }
                };
                out.push((w[0], w[1], lab));
            }
        }
        (events, flags, out)
    }

    /// `VOXTYPE_L2_REPLAY=<dir>`: fixtures from
    /// `scripts/dev/l2-replay-fixtures.py`. Every file's events, flags and
    /// final labels must equal the reference's.
    #[test]
    #[ignore = "needs VOXTYPE_L2_REPLAY fixtures from diar-eval"]
    fn l2_replay_matches_reference() {
        let dir = std::env::var("VOXTYPE_L2_REPLAY").expect("VOXTYPE_L2_REPLAY");
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        files.sort();
        assert!(!files.is_empty());
        let mut failed = Vec::new();
        for path in files {
            let f: Fixture = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let (events, flags, labels) = replay(&f);
            let want_events: Vec<String> = f
                .events
                .iter()
                .map(|e| match e["ev"].as_str().unwrap() {
                    "merge" => format!("merge {}->{}", e["drop"], e["keep"]),
                    _ => format!(
                        "drift {} {}->{} @{}",
                        e["slot"].as_str().unwrap(),
                        e["from"],
                        e["to"],
                        (e["t"].as_f64().unwrap() * 10.0).round()
                    ),
                })
                .collect();
            let want_flags: Vec<String> = f
                .flags
                .iter()
                .map(|e| {
                    format!(
                        "{} @{}",
                        e["slot"].as_str().unwrap(),
                        (e["t"].as_f64().unwrap() * 10.0).round()
                    )
                })
                .collect();
            let want_labels: Vec<(u64, u64, usize)> = f
                .labels
                .iter()
                .map(|(a, b, l)| (ms(*a), ms(*b), l[1..].parse().unwrap()))
                .collect();
            let same_labels = labels.len() == want_labels.len()
                && labels
                    .iter()
                    .zip(&want_labels)
                    .all(|(a, b)| a.2 == b.2 && a.0.abs_diff(b.0) <= 1 && a.1.abs_diff(b.1) <= 1);
            println!(
                "{:10} events {:?} flags {:?} labels {}/{} {}",
                f.name,
                events,
                flags,
                labels.len(),
                want_labels.len(),
                if same_labels { "same" } else { "DIFFERENT" }
            );
            if events != want_events || flags != want_flags || !same_labels {
                failed.push(format!("{}: events {events:?} vs {want_events:?}, flags {flags:?} vs {want_flags:?}, labels same: {same_labels}", f.name));
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }
}
