//! Carrying a meeting on across a daemon crash.
//!
//! After every chunk the daemon writes `live.json` into the running
//! meeting's folder: how far the meeting has got (chunks, segment IDs, each
//! track's place on the timeline), whether it is paused, when the recording
//! announcement played, and the diarizer's speaker state. Stopping the
//! meeting removes it.
//!
//! A daemon that starts and finds a meeting still marked active, with a
//! `live.json` written by a process that is gone less than
//! [`RESUME_WINDOW`] ago, carries that meeting on instead of leaving it for
//! `meeting recover`: same meeting ID, the same speakers, a gap marked in
//! the transcript where audio was lost, the audio continuing in a new part
//! (`mic.part2.opus`), and the audio still waiting to be transcribed (the
//! [`super::spool`]) transcribed first.

use super::announce::Window;
#[cfg(test)]
use super::spool::Spool;
use super::spool::{self, Spooled};
use super::storage::MeetingStorage;
use super::{MeetingId, MeetingStatus};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The checkpoint's file name in the meeting folder.
pub const LIVE_FILE: &str = "live.json";

/// A meeting is carried on only if its daemon died this recently. Longer
/// than that and the user has most likely moved on, so the meeting is left
/// for `meeting recover` as before.
pub const RESUME_WINDOW: Duration = Duration::from_secs(120);

const VERSION: u32 = 1;

/// A running meeting's progress, written after every chunk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveCheckpoint {
    pub version: u32,
    pub meeting_id: String,
    /// The daemon recording the meeting
    pub pid: u32,
    /// Its start time in clock ticks since boot, so a reused PID is not
    /// taken for it
    #[serde(default)]
    pub process_start: Option<u64>,
    /// Unix milliseconds
    pub written_at_ms: u64,
    pub chunks_processed: u32,
    pub next_segment_id: u32,
    /// Where each track has got to on the meeting's timeline
    pub mic_offset_ms: u64,
    pub loopback_offset_ms: u64,
    pub paused: bool,
    #[serde(default)]
    pub announcement: Option<Window>,
    #[serde(default)]
    pub diarizer: Option<DiarizerState>,
    /// Microphone lines judged to be the user's own voice
    #[serde(default)]
    pub own_voice_ids: Vec<u32>,
    /// The retained-audio part being written
    #[serde(default = "first_part")]
    pub audio_part: u32,
    /// Samples of each track the meeting has taken in for transcription
    /// since it began, so a resume skips spooled audio already transcribed
    #[serde(default)]
    pub consumed_mic_samples: u64,
    #[serde(default)]
    pub consumed_loopback_samples: u64,
}

fn first_part() -> u32 {
    1
}

/// A diarizer's [`snapshot`](super::diarization::Diarizer::snapshot), with
/// the backend that wrote it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiarizerState {
    pub backend: String,
    /// The snapshot, JSON as the backends write it, or a string when not
    pub snapshot: serde_json::Value,
}

impl DiarizerState {
    pub fn new(backend: &str, snapshot: Vec<u8>) -> Self {
        let snapshot = serde_json::from_slice(&snapshot).unwrap_or_else(|_| {
            serde_json::Value::String(String::from_utf8_lossy(&snapshot).into_owned())
        });
        Self {
            backend: backend.to_string(),
            snapshot,
        }
    }

    /// The bytes to hand back to `restore`.
    pub fn bytes(&self) -> Vec<u8> {
        match &self.snapshot {
            serde_json::Value::String(s) => s.clone().into_bytes(),
            value => serde_json::to_vec(value).unwrap_or_default(),
        }
    }
}

impl LiveCheckpoint {
    /// A checkpoint for this process, stamped now.
    pub fn now(meeting_id: &MeetingId) -> Self {
        Self {
            version: VERSION,
            meeting_id: meeting_id.to_string(),
            pid: std::process::id(),
            process_start: process_start(std::process::id()),
            written_at_ms: unix_ms(),
            chunks_processed: 0,
            next_segment_id: 0,
            mic_offset_ms: 0,
            loopback_offset_ms: 0,
            paused: false,
            announcement: None,
            diarizer: None,
            own_voice_ids: Vec::new(),
            audio_part: 1,
            consumed_mic_samples: 0,
            consumed_loopback_samples: 0,
        }
    }

    /// Write it into the meeting folder `dir`, atomically.
    pub fn write(&self, dir: &Path) -> std::io::Result<()> {
        let staged = dir.join(format!(".{}.{}", LIVE_FILE, std::process::id()));
        std::fs::write(&staged, serde_json::to_vec(self)?)?;
        std::fs::rename(&staged, dir.join(LIVE_FILE))
    }

    pub fn read(dir: &Path) -> Option<Self> {
        let checkpoint: Self = serde_json::from_slice(&std::fs::read(dir.join(LIVE_FILE)).ok()?)
            .map_err(|e| tracing::warn!("Ignoring an unreadable {}: {}", LIVE_FILE, e))
            .ok()?;
        (checkpoint.version == VERSION).then_some(checkpoint)
    }

    pub fn remove(dir: &Path) {
        let _ = std::fs::remove_file(dir.join(LIVE_FILE));
    }

    /// Whether the process that wrote it is still running.
    pub fn writer_alive(&self) -> bool {
        process_alive(self.pid, self.process_start)
    }

    /// Where the timeline picks up again: the furthest track.
    pub fn resume_ms(&self) -> u64 {
        self.mic_offset_ms.max(self.loopback_offset_ms)
    }
}

/// A meeting to carry on, and what it needs to.
#[derive(Debug, Clone)]
pub struct ResumePlan {
    pub meeting_id: MeetingId,
    pub dir: PathBuf,
    pub title: Option<String>,
    pub started_at: chrono::DateTime<chrono::Utc>,
    pub checkpoint: LiveCheckpoint,
    /// Audio captured after the last chunk and never transcribed
    pub spool: Option<Spooled>,
    /// About how long nothing was recorded
    pub gap_ms: u64,
}

impl ResumePlan {
    /// The spooled audio the checkpoint does not cover yet, both tracks the
    /// same length so the live audio that follows stays in line between
    /// them. A pair the meeting checkpointed but the daemon had not yet
    /// dropped from the spool when it died is skipped, not transcribed twice.
    pub fn spooled_audio(&self) -> (Vec<f32>, Vec<f32>) {
        let Some(spool) = self.spool.as_ref() else {
            return (Vec::new(), Vec::new());
        };
        let unconsumed = |samples: &[f32], base: u64, consumed: u64| -> Vec<f32> {
            let skip = consumed.saturating_sub(base) as usize;
            samples.get(skip..).unwrap_or_default().to_vec()
        };
        let mut mic = unconsumed(
            &spool.mic,
            spool.mic_base,
            self.checkpoint.consumed_mic_samples,
        );
        let mut loopback = unconsumed(
            &spool.loopback,
            spool.loopback_base,
            self.checkpoint.consumed_loopback_samples,
        );
        if !loopback.is_empty() {
            let len = mic.len().max(loopback.len());
            mic.resize(len, 0.0);
            loopback.resize(len, 0.0);
        }
        (mic, loopback)
    }
}

/// The meeting a crashed daemon was recording, if it should be carried on:
/// still active, not paused, its `live.json` from a process that is gone,
/// and the last sign of that process at most [`RESUME_WINDOW`] before
/// `now_ms`. `spool_dir` holds the audio it had not transcribed yet.
pub fn find_resumable(
    storage: &MeetingStorage,
    spool_dir: &Path,
    now_ms: u64,
) -> Option<ResumePlan> {
    let meetings = storage
        .list_meetings(None)
        .map_err(|e| tracing::warn!("Cannot list meetings to resume: {}", e))
        .ok()?;
    meetings
        .into_iter()
        .filter(|m| m.status == MeetingStatus::Active)
        .filter_map(|m| {
            let dir = m.storage_path.clone()?;
            let checkpoint = LiveCheckpoint::read(&dir)?;
            if checkpoint.meeting_id != m.id.to_string() {
                return None;
            }
            if checkpoint.paused {
                tracing::info!("Meeting {} was paused when voxtype stopped; not resuming it", m.id);
                return None;
            }
            if checkpoint.writer_alive() {
                return None;
            }
            let spool = spool::read(spool_dir, &m.id);
            let last_alive = spool
                .as_ref()
                .map_or(checkpoint.written_at_ms, |s| {
                    s.written_at_ms.max(checkpoint.written_at_ms)
                });
            let gap_ms = now_ms.saturating_sub(last_alive);
            if gap_ms > RESUME_WINDOW.as_millis() as u64 {
                tracing::info!(
                    "Meeting {} stopped {} s ago, too long to carry on; see voxtype meeting recover",
                    m.id,
                    gap_ms / 1000
                );
                return None;
            }
            Some(ResumePlan {
                meeting_id: m.id,
                dir,
                title: m.title.clone(),
                started_at: m.started_at,
                checkpoint,
                spool,
                gap_ms,
            })
        })
        .max_by_key(|plan| plan.checkpoint.written_at_ms)
}

pub fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A process's start time in clock ticks since boot (field 22 of
/// `/proc/<pid>/stat`).
fn process_start(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_name = &stat[stat.rfind(')')? + 1..];
    after_name.split_whitespace().nth(19)?.parse().ok()
}

/// Whether `pid` is still the process that started at `start`.
fn process_alive(pid: u32, start: Option<u64>) -> bool {
    if pid == std::process::id() {
        return true;
    }
    if Path::new("/proc/self/stat").exists() {
        return match (process_start(pid), start) {
            (Some(now), Some(then)) => now == then,
            (Some(_), None) => true,
            (None, _) => false,
        };
    }
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meeting::data::MeetingMetadata;
    use crate::meeting::StorageConfig;

    fn storage(dir: &Path) -> MeetingStorage {
        MeetingStorage::open(StorageConfig {
            storage_path: dir.to_path_buf(),
            retain_audio: false,
            max_meetings: 0,
            my_name: None,
        })
        .unwrap()
    }

    fn dead_pid() -> u32 {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    /// An active meeting whose daemon (a process that has exited) wrote its
    /// checkpoint at `written_at_ms`.
    fn crashed_meeting(storage: &MeetingStorage, written_at_ms: u64) -> (MeetingId, PathBuf) {
        let metadata = MeetingMetadata::new(Some("Standup".into()));
        let dir = storage.create_meeting(&metadata).unwrap();
        let mut checkpoint = LiveCheckpoint::now(&metadata.id);
        checkpoint.pid = dead_pid();
        checkpoint.process_start = Some(1);
        checkpoint.written_at_ms = written_at_ms;
        checkpoint.chunks_processed = 3;
        checkpoint.write(&dir).unwrap();
        (metadata.id, dir)
    }

    const NOW: u64 = 1_800_000_000_000;

    #[test]
    fn a_checkpoint_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let mut checkpoint = LiveCheckpoint::now(&MeetingId::new());
        checkpoint.announcement = Some(Window {
            start_ms: 100,
            end_ms: 2_100,
            phrase: Some("this call is recorded".into()),
        });
        checkpoint.diarizer = Some(DiarizerState::new("hybrid", br#"{"clusters":2}"#.to_vec()));
        checkpoint.write(dir.path()).unwrap();
        let back = LiveCheckpoint::read(dir.path()).unwrap();
        assert_eq!(back, checkpoint);
        assert_eq!(back.diarizer.unwrap().bytes(), br#"{"clusters":2}"#);
        LiveCheckpoint::remove(dir.path());
        assert!(LiveCheckpoint::read(dir.path()).is_none());
    }

    #[test]
    fn a_meeting_whose_daemon_died_moments_ago_is_resumed() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = storage(tmp.path());
        let (id, _) = crashed_meeting(&storage, NOW - 3_000);
        let plan = find_resumable(&storage, &tmp.path().join("spool"), NOW).expect("resumable");
        assert_eq!(plan.meeting_id, id);
        assert_eq!(plan.gap_ms, 3_000);
        assert_eq!(plan.checkpoint.chunks_processed, 3);
        assert_eq!(plan.title.as_deref(), Some("Standup"));
    }

    #[test]
    fn the_spool_tells_when_the_daemon_was_last_alive() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = storage(tmp.path());
        let (id, _) = crashed_meeting(&storage, unix_ms() - 100_000);
        let spool_dir = tmp.path().join("spool");
        let mut spool = spool::Spool::create(&spool_dir, &id).unwrap();
        spool.append(&[0.1; 160], &[]);
        drop(spool);
        let spooled_at = spool::read(&spool_dir, &id).unwrap().written_at_ms;
        let plan = find_resumable(&storage, &spool_dir, spooled_at + 2_000).unwrap();
        assert_eq!(plan.gap_ms, 2_000);
        assert_eq!(plan.spool.unwrap().mic.len(), 160);
    }

    #[test]
    fn too_long_ago_paused_or_still_running_is_not_resumed() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = storage(tmp.path());
        let spool_dir = tmp.path().join("spool");
        let (_, dir) = crashed_meeting(&storage, NOW - 121_000);
        assert!(
            find_resumable(&storage, &spool_dir, NOW).is_none(),
            "too long ago"
        );

        let mut paused = LiveCheckpoint::read(&dir).unwrap();
        paused.written_at_ms = NOW;
        paused.paused = true;
        paused.write(&dir).unwrap();
        assert!(
            find_resumable(&storage, &spool_dir, NOW).is_none(),
            "paused"
        );

        let mut running = LiveCheckpoint::now(&MeetingId::parse(&paused.meeting_id).unwrap());
        running.written_at_ms = NOW;
        running.write(&dir).unwrap();
        assert!(
            find_resumable(&storage, &spool_dir, NOW).is_none(),
            "this process"
        );
    }

    #[test]
    fn a_stopped_meeting_is_not_resumed() {
        let tmp = tempfile::tempdir().unwrap();
        let storage = storage(tmp.path());
        let (id, _) = crashed_meeting(&storage, NOW);
        let mut metadata = storage.get_meeting(&id).unwrap().unwrap();
        metadata.status = MeetingStatus::Completed;
        storage.update_meeting(&metadata).unwrap();
        assert!(find_resumable(&storage, &tmp.path().join("spool"), NOW).is_none());
    }

    #[test]
    fn spooled_tracks_are_evened_up_when_both_exist() {
        let plan = |mic: usize, loopback: usize| ResumePlan {
            meeting_id: MeetingId::new(),
            dir: PathBuf::new(),
            title: None,
            started_at: chrono::Utc::now(),
            checkpoint: LiveCheckpoint::now(&MeetingId::new()),
            spool: Some(Spooled {
                mic: vec![0.1; mic],
                loopback: vec![0.2; loopback],
                mic_base: 0,
                loopback_base: 0,
                written_at_ms: 0,
            }),
            gap_ms: 0,
        };
        let (mic, loopback) = plan(100, 60).spooled_audio();
        assert_eq!((mic.len(), loopback.len()), (100, 100));
        let (mic, loopback) = plan(100, 0).spooled_audio();
        assert_eq!(
            (mic.len(), loopback.len()),
            (100, 0),
            "mic-only stays mic-only"
        );
    }

    // --- A daemon killed mid-meeting, and the one that carries it on ---

    use crate::meeting::diarization::{
        self, hybrid::HybridDiarizer, DiarizedSegment, Diarizer, SpeakerId,
    };
    use crate::meeting::{AudioSource, MeetingConfig, MeetingDaemon, TranscriptSegment};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    const CRASH_DIR_ENV: &str = "VOXTYPE_TEST_MEETING_CRASH_DIR";
    const RATE: usize = 16_000;

    /// "u0", "u1", ... for anything that is not silence.
    struct Words(AtomicU32);

    impl crate::transcribe::Transcriber for Words {
        fn short_clips_are_cheap(&self) -> bool {
            true
        }

        fn transcribe(&self, samples: &[f32]) -> Result<String, crate::error::TranscribeError> {
            if samples.iter().all(|s| s.abs() < 0.05) {
                return Ok(String::new());
            }
            Ok(format!("u{}", self.0.fetch_add(1, Ordering::SeqCst)))
        }
    }

    /// Tells voices apart by pitch, numbering them as it meets them. Its
    /// whole memory is the pitches it has met, so a fresh one after a
    /// restart numbers them again from the first voice it hears.
    #[derive(Default)]
    struct ByPitch(Mutex<Vec<f32>>);

    impl Diarizer for ByPitch {
        fn diarize(
            &self,
            samples: &[f32],
            _source: AudioSource,
            chunk_start_ms: u64,
            segments: &[TranscriptSegment],
        ) -> Vec<DiarizedSegment> {
            segments
                .iter()
                .map(|seg| {
                    let speaker = diarization::segment_sample_range(
                        seg,
                        chunk_start_ms,
                        RATE as u32,
                        samples.len(),
                    )
                    .map(|(start, end)| {
                        // Pitch over the voiced stretch, not the quiet edges.
                        let audio = &samples[start..end];
                        let first = audio.iter().position(|s| s.abs() > 0.01).unwrap_or(0);
                        let last = audio.iter().rposition(|s| s.abs() > 0.01).unwrap_or(0);
                        let audio = &audio[first..=last.max(first)];
                        let crossings = audio
                            .windows(2)
                            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                            .count();
                        let pitch = crossings as f32 * RATE as f32 / audio.len() as f32 / 2.0;
                        let mut seen = self.0.lock().unwrap();
                        let n = seen
                            .iter()
                            .position(|p| (p - pitch).abs() < pitch * 0.1)
                            .unwrap_or_else(|| {
                                seen.push(pitch);
                                seen.len() - 1
                            });
                        SpeakerId::Auto(n as u32)
                    })
                    .unwrap_or(SpeakerId::Unknown);
                    DiarizedSegment {
                        speaker,
                        start_ms: seg.start_ms,
                        end_ms: seg.end_ms,
                        text: seg.text.clone(),
                        confidence: 0.9,
                    }
                })
                .collect()
        }

        fn snapshot(&self) -> Option<Vec<u8>> {
            serde_json::to_vec(&*self.0.lock().unwrap()).ok()
        }

        fn restore(&self, snapshot: &[u8]) -> Result<(), String> {
            *self.0.lock().unwrap() =
                serde_json::from_slice(snapshot).map_err(|e| e.to_string())?;
            Ok(())
        }

        fn name(&self) -> &'static str {
            "pitch"
        }
    }

    fn meeting_config(root: &Path) -> MeetingConfig {
        MeetingConfig {
            enabled: true,
            chunk_duration_secs: 10,
            storage: crate::meeting::StorageConfig {
                storage_path: root.join("meetings"),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            ..Default::default()
        }
    }

    fn daemon(root: &Path) -> MeetingDaemon {
        let (tx, _rx) = crate::meeting::event_channel();
        let mut daemon = MeetingDaemon::for_test(
            meeting_config(root),
            Arc::new(Words(AtomicU32::new(0))),
            Some(Box::new(HybridDiarizer::new(Box::<ByPitch>::default()))),
            tx,
        );
        daemon.enable_checkpoints();
        daemon
    }

    fn silence(secs: usize) -> Vec<f32> {
        vec![0.0; secs * RATE]
    }

    /// `secs` of a voice at `pitch` Hz, speaking from 1 s to a second
    /// before the end.
    fn voice(secs: usize, pitch: f32) -> Vec<f32> {
        (0..secs * RATE)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                if t >= 1.0 && t < secs as f32 - 1.0 {
                    0.5 * (2.0 * std::f32::consts::PI * pitch * t).sin()
                } else {
                    0.0
                }
            })
            .collect()
    }

    /// The daemon that gets killed: records two remote voices, one chunk
    /// each, then holds two seconds of the second voice untranscribed in
    /// the spool, and waits to be killed.
    #[test]
    #[ignore = "the crashing daemon of a_meeting_killed_mid_way_carries_on_with_its_speakers"]
    fn crash_child() {
        let Some(root) = std::env::var_os(CRASH_DIR_ENV).map(PathBuf::from) else {
            return;
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut daemon = daemon(&root);
            let id = daemon.start(Some("Call".into()), None).await.unwrap();
            daemon.process_pair(silence(10), voice(10, 300.0)).await;
            daemon.process_pair(silence(10), voice(10, 900.0)).await;
            // What the daemon's spool holds once both pairs are dropped from
            // it: nothing transcribed, starting where the checkpoint ends.
            let done = daemon.checkpoint().unwrap();
            let mut spool = Spool::create_at(
                &root.join("spool"),
                &id,
                done.consumed_mic_samples,
                done.consumed_loopback_samples,
            )
            .unwrap();
            spool.append(&silence(4), &voice(4, 900.0));
            std::fs::write(root.join("ready"), id.to_string()).unwrap();
            loop {
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }

    #[tokio::test]
    async fn a_meeting_killed_mid_way_carries_on_with_its_speakers() {
        let root = tempfile::tempdir().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "meeting::live::tests::crash_child", "--ignored"])
            .env(CRASH_DIR_ENV, root.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !root.path().join("ready").exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the recording daemon never got going"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        // kill -9: nothing gets to stop the meeting or clean up.
        child.kill().unwrap();
        child.wait().unwrap();

        let storage = MeetingStorage::open(meeting_config(root.path()).storage).unwrap();
        let plan = find_resumable(&storage, &root.path().join("spool"), unix_ms())
            .expect("a meeting killed moments ago is carried on");
        assert_eq!(
            plan.checkpoint.chunks_processed, 4,
            "two pairs, two tracks each"
        );
        assert_eq!(plan.spool.as_ref().unwrap().loopback.len(), 4 * RATE);

        // What the restarted daemon does: resume, transcribe the spool, go on.
        let mut daemon = daemon(root.path());
        assert_eq!(daemon.resume_from(&plan).await.unwrap(), plan.meeting_id);
        let (mic, loopback) = plan.spooled_audio();
        daemon.process_pair(mic, loopback).await;
        daemon.process_pair(silence(10), voice(10, 300.0)).await;
        daemon.stop().await.unwrap();

        let transcript = storage.load_transcript(&plan.meeting_id).unwrap();
        let speakers: Vec<(u64, String)> = transcript
            .segments
            .iter()
            .map(|s| (s.start_ms / 1000, s.speaker_id.clone().unwrap_or_default()))
            .collect();
        // Before the crash: the first voice, then the second. After it, the
        // spooled second voice and the first voice again keep their names.
        // A diarizer that started over would call the spooled voice the
        // first remote speaker.
        assert_eq!(
            speakers.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(),
            ["Remote 1", "Remote 2", "Remote 2", "Remote 1"],
            "{speakers:?}"
        );
        let starts: Vec<u64> = speakers.iter().map(|(t, _)| *t).collect();
        assert!(starts.windows(2).all(|w| w[0] <= w[1]), "{starts:?}");
        assert!(starts[2] >= 20, "the timeline carries on: {starts:?}");
        let ids: std::collections::HashSet<u32> =
            transcript.segments.iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), 4, "segment IDs stay unique");
        assert_eq!(transcript.total_chunks, 8);
        assert_eq!(
            transcript.gaps,
            vec![crate::meeting::TranscriptGap {
                at_ms: 24_000,
                missing_ms: plan.gap_ms
            }],
            "the gap follows the spooled audio"
        );
        let metadata = storage.get_meeting(&plan.meeting_id).unwrap().unwrap();
        assert_eq!(metadata.status, MeetingStatus::Completed);
        assert!(
            LiveCheckpoint::read(&plan.dir).is_none(),
            "stopping removes the checkpoint"
        );
    }
}
