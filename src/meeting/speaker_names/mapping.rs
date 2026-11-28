//! Join the meeting client's speaker indicator to the diarized lines.
//!
//! The browser extension reports who the Zoom or Meet web client lights as
//! the active speaker, with wall-clock timestamps. The diarizer reports
//! which anonymous voice ("Remote 1", "Remote 2") spoke when. This module
//! joins the two at two levels:
//!
//! * [`assign`] names a diarized speaker key when the indicator agrees with
//!   it clearly and for long enough, over everything heard so far.
//! * [`name_line`] names one line when a single name covers most of it.
//!   This is what splits a cluster that holds several people and merges
//!   two clusters that are one person.
//!
//! Rules, in the order they matter:
//!
//! * Lag. The indicator lights 0.3 to 1 s after the voice starts. Indicator
//!   intervals are shifted earlier by a lag measured from the data
//!   (indicator switches that follow a turn onset) or taken from [`Params`].
//! * Flicker. A lit interval shorter than `min_active_ms` is folded into the
//!   one before it.
//! * Crosstalk. Time where two diarized speakers overlap is not evidence for
//!   either of them.
//! * Self. Names the caller excludes, names the client marks as the user,
//!   and names lit over the microphone far more than over the loopback are
//!   never assigned.
//! * Ambiguity. A key or line stays unnamed unless the winning name has
//!   enough evidence, a clear share of the observed time, and a margin over
//!   the runner-up.
//! * Shared names. Two keys may get the same name (a diarizer that split
//!   one person), but only when the indicator switched to that name at the
//!   second key's turn onsets. A sticky spotlight that stays on one person
//!   while another talks never produces those switches.
//!
//! Pure: no I/O, no clocks, no globals. A port of the spike's
//! `speaker_map.py`, whose tests are ported one to one below.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// One transcript line as the mapping sees it, on the meeting clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The segment ID, so a decision can be applied to the line
    pub id: u32,
    /// The speaker the diarizer gave the line (never a hand-made move)
    pub key: String,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Heard on the microphone; otherwise on the loopback
    pub mic: bool,
}

impl Line {
    pub fn duration(&self) -> i64 {
        (self.end_ms - self.start_ms).max(0)
    }

    fn loopback(&self) -> bool {
        !self.mic
    }
}

/// The client's indicator state from `t_ms` (meeting time) until the next
/// event.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerEvent {
    pub t_ms: i64,
    /// The names lit, sorted
    pub active: Vec<String>,
    pub confidence: f64,
    /// The user's own name, when the client marks it
    pub self_name: Option<String>,
    /// The state is unchanged; the event only proves the stream is alive
    pub heartbeat: bool,
    /// A screen share or a pinned or spotlit tile is on screen, so the
    /// client may keep one tile lit whoever talks
    pub held: bool,
    /// Everyone the client shows in the call, sorted, when the event says;
    /// `None` leaves the roster as the last event that gave one
    pub roster: Option<Vec<String>>,
}

impl SpeakerEvent {
    pub fn new(t_ms: i64, active: &[&str]) -> Self {
        let mut active: Vec<String> = active.iter().map(|s| s.to_string()).collect();
        active.sort();
        active.dedup();
        Self {
            t_ms,
            active,
            confidence: 1.0,
            self_name: None,
            heartbeat: false,
            held: false,
            roster: None,
        }
    }
}

/// Thresholds for [`assign`]. The defaults are the spike's, tested against
/// synthetic meetings and a real two-hour call.
#[derive(Debug, Clone, PartialEq)]
pub struct Params {
    /// A fixed lag, or `None` to measure it and fall back to `default_lag_ms`
    pub lag_ms: Option<i64>,
    pub default_lag_ms: i64,
    pub min_lag_ms: i64,
    pub max_lag_ms: i64,
    /// Indicator switches farther than this after a turn onset don't measure lag
    pub lag_window_ms: i64,
    pub min_lag_samples: usize,
    /// Lit intervals shorter than this are flicker
    pub min_active_ms: i64,
    /// A state not refreshed by an event for this long has gone stale (the
    /// tab closed, the extension stopped)
    pub max_hold_ms: i64,
    /// Lines shorter than this carry too little timing to vote
    pub min_segment_ms: i64,
    /// A silence longer than this before a line makes it a turn onset
    pub onset_gap_ms: i64,
    pub min_speech_ms: i64,
    pub min_evidence_ms: f64,
    pub min_coverage: f64,
    pub min_share: f64,
    pub min_margin: f64,
    /// Indicator switches needed to give a second key a name another key holds
    pub min_shared_onsets: u32,
    /// A name lit this many times more over the mic than the loopback is the user
    pub self_ratio: f64,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            lag_ms: None,
            default_lag_ms: 600,
            min_lag_ms: 0,
            max_lag_ms: 1500,
            lag_window_ms: 2000,
            min_lag_samples: 3,
            min_active_ms: 300,
            max_hold_ms: 120_000,
            min_segment_ms: 700,
            onset_gap_ms: 1500,
            min_speech_ms: 3000,
            min_evidence_ms: 3000.0,
            min_coverage: 0.25,
            min_share: 0.6,
            min_margin: 1.8,
            min_shared_onsets: 2,
            self_ratio: 2.0,
        }
    }
}

/// Why a key got its name, or did not.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub key: String,
    pub name: Option<String>,
    pub reason: String,
    pub speech_ms: i64,
    pub evidence_ms: f64,
    pub runner_up: Option<String>,
    pub runner_up_ms: f64,
    pub share: f64,
    pub coverage: f64,
    pub onsets: u32,
    pub shared: bool,
}

/// What [`assign`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    /// Speaker key to name, for the keys that got one
    pub names: BTreeMap<String, String>,
    pub decisions: BTreeMap<String, Decision>,
    pub lag_ms: i64,
    pub lag_measured: bool,
    pub lag_samples: usize,
    /// Names never assigned: excluded by the caller, marked as the user by
    /// the client, or found to be the user from the microphone
    pub excluded: BTreeSet<String>,
}

/// A stretch of time the indicator lit `names`.
#[derive(Debug, Clone, PartialEq)]
pub struct Lit {
    pub start: i64,
    pub end: i64,
    pub names: BTreeSet<String>,
    pub confidence: f64,
    /// Some of it was lit under a screen share or a pinned tile
    pub held: bool,
}

/// Turn indicator events into intervals, with flicker folded away.
pub fn lit_intervals(events: &[SpeakerEvent], params: &Params) -> Vec<Lit> {
    let mut events: Vec<&SpeakerEvent> = events.iter().collect();
    events.sort_by_key(|e| e.t_ms);
    let mut raw: Vec<Lit> = Vec::new();
    for (i, ev) in events.iter().enumerate() {
        let next = events
            .get(i + 1)
            .map(|n| n.t_ms)
            .unwrap_or(ev.t_ms + params.max_hold_ms);
        // Heartbeats refresh the hold: the state lasts until the next event,
        // never longer than max_hold_ms past the last proof of life.
        let end = next.min(ev.t_ms + params.max_hold_ms);
        if end > ev.t_ms {
            raw.push(Lit {
                start: ev.t_ms,
                end,
                names: ev.active.iter().cloned().collect(),
                confidence: ev.confidence,
                held: ev.held,
            });
        }
    }
    // Extend across heartbeats: consecutive equal states merge.
    let mut merged: Vec<Lit> = Vec::new();
    for lit in raw {
        match merged.last_mut() {
            Some(prev) if prev.names == lit.names && prev.end >= lit.start => {
                prev.end = prev.end.max(lit.end);
                prev.confidence = prev.confidence.min(lit.confidence);
                prev.held |= lit.held;
            }
            _ => merged.push(lit),
        }
    }
    // Fold flicker into the interval before it.
    let mut out: Vec<Lit> = Vec::new();
    for lit in merged {
        let short = lit.end - lit.start < params.min_active_ms;
        match out.last_mut() {
            Some(prev) if short && prev.end >= lit.start => {
                prev.end = lit.end;
            }
            Some(prev) if prev.names == lit.names && prev.end >= lit.start => {
                prev.end = lit.end;
                prev.confidence = prev.confidence.min(lit.confidence);
                prev.held |= lit.held;
            }
            _ => out.push(lit),
        }
    }
    out
}

/// `span` minus the union of `cuts`.
pub fn subtract(span: (i64, i64), cuts: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut pieces = vec![span];
    for &(c0, c1) in cuts {
        let mut next = Vec::new();
        for (p0, p1) in pieces {
            if c1 <= p0 || c0 >= p1 {
                next.push((p0, p1));
                continue;
            }
            if c0 > p0 {
                next.push((p0, c0));
            }
            if c1 < p1 {
                next.push((c1, p1));
            }
        }
        pieces = next;
    }
    pieces
}

/// For each loopback line (by index), the parts no other key overlaps.
fn solo_spans(lines: &[Line]) -> HashMap<usize, Vec<(i64, i64)>> {
    let mut loop_idx: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].loopback()).collect();
    loop_idx.sort_by_key(|&i| lines[i].start_ms);
    // Lines are short, so only neighbours that start before this line ends
    // can overlap it; the longest line bounds how far back to look.
    let longest = loop_idx
        .iter()
        .map(|&i| lines[i].duration())
        .max()
        .unwrap_or(0);
    let mut out = HashMap::new();
    for (pos, &i) in loop_idx.iter().enumerate() {
        let s = &lines[i];
        let mut others = Vec::new();
        for &j in loop_idx[..pos].iter().rev() {
            let o = &lines[j];
            if o.start_ms + longest < s.start_ms {
                break;
            }
            if o.key != s.key && o.end_ms > s.start_ms && o.start_ms < s.end_ms {
                others.push((o.start_ms, o.end_ms));
            }
        }
        for &j in &loop_idx[pos + 1..] {
            let o = &lines[j];
            if o.start_ms >= s.end_ms {
                break;
            }
            if o.key != s.key && o.end_ms > s.start_ms {
                others.push((o.start_ms, o.end_ms));
            }
        }
        out.insert(i, subtract((s.start_ms, s.end_ms), &others));
    }
    out
}

/// Loopback lines that start a turn: a new key, or speech after a pause.
pub fn turn_onsets<'a>(lines: &'a [Line], params: &Params) -> Vec<&'a Line> {
    let mut loopback: Vec<&Line> = lines.iter().filter(|l| l.loopback()).collect();
    loopback.sort_by_key(|l| l.start_ms);
    let mut onsets = Vec::new();
    let mut prev: Option<&Line> = None;
    for s in loopback {
        let is_onset = match prev {
            None => true,
            Some(p) => s.key != p.key || s.start_ms - p.end_ms >= params.onset_gap_ms,
        };
        if is_onset {
            onsets.push(s);
        }
        prev = match prev {
            Some(p) if s.end_ms < p.end_ms => Some(p),
            _ => Some(s),
        };
    }
    onsets
}

/// Times the indicator lit a new name, with the newly lit names.
pub fn switches(events: &[SpeakerEvent]) -> Vec<(i64, BTreeSet<String>)> {
    let mut sorted: Vec<&SpeakerEvent> = events.iter().collect();
    sorted.sort_by_key(|e| e.t_ms);
    let mut out = Vec::new();
    let mut before: BTreeSet<String> = BTreeSet::new();
    for ev in sorted {
        let now: BTreeSet<String> = ev.active.iter().cloned().collect();
        let added: BTreeSet<String> = now.difference(&before).cloned().collect();
        if !added.is_empty() {
            out.push((ev.t_ms, added));
        }
        before = now;
    }
    out
}

/// The median delay from a turn onset to the indicator switch that follows
/// it, as (lag, measured, samples). Falls back to `default_lag_ms` with too
/// few samples, as in a 1:1 where the indicator never moves.
pub fn measure_lag(lines: &[Line], events: &[SpeakerEvent], params: &Params) -> (i64, bool, usize) {
    let onsets: Vec<i64> = turn_onsets(lines, params)
        .iter()
        .map(|o| o.start_ms)
        .collect();
    let mut samples: Vec<i64> = Vec::new();
    for (t, _) in switches(events) {
        // The latest onset at or before the switch, within the window.
        let latest = onsets
            .iter()
            .copied()
            .filter(|&o| t - o >= 0 && t - o <= params.lag_window_ms)
            .max();
        if let Some(o) = latest {
            samples.push(t - o);
        }
    }
    if samples.len() < params.min_lag_samples {
        return (params.default_lag_ms, false, samples.len());
    }
    samples.sort_unstable();
    let n = samples.len();
    let median = if n % 2 == 1 {
        samples[n / 2] as f64
    } else {
        (samples[n / 2 - 1] + samples[n / 2]) as f64 / 2.0
    };
    let lag = (median.trunc() as i64).clamp(params.min_lag_ms, params.max_lag_ms);
    (lag, true, n)
}

/// `events` moved `lag` ms earlier, onto the voice's timeline.
pub fn shift(events: &[SpeakerEvent], lag: i64) -> Vec<SpeakerEvent> {
    events
        .iter()
        .map(|e| SpeakerEvent {
            t_ms: e.t_ms - lag,
            ..e.clone()
        })
        .collect()
}

/// The lit intervals that overlap `(s0, s1)`, from `lits` sorted by start.
fn overlapping(lits: &[Lit], s0: i64, s1: i64, max_len: i64) -> impl Iterator<Item = &Lit> {
    let from = lits.partition_point(|l| l.start < s0 - max_len);
    lits[from..]
        .iter()
        .take_while(move |l| l.start < s1)
        .filter(move |l| l.end > s0)
}

fn longest(lits: &[Lit]) -> i64 {
    lits.iter().map(|l| l.end - l.start).max().unwrap_or(0)
}

/// Name the loopback speaker keys in `lines` from indicator `events`.
pub fn assign(
    lines: &[Line],
    events: &[SpeakerEvent],
    params: &Params,
    exclude: &[String],
) -> Assignment {
    let (lag, measured, samples) = match params.lag_ms {
        Some(lag) => (lag, false, 0),
        None => measure_lag(lines, events, params),
    };

    let lits = lit_intervals(&shift(events, lag), params);
    let max_len = longest(&lits);

    let mut excluded: BTreeSet<String> = exclude
        .iter()
        .filter(|n| !n.trim().is_empty())
        .cloned()
        .collect();
    excluded.extend(events.iter().filter_map(|e| e.self_name.clone()));

    let mut evidence: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
    let mut speech: BTreeMap<String, i64> = BTreeMap::new();
    let mut mic_lit: BTreeMap<String, f64> = BTreeMap::new();
    let mut loop_lit: BTreeMap<String, f64> = BTreeMap::new();

    let solo = solo_spans(lines);
    for (i, seg) in lines.iter().enumerate() {
        if seg.loopback() {
            *speech.entry(seg.key.clone()).or_default() += seg.duration();
        }
        if seg.duration() < params.min_segment_ms {
            continue;
        }
        let spans = if seg.loopback() {
            solo.get(&i)
                .cloned()
                .unwrap_or_else(|| vec![(seg.start_ms, seg.end_ms)])
        } else {
            vec![(seg.start_ms, seg.end_ms)]
        };
        for (s0, s1) in spans {
            for lit in overlapping(&lits, s0, s1, max_len) {
                let ov = s1.min(lit.end) - s0.max(lit.start);
                if ov <= 0 || lit.names.is_empty() {
                    continue;
                }
                let credit = ov as f64 * lit.confidence / lit.names.len() as f64;
                for name in &lit.names {
                    if seg.mic {
                        *mic_lit.entry(name.clone()).or_default() += credit;
                    } else {
                        *loop_lit.entry(name.clone()).or_default() += credit;
                        *evidence
                            .entry(seg.key.clone())
                            .or_default()
                            .entry(name.clone())
                            .or_default() += credit;
                    }
                }
            }
        }
    }

    for (name, on_mic) in &mic_lit {
        let on_loop = loop_lit.get(name).copied().unwrap_or(0.0);
        if *on_mic >= params.min_evidence_ms && *on_mic > params.self_ratio * on_loop {
            excluded.insert(name.clone());
        }
    }

    // Indicator switches to a name right after a key's turn onset.
    let mut onset_hits: HashMap<String, HashMap<String, u32>> = HashMap::new();
    let onsets = turn_onsets(lines, params);
    let near_ms = params.min_active_ms.max(400);
    for (t, names) in switches(events) {
        let aligned = t - lag;
        let near: Vec<&&Line> = onsets
            .iter()
            .filter(|o| (aligned - o.start_ms).abs() <= near_ms)
            .collect();
        if near.len() == 1 {
            for name in names {
                *onset_hits
                    .entry(near[0].key.clone())
                    .or_default()
                    .entry(name)
                    .or_default() += 1;
            }
        }
    }

    let keys: BTreeSet<String> = lines
        .iter()
        .filter(|l| l.loopback())
        .map(|l| l.key.clone())
        .collect();
    let mut decisions: BTreeMap<String, Decision> = BTreeMap::new();
    for key in keys {
        let mut ranked: Vec<(String, f64)> = evidence
            .get(&key)
            .map(|votes| {
                votes
                    .iter()
                    .filter(|(n, _)| !excluded.contains(*n))
                    .map(|(n, v)| (n.clone(), *v))
                    .collect()
            })
            .unwrap_or_default();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let observed: f64 = ranked.iter().map(|(_, v)| v).sum();
        let spoken = speech.get(&key).copied().unwrap_or(0);
        let mut d = Decision {
            key: key.clone(),
            name: None,
            reason: String::new(),
            speech_ms: spoken,
            evidence_ms: 0.0,
            runner_up: None,
            runner_up_ms: 0.0,
            share: 0.0,
            coverage: 0.0,
            onsets: 0,
            shared: false,
        };
        if let Some((top, top_ms)) = ranked.first() {
            d.evidence_ms = *top_ms;
            d.share = if observed > 0.0 {
                top_ms / observed
            } else {
                0.0
            };
            if let Some((second, second_ms)) = ranked.get(1) {
                d.runner_up = Some(second.clone());
                d.runner_up_ms = *second_ms;
            }
            d.onsets = onset_hits
                .get(&key)
                .and_then(|h| h.get(top))
                .copied()
                .unwrap_or(0);
        }
        d.coverage = if spoken > 0 {
            observed / spoken as f64
        } else {
            0.0
        };
        d.reason = if spoken < params.min_speech_ms {
            "too little speech"
        } else if ranked.is_empty() {
            "never lit while speaking"
        } else if d.evidence_ms < params.min_evidence_ms {
            "not enough evidence"
        } else if d.coverage < params.min_coverage {
            "indicator rarely lit while speaking"
        } else if d.share < params.min_share {
            "ambiguous: no clear majority"
        } else if d.runner_up.is_some() && d.evidence_ms < params.min_margin * d.runner_up_ms {
            "ambiguous: runner-up too close"
        } else {
            d.name = ranked.first().map(|(n, _)| n.clone());
            "named"
        }
        .to_string();
        decisions.insert(key, d);
    }

    // A name on several keys: the key with the most evidence keeps it
    // outright; any other key keeps it only with switch evidence of its own.
    let mut by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for d in decisions.values() {
        if let Some(name) = &d.name {
            by_name.entry(name.clone()).or_default().push(d.key.clone());
        }
    }
    for holders in by_name.values_mut() {
        if holders.len() < 2 {
            continue;
        }
        holders.sort_by(|a, b| {
            decisions[b]
                .evidence_ms
                .total_cmp(&decisions[a].evidence_ms)
                .then_with(|| a.cmp(b))
        });
        let first = holders[0].clone();
        for key in &holders[1..] {
            if decisions[key].onsets >= params.min_shared_onsets {
                decisions.get_mut(key).unwrap().shared = true;
                decisions.get_mut(&first).unwrap().shared = true;
            } else {
                let d = decisions.get_mut(key).unwrap();
                d.name = None;
                d.reason = format!("name held by {first}, no switch evidence");
            }
        }
    }

    let names = decisions
        .iter()
        .filter_map(|(k, d)| d.name.clone().map(|n| (k.clone(), n)))
        .collect();
    Assignment {
        names,
        decisions,
        lag_ms: lag,
        lag_measured: measured,
        lag_samples: samples,
        excluded,
    }
}

/// Thresholds for [`name_line`]: the rule that named most lines of a real
/// two-hour Zoom call correctly, including the lines of a cluster that held
/// a dozen people.
#[derive(Debug, Clone, PartialEq)]
pub struct LineRule {
    /// Shorter lines carry too little timing to name
    pub min_line_ms: i64,
    /// The winner covers at least this share of the line
    pub min_share: f64,
    /// And at least this many times the runner-up's time
    pub min_margin: f64,
}

impl Default for LineRule {
    fn default() -> Self {
        Self {
            min_line_ms: 1500,
            min_share: 0.7,
            min_margin: 3.0,
        }
    }
}

/// Who the indicator shows for one line, if one name clearly dominates it.
///
/// `lits` are on the voice's timeline (lag already applied, see [`shift`]),
/// sorted by start. Only intervals with a single name lit count, and never
/// an `excluded` name: time where two names are lit, or the user is, says
/// nothing about who this line is. Neither does time under a screen share
/// or a pinned tile, when the client can keep one tile lit whoever talks.
pub fn name_line(
    line: &Line,
    lits: &[Lit],
    excluded: &BTreeSet<String>,
    rule: &LineRule,
) -> Option<String> {
    if line.mic || line.duration() < rule.min_line_ms {
        return None;
    }
    let (a, b) = (line.start_ms, line.end_ms);
    let mut cover: BTreeMap<&str, i64> = BTreeMap::new();
    for lit in overlapping(lits, a, b, longest(lits)) {
        if lit.names.len() != 1 || lit.held {
            continue;
        }
        let name = lit.names.iter().next().unwrap();
        if excluded.contains(name) {
            continue;
        }
        let ov = b.min(lit.end) - a.max(lit.start);
        if ov > 0 {
            *cover.entry(name.as_str()).or_default() += ov;
        }
    }
    let mut ranked: Vec<(&str, i64)> = cover.into_iter().collect();
    ranked.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(y.0)));
    let (top, top_ms) = *ranked.first()?;
    let second = ranked.get(1).map(|r| r.1).unwrap_or(0);
    let share = top_ms as f64 / (b - a) as f64;
    (share >= rule.min_share && top_ms as f64 >= rule.min_margin * second as f64)
        .then(|| top.to_string())
}

/// Maps wall-clock epoch ms to meeting ms through recorded anchors.
///
/// The daemon records an anchor `(epoch_ms, meeting_ms)` at each chunk's
/// first and last sample. Between anchors time runs linearly; a pause is
/// two anchors with the same `meeting_ms`, so anything said while paused
/// lands on the moment of the pause. Events before the first anchor map to
/// `None`; after the last, time runs on at real speed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Clock {
    anchors: Vec<(f64, i64)>,
}

impl Clock {
    pub fn new(anchors: &[(f64, i64)]) -> Self {
        let mut clock = Self::default();
        for &(e, m) in anchors {
            clock.add(e, m);
        }
        clock
    }

    /// Record that the meeting was at `meeting_ms` at wall time `epoch_ms`.
    pub fn add(&mut self, epoch_ms: f64, meeting_ms: i64) {
        let at = self
            .anchors
            .partition_point(|&(e, m)| (e, m) <= (epoch_ms, meeting_ms));
        if self.anchors.get(at.wrapping_sub(1)) != Some(&(epoch_ms, meeting_ms)) {
            self.anchors.insert(at, (epoch_ms, meeting_ms));
        }
    }

    pub fn anchors(&self) -> &[(f64, i64)] {
        &self.anchors
    }

    pub fn is_empty(&self) -> bool {
        self.anchors.is_empty()
    }

    pub fn to_meeting_ms(&self, epoch_ms: f64) -> Option<i64> {
        let a = &self.anchors;
        let first = a.first()?;
        if epoch_ms < first.0 {
            return None;
        }
        // The first pair whose span holds the time, as the spike scans them.
        let i = a.partition_point(|&(e, _)| e < epoch_ms).max(1) - 1;
        for w in a[i.saturating_sub(1)..].windows(2) {
            let ((e0, m0), (e1, m1)) = (w[0], w[1]);
            if e0 <= epoch_ms && epoch_ms <= e1 {
                if e1 == e0 || m1 == m0 {
                    return Some(m0);
                }
                let m = m0 as f64 + (epoch_ms - e0) * (m1 - m0) as f64 / (e1 - e0);
                return Some(m.round() as i64);
            }
            if e0 > epoch_ms {
                break;
            }
        }
        let (e_last, m_last) = *a.last().unwrap();
        Some((m_last as f64 + epoch_ms - e_last).round() as i64)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small deterministic generator, so the jittered tests need no crate.
    pub(crate) struct Rng(u64);

    impl Rng {
        pub(crate) fn new(seed: u64) -> Self {
            Self(
                seed.wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407),
            )
        }

        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }

        /// In `lo..=hi`
        pub(crate) fn range(&mut self, lo: i64, hi: i64) -> i64 {
            lo + (self.next() % (hi - lo + 1) as u64) as i64
        }

        pub(crate) fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
            items[self.next() as usize % items.len()]
        }
    }

    pub(crate) type Turn = (&'static str, i64, i64);

    pub(crate) fn seg(key: &str, start: i64, end: i64) -> Line {
        Line {
            id: 0,
            key: key.to_string(),
            start_ms: start,
            end_ms: end,
            mic: false,
        }
    }

    fn mic(key: &str, start: i64, end: i64) -> Line {
        Line {
            mic: true,
            ..seg(key, start, end)
        }
    }

    /// Loopback lines for `turns`, split into lines of at most `line_ms`.
    pub(crate) fn conversation(turns: &[Turn], key: impl Fn(&str, i64) -> String) -> Vec<Line> {
        let mut lines = Vec::new();
        for &(person, start, end) in turns {
            let k = key(person, start);
            let mut t = start;
            while t < end {
                lines.push(seg(&k, t, end.min(t + 5000)));
                t += 5000;
            }
        }
        for (i, l) in lines.iter_mut().enumerate() {
            l.id = i as u32;
        }
        lines
    }

    pub(crate) fn keys(person: &str, _start: i64) -> String {
        match person {
            "Ana" => "Remote 1",
            "Ben" => "Remote 2",
            "Cleo" => "Remote 3",
            other => other,
        }
        .to_string()
    }

    /// Dominant-speaker events: each turn lights its person `lag` ms later.
    pub(crate) fn indicator(turns: &[Turn], lag: i64, jitter: i64, seed: u64) -> Vec<SpeakerEvent> {
        let mut rng = Rng::new(seed);
        let mut evs: Vec<SpeakerEvent> = turns
            .iter()
            .map(|&(p, start, _)| {
                let j = if jitter > 0 {
                    rng.range(-jitter, jitter)
                } else {
                    0
                };
                SpeakerEvent::new(start + lag + j, &[p])
            })
            .collect();
        evs.sort_by_key(|e| e.t_ms);
        evs
    }

    pub(crate) fn alternating(
        people: &[&'static str],
        n: usize,
        turn_ms: i64,
        gap_ms: i64,
    ) -> Vec<Turn> {
        let mut turns = Vec::new();
        let mut t = 1000;
        for i in 0..n {
            turns.push((people[i % people.len()], t, t + turn_ms));
            t += turn_ms + gap_ms;
        }
        turns
    }

    fn names(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn run(lines: &[Line], events: &[SpeakerEvent]) -> Assignment {
        assign(lines, events, &Params::default(), &[])
    }

    fn three() -> BTreeMap<String, String> {
        names(&[
            ("Remote 1", "Ana"),
            ("Remote 2", "Ben"),
            ("Remote 3", "Cleo"),
        ])
    }

    // ------------------------------------------------------------ basics

    #[test]
    fn three_speakers_named() {
        let turns = alternating(&["Ana", "Ben", "Cleo"], 12, 8000, 400);
        let r = run(&conversation(&turns, keys), &indicator(&turns, 700, 150, 1));
        assert_eq!(r.names, three());
        assert!(r.lag_measured);
        assert!((r.lag_ms - 700).abs() < 200, "{}", r.lag_ms);
    }

    #[test]
    fn lag_range_is_tolerated() {
        let turns = alternating(&["Ana", "Ben", "Cleo"], 12, 8000, 400);
        for lag in [300, 500, 800, 1000] {
            let r = run(
                &conversation(&turns, keys),
                &indicator(&turns, lag, 200, lag as u64),
            );
            assert_eq!(r.names, three(), "lag {lag}");
        }
    }

    #[test]
    fn lag_falls_back_to_default_without_switches() {
        // A 1:1: the indicator lights the one remote person once and stays.
        let lines = conversation(&[("Ana", 1000, 60_000)], keys);
        let r = run(&lines, &[SpeakerEvent::new(500, &["Ana"])]);
        assert!(!r.lag_measured);
        assert_eq!(r.lag_ms, Params::default().default_lag_ms);
        assert_eq!(r.names, names(&[("Remote 1", "Ana")]));
    }

    #[test]
    fn result_maps_keys_never_lines() {
        let turns = alternating(&["Ana", "Ben"], 12, 8000, 400);
        let lines = conversation(&turns, keys);
        let r = run(&lines, &indicator(&turns, 600, 0, 1));
        let all: BTreeSet<String> = lines.iter().map(|l| l.key.clone()).collect();
        assert!(r.names.keys().all(|k| all.contains(k)));
    }

    // ------------------------------------------------------------ noise

    #[test]
    fn flicker_is_ignored() {
        let turns = alternating(&["Ana", "Ben", "Cleo"], 12, 8000, 400);
        let base = indicator(&turns, 600, 0, 1);
        let mut rng = Rng::new(7);
        let mut evs = base.clone();
        for _ in 0..40 {
            let t = rng.range(1000, turns.last().unwrap().2);
            let who = rng.pick(&["Ana", "Ben", "Cleo", "Dana"]);
            evs.push(SpeakerEvent::new(t, &[who]));
            // Each flicker reverts 150 ms later to whoever was lit.
            if let Some(before) = base.iter().rfind(|e| e.t_ms <= t) {
                let mut back = before.clone();
                back.t_ms = t + 150;
                evs.push(back);
            }
        }
        let r = run(&conversation(&turns, keys), &evs);
        assert_eq!(r.names, three());
        assert!(!r.names.values().any(|n| n == "Dana"));
    }

    #[test]
    fn flicker_folds_into_previous_interval() {
        let evs = [
            SpeakerEvent::new(0, &["A"]),
            SpeakerEvent::new(1000, &["B"]),
            SpeakerEvent::new(1100, &["A"]),
        ];
        let p = Params {
            max_hold_ms: 5000,
            ..Params::default()
        };
        let lits = lit_intervals(&evs, &p);
        assert_eq!(lits.len(), 1);
        assert_eq!(lits[0].names, BTreeSet::from(["A".to_string()]));
    }

    #[test]
    fn crosstalk_is_not_evidence() {
        let turns = alternating(&["Ana", "Ben"], 10, 8000, 400);
        let mut lines = conversation(&turns, keys);
        // Cleo only ever talks over Ana, and Zoom keeps Ana lit.
        for &(p, s, _) in &turns {
            if p == "Ana" {
                lines.push(seg("Remote 3", s + 1000, s + 4000));
            }
        }
        let r = run(&lines, &indicator(&turns, 600, 0, 1));
        assert_eq!(r.names.get("Remote 1").map(String::as_str), Some("Ana"));
        assert_eq!(r.names.get("Remote 2").map(String::as_str), Some("Ben"));
        assert!(!r.names.contains_key("Remote 3"));
        let reason = &r.decisions["Remote 3"].reason;
        assert!(
            reason == "never lit while speaking" || reason == "not enough evidence",
            "{reason}"
        );
    }

    #[test]
    fn brief_overlap_at_turn_edges_still_names() {
        // Each turn starts before the last ends.
        let turns = alternating(&["Ana", "Ben", "Cleo"], 12, 8000, -600);
        let r = run(&conversation(&turns, keys), &indicator(&turns, 700, 0, 1));
        assert_eq!(r.names, three());
    }

    // ------------------------------------------------------------ absence

    #[test]
    fn silent_participant_gets_no_key() {
        let turns = alternating(&["Ana", "Ben"], 12, 8000, 400);
        // Dana is in the roster and gallery but never speaks or lights up.
        let r = run(&conversation(&turns, keys), &indicator(&turns, 600, 0, 1));
        let named: BTreeSet<&str> = r.names.values().map(String::as_str).collect();
        assert_eq!(named, BTreeSet::from(["Ana", "Ben"]));
    }

    #[test]
    fn too_little_speech_stays_unnamed() {
        let mut turns = alternating(&["Ana", "Ben"], 12, 8000, 400);
        turns.push(("Cleo", 200_000, 202_000));
        let r = run(&conversation(&turns, keys), &indicator(&turns, 600, 0, 1));
        assert!(!r.names.contains_key("Remote 3"));
        assert_eq!(r.decisions["Remote 3"].reason, "too little speech");
    }

    #[test]
    fn stale_stream_stops_counting() {
        let turns = alternating(&["Ana", "Ben"], 4, 8000, 400);
        let mut all = turns.clone();
        all.push(("Cleo", 400_000, 460_000));
        // The tab closed before Cleo talked: the last state must not cover her.
        let p = Params {
            max_hold_ms: 30_000,
            ..Params::default()
        };
        let r = assign(
            &conversation(&all, keys),
            &indicator(&turns, 600, 0, 1),
            &p,
            &[],
        );
        assert!(!r.names.contains_key("Remote 3"));
    }

    // ------------------------------------------------------------ ambiguity

    #[test]
    fn sticky_spotlight_does_not_name_the_second_voice() {
        // Zoom keeps Ana lit (a pinned video, a screen share) while Ana and
        // Ben take turns. Ana's key gets the name; Ben's must not.
        let turns = alternating(&["Ana", "Ben"], 12, 8000, 400);
        let r = run(
            &conversation(&turns, keys),
            &[SpeakerEvent::new(500, &["Ana"])],
        );
        assert_ne!(r.names.get("Remote 2").map(String::as_str), Some("Ana"));
        assert_eq!(r.names.get("Remote 1").map(String::as_str), Some("Ana"));
        assert!(r.decisions["Remote 2"]
            .reason
            .contains("no switch evidence"));
    }

    #[test]
    fn two_names_always_lit_together_is_ambiguous() {
        let turns = alternating(&["Ana", "Ben"], 12, 8000, 400);
        let r = run(
            &conversation(&turns, keys),
            &[SpeakerEvent::new(500, &["Ana", "Ben"])],
        );
        assert!(r.names.is_empty());
        for d in r.decisions.values() {
            assert!(d.reason.starts_with("ambiguous"), "{}", d.reason);
        }
    }

    /// An indicator flipping between the two names every 2.5 s, A for Ana
    /// and B for Ben, as Python's `random.Random(seed)` drew it in the spike.
    fn flips(pattern: &str) -> Vec<SpeakerEvent> {
        pattern
            .chars()
            .enumerate()
            .map(|(i, c)| {
                SpeakerEvent::new(i as i64 * 2500, &[if c == 'A' { "Ana" } else { "Ben" }])
            })
            .collect()
    }

    #[test]
    fn indicator_unrelated_to_voices_is_ambiguous() {
        // The spike's seed 3.
        let turns = alternating(&["Ana", "Ben"], 12, 8000, 400);
        let r = run(
            &conversation(&turns, keys),
            &flips("AABBAABBAABBBAAABAAAABABBBBBBABAAABABBBBBBBA"),
        );
        assert!(r.names.is_empty(), "{:?}", r.names);
    }

    #[test]
    fn decisions_match_the_python_spike_number_for_number() {
        // (pattern, lag, names, per key (reason, evidence, share)) as the
        // spike's speaker_map.py computes them for the same input.
        type Key = (&'static str, &'static str, i64, f64);
        type Case = (
            &'static str,
            i64,
            &'static [(&'static str, &'static str)],
            [Key; 2],
        );
        let cases: [Case; 4] = [
            (
                "BBABBBBBBAABAABABAABBABBBABBBAAABABBABAAAAAB",
                1100,
                &[],
                [
                    ("Remote 1", "ambiguous: no clear majority", 27600, 0.575),
                    ("Remote 2", "ambiguous: no clear majority", 24600, 0.512),
                ],
            ),
            (
                "AABABBBBAABABBABBAABAAAABABAABBABAABBABAABAB",
                750,
                &[],
                [
                    ("Remote 1", "ambiguous: no clear majority", 27900, 0.581),
                    ("Remote 2", "ambiguous: no clear majority", 25600, 0.533),
                ],
            ),
            (
                "AAABABBAAABBBBBAABBBBBAAAAAABAABABBBBBBABBAB",
                900,
                &[("Remote 2", "Ben")],
                [
                    ("Remote 1", "ambiguous: no clear majority", 27700, 0.577),
                    ("Remote 2", "named", 32000, 0.667),
                ],
            ),
            (
                "ABABBAAAABBAABBAABAABBAABBBABBAAABBABABBABBB",
                1500,
                &[],
                [
                    ("Remote 1", "ambiguous: no clear majority", 24800, 0.517),
                    ("Remote 2", "ambiguous: no clear majority", 25000, 0.521),
                ],
            ),
        ];
        let turns = alternating(&["Ana", "Ben"], 12, 8000, 400);
        for (pattern, lag, want, per_key) in cases {
            let r = run(&conversation(&turns, keys), &flips(pattern));
            assert_eq!(r.lag_ms, lag, "{pattern}");
            assert_eq!(r.names, names(want), "{pattern}");
            for (key, reason, evidence, share) in per_key {
                let d = &r.decisions[key];
                assert_eq!(d.reason, reason, "{pattern} {key}");
                assert_eq!(d.evidence_ms.round() as i64, evidence, "{pattern} {key}");
                assert!(
                    (d.share - share).abs() < 0.0005,
                    "{pattern} {key} {}",
                    d.share
                );
            }
        }
    }

    #[test]
    fn diarizer_split_gives_both_keys_the_name() {
        // Ben is split: his early turns are Remote 2, later ones Remote 4.
        let turns = alternating(&["Ana", "Ben"], 16, 8000, 400);
        let split = |p: &str, start: i64| match p {
            "Ben" if start >= 60_000 => "Remote 4".to_string(),
            _ => keys(p, start),
        };
        let r = run(
            &conversation(&turns, split),
            &indicator(&turns, 600, 100, 1),
        );
        assert_eq!(r.names.get("Remote 2").map(String::as_str), Some("Ben"));
        assert_eq!(r.names.get("Remote 4").map(String::as_str), Some("Ben"));
        assert!(r.decisions["Remote 4"].shared);
    }

    // ------------------------------------------------------------ self

    fn with_self() -> (Vec<Turn>, Vec<Line>) {
        let turns = alternating(&["Ana", "Pete", "Ben"], 12, 8000, 400);
        let remote: Vec<Turn> = turns.iter().copied().filter(|t| t.0 != "Pete").collect();
        let mut lines = conversation(&remote, keys);
        for &(p, s, e) in &turns {
            if p == "Pete" {
                lines.push(mic("You", s, e));
                // Echo bleed: a short slice of Pete on the loopback, as Remote 1.
                lines.push(seg("Remote 1", s + 500, s + 2500));
            }
        }
        (turns, lines)
    }

    #[test]
    fn self_detected_from_mic_overlap() {
        let (turns, lines) = with_self();
        let r = run(&lines, &indicator(&turns, 600, 0, 1));
        assert!(r.excluded.contains("Pete"));
        assert!(!r.names.values().any(|n| n == "Pete"));
        assert_eq!(r.names.get("Remote 1").map(String::as_str), Some("Ana"));
        assert_eq!(r.names.get("Remote 2").map(String::as_str), Some("Ben"));
    }

    #[test]
    fn self_from_event_and_explicit_exclude() {
        let turns = alternating(&["Ana", "Ben"], 12, 8000, 400);
        let evs: Vec<SpeakerEvent> = indicator(&turns, 600, 0, 1)
            .into_iter()
            .map(|e| SpeakerEvent {
                self_name: Some("Ben".into()),
                ..e
            })
            .collect();
        let r = run(&conversation(&turns, keys), &evs);
        assert!(!r.names.values().any(|n| n == "Ben"));
        let r = assign(
            &conversation(&turns, keys),
            &indicator(&turns, 600, 0, 1),
            &Params::default(),
            &["Ana".to_string()],
        );
        assert!(!r.names.values().any(|n| n == "Ana"));
    }

    // ------------------------------------------------------------ plumbing

    #[test]
    fn subtract_cuts_spans() {
        assert_eq!(
            subtract((0, 10), &[(2, 4), (6, 7)]),
            vec![(0, 2), (4, 6), (7, 10)]
        );
        assert_eq!(subtract((0, 10), &[(-5, 20)]), vec![]);
    }

    #[test]
    fn measure_lag_finds_the_delay() {
        let turns = alternating(&["Ana", "Ben"], 12, 8000, 400);
        let (lag, measured, n) = measure_lag(
            &conversation(&turns, keys),
            &indicator(&turns, 900, 0, 1),
            &Params::default(),
        );
        assert!(measured);
        assert_eq!(lag, 900);
        assert_eq!(n, turns.len());
    }

    #[test]
    fn heartbeats_extend_the_hold() {
        let p = Params {
            max_hold_ms: 10_000,
            ..Params::default()
        };
        let mut evs = vec![SpeakerEvent::new(0, &["A"])];
        for t in (8000..40_000).step_by(8000) {
            evs.push(SpeakerEvent {
                heartbeat: true,
                ..SpeakerEvent::new(t, &["A"])
            });
        }
        let lits = lit_intervals(&evs, &p);
        assert_eq!(lits.len(), 1);
        assert_eq!((lits[0].start, lits[0].end), (0, 32_000 + 10_000));
    }

    #[test]
    fn clock_with_pause() {
        // Started at epoch 1_000_000; paused at meeting 10 s for 5 s.
        let c = Clock::new(&[
            (1_000_000.0, 0),
            (1_010_000.0, 10_000),
            (1_015_000.0, 10_000),
        ]);
        assert_eq!(c.to_meeting_ms(999_000.0), None);
        assert_eq!(c.to_meeting_ms(1_004_000.0), Some(4_000));
        assert_eq!(c.to_meeting_ms(1_012_000.0), Some(10_000));
        assert_eq!(c.to_meeting_ms(1_020_000.0), Some(15_000));
    }

    #[test]
    fn clock_follows_chunk_anchors_that_run_slow() {
        // Two chunks, each 30 s of audio captured in 30.3 s of wall time.
        let c = Clock::new(&[
            (0.0, 0),
            (30_300.0, 30_000),
            (30_300.0, 30_000),
            (60_600.0, 60_000),
        ]);
        assert_eq!(c.to_meeting_ms(15_150.0), Some(15_000));
        assert_eq!(c.to_meeting_ms(45_450.0), Some(45_000));
        assert_eq!(c.to_meeting_ms(61_600.0), Some(61_000));
        assert_eq!(Clock::default().to_meeting_ms(5.0), None);
    }

    // ------------------------------------------------------------ line rule

    fn lits_for(events: &[SpeakerEvent], lag: i64) -> Vec<Lit> {
        lit_intervals(&shift(events, lag), &Params::default())
    }

    #[test]
    fn a_line_mostly_under_one_name_gets_it() {
        let evs = [
            SpeakerEvent::new(1640, &["Ana"]),
            SpeakerEvent::new(9640, &["Ben"]),
        ];
        let lits = lits_for(&evs, 640);
        let none = BTreeSet::new();
        let rule = LineRule::default();
        assert_eq!(
            name_line(&seg("Remote 1", 1000, 6000), &lits, &none, &rule),
            Some("Ana".into())
        );
        assert_eq!(
            name_line(&seg("Remote 1", 9000, 14_000), &lits, &none, &rule),
            Some("Ben".into())
        );
    }

    #[test]
    fn a_line_split_between_two_names_gets_none() {
        let evs = [
            SpeakerEvent::new(1000, &["Ana"]),
            SpeakerEvent::new(3500, &["Ben"]),
        ];
        let lits = lits_for(&evs, 0);
        let line = seg("Remote 1", 1000, 6000);
        assert_eq!(
            name_line(&line, &lits, &BTreeSet::new(), &LineRule::default()),
            None
        );
    }

    #[test]
    fn short_and_microphone_lines_are_not_named() {
        let lits = lits_for(&[SpeakerEvent::new(0, &["Ana"])], 0);
        let none = BTreeSet::new();
        let rule = LineRule::default();
        assert_eq!(
            name_line(&seg("Remote 1", 1000, 2400), &lits, &none, &rule),
            None
        );
        assert_eq!(
            name_line(&mic("You", 1000, 6000), &lits, &none, &rule),
            None
        );
        assert_eq!(
            name_line(&seg("Remote 1", 1000, 2500), &lits, &none, &rule),
            Some("Ana".into())
        );
    }

    #[test]
    fn a_line_under_two_names_lit_together_or_the_user_is_not_named() {
        let both = lits_for(&[SpeakerEvent::new(0, &["Ana", "Ben"])], 0);
        let rule = LineRule::default();
        let line = seg("Remote 1", 1000, 6000);
        assert_eq!(name_line(&line, &both, &BTreeSet::new(), &rule), None);
        let me = lits_for(&[SpeakerEvent::new(0, &["Pete"])], 0);
        let excluded = BTreeSet::from(["Pete".to_string()]);
        assert_eq!(name_line(&line, &me, &excluded, &rule), None);
    }

    #[test]
    fn a_line_with_too_little_of_the_indicator_is_not_named() {
        // Ana lit for 3 s of a 5 s line: 60%, under the 70% share.
        let evs = [
            SpeakerEvent::new(1000, &["Ana"]),
            SpeakerEvent::new(4000, &[]),
        ];
        let lits = lits_for(&evs, 0);
        let line = seg("Remote 1", 1000, 6000);
        assert_eq!(
            name_line(&line, &lits, &BTreeSet::new(), &LineRule::default()),
            None
        );
    }

    #[test]
    fn the_line_rule_holds_at_its_boundaries() {
        // A 10 s line. `ana` and `ben` are how long each is lit, in turn,
        // from the line's start; the rest of the line nobody is lit.
        let judge = |ana: i64, ben: i64| {
            let mut evs = vec![SpeakerEvent::new(1000, &["Ana"])];
            if ben > 0 {
                evs.push(SpeakerEvent::new(1000 + ana, &["Ben"]));
            }
            evs.push(SpeakerEvent::new(1000 + ana + ben, &[]));
            let lits = lits_for(&evs, 0);
            name_line(
                &seg("Remote 1", 1000, 11_000),
                &lits,
                &BTreeSet::new(),
                &LineRule::default(),
            )
        };
        // Exactly 70% with nobody else: named.
        assert_eq!(judge(7000, 0), Some("Ana".into()));
        // Just under 70%: not named.
        assert_eq!(judge(6900, 0), None);
        // 75% at exactly three times the runner-up: named.
        assert_eq!(judge(7500, 2500), Some("Ana".into()));
        // 72% at 2.88 times the runner-up: not named.
        assert_eq!(judge(7200, 2500), None);
    }

    #[test]
    fn a_line_under_a_screen_share_or_pinned_tile_is_not_named() {
        let held = SpeakerEvent {
            held: true,
            ..SpeakerEvent::new(0, &["Ana"])
        };
        let lits = lits_for(&[held], 0);
        let line = seg("Remote 1", 1000, 6000);
        assert_eq!(
            name_line(&line, &lits, &BTreeSet::new(), &LineRule::default()),
            None
        );
    }

    #[test]
    fn a_clear_winner_needs_three_times_the_runner_up() {
        // 4 s Ana, 1 s Ben in a 5 s line: 80% share and 4x margin.
        let evs = [
            SpeakerEvent::new(1000, &["Ana"]),
            SpeakerEvent::new(5000, &["Ben"]),
        ];
        let lits = lits_for(&evs, 0);
        let rule = LineRule::default();
        let none = BTreeSet::new();
        assert_eq!(
            name_line(&seg("Remote 1", 1000, 6000), &lits, &none, &rule),
            Some("Ana".into())
        );
        let strict = LineRule {
            min_margin: 5.0,
            ..LineRule::default()
        };
        assert_eq!(
            name_line(&seg("Remote 1", 1000, 6000), &lits, &none, &strict),
            None
        );
    }
}
