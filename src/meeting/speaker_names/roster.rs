//! A two-person call, read from the roster the browser extension reports.
//!
//! The indicator names nobody while a screen share holds the big frame,
//! which can be a whole call. The roster (everyone the page shows) still
//! says who is there: when it is the user and one other person for long
//! enough, every remote voice is that person, as a "Pete <> Andrew" title
//! says (see [`crate::meeting::title_labels`]).
//!
//! The rules lean towards saying nothing:
//!
//! * The user must be recognised in the roster (the client's own mark, the
//!   configured name, the account's full name, or a name the indicator
//!   lit over the microphone), or nothing is read from it.
//! * The pair must hold for [`MIN_PAIR_MS`] and for most of the time
//!   anyone besides the user is shown.
//! * A third name shown for a few seconds (a tooltip, someone who never
//!   got past the waiting room) is not a person. One that stays
//!   [`MIN_STAY_MS`] at a stretch, or [`MIN_TOTAL_STAY_MS`] in all, has
//!   joined: from then on the call is not a 1:1.
//!
//! Pure: no I/O, no clocks.

use super::mapping::{Line, SpeakerEvent};
use std::collections::{BTreeMap, BTreeSet};

/// How long the roster must show the user and one other person.
pub const MIN_PAIR_MS: i64 = 60_000;

/// The pair's share of the time anyone besides the user is shown.
pub const MIN_PAIR_SHARE: f64 = 0.8;

/// A name shown this long at a stretch is someone who joined.
pub const MIN_STAY_MS: i64 = 20_000;

/// A name shown this long in all is someone who joined.
pub const MIN_TOTAL_STAY_MS: i64 = 60_000;

/// A roster no event follows for this long has gone stale (the tab
/// closed): it counts for no more than this.
pub const MAX_HOLD_MS: i64 = 120_000;

/// A key whose microphone speech is more than this share of its speech is
/// a mixed key, not a remote voice. Echo the meeting moved off the
/// microphone onto the remote speaker stays well under it.
const MAX_MIC_SHARE: f64 = 0.1;

/// What the roster says about who is on the call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Roster {
    /// Too little to say: no roster, the user never recognised in it, or a
    /// pair not seen for long enough
    #[default]
    Unknown,
    /// The user and `other`, until a third person joined at `until_ms`
    Pair {
        other: String,
        until_ms: Option<i64>,
    },
    /// More than one other person stayed on the call
    Crowd,
}

impl Roster {
    /// The other person of a two-person call.
    pub fn other(&self) -> Option<&str> {
        match self {
            Roster::Pair { other, .. } => Some(other),
            _ => None,
        }
    }

    /// Whether the call was still the pair at `t_ms`: a remote voice then
    /// is the other person.
    pub fn covers(&self, t_ms: i64) -> bool {
        match self {
            Roster::Pair { until_ms, .. } => until_ms.is_none_or(|u| t_ms < u),
            _ => false,
        }
    }
}

/// How well `entry` (a roster name) is the user known as `name`: 2 for the
/// whole name, 1 for the first name alone, 0 for someone else.
fn score(entry: &str, name: &str) -> u8 {
    let first = |s: &str| s.split_whitespace().next().unwrap_or("").to_lowercase();
    if entry.to_lowercase() == name.to_lowercase() {
        2
    } else if !first(entry).is_empty() && first(entry) == first(name) {
        1
    } else {
        0
    }
}

/// The user's entries in `roster`: those matching one of `me` best. `None`
/// when only first names match and more than one entry does, so the user
/// cannot be told apart.
fn user_entries<'a>(roster: &'a [String], me: &BTreeSet<String>) -> Option<BTreeSet<&'a str>> {
    let scored: Vec<(&str, u8)> = roster
        .iter()
        .map(|e| {
            (
                e.as_str(),
                me.iter().map(|n| score(e, n)).max().unwrap_or(0),
            )
        })
        .collect();
    let best = scored.iter().map(|(_, s)| *s).max().unwrap_or(0);
    let mine: BTreeSet<&str> = scored
        .iter()
        .filter(|(_, s)| best > 0 && *s == best)
        .map(|(e, _)| *e)
        .collect();
    (best != 1 || mine.len() <= 1).then_some(mine)
}

/// One stretch of time the roster held, read against the user.
struct Span {
    start: i64,
    end: i64,
    /// Everyone shown besides the user
    others: BTreeSet<String>,
    /// The user was among them
    user_shown: bool,
}

/// A roster from the time it was reported: who besides the user it showed
/// and whether it showed the user, or `None` when the user could not be
/// told apart in it.
type Held = (i64, Option<(BTreeSet<String>, bool)>);

/// The stretches each roster held: from its event to the next that
/// carries a roster, or to the last event heard, at most [`MAX_HOLD_MS`]
/// past any event. Rosters in which the user cannot be told apart are
/// left out.
fn spans(events: &[SpeakerEvent], me: &BTreeSet<String>) -> Vec<Span> {
    let mut events: Vec<&SpeakerEvent> = events.iter().collect();
    events.sort_by_key(|e| e.t_ms);
    let mut out = Vec::new();
    let mut current: Option<Held> = None;
    let mut last = i64::MIN;
    let mut close = |current: &mut Option<Held>, end: i64| {
        if let Some((start, Some((others, user_shown)))) = current.take() {
            if end > start {
                out.push(Span {
                    start,
                    end,
                    others,
                    user_shown,
                });
            }
        }
    };
    for ev in events {
        if current.is_some() && ev.t_ms - last > MAX_HOLD_MS {
            close(&mut current, last + MAX_HOLD_MS);
        }
        if let Some(roster) = &ev.roster {
            close(&mut current, ev.t_ms);
            let read = user_entries(roster, me).map(|mine| {
                let others: BTreeSet<String> = roster
                    .iter()
                    .filter(|e| !mine.contains(e.as_str()))
                    .cloned()
                    .collect();
                (others, !mine.is_empty())
            });
            current = Some((ev.t_ms, read));
        }
        last = ev.t_ms;
    }
    close(&mut current, last);
    out
}

/// When `name` joined: the start of its first stretch of [`MIN_STAY_MS`],
/// or of its first stretch at all once it was shown [`MIN_TOTAL_STAY_MS`]
/// in all. `None` for a name only ever shown in passing.
fn joined(spans: &[Span], name: &str) -> Option<i64> {
    let mut stretches: Vec<(i64, i64)> = Vec::new();
    for s in spans.iter().filter(|s| s.others.contains(name)) {
        match stretches.last_mut() {
            Some(last) if s.start <= last.1 => last.1 = last.1.max(s.end),
            _ => stretches.push((s.start, s.end)),
        }
    }
    let total: i64 = stretches.iter().map(|(a, b)| b - a).sum();
    stretches
        .iter()
        .find(|(a, b)| b - a >= MIN_STAY_MS)
        .map(|(a, _)| *a)
        .or_else(|| (total >= MIN_TOTAL_STAY_MS).then(|| stretches[0].0))
}

/// What the roster in `events` says, with `me` the names the user goes by.
pub fn read(events: &[SpeakerEvent], me: &BTreeSet<String>) -> Roster {
    let spans = spans(events, me);
    if !spans.iter().any(|s| s.user_shown) {
        return Roster::Unknown;
    }
    let names: BTreeSet<&String> = spans.iter().flat_map(|s| &s.others).collect();
    let people: BTreeMap<&String, i64> = names
        .into_iter()
        .filter_map(|n| joined(&spans, n).map(|t| (n, t)))
        .collect();

    fn alone_with(s: &Span) -> Option<&String> {
        (s.others.len() == 1).then(|| s.others.iter().next().unwrap())
    }
    let mut pair_ms: BTreeMap<&String, i64> = BTreeMap::new();
    for s in &spans {
        if let Some(other) = alone_with(s) {
            *pair_ms.entry(other).or_default() += s.end - s.start;
        }
    }
    let crowd = if people.len() >= 2 {
        Roster::Crowd
    } else {
        Roster::Unknown
    };
    let Some(other) = pair_ms
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(n, _)| (*n).clone())
    else {
        return crowd;
    };

    let until = people
        .iter()
        .filter(|(n, _)| **n != &other)
        .map(|(_, t)| *t)
        .min();
    let before = |s: &Span| (s.end.min(until.unwrap_or(i64::MAX)) - s.start).max(0);
    let mut pair = 0;
    let mut with_user = 0;
    let mut anyone = 0;
    for s in &spans {
        let ms = before(s);
        if !s.others.is_empty() {
            anyone += ms;
        }
        if alone_with(s) == Some(&other) {
            pair += ms;
            if s.user_shown {
                with_user += ms;
            }
        }
    }
    if pair >= MIN_PAIR_MS
        && with_user >= MIN_PAIR_MS
        && pair as f64 >= MIN_PAIR_SHARE * anyone as f64
    {
        Roster::Pair {
            other,
            until_ms: until,
        }
    } else {
        crowd
    }
}

/// Speech per diarized key, for telling remote voices from the user.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeySpeech {
    pub loopback_ms: i64,
    pub mic_ms: i64,
    /// When the key's last line starts
    pub last_start_ms: i64,
}

impl KeySpeech {
    /// Heard on the loopback, with at most a little microphone speech (echo
    /// the meeting moved to the remote speaker).
    pub fn remote(&self) -> bool {
        self.loopback_ms > 0
            && self.mic_ms as f64 <= MAX_MIC_SHARE * (self.loopback_ms + self.mic_ms) as f64
    }
}

/// Speech per key among `lines`, the user's own `You` left out.
pub fn speech<'a>(lines: impl IntoIterator<Item = &'a Line>) -> BTreeMap<String, KeySpeech> {
    let mut out: BTreeMap<String, KeySpeech> = BTreeMap::new();
    for line in lines {
        if line.key == crate::meeting::data::MY_SPEAKER_KEY {
            continue;
        }
        let k = out.entry(line.key.clone()).or_default();
        if line.mic {
            k.mic_ms += line.duration();
        } else {
            k.loopback_ms += line.duration();
        }
        k.last_start_ms = k.last_start_ms.max(line.start_ms);
    }
    out
}

/// The remote keys `roster` names after its other person: every key heard
/// on the loopback whose lines all start while the call was the pair.
pub fn keys_named(lines: &[Line], roster: &Roster) -> BTreeSet<String> {
    if roster.other().is_none() {
        return BTreeSet::new();
    }
    speech(lines)
        .into_iter()
        .filter(|(_, s)| s.remote() && roster.covers(s.last_start_ms))
        .map(|(k, _)| k)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;

    fn me() -> BTreeSet<String> {
        BTreeSet::from(["Pete Jackson".to_string()])
    }

    /// A roster event at `t_ms` showing `names`.
    fn at(t_ms: i64, names: &[&str]) -> SpeakerEvent {
        let mut roster: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        roster.sort();
        SpeakerEvent {
            roster: Some(roster),
            ..SpeakerEvent::new(t_ms, &[])
        }
    }

    /// A heartbeat at `t_ms`: no roster, nobody lit, a share on screen.
    fn beat(t_ms: i64) -> SpeakerEvent {
        SpeakerEvent {
            heartbeat: true,
            held: true,
            ..SpeakerEvent::new(t_ms, &[])
        }
    }

    /// `events` plus a heartbeat every 30 s up to `end_ms`, as the
    /// extension sends while a share holds the frame.
    fn with_beats(mut events: Vec<SpeakerEvent>, end_ms: i64) -> Vec<SpeakerEvent> {
        events.extend((0..=end_ms).step_by(30_000).map(beat));
        events.sort_by_key(|e| e.t_ms);
        events
    }

    fn pair(other: &str, until_ms: Option<i64>) -> Roster {
        Roster::Pair {
            other: other.into(),
            until_ms,
        }
    }

    #[test]
    fn a_steady_two_person_roster_is_a_one_on_one() {
        let evs = with_beats(vec![at(0, &["Pete Jackson", "Ana Lee"])], 30 * MIN);
        assert_eq!(read(&evs, &me()), pair("Ana Lee", None));
    }

    #[test]
    fn a_short_pair_is_not_enough() {
        let evs = with_beats(vec![at(0, &["Pete Jackson", "Ana Lee"])], 30_000);
        assert_eq!(read(&evs, &me()), Roster::Unknown);
    }

    /// Nothing is read from a roster in which the user is never found: the
    /// two names might be the user and someone else, or two others.
    #[test]
    fn the_user_must_be_recognised() {
        let evs = with_beats(vec![at(0, &["Pete Jackson", "Ana Lee"])], 30 * MIN);
        assert_eq!(read(&evs, &BTreeSet::new()), Roster::Unknown);
        assert_eq!(
            read(&evs, &BTreeSet::from(["Sam".to_string()])),
            Roster::Unknown
        );
        // Known by first name alone, the user is still found...
        assert_eq!(
            read(&evs, &BTreeSet::from(["Pete".to_string()])),
            pair("Ana Lee", None)
        );
        // ...unless the other person shares it.
        let twins = with_beats(vec![at(0, &["Pete Jackson", "Pete Smith"])], 30 * MIN);
        assert_eq!(
            read(&twins, &BTreeSet::from(["Pete".to_string()])),
            Roster::Unknown
        );
        // The whole name tells them apart.
        assert_eq!(read(&twins, &me()), pair("Pete Smith", None));
    }

    /// The 2026-11-21 call, shape for shape: a lobby roster, the pair for
    /// 100 minutes under a share, a third name shown for 5 s four times, a
    /// moment where the user's tile is missing, and the other leaving at
    /// the end.
    #[test]
    fn a_name_shown_in_passing_does_not_break_the_pair() {
        let p = ["Pete Jackson", "Ana Lee"];
        let mut evs = vec![
            at(0, &["Someone Else"]),
            at(4_000, &p),
            at(1_136_000, &["Ana Lee"]),
            at(1_138_000, &p),
        ];
        for t in [5_266_000, 5_394_000, 5_497_000, 5_735_000] {
            evs.push(at(t, &["Pete Jackson", "Ana Lee", "Tooltip"]));
            evs.push(at(t + 5_000, &p));
        }
        evs.push(at(6_077_000, &["Pete Jackson"]));
        let evs = with_beats(evs, 6_080_000);
        assert_eq!(read(&evs, &me()), pair("Ana Lee", None));
    }

    #[test]
    fn a_third_person_who_stays_ends_the_pair() {
        let evs = with_beats(
            vec![
                at(0, &["Pete Jackson", "Ana Lee"]),
                at(10 * MIN, &["Pete Jackson", "Ana Lee", "Ben Ode"]),
            ],
            20 * MIN,
        );
        assert_eq!(read(&evs, &me()), pair("Ana Lee", Some(10 * MIN)));
        let r = read(&evs, &me());
        assert!(r.covers(10 * MIN - 1));
        assert!(!r.covers(10 * MIN));
    }

    /// Short visits that add up are someone on the call.
    #[test]
    fn a_third_person_who_keeps_coming_back_ends_the_pair() {
        let p = ["Pete Jackson", "Ana Lee"];
        let mut evs = vec![at(0, &p)];
        for i in 0..8 {
            let t = 5 * MIN + i * MIN;
            evs.push(at(t, &["Pete Jackson", "Ana Lee", "Ben Ode"]));
            evs.push(at(t + 10_000, &p));
        }
        let evs = with_beats(evs, 20 * MIN);
        assert_eq!(read(&evs, &me()), pair("Ana Lee", Some(5 * MIN)));
    }

    #[test]
    fn three_people_from_the_start_are_a_crowd() {
        let evs = with_beats(
            vec![at(0, &["Pete Jackson", "Ana Lee", "Ben Ode"])],
            20 * MIN,
        );
        assert_eq!(read(&evs, &me()), Roster::Crowd);
    }

    /// The client's own mark finds the user whatever they are called.
    #[test]
    fn the_clients_self_mark_counts_through_the_caller() {
        let evs = with_beats(vec![at(0, &["P. J.", "Ana Lee"])], 30 * MIN);
        assert_eq!(
            read(&evs, &BTreeSet::from(["P. J.".to_string()])),
            pair("Ana Lee", None)
        );
    }

    /// A roster left standing by a closed tab counts for two minutes past
    /// the last event, not for the rest of the meeting.
    #[test]
    fn a_stale_roster_stops_counting() {
        let evs = vec![
            at(0, &["Pete Jackson", "Ana Lee"]),
            beat(30_000),
            // The tab closed for an hour; a new page reports again.
            beat(60 * MIN),
            beat(60 * MIN + 30_000),
        ];
        let held: Vec<(i64, i64)> = spans(&evs, &me())
            .iter()
            .map(|s| (s.start, s.end))
            .collect();
        assert_eq!(held, vec![(0, 30_000 + MAX_HOLD_MS)]);
    }

    fn line(id: u32, key: &str, start_s: i64, mic: bool) -> Line {
        Line {
            id,
            key: key.into(),
            start_ms: start_s * 1000,
            end_ms: start_s * 1000 + 4000,
            mic,
        }
    }

    #[test]
    fn a_remote_voice_has_at_most_a_tenth_of_its_speech_on_the_microphone() {
        let key = |loopback_ms, mic_ms| KeySpeech {
            loopback_ms,
            mic_ms,
            last_start_ms: 0,
        };
        assert!(key(9000, 0).remote());
        assert!(key(9000, 1000).remote(), "exactly 10% is still remote");
        assert!(!key(9000, 1001).remote(), "just over 10% is mixed");
        assert!(!key(0, 1000).remote(), "the microphone alone is the user");
        assert!(!key(0, 0).remote());
    }

    #[test]
    fn remote_keys_before_the_third_person_are_named() {
        let lines = vec![
            line(0, "You", 0, true),
            line(1, "Remote 1", 10, false),
            line(2, "Remote 2", 20, false),
            line(3, "Remote 2", 700, false),
            line(4, "Remote 3", 30, false),
            // Echo moved off the mic onto Remote 1: still a remote voice.
            line(5, "Remote 1", 40, true),
            line(6, "Remote 1", 50, false),
            line(7, "Remote 1", 60, false),
            line(8, "Remote 1", 70, false),
            line(9, "Remote 1", 80, false),
            line(10, "Remote 1", 90, false),
            line(11, "Remote 1", 100, false),
            line(12, "Remote 1", 110, false),
            line(13, "Remote 1", 120, false),
            line(14, "Remote 1", 130, false),
            // A key heard on both tracks alike is left alone.
            line(15, "SPEAKER_00", 140, true),
            line(16, "SPEAKER_00", 150, false),
        ];
        let r = pair("Ana Lee", Some(600_000));
        let named = keys_named(&lines, &r);
        assert_eq!(
            named,
            BTreeSet::from(["Remote 1".to_string(), "Remote 3".to_string()])
        );
        assert!(keys_named(&lines, &Roster::Crowd).is_empty());
        assert!(keys_named(&lines, &Roster::Unknown).is_empty());
        assert_eq!(
            keys_named(&lines, &pair("Ana Lee", None)).len(),
            3,
            "no third person: every remote key"
        );
    }
}
