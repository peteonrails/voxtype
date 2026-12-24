//! Speaker names from the meeting client's own "who is talking" indicator.
//!
//! The voxtype browser extension watches the Zoom or Google Meet web client
//! and reports, with timestamps, whose tile is lit as the active speaker.
//! Its native messaging host ([`host`], run as `voxtype meeting
//! speaker-host`) appends those events to a file in the runtime
//! directory. A running meeting follows that file and names the remote
//! lines as they are transcribed:
//!
//! * [`mapping`]: the pure joins of indicator time and diarized lines.
//! * [`feed`]: reading the event file and choosing the call's stream.
//! * [`live`]: the per-meeting state and the decision for each chunk.
//! * [`roster`]: a two-person call read from who the page shows, which
//!   names every remote voice when the indicator names nobody (a screen
//!   share held the whole call).
//! * [`apply`]: writing decisions as automatic names and line moves, which
//!   the user's own edits always override.
//!
//! With no extension installed nothing is ever read and nothing changes,
//! so this is on by default (`[meeting] speaker_names = "auto"`).

pub mod apply;
pub mod feed;
pub mod host;
pub mod live;
pub mod mapping;
pub mod roster;

use crate::meeting::storage::{MeetingStorage, StorageError};
use crate::meeting::{AudioSource, MeetingId, TranscriptSegment};
use std::path::PathBuf;

pub use live::{Decisions, Live, SavedEvents, Status};

/// The values `[meeting] speaker_names` takes.
pub const MODES: &[&str] = crate::cli::SPEAKER_NAME_MODES;

/// How a live meeting names speakers from events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The file the native messaging host writes
    pub events_path: PathBuf,
    /// Names that are the user, never given to anyone else
    pub exclude: Vec<String>,
}

impl Settings {
    /// From `[meeting] speaker_names` and `speaker_events_path`: `None`
    /// when naming is off. An empty path means the host's default.
    pub fn resolve(mode: &str, events_path: &str, my_name: Option<&str>) -> Option<Self> {
        if mode.trim().eq_ignore_ascii_case("off") {
            return None;
        }
        Some(Self {
            events_path: events_path_from(events_path),
            exclude: my_name
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(|n| vec![n.to_string()])
                .unwrap_or_default(),
        })
    }
}

/// The event file `[meeting] speaker_events_path` names: empty for the
/// host's default, and `~/` for the home directory.
pub fn events_path_from(configured: &str) -> PathBuf {
    match configured.trim() {
        "" => feed::default_path(),
        path => match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
            (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
            _ => PathBuf::from(path),
        },
    }
}

/// A transcript line as the mapping sees it: on the diarizer's speaker,
/// whatever it was moved to since.
pub fn line_of(segment: &TranscriptSegment) -> mapping::Line {
    mapping::Line {
        id: segment.id,
        key: segment
            .original_speaker
            .clone()
            .unwrap_or_else(|| segment.speaker_key()),
        start_ms: segment.start_ms as i64,
        end_ms: segment.end_ms as i64,
        mic: segment.source != AudioSource::Loopback,
    }
}

/// Name a stored meeting's speakers again from the events kept in its
/// folder, as after `meeting retranscribe` renumbered its lines and
/// diarized them afresh. Every line is judged again; the user's own names
/// and moves stay. Returns `None` when the meeting kept no events.
pub fn rerun_stored(
    storage: &MeetingStorage,
    meeting_id: &MeetingId,
    exclude: &[String],
) -> Result<Option<apply::Applied>, StorageError> {
    let folder = storage.get_meeting_path(meeting_id)?;
    let Some(saved) = SavedEvents::read(&folder) else {
        return Ok(None);
    };
    let transcript = storage.load_transcript_all(meeting_id)?;
    let lines: Vec<mapping::Line> = transcript.segments.iter().map(line_of).collect();
    let decisions = live::decide(
        &lines,
        &saved.events(),
        &mapping::Params::default(),
        &mapping::LineRule::default(),
        exclude,
        &mut live::Memo::default(),
        |_| true,
    );
    let applied = apply::apply(storage, meeting_id, &lines, &decisions)?;
    if applied.any() {
        // Rewrites transcript.json and the search index with the names.
        storage.save_transcript(meeting_id, &storage.load_transcript_all(meeting_id)?)?;
        tracing::info!(
            "Speaker names from the call: {} name(s) and {} line move(s) updated",
            applied.labels,
            applied.moves
        );
    }
    Ok(Some(applied))
}

/// What the events kept in a stored meeting's `folder` say about who was
/// on the call, with `exclude` the names the user goes by.
pub fn stored_roster(folder: &std::path::Path, exclude: &[String]) -> roster::Roster {
    let Some(saved) = SavedEvents::read(folder) else {
        return roster::Roster::default();
    };
    let events = saved.events();
    let me: std::collections::BTreeSet<String> = exclude
        .iter()
        .filter(|n| !n.trim().is_empty())
        .cloned()
        .chain(events.iter().filter_map(|e| e.self_name.clone()))
        .collect();
    roster::read(&events, &me)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_follow_the_mode_and_path() {
        assert_eq!(Settings::resolve("off", "", None), None);
        assert_eq!(Settings::resolve(" OFF ", "/x", None), None);
        let s = Settings::resolve("auto", "", Some(" Pete ")).unwrap();
        assert_eq!(s.events_path, feed::default_path());
        assert_eq!(s.exclude, vec!["Pete".to_string()]);
        let s = Settings::resolve("auto", "/tmp/e.ndjson", Some("")).unwrap();
        assert_eq!(s.events_path, PathBuf::from("/tmp/e.ndjson"));
        assert!(s.exclude.is_empty());
    }
}
