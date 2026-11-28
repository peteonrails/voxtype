//! Writing the decisions into a meeting's names and line moves.
//!
//! Everything written here is marked as coming from speaker events
//! ([`NameSource::SpeakerEvents`]), so it can be revised as the evidence
//! grows and never touches what the user did:
//!
//! * A speaker the user named keeps that name. A line the user moved, or
//!   gave back to the diarizer's speaker, stays where they put it.
//! * A key the events name gets that name, replacing a name from the
//!   meeting's title. Once the events show more than one other person, the
//!   title's name for every remote voice is taken back: a title like
//!   "Pete <> Andrew" describes a two-person call.
//! * A line the line rule named moves to that person's own speaker unless
//!   its key already shows that name. A person's speaker key is their name,
//!   so `meeting label Ana "Ana Smith"` renames them, and the rename is
//!   carried to every key the events name Ana.

use super::live::Decisions;
use super::mapping::Line;
use crate::meeting::storage::{MeetingStorage, NameSource, StorageError};
use crate::meeting::MeetingId;
use std::collections::{BTreeSet, HashMap};

/// What [`apply`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Applied {
    /// Speaker names set, replaced or taken back
    pub labels: usize,
    /// Lines moved or moved back
    pub moves: usize,
}

impl Applied {
    pub fn any(&self) -> bool {
        self.labels + self.moves > 0
    }
}

/// The speaker key for a person the events name: the name itself, unless
/// that could be mistaken for a diarizer's key.
pub fn person_key(name: &str, diarized: &BTreeSet<String>) -> String {
    let name = name.trim();
    let lower = name.to_lowercase();
    let numbered = |prefix: &str| {
        lower
            .strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && rest.trim().chars().all(|c| c.is_ascii_digit()))
    };
    let reserved = ["you", "remote", "unknown"].contains(&lower.as_str())
        || numbered("remote ")
        || numbered("speaker_")
        || numbered("speaker ")
        || numbered("person ")
        || diarized.contains(name);
    if reserved {
        format!("{name} (call)")
    } else {
        name.to_string()
    }
}

/// Bring the meeting's names and line moves in line with `d`. `lines` are
/// the meeting's lines with the diarizer's keys.
pub fn apply(
    storage: &MeetingStorage,
    id: &MeetingId,
    lines: &[Line],
    d: &Decisions,
) -> Result<Applied, StorageError> {
    let mut done = Applied::default();
    let diarized: BTreeSet<String> = lines
        .iter()
        .filter(|l| !l.mic)
        .map(|l| l.key.clone())
        .collect();
    let labels = storage.get_speaker_labels_sourced(id)?;
    let by_hand = |labels: &HashMap<String, (String, NameSource)>, key: &str| {
        labels
            .get(key)
            .filter(|(_, s)| *s == NameSource::Hand)
            .map(|(l, _)| l.clone())
    };
    // What the user calls a person the events name: their name for that
    // person's own key, else for a key the events give that name, else the
    // name as the meeting client shows it.
    let alias = |labels: &HashMap<String, (String, NameSource)>, name: &str| -> String {
        by_hand(labels, &person_key(name, &diarized))
            .or_else(|| {
                d.key_names
                    .iter()
                    .filter(|(_, n)| n.as_str() == name)
                    .find_map(|(k, _)| by_hand(labels, k))
            })
            .unwrap_or_else(|| name.to_string())
    };

    for key in &diarized {
        let current = labels.get(key).map(|(_, s)| *s);
        if current == Some(NameSource::Hand) {
            continue;
        }
        let change = match d.key_names.get(key) {
            Some(name) => storage.set_auto_speaker_label(
                id,
                key,
                Some(&alias(&labels, name)),
                NameSource::SpeakerEvents,
            )?,
            None if current == Some(NameSource::SpeakerEvents) => {
                storage.set_auto_speaker_label(id, key, None, NameSource::SpeakerEvents)?
            }
            None if current == Some(NameSource::Title) && d.several_people => {
                tracing::info!(
                    "Speaker names: the call has several people, so {} loses the title's name",
                    key
                );
                storage.set_auto_speaker_label(id, key, None, NameSource::Title)?
            }
            None => false,
        };
        done.labels += change as usize;
    }

    let people: BTreeSet<&String> = d.line_names.values().collect();
    for name in people {
        let key = person_key(name, &diarized);
        if by_hand(&labels, &key).is_some() {
            continue;
        }
        let shown = alias(&labels, name);
        let label = (shown != key).then_some(shown.as_str());
        let current = labels.get(&key).map(|(l, _)| l.as_str());
        if current != label {
            done.labels +=
                storage.set_auto_speaker_label(id, &key, label, NameSource::SpeakerEvents)?
                    as usize;
        }
    }

    let labels = storage.get_speaker_labels_sourced(id)?;
    let overrides = storage.get_speaker_overrides_sourced(id)?;
    for line in lines.iter().filter(|l| !l.mic) {
        let current = overrides.get(&line.id);
        if current.is_some_and(|(_, s)| *s == NameSource::Hand) {
            continue;
        }
        let wanted = d.line_names.get(&line.id).and_then(|name| {
            let shown = labels.get(&line.key).map(|(l, _)| l.as_str());
            let here = shown.is_some_and(|l| l.eq_ignore_ascii_case(&alias(&labels, name)))
                || d.key_names.get(&line.key) == Some(name);
            (!here).then(|| person_key(name, &diarized))
        });
        let now = current.map(|(k, _)| k.clone());
        if wanted != now {
            done.moves += storage.set_auto_segment_speaker(
                id,
                line.id,
                wanted.as_deref(),
                NameSource::SpeakerEvents,
            )? as usize;
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meeting::{
        AudioSource, MeetingMetadata, StorageConfig, Transcript, TranscriptSegment,
    };
    use std::collections::BTreeMap;

    fn storage() -> (MeetingStorage, tempfile::TempDir, MeetingId) {
        let dir = tempfile::tempdir().unwrap();
        let storage = MeetingStorage::open(StorageConfig {
            storage_path: dir.path().to_path_buf(),
            retain_audio: false,
            max_meetings: 0,
            my_name: None,
        })
        .unwrap();
        let meta = MeetingMetadata::new(Some("Weekly".into()));
        let id = meta.id;
        let mut meta = meta;
        meta.storage_path = Some(storage.create_meeting(&meta).unwrap());
        storage.update_meeting(&meta).unwrap();
        let mut t = Transcript::new();
        for (i, key) in ["Remote 1", "Remote 1", "Remote 2", "Remote 2"]
            .iter()
            .enumerate()
        {
            let mut s = TranscriptSegment::new(
                i as u32,
                i as u64 * 5000,
                i as u64 * 5000 + 4000,
                "hi".into(),
                0,
            );
            s.source = AudioSource::Loopback;
            s.speaker_id = Some(key.to_string());
            t.add_segment(s);
        }
        storage.save_transcript(&id, &t).unwrap();
        (storage, dir, id)
    }

    fn lines() -> Vec<Line> {
        ["Remote 1", "Remote 1", "Remote 2", "Remote 2"]
            .iter()
            .enumerate()
            .map(|(i, k)| Line {
                id: i as u32,
                key: k.to_string(),
                start_ms: i as i64 * 5000,
                end_ms: i as i64 * 5000 + 4000,
                mic: false,
            })
            .collect()
    }

    fn decisions(keys: &[(&str, &str)], lines: &[(u32, &str)]) -> Decisions {
        Decisions {
            key_names: keys
                .iter()
                .map(|(k, n)| (k.to_string(), n.to_string()))
                .collect(),
            line_names: lines
                .iter()
                .map(|(i, n)| (*i, n.to_string()))
                .collect::<BTreeMap<_, _>>(),
            ..Default::default()
        }
    }

    fn shown(storage: &MeetingStorage, id: &MeetingId) -> Vec<String> {
        storage
            .load_transcript(id)
            .unwrap()
            .segments
            .iter()
            .map(|s| s.speaker_display())
            .collect()
    }

    #[test]
    fn keys_and_lines_are_named_and_moved_only_where_needed() {
        let (storage, _dir, id) = storage();
        // Remote 1 is Ana; Remote 2 holds Ben and Cleo.
        let d = decisions(
            &[("Remote 1", "Ana")],
            &[(0, "Ana"), (2, "Ben"), (3, "Cleo")],
        );
        let done = apply(&storage, &id, &lines(), &d).unwrap();
        assert_eq!(done.moves, 2);
        assert_eq!(shown(&storage, &id), ["Ana", "Ana", "Ben", "Cleo"]);
        // Running again changes nothing.
        assert!(!apply(&storage, &id, &lines(), &d).unwrap().any());
        let t = storage.load_transcript(&id).unwrap();
        assert_eq!(t.segments[2].speaker_key(), "Ben");
        assert_eq!(t.segments[2].original_speaker.as_deref(), Some("Remote 2"));
        assert!(t.segments[0].original_speaker.is_none());
    }

    #[test]
    fn a_hand_label_and_a_hand_move_win() {
        let (storage, _dir, id) = storage();
        storage
            .set_speaker_label(&id, "Remote 1", "Dr. Ana")
            .unwrap();
        storage.reassign_segment(&id, 3, "Remote 1", true).unwrap();
        let d = decisions(&[("Remote 1", "Ana"), ("Remote 2", "Ben")], &[(3, "Cleo")]);
        apply(&storage, &id, &lines(), &d).unwrap();
        let labels = storage.get_speaker_labels(&id).unwrap();
        assert_eq!(labels["Remote 1"], "Dr. Ana");
        assert_eq!(labels["Remote 2"], "Ben");
        assert_eq!(
            shown(&storage, &id),
            ["Dr. Ana", "Dr. Ana", "Ben", "Dr. Ana"]
        );
    }

    /// The user names a diarized key that holds two people (Remote 2 has
    /// Ben's line and Cleo's). Their name stands for the key, but a line
    /// the call clearly shows as someone else still moves to that person;
    /// a line the user moved themselves stays where they put it.
    #[test]
    fn a_hand_label_on_a_mixed_key_still_lets_named_lines_move() {
        let (storage, _dir, id) = storage();
        storage.set_speaker_label(&id, "Remote 2", "Ben").unwrap();
        let d = decisions(&[], &[(2, "Ben"), (3, "Cleo")]);
        apply(&storage, &id, &lines(), &d).unwrap();
        assert_eq!(
            shown(&storage, &id),
            ["Remote 1", "Remote 1", "Ben", "Cleo"]
        );
        assert_eq!(storage.get_speaker_labels(&id).unwrap()["Remote 2"], "Ben");

        // The user puts Cleo's line back on Remote 2 by hand: it stays.
        storage.reassign_segment(&id, 3, "Remote 2", true).unwrap();
        assert!(!apply(&storage, &id, &lines(), &d).unwrap().any());
        assert_eq!(shown(&storage, &id), ["Remote 1", "Remote 1", "Ben", "Ben"]);

        // A hand label naming someone the call never showed changes
        // nothing about where the call's named lines go.
        storage.set_speaker_label(&id, "Remote 2", "Dana").unwrap();
        apply(&storage, &id, &lines(), &d).unwrap();
        assert_eq!(
            shown(&storage, &id),
            ["Remote 1", "Remote 1", "Ben", "Dana"]
        );
    }

    #[test]
    fn a_line_the_user_gave_back_is_not_moved_again() {
        let (storage, _dir, id) = storage();
        let d = decisions(&[], &[(2, "Ben")]);
        apply(&storage, &id, &lines(), &d).unwrap();
        assert_eq!(shown(&storage, &id)[2], "Ben");
        storage.reset_segment_speaker(&id, 2, true).unwrap();
        assert_eq!(shown(&storage, &id)[2], "Remote 2");
        assert!(!apply(&storage, &id, &lines(), &d).unwrap().any());
        assert_eq!(shown(&storage, &id)[2], "Remote 2");
    }

    #[test]
    fn the_users_name_for_a_person_follows_them_everywhere() {
        let (storage, _dir, id) = storage();
        let d = decisions(&[("Remote 1", "Ana")], &[(2, "Ana")]);
        apply(&storage, &id, &lines(), &d).unwrap();
        storage.set_speaker_label(&id, "Ana", "Ana Smith").unwrap();
        apply(&storage, &id, &lines(), &d).unwrap();
        assert_eq!(
            shown(&storage, &id),
            ["Ana Smith", "Ana Smith", "Ana Smith", "Remote 2"]
        );
    }

    #[test]
    fn a_title_name_gives_way_to_the_events() {
        let (storage, _dir, id) = storage();
        for key in ["Remote 1", "Remote 2"] {
            storage
                .label_speaker_if_unlabeled(&id, key, "Andrew", NameSource::Title)
                .unwrap();
        }
        let mut d = decisions(&[("Remote 1", "Andrew Smith")], &[]);
        apply(&storage, &id, &lines(), &d).unwrap();
        let labels = storage.get_speaker_labels(&id).unwrap();
        assert_eq!(labels["Remote 1"], "Andrew Smith");
        // One remote person so far: the title still names the rest.
        assert_eq!(labels["Remote 2"], "Andrew");
        d.several_people = true;
        apply(&storage, &id, &lines(), &d).unwrap();
        assert!(!storage
            .get_speaker_labels(&id)
            .unwrap()
            .contains_key("Remote 2"));
    }

    #[test]
    fn a_key_name_the_evidence_no_longer_supports_is_taken_back() {
        let (storage, _dir, id) = storage();
        apply(
            &storage,
            &id,
            &lines(),
            &decisions(&[("Remote 2", "Ben")], &[]),
        )
        .unwrap();
        assert_eq!(shown(&storage, &id)[2], "Ben");
        apply(&storage, &id, &lines(), &decisions(&[], &[])).unwrap();
        assert_eq!(shown(&storage, &id)[2], "Remote 2");
    }

    #[test]
    fn a_name_like_a_diarizer_key_gets_its_own_key() {
        let keys: BTreeSet<String> = ["Remote 1".to_string()].into();
        assert_eq!(person_key("Ana", &keys), "Ana");
        assert_eq!(person_key("Remote 1", &keys), "Remote 1 (call)");
        assert_eq!(person_key("you", &keys), "you (call)");
        assert_eq!(person_key("SPEAKER_03", &keys), "SPEAKER_03 (call)");
        assert_eq!(person_key("Remote Team", &keys), "Remote Team");
    }
}
