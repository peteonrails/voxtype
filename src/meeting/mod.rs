//! Meeting transcription mode
//!
//! Provides continuous meeting transcription with chunked processing,
//! speaker attribution, and export capabilities.
//!
//! Enables transcription of longer meetings (up to 3 hours) with
//! automatic chunking and speaker separation.
//!
//! # Architecture
//!
//! ```text
//! Mic + Loopback → ChunkProcessor → VAD → Transcription → Storage
//!                                           ↓
//!                                   Diarization (Phase 3)
//! ```
//!
//! # Phases
//!
//! - **Phase 1 (v0.5.0):** Basic meeting mode with chunked processing
//! - **Phase 2 (v0.5.1):** Dual audio + simple You/Remote attribution
//! - **Phase 3 (v0.5.2):** ML-based speaker diarization
//! - **Phase 4 (v0.6.0):** Remote server sync for corporate deployments
//! - **Phase 5 (v0.6.1):** AI summarization with action items

pub mod actions;
pub mod announce;
pub mod assistant;
pub mod calendar;
pub mod chunk;
pub mod data;
pub mod detect;
pub mod diarization;
pub mod echo;
pub mod events;
pub mod export;
pub mod hook;
pub mod import;
pub mod levels;
pub mod live;
pub mod manifest;
pub mod meeting_recorder;
pub mod my_name;
pub mod notes;
pub mod notice;
pub mod playback;
pub mod recover;
pub mod repeat;
pub mod retained_audio;
pub mod retitle;
pub mod retranscribe;
pub mod search;
pub mod share;
pub mod silent_track;
pub mod soundcheck;
pub mod speaker_names;
pub mod spool;
pub mod start;
pub mod state;
pub mod status_notice;
pub mod storage;
pub mod summary;
pub mod title_labels;
pub mod trim;
#[cfg(unix)]
pub mod view;
pub mod view_presence;
pub mod waveform;
pub mod worker;

pub use chunk::{ChunkBuffer, ChunkConfig, ChunkProcessor, ProcessedChunk, VoiceActivityDetector};
pub use data::{
    ActionItem, AudioSource, MeetingData, MeetingId, MeetingMetadata, MeetingStatus,
    MeetingSummary, SegmentAnnotation, SegmentWord, Transcript, TranscriptGap, TranscriptSegment,
};
pub use events::{DiarizationInfo, MeetingEventHub, MeetingHudState};
pub use export::{export_meeting, export_meeting_to_file, ExportFormat, ExportOptions};
pub use state::{ChunkState, MeetingState};
pub use storage::{MeetingListEntry, MeetingStorage, NameSource, StorageConfig, StorageError};

use crate::error::{MeetingError, Result};
use crate::output::post_process::PostProcessor;
use crate::transcribe::{self, Transcriber};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Meeting daemon configuration
#[derive(Debug, Clone)]
pub struct MeetingConfig {
    /// Enable meeting mode
    pub enabled: bool,
    /// Duration of each audio chunk in seconds
    pub chunk_duration_secs: u32,
    /// Storage configuration
    pub storage: StorageConfig,
    /// Whether to retain raw audio files
    pub retain_audio: bool,
    /// Maximum meeting duration in minutes (0 = unlimited)
    pub max_duration_mins: u32,
    /// RMS threshold for meeting chunk voice activity detection
    pub vad_threshold: f32,
    /// Diarization configuration (None = disabled)
    pub diarization: Option<diarization::DiarizationConfig>,
    /// The short-line echo rules (`[meeting.audio] echo_fuzzy`)
    pub echo_rules: echo::EchoRules,
    /// Name the speakers of a two-person meeting from its title
    /// (`meeting.auto_label_from_title`)
    pub auto_label_from_title: bool,
    /// Name remote speakers from the browser extension's events
    /// (`meeting.speaker_names`); `None` when off, and for imports and
    /// retranscriptions, which have no live events
    pub speaker_names: Option<speaker_names::Settings>,
}

impl Default for MeetingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            chunk_duration_secs: 30,
            storage: StorageConfig::default(),
            retain_audio: false,
            max_duration_mins: 180,
            vad_threshold: 0.01,
            diarization: None,
            echo_rules: echo::EchoRules::default(),
            auto_label_from_title: true,
            speaker_names: None,
        }
    }
}

/// Dropped in the runtime directory, holding a meeting ID, when a command
/// changed that meeting's stored summary without regenerating it, so the
/// daemon tells the views on meeting.sock (`summary_updated`).
pub const SUMMARY_UPDATED_TRIGGER: &str = "meeting_summary_updated";

/// Events from the meeting daemon
#[derive(Debug)]
pub enum MeetingEvent {
    /// Meeting started
    Started {
        meeting_id: MeetingId,
        title: Option<String>,
        started_at: chrono::DateTime<chrono::Utc>,
        diarization_enabled: bool,
        diarization_backend: Option<String>,
    },
    /// Chunk processed
    ChunkProcessed {
        chunk_id: u32,
        segments: Vec<TranscriptSegment>,
    },
    /// Segments already published under speaker `from` are now `to`, as
    /// when hybrid diarization numbers the remote side on hearing a second
    /// voice
    SpeakerRenamed { from: String, to: String },
    /// A segment already published changed speaker, as when the user moves
    /// a line to someone else with `meeting reassign`
    SegmentUpdated { segment: TranscriptSegment },
    /// A segment already published was deleted with `meeting delete-line`
    SegmentDeleted { segment_id: u32 },
    /// The stored summary changed without being regenerated, as when its
    /// action items' owners followed a speaker rename
    SummaryUpdated { meeting_id: MeetingId },
    /// Meeting paused
    Paused,
    /// Meeting resumed
    Resumed,
    /// Meeting stopped
    Stopped { meeting_id: MeetingId },
    /// Error occurred
    Error(String),
    /// The meeting worker finished a pair of chunks; what it found for the
    /// daemon to tell the user. Follows that pair's `ChunkProcessed` events.
    PairProcessed(worker::PairOutcome),
}

/// The sending end of a meeting's event channel, held by [`MeetingDaemon`].
pub type MeetingEventSender = mpsc::UnboundedSender<MeetingEvent>;

/// The receiving end of a meeting's event channel, read by the daemon's
/// event loop.
pub type MeetingEventReceiver = mpsc::UnboundedReceiver<MeetingEvent>;

/// The channel a [`MeetingDaemon`] publishes its events on.
///
/// Unbounded, so that sending never waits. Most of the meeting runs on the
/// task that reads this channel: the daemon's event loop awaits
/// `apply_segment_edits`, `retitle` and the rest inline, and only gets back
/// to reading events once they return. Chunks are processed on the meeting
/// worker's thread ([`worker::MeetingWorker`]), whose events arrive here too. With a bounded channel, a call that
/// published more events than the channel had room for waited for a reader
/// that was waiting for the call, and the whole daemon stopped: no more
/// chunks, no dictation, no `meeting stop`. Naming a speaker who had 52
/// lines did that against a capacity of 32.
///
/// What can pile up is bounded by the transcript: one event per line a
/// call changes, and a few per chunk.
pub fn event_channel() -> (MeetingEventSender, MeetingEventReceiver) {
    mpsc::unbounded_channel()
}

/// Wall time now, epoch ms.
fn epoch_ms_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Meeting daemon for continuous transcription
pub struct MeetingDaemon {
    config: MeetingConfig,
    state: MeetingState,
    storage: MeetingStorage,
    current_meeting: Option<MeetingData>,
    transcriber: Option<Arc<dyn Transcriber>>,
    /// Keeps GPU models resident (no `gpu_release`) for the meeting's life.
    _resident: crate::transcribe::native::ResidentHold,
    diarizer: Option<Box<dyn diarization::Diarizer>>,
    /// Why the configured diarization backend was replaced, for the user
    diarization_notice: Option<String>,
    /// What the diarizer found mid-meeting for the user, not yet collected
    diarization_notes: Vec<String>,
    /// The diarization backend status last showed
    reported_backend: Option<String>,
    /// A change to it not yet collected
    backend_change: Option<String>,
    engine_name: String,
    event_tx: MeetingEventSender,
    post_processor: Option<PostProcessor>,
    /// Previous chunk's post-processed text, tracked per audio source
    /// so mic and loopback contexts don't bleed into each other
    last_chunk_text: HashMap<AudioSource, String>,
    /// Cumulative audio duration consumed per source, in milliseconds.
    /// Used to compute per-source start offsets so mic and loopback
    /// timelines stay anchored to real wall-clock elapsed time instead
    /// of being pushed forward by the other source's segments.
    source_offsets: HashMap<AudioSource, u64>,
    /// ID for the meeting's next transcript segment, unique across chunks
    /// and tracks so consumers (the HUD, edits) can address a segment.
    next_segment_id: u32,
    /// The engine's model, for meeting.json
    model_name: Option<String>,
    /// Writes the meeting's audio into its folder when `retain_audio` is on
    audio: Option<retained_audio::AudioRetainer>,
    /// `post_meeting_command`, run once a stopped meeting's folder is final
    post_meeting: hook::PostMeetingSettings,
    /// Microphone lines the audio showed to be your own voice. They are
    /// judged once, with their chunk's audio, and kept out of the short-echo
    /// rules on every later dedup pass, which has no audio for them.
    own_voice_ids: std::collections::HashSet<u32>,
    /// The microphone is recorded through PipeWire's echo canceller, whose
    /// leftover echo does not follow the loopback at a fixed level
    echo_cancelled: bool,
    /// Assistant settings for the summary written when a meeting stops
    assistant: Option<assistant::AssistantSettings>,
    /// The user, for naming speakers from a meeting's title; `None` when
    /// that is off or the user's name is unknown
    me: Option<title_labels::Me>,
    /// The names the running meeting's title gives its two sides
    title_labels: Option<title_labels::TitleLabels>,
    /// When the recording announcement played, to keep it out of the
    /// transcript
    announcement: Option<announce::Window>,
    /// Watches each track for sound that puts no lines in the transcript
    silent_tracks: silent_track::Monitor,
    /// What the watch found since the caller last asked
    track_changes: Vec<silent_track::Change>,
    /// Write `live.json` so a crashed daemon can carry the meeting on.
    /// Only the daemon does; an import or retranscription never resumes.
    checkpoints: bool,
    /// The retained-audio part being written: 1, or more after a resume
    audio_part: u32,
    /// Samples of each track handed to `process_pair` since the meeting
    /// began, for the checkpoint
    consumed_mic: u64,
    consumed_loopback: u64,
    /// Names from the browser extension, while a meeting runs with them on
    speaker_names: Option<speaker_names::Live>,
    /// Wall time of the first sample captured, epoch ms: zero on the
    /// audio's own timeline
    capture_epoch_ms: Option<f64>,
    /// Samples received per track since the meeting started, paused ones
    /// included, to tell when each chunk was captured
    received: HashMap<AudioSource, u64>,
    /// The browser extension showed more than one other person talking
    several_people: bool,
    /// Who the call's participant list shows, as of the last chunk named
    roster: speaker_names::roster::Roster,
    /// What a re-run already knows about the call's participant list, from
    /// the events the meeting kept
    known_roster: Option<speaker_names::roster::Roster>,
    /// Lines put on the one remote voice of a 1:1, with the speaker the
    /// diarizer gave them, so they can go back if a third person joins
    kept_whole: HashMap<u32, String>,
}

/// Whether two names for the other person of a 1:1 are one person: the
/// same name, or the same first name ("Andrew" in a title, "Andrew Smith"
/// on the call).
fn same_person(a: &str, b: &str) -> bool {
    let first = |s: &str| s.split_whitespace().next().unwrap_or("").to_lowercase();
    a.eq_ignore_ascii_case(b) || (!first(a).is_empty() && first(a) == first(b))
}

/// Who the title names as the user, when titles name speakers at all:
/// `meeting.my_name` first, then the account's full name.
fn title_me(config: &MeetingConfig) -> Option<title_labels::Me> {
    if !config.auto_label_from_title {
        return None;
    }
    title_labels::Me::resolve(config.storage.my_name.as_deref())
}

impl MeetingDaemon {
    /// Create a new meeting daemon.
    ///
    /// `meeting_app_config` is the configuration the meeting transcribes
    /// with ([`start::meeting_transcription_config`]). `resident` is
    /// dictation's loaded transcriber when it serves that configuration
    /// ([`start::shares_dictation_transcriber`]); without one the meeting
    /// loads its own. Transcribers serialize their own calls, so a shared one
    /// takes dictation and meeting chunks in turn.
    pub fn new(
        config: MeetingConfig,
        meeting_app_config: &crate::config::Config,
        event_tx: MeetingEventSender,
        resident: Option<Arc<dyn Transcriber>>,
    ) -> Result<Self> {
        let storage = MeetingStorage::open(config.storage.clone()).map_err(|e| {
            MeetingError::Storage(format!(
                "{} at {}. Check [meeting] storage_path",
                e,
                config.storage.storage_path.display()
            ))
        })?;

        let transcriber: Arc<dyn Transcriber> = match resident {
            Some(transcriber) => {
                tracing::info!("Meeting transcribes with dictation's loaded model");
                transcriber
            }
            None => {
                let start = std::time::Instant::now();
                // Never the cloud download bridge: it covers dictation only,
                // and meeting audio stays on this computer.
                let transcriber =
                    Arc::from(transcribe::create_engine_transcriber(meeting_app_config)?);
                tracing::info!(
                    "Meeting model loaded in {:.2}s",
                    start.elapsed().as_secs_f32()
                );
                transcriber
            }
        };
        let engine_name = format!("{:?}", meeting_app_config.engine).to_lowercase();
        let model_name = Some(meeting_app_config.model_name().to_string());
        let app_config = meeting_app_config;

        // A model backend would add seconds to every segment of every chunk
        // and compete with the summary for the same model, so meetings run
        // only a post-process command.
        let post_process = app_config.output.active_post_process();
        if post_process.is_some_and(|cfg| cfg.llm().is_some()) {
            tracing::info!(
                "Meeting transcripts are not cleaned up by the [output.post_process] model backend"
            );
        }
        let post_processor = post_process.filter(|cfg| cfg.llm().is_none()).map(|cfg| {
            tracing::info!(
                "Meeting post-processing enabled: command={:?}, timeout={}ms",
                cfg.command,
                cfg.timeout_ms
            );
            // No desktop notices from meeting chunks: see `without_notices`.
            PostProcessor::new(cfg).without_notices()
        });

        // Create diarizer if configured
        let mut diarization_notice = None;
        let diarizer = config.diarization.as_ref().and_then(|diar_config| {
            if diar_config.enabled {
                let (d, notice) = diarization::create_diarizer(diar_config);
                tracing::info!("Meeting diarization enabled: {}", d.describe());
                diarization_notice = notice;
                Some(d)
            } else {
                None
            }
        });

        let me = title_me(&config);

        Ok(Self {
            config,
            state: MeetingState::Idle,
            storage,
            current_meeting: None,
            transcriber: Some(transcriber),
            _resident: crate::transcribe::native::ResidentHold::new(),
            diarizer,
            diarization_notice,
            diarization_notes: Vec::new(),
            reported_backend: None,
            backend_change: None,
            engine_name,
            event_tx,
            post_processor,
            last_chunk_text: HashMap::new(),
            source_offsets: HashMap::new(),
            next_segment_id: 0,
            model_name,
            audio: None,
            post_meeting: hook::PostMeetingSettings::from_config(app_config),
            own_voice_ids: Default::default(),
            echo_cancelled: false,
            assistant: Some(assistant::AssistantSettings::from_config(app_config)),
            me,
            title_labels: None,
            announcement: None,
            silent_tracks: silent_track::Monitor::default(),
            track_changes: Vec::new(),
            speaker_names: None,
            capture_epoch_ms: None,
            received: HashMap::new(),
            several_people: false,
            roster: Default::default(),
            known_roster: None,
            kept_whole: HashMap::new(),
            checkpoints: false,
            audio_part: 1,
            consumed_mic: 0,
            consumed_loopback: 0,
        })
    }

    /// A daemon around a given transcriber, for tests that drive chunks
    /// without loading a model.
    #[cfg(test)]
    pub(crate) fn for_test(
        config: MeetingConfig,
        transcriber: Arc<dyn Transcriber>,
        diarizer: Option<Box<dyn diarization::Diarizer>>,
        event_tx: MeetingEventSender,
    ) -> Self {
        Self {
            storage: MeetingStorage::open(config.storage.clone()).unwrap(),
            config,
            state: MeetingState::Idle,
            current_meeting: None,
            transcriber: Some(transcriber),
            _resident: crate::transcribe::native::ResidentHold::new(),
            diarizer,
            diarization_notice: None,
            diarization_notes: Vec::new(),
            reported_backend: None,
            backend_change: None,
            engine_name: "test".to_string(),
            event_tx,
            post_processor: None,
            last_chunk_text: HashMap::new(),
            source_offsets: HashMap::new(),
            next_segment_id: 0,
            model_name: Some("test-model".to_string()),
            audio: None,
            post_meeting: hook::PostMeetingSettings::default(),
            own_voice_ids: Default::default(),
            echo_cancelled: false,
            assistant: None,
            me: None,
            title_labels: None,
            announcement: None,
            silent_tracks: silent_track::Monitor::default(),
            track_changes: Vec::new(),
            speaker_names: None,
            capture_epoch_ms: None,
            received: HashMap::new(),
            several_people: false,
            roster: Default::default(),
            known_roster: None,
            kept_whole: HashMap::new(),
            checkpoints: false,
            audio_part: 1,
            consumed_mic: 0,
            consumed_loopback: 0,
        }
    }

    /// Write `live.json` after every chunk, so a daemon that crashes can
    /// carry this meeting on when it restarts ([`live`]).
    pub fn enable_checkpoints(&mut self) {
        self.checkpoints = true;
    }

    /// The meeting is ending on purpose: remove its checkpoint first, so a
    /// crash while the last chunk is transcribed leaves it for `meeting
    /// recover` rather than starting it up again.
    pub fn end_checkpoints(&mut self) {
        self.checkpoints = false;
        if let Some(dir) = self.meeting_dir() {
            live::LiveCheckpoint::remove(&dir);
        }
    }

    fn meeting_dir(&self) -> Option<std::path::PathBuf> {
        self.current_meeting.as_ref()?.metadata.storage_path.clone()
    }

    /// The running meeting's progress, as [`live::LiveCheckpoint`].
    pub fn checkpoint(&self) -> Option<live::LiveCheckpoint> {
        let id = self.current_meeting_id()?;
        let mut checkpoint = live::LiveCheckpoint::now(&id);
        checkpoint.chunks_processed = self.state.chunks_processed();
        checkpoint.next_segment_id = self.next_segment_id;
        let offset = |source| self.source_offsets.get(&source).copied().unwrap_or(0);
        checkpoint.mic_offset_ms = offset(AudioSource::Microphone);
        checkpoint.loopback_offset_ms = offset(AudioSource::Loopback);
        checkpoint.paused = self.state.is_paused();
        checkpoint.announcement = self.announcement.clone();
        checkpoint.diarizer = self
            .diarizer
            .as_ref()
            .and_then(|d| Some(live::DiarizerState::new(d.name(), d.snapshot()?)));
        let mut own: Vec<u32> = self.own_voice_ids.iter().copied().collect();
        own.sort_unstable();
        checkpoint.own_voice_ids = own;
        checkpoint.audio_part = self.audio_part;
        checkpoint.consumed_mic_samples = self.consumed_mic;
        checkpoint.consumed_loopback_samples = self.consumed_loopback;
        Some(checkpoint)
    }

    fn write_checkpoint(&self) {
        if !self.checkpoints || !(self.state.is_active() || self.state.is_paused()) {
            return;
        }
        let (Some(dir), Some(checkpoint)) = (self.meeting_dir(), self.checkpoint()) else {
            return;
        };
        if let Err(e) = checkpoint.write(&dir) {
            tracing::warn!("Cannot write the meeting checkpoint: {}", e);
        }
    }

    /// Carry on the meeting a crashed daemon was recording, as `plan` found
    /// it: the same meeting, its speakers, its place on the timeline, a gap
    /// marked where audio was lost, and its audio continuing in a new part.
    /// The caller transcribes the plan's spooled audio first.
    pub async fn resume_from(&mut self, plan: &live::ResumePlan) -> Result<MeetingId> {
        if !self.state.is_idle() {
            return Err(MeetingError::AlreadyInProgress.into());
        }
        let id = plan.meeting_id;
        let mut metadata = self
            .storage
            .get_meeting(&id)
            .map_err(|e| MeetingError::Storage(e.to_string()))?
            .ok_or_else(|| MeetingError::Storage(format!("meeting {id} is gone")))?;
        let mut transcript = match self.storage.load_transcript_all(&id) {
            Ok(t) => t,
            Err(storage::StorageError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                Transcript::default()
            }
            Err(e) => return Err(MeetingError::Storage(e.to_string()).into()),
        };
        let checkpoint = &plan.checkpoint;
        let resume_ms = checkpoint.resume_ms();

        // The spooled audio comes first after the restart, so the audio that
        // was lost lies after it.
        let (spool_mic, spool_loopback) = plan.spooled_audio();
        let spooled_ms = spool_mic.len().max(spool_loopback.len()) as u64 * 1000
            / ChunkConfig::default().sample_rate as u64;
        transcript.gaps.push(TranscriptGap {
            at_ms: resume_ms + spooled_ms,
            missing_ms: plan.gap_ms,
        });

        self.source_offsets = HashMap::from([
            (AudioSource::Microphone, checkpoint.mic_offset_ms),
            (AudioSource::Loopback, checkpoint.loopback_offset_ms),
        ]);
        let highest_id = transcript
            .segments
            .iter()
            .map(|s| s.id + 1)
            .max()
            .unwrap_or(0);
        self.next_segment_id = checkpoint.next_segment_id.max(highest_id);
        self.own_voice_ids = checkpoint.own_voice_ids.iter().copied().collect();
        self.consumed_mic = checkpoint.consumed_mic_samples;
        self.consumed_loopback = checkpoint.consumed_loopback_samples;
        self.announcement = checkpoint.announcement.clone();
        self.title_labels = self.labels_for_title(metadata.title.as_deref());
        self.silent_tracks = silent_track::Monitor::new(self.config.vad_threshold);
        self.track_changes.clear();
        self.last_chunk_text.clear();

        if let Some(ref diarizer) = self.diarizer {
            match &checkpoint.diarizer {
                Some(saved) if saved.backend == diarizer.name() => {
                    match diarizer.restore(&saved.bytes()) {
                        Ok(()) => tracing::info!("Restored the meeting's speakers"),
                        Err(e) => tracing::warn!("Speakers start over after the restart: {}", e),
                    }
                }
                Some(saved) => tracing::warn!(
                    "Speakers start over after the restart: they were found by the {} \
                     diarizer, not {}",
                    saved.backend,
                    diarizer.name()
                ),
                None => {}
            }
            diarizer.note_gap(plan.gap_ms);
        }

        self.audio = None;
        if let Some(dir) = metadata
            .storage_path
            .clone()
            .filter(|_| self.config.retain_audio)
        {
            let part = retained_audio::next_part(&dir).max(checkpoint.audio_part + 1);
            let recorded = retained_audio::record_part(
                &dir,
                retained_audio::AudioPart {
                    part,
                    start_ms: resume_ms,
                },
            );
            if let Err(e) = recorded {
                tracing::warn!("Cannot record where audio part {} starts: {}", part, e);
            }
            match retained_audio::AudioRetainer::start_part(
                &dir,
                retained_audio::Encoder::detect(),
                part,
            ) {
                Ok(audio) => {
                    self.audio = Some(audio);
                    self.audio_part = part;
                    metadata.audio_retained = true;
                }
                Err(e) => tracing::error!("Failed to start keeping meeting audio: {}", e),
            }
        }

        let elapsed = (chrono::Utc::now() - metadata.started_at)
            .to_std()
            .unwrap_or_default();
        let started_at = std::time::Instant::now()
            .checked_sub(elapsed)
            .unwrap_or_else(std::time::Instant::now);
        self.state = MeetingState::Active {
            started_at,
            current_chunk: ChunkState::Recording {
                started_at: std::time::Instant::now(),
            },
            chunks_processed: checkpoint.chunks_processed,
        };

        metadata.status = MeetingStatus::Active;
        if let Err(e) = self.storage.update_meeting(&metadata) {
            tracing::warn!("Failed to update the resumed meeting: {}", e);
        }
        let title = metadata.title.clone();
        let started = metadata.started_at;
        let diarization_enabled = self.config.diarization.as_ref().is_some_and(|c| c.enabled);
        let diarization_backend = self.diarization_backend();
        self.reported_backend = diarization_backend.clone();
        self.current_meeting = Some(MeetingData {
            metadata,
            transcript,
            notes: None,
        });
        self.persist_transcript();
        self.write_checkpoint();

        self.emit(MeetingEvent::Started {
            meeting_id: id,
            title,
            started_at: started,
            diarization_enabled,
            diarization_backend,
        });
        tracing::warn!(
            "Meeting {} carried on after a restart; about {} s of audio is missing",
            id,
            plan.gap_ms.div_ceil(1000)
        );
        Ok(id)
    }

    /// Why the configured diarization backend could not be used, if it
    /// could not. Speaker labels then come from the simple backend.
    pub fn diarization_notice(&self) -> Option<&str> {
        self.diarization_notice.as_deref()
    }

    /// The diarization backend, as status and the meeting's record name
    /// it: the configured one, except that voxtype's own engine names what
    /// actually runs (Sortformer under hybrid, say).
    pub fn diarization_backend(&self) -> Option<String> {
        let configured = self.config.diarization.as_ref().map(|c| c.backend.clone());
        if self
            .config
            .diarization
            .as_ref()
            .is_some_and(|c| c.native.remote_diarizer().is_some())
        {
            if let Some(running) = self.diarizer.as_ref().map(|d| d.describe()) {
                return Some(running);
            }
        }
        configured
    }

    /// The diarization backend once it differs from what was last
    /// reported (a crowded meeting handing its labels to ECAPA), recorded
    /// in meeting.json too. Collected once.
    pub fn take_backend_change(&mut self) -> Option<String> {
        self.backend_change.take()
    }

    fn note_backend_change(&mut self) {
        let now = self.diarization_backend();
        if now == self.reported_backend {
            return;
        }
        self.reported_backend = now.clone();
        if let (Some(id), Some(backend)) = (self.current_meeting_id(), now.clone()) {
            let result = self.storage.get_context(&id).and_then(|context| {
                self.storage.set_context(
                    &id,
                    &manifest::MeetingContext {
                        diarization: Some(backend),
                        ..context
                    },
                )
            });
            if let Err(e) = result {
                tracing::warn!("Failed to record the meeting's diarization backend: {}", e);
            }
        }
        self.backend_change = now;
    }

    /// What the diarizer found since the last call for the user to know.
    pub fn take_diarization_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.diarization_notes)
    }

    /// Start a new meeting
    pub async fn start(&mut self, title: Option<String>, url: Option<String>) -> Result<MeetingId> {
        self.start_at(title, url, None).await
    }

    /// Start a new meeting dated `started_at` instead of now, as an
    /// imported recording is.
    pub async fn start_at(
        &mut self,
        title: Option<String>,
        url: Option<String>,
        started_at: Option<chrono::DateTime<chrono::Utc>>,
    ) -> Result<MeetingId> {
        if !self.state.is_idle() {
            return Err(MeetingError::AlreadyInProgress.into());
        }

        // Create meeting
        let mut meeting = MeetingData::new(title);
        meeting.metadata.model = Some(self.engine_name.clone());
        meeting.metadata.url = url;
        if let Some(started_at) = started_at {
            meeting.metadata.started_at = started_at;
        }

        // Create storage directory
        let storage_path = self
            .storage
            .create_meeting(&meeting.metadata)
            .map_err(|e| MeetingError::Storage(e.to_string()))?;
        meeting.metadata.storage_path = Some(storage_path.clone());

        let meeting_id = meeting.metadata.id;
        let title = meeting.metadata.title.clone();
        let started_at = meeting.metadata.started_at;
        self.title_labels = self.labels_for_title(title.as_deref());
        let diarization_enabled = self.config.diarization.as_ref().is_some_and(|c| c.enabled);
        let diarization_backend = self.diarization_backend();
        self.reported_backend = diarization_backend.clone();

        let context = manifest::MeetingContext {
            engine: Some(self.engine_name.clone()),
            model: self.model_name.clone(),
            diarization: diarization_backend.clone().filter(|_| diarization_enabled),
            voxtype_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            echo_cancel: None,
        };
        if let Err(e) = self.storage.set_context(&meeting_id, &context) {
            tracing::warn!("Failed to record the meeting's engine and model: {}", e);
        }

        self.audio = None;
        if self.config.retain_audio {
            match retained_audio::AudioRetainer::start(
                &storage_path,
                retained_audio::Encoder::detect(),
            ) {
                Ok(audio) => {
                    self.audio = Some(audio);
                    meeting.metadata.audio_retained = true;
                    if let Err(e) = self.storage.update_meeting(&meeting.metadata) {
                        tracing::warn!("Failed to mark the meeting's audio as kept: {}", e);
                    }
                }
                Err(e) => tracing::error!("Failed to start keeping meeting audio: {}", e),
            }
        }
        self.current_meeting = Some(meeting);
        self.state = MeetingState::start();
        self.next_segment_id = 0;
        self.own_voice_ids.clear();
        self.silent_tracks = silent_track::Monitor::new(self.config.vad_threshold);
        self.track_changes.clear();
        self.received.clear();
        self.several_people = false;
        self.roster = Default::default();
        self.known_roster = None;
        self.kept_whole.clear();
        self.capture_epoch_ms.get_or_insert_with(epoch_ms_now);
        self.speaker_names = self.config.speaker_names.as_ref().map(|settings| {
            let mut exclude = settings.exclude.clone();
            if let Some(me) = title_labels::Me::resolve(self.config.storage.my_name.as_deref()) {
                exclude.extend(me.names().iter().cloned());
            }
            exclude.sort();
            exclude.dedup();
            let mut live = speaker_names::Live::start(settings.events_path.clone(), exclude);
            if let Some(dir) = self
                .current_meeting
                .as_ref()
                .and_then(|m| m.metadata.storage_path.as_deref())
            {
                live.keep_in(dir);
            }
            live
        });
        self.audio_part = 1;
        self.consumed_mic = 0;
        self.consumed_loopback = 0;
        self.write_checkpoint();

        self.emit(MeetingEvent::Started {
            meeting_id,
            title,
            started_at,
            diarization_enabled,
            diarization_backend,
        });
        tracing::info!("Meeting started: {}", meeting_id);

        Ok(meeting_id)
    }

    /// Pause the current meeting
    pub async fn pause(&mut self) -> Result<()> {
        if !self.state.is_active() {
            return Err(MeetingError::NotActive.into());
        }

        self.state = std::mem::take(&mut self.state).pause();
        if let Some(ref mut meeting) = self.current_meeting {
            meeting.metadata.status = MeetingStatus::Paused;
            if let Err(e) = self.storage.update_meeting(&meeting.metadata) {
                tracing::warn!("Failed to persist paused meeting status: {}", e);
            }
        }
        self.write_checkpoint();
        self.emit(MeetingEvent::Paused);
        tracing::info!("Meeting paused");

        Ok(())
    }

    /// Resume a paused meeting
    pub async fn resume(&mut self) -> Result<()> {
        if !self.state.is_paused() {
            return Err(MeetingError::NotPaused.into());
        }

        self.state = std::mem::take(&mut self.state).resume();
        if let Some(ref mut meeting) = self.current_meeting {
            meeting.metadata.status = MeetingStatus::Active;
            if let Err(e) = self.storage.update_meeting(&meeting.metadata) {
                tracing::warn!("Failed to persist resumed meeting status: {}", e);
            }
        }
        self.write_checkpoint();
        self.emit(MeetingEvent::Resumed);
        tracing::info!("Meeting resumed");

        Ok(())
    }

    /// Stop the current meeting
    pub async fn stop(&mut self) -> Result<MeetingId> {
        if self.state.is_idle() {
            return Err(MeetingError::NotInProgress.into());
        }
        self.end_checkpoints();

        self.state = std::mem::take(&mut self.state).stop();
        self.last_chunk_text.clear();
        self.source_offsets.clear();

        // Close the audio files first, so the manifest written below sees
        // their final sizes.
        if let Some(audio) = self.audio.take() {
            audio.finish();
        }

        // Keep the call's speaker events with the meeting, so naming can
        // run again if the transcript is redone.
        if let (Some(live), Some(meeting)) = (self.speaker_names.take(), &self.current_meeting) {
            if let Some(dir) = &meeting.metadata.storage_path {
                match live.saved() {
                    Some(saved) => {
                        if let Err(e) = saved.write(dir) {
                            tracing::warn!("Failed to keep the meeting's speaker events: {}", e);
                        }
                    }
                    None => speaker_names::live::remove_journal(dir),
                }
            }
        }

        // Finalize meeting
        if let Some(ref mut meeting) = self.current_meeting {
            meeting.complete();
            meeting.metadata.chunk_count = meeting.transcript.total_chunks;
            if let Some(ref dir) = meeting.metadata.storage_path {
                meeting.metadata.audio_retained = !retained_audio::retained_files(dir).is_empty();
            }

            // Save transcript
            self.storage
                .save_transcript(&meeting.metadata.id, &meeting.transcript)
                .map_err(|e| MeetingError::Storage(e.to_string()))?;

            // Update metadata
            self.storage
                .update_meeting(&meeting.metadata)
                .map_err(|e| MeetingError::Storage(e.to_string()))?;
        }

        let meeting_id = self
            .current_meeting
            .as_ref()
            .map(|m| m.metadata.id)
            .unwrap_or_default();

        self.emit(MeetingEvent::Stopped { meeting_id });
        tracing::info!("Meeting stopped: {}", meeting_id);

        // Clean up
        self.state = std::mem::take(&mut self.state).finalize();
        self.current_meeting = None;

        Ok(meeting_id)
    }

    /// What runs once a stopped meeting's folder is final: the manifest
    /// rewrite and `post_meeting_command`. The daemon spawns it after the
    /// auto-summary, off its event loop.
    pub fn post_meeting(&self, meeting_id: MeetingId) -> hook::PostMeeting {
        hook::PostMeeting {
            storage: self.config.storage.clone(),
            meeting_id,
            settings: self.post_meeting.clone(),
        }
    }

    /// The summary to run for a meeting that just stopped, unless
    /// `[meeting.summary] auto = false`. Whether it runs when auto is unset
    /// (consent given or not) is decided by the job itself, off the event
    /// loop, since that means asking `omarchy-default-agent`.
    pub fn auto_summary(&self, meeting_id: MeetingId) -> Option<assistant::summarize::AutoSummary> {
        let settings = self.assistant.clone()?;
        if settings.summary_auto == Some(false) {
            return None;
        }
        Some(assistant::summarize::AutoSummary {
            settings,
            storage: self.config.storage.clone(),
            meeting_id,
        })
    }

    /// Record the echo handling the running meeting uses (`aec`, `gtcrn`
    /// or `off`), for meeting.json and `meeting status --json`.
    pub fn record_echo_cancel(&mut self, path: &str) {
        self.echo_cancelled = path == "webrtc";
        let Some(id) = self.current_meeting_id() else {
            return;
        };
        let result = self.storage.get_context(&id).and_then(|context| {
            self.storage.set_context(
                &id,
                &manifest::MeetingContext {
                    echo_cancel: Some(path.to_string()),
                    ..context
                },
            )
        });
        if let Err(e) = result {
            tracing::warn!("Failed to record the meeting's echo handling: {}", e);
        }
    }

    /// Note when the recording announcement plays, on this meeting's
    /// timeline, so chunks covering it leave it out of the transcript.
    pub fn set_announcement(&mut self, window: announce::Window) {
        self.announcement = Some(window);
        self.write_checkpoint();
    }

    /// When the recording announcement played, once it has.
    pub fn announcement(&self) -> Option<&announce::Window> {
        self.announcement.as_ref()
    }

    /// Get current meeting state
    pub fn state(&self) -> &MeetingState {
        &self.state
    }

    /// Get current meeting ID if one is active
    pub fn current_meeting_id(&self) -> Option<MeetingId> {
        self.current_meeting.as_ref().map(|m| m.metadata.id)
    }

    /// When the meeting's first sample was captured, epoch ms. The daemon
    /// starts capturing before the model loads, so this comes before the
    /// meeting starts; without it the start is used.
    pub fn set_capture_epoch(&mut self, epoch_ms: f64) {
        self.capture_epoch_ms = Some(epoch_ms);
    }

    /// Whether the browser extension's events are reaching this meeting,
    /// for `meeting status`; `None` with no meeting running.
    pub fn speaker_names_status(&self) -> Option<speaker_names::Status> {
        self.current_meeting.as_ref()?;
        Some(
            self.speaker_names
                .as_ref()
                .map(speaker_names::Live::status)
                .unwrap_or_else(speaker_names::Status::off),
        )
    }

    /// Align all per-source timestamp offsets to the furthest-advanced source.
    ///
    /// Call this after dispatching the per-iteration chunks for all sources so
    /// any source that received a short or empty chunk (e.g. loopback monitor
    /// lagging at startup) catches up to wall-clock before the next iteration.
    pub fn sync_source_offsets(&mut self) {
        let max_offset = self.source_offsets.values().copied().max().unwrap_or(0);
        for offset in self.source_offsets.values_mut() {
            *offset = max_offset;
        }
    }

    /// Get mutable access to current meeting data (for dedup, etc.)
    pub fn current_meeting_mut(&mut self) -> Option<&mut MeetingData> {
        self.current_meeting.as_mut()
    }

    /// Process a chunk of audio
    pub async fn process_chunk(
        &mut self,
        samples: Vec<f32>,
    ) -> Result<Option<Vec<TranscriptSegment>>> {
        self.process_chunk_with_source(samples, AudioSource::Microphone)
            .await
    }

    /// Whether `samples` pass this meeting's energy gate (the same check
    /// `process_chunk_with_source` applies). Used to gate a mic chunk on its
    /// raw audio before speech enhancement lowers its level.
    pub fn contains_speech(&self, samples: &[f32]) -> bool {
        VoiceActivityDetector::new(
            self.config.vad_threshold,
            ChunkConfig::default().sample_rate,
        )
        .contains_speech(samples)
    }

    /// Process a chunk of audio with a specific source label
    pub async fn process_chunk_with_source(
        &mut self,
        samples: Vec<f32>,
        source: AudioSource,
    ) -> Result<Option<Vec<TranscriptSegment>>> {
        self.process_chunk_with_source_checked(samples, source, false)
            .await
    }

    /// Process a chunk of audio with a specific source label. With
    /// `speech_checked`, the caller already found speech in the chunk's raw
    /// audio (`contains_speech`) and the energy gate is not applied again to
    /// these (enhanced) samples.
    pub async fn process_chunk_with_source_checked(
        &mut self,
        samples: Vec<f32>,
        source: AudioSource,
        speech_checked: bool,
    ) -> Result<Option<Vec<TranscriptSegment>>> {
        let Some(chunk) = self
            .transcribe_track(samples, source, speech_checked)
            .await?
        else {
            return Ok(None);
        };
        let mut done = [chunk];
        self.name_from_speaker_events(&mut done).await;
        let [(chunk_id, segments)] = done;
        self.persist_transcript();
        self.emit(MeetingEvent::ChunkProcessed {
            chunk_id,
            segments: segments.clone(),
        });
        Ok(Some(segments))
    }

    /// Process one chunk of each track covering the same stretch of time.
    ///
    /// The microphone picks up the remote side through the speakers, so
    /// once both tracks are transcribed, phrases on the microphone track
    /// that the loopback track also holds are stripped as echo. Only then
    /// are the chunks published, so a live consumer never sees the echo as
    /// something you said. A track that fails to transcribe is logged and
    /// the other still processed; the first such error is returned, so the
    /// caller can tell the user that part of the transcript is missing.
    pub async fn process_pair(&mut self, mic: Vec<f32>, loopback: Vec<f32>) -> Option<String> {
        self.process_pair_checked(mic, loopback, false).await
    }

    /// Process one chunk of each track covering the same stretch of time.
    /// With `mic_speech_checked`, the caller already found speech in the mic
    /// chunk's raw audio (`contains_speech`) before enhancement lowered its
    /// level, so the energy gate is not applied again to the mic track.
    pub async fn process_pair_checked(
        &mut self,
        mic: Vec<f32>,
        loopback: Vec<f32>,
        mic_speech_checked: bool,
    ) -> Option<String> {
        // Counted whatever becomes of the pair (paused, failed), so the
        // checkpoint written below says how much of the spool it covers.
        self.consumed_mic += mic.len() as u64;
        self.consumed_loopback += loopback.len() as u64;
        // Kept as recorded, before VAD skips anything, so the files hold
        // the whole meeting on the transcript's timeline. Paused audio is
        // dropped like it is from the transcript.
        if self.state.is_active() {
            if let Some(ref mut audio) = self.audio {
                audio.push(mic.clone(), loopback.clone());
            }
        }

        // Measure both tracks before they are handed off, so the short-echo
        // rules can tell your voice from the remote's echo by level.
        let probe = (!mic.is_empty() && !loopback.is_empty()).then(|| {
            let offset = |s| self.source_offsets.get(&s).copied().unwrap_or(0);
            echo::EchoProbe::new(
                &mic,
                offset(AudioSource::Microphone),
                &loopback,
                offset(AudioSource::Loopback),
                ChunkConfig::default().sample_rate,
                self.config.vad_threshold,
            )
            .under_canceller(self.echo_cancelled)
        });
        // What the speech check is about to see of each track, so a side
        // that has sound but never passes it does not go missing unnoticed.
        let readings = self.state.is_active().then(|| {
            let read = |samples: &[f32], call: Option<&[f32]>| {
                silent_track::read_chunk(
                    samples,
                    call,
                    ChunkConfig::default().sample_rate,
                    self.config.vad_threshold,
                )
            };
            [
                (
                    AudioSource::Microphone,
                    read(&mic, Some(loopback.as_slice()).filter(|l| !l.is_empty())),
                ),
                (AudioSource::Loopback, read(&loopback, None)),
            ]
        });
        let mut done = Vec::new();
        let mut first_error: Option<String> = None;
        for (samples, source, speech_checked) in [
            (mic, AudioSource::Microphone, mic_speech_checked),
            (loopback, AudioSource::Loopback, false),
        ] {
            if samples.is_empty() {
                continue;
            }
            match self.transcribe_track(samples, source, speech_checked).await {
                Ok(Some(chunk)) => done.push(chunk),
                Ok(None) => {}
                Err(e) => {
                    tracing::error!("Error processing {} chunk: {}", source, e);
                    first_error.get_or_insert_with(|| e.to_string());
                }
            }
        }

        // Keep both timelines on wall-clock even if one track came up short
        // or was skipped this round (PR #330).
        self.sync_source_offsets();

        let had_loopback = done
            .iter()
            .flat_map(|(_, segments)| segments)
            .any(|s| s.source == AudioSource::Loopback);
        // Judge this chunk's microphone lines by their audio, once, while
        // it is at hand: your own voice, or nothing but the remote's echo.
        let rules = self.config.echo_rules;
        let mut echo_ids = std::collections::HashSet::new();
        // Lines the audio measured and found no voice of yours in.
        let mut quiet_ids = std::collections::HashSet::new();
        // Loopback lines with no speech on the loopback under them.
        let mut silent_remote_ids = std::collections::HashSet::new();
        if let Some(probe) = &probe {
            for seg in done.iter().flat_map(|(_, segments)| segments) {
                if seg.source == AudioSource::Loopback
                    && !probe.remote_speech(seg.start_ms, seg.end_ms)
                {
                    silent_remote_ids.insert(seg.id);
                }
                if seg.source != AudioSource::Microphone {
                    continue;
                }
                if probe.own_voice(seg.start_ms, seg.end_ms) {
                    self.own_voice_ids.insert(seg.id);
                    continue;
                }
                quiet_ids.insert(seg.id);
                if rules.guard && probe.echo_only(seg.start_ms, seg.end_ms) {
                    echo_ids.insert(seg.id);
                }
            }
        }
        if !rules.guard {
            quiet_ids.clear();
            silent_remote_ids.clear();
        }
        if had_loopback || !echo_ids.is_empty() || !quiet_ids.is_empty() {
            let own = &self.own_voice_ids;
            if let Some(ref mut meeting) = self.current_meeting {
                if !silent_remote_ids.is_empty() {
                    let dropped = meeting
                        .transcript
                        .drop_remote_no_speech_lines(&silent_remote_ids);
                    if !dropped.is_empty() {
                        tracing::info!(
                            "Echo guard: dropped {} no-speech phrase(s) on the loopback with no remote speech under them",
                            dropped.len()
                        );
                    }
                }
                // A no-speech phrase is no one's line: dropped before an
                // echo line could move it to the remote speaker.
                if !quiet_ids.is_empty() {
                    let dropped = meeting.transcript.drop_no_speech_lines(&quiet_ids);
                    if !dropped.is_empty() {
                        tracing::info!(
                            "Echo guard: dropped {} no-speech phrase(s) said over the remote",
                            dropped.len()
                        );
                        for id in dropped {
                            echo_ids.remove(&id);
                        }
                    }
                }
                if !quiet_ids.is_empty() {
                    let dropped = meeting.transcript.drop_opening_echoes(&quiet_ids);
                    if !dropped.is_empty() {
                        tracing::info!(
                            "Echo guard: dropped {} short microphone line(s) that open with the remote's words",
                            dropped.len()
                        );
                        for id in dropped {
                            echo_ids.remove(&id);
                        }
                    }
                }
                if !echo_ids.is_empty() {
                    let settled = meeting.transcript.resolve_echo_lines(&echo_ids);
                    if !settled.dropped.is_empty() || !settled.moved.is_empty() {
                        tracing::info!(
                            "Echo guard: dropped {} microphone line(s) the loopback already has, moved {} to the remote speaker",
                            settled.dropped.len(),
                            settled.moved.len()
                        );
                    }
                }
                if had_loopback {
                    let removed = meeting
                        .transcript
                        .dedup_bleed_through_with(&rules, &|s| own.contains(&s.id));
                    if removed > 0 {
                        tracing::info!("Removed {} bleed-through word(s) via dedup", removed);
                    }
                }
                // Publish what is left of each segment: text the dedup
                // trimmed, and the speaker of a line moved to the remote.
                let kept = &meeting.transcript.segments;
                for (_, segments) in &mut done {
                    segments.retain_mut(|seg| match kept.iter().find(|k| k.id == seg.id) {
                        Some(k) => {
                            seg.text = k.text.clone();
                            seg.speaker_id = k.speaker_id.clone();
                            seg.speaker_label = k.speaker_label.clone();
                            true
                        }
                        None => false,
                    });
                }
            }
        }

        self.name_from_speaker_events(&mut done).await;

        for (source, reading) in readings.into_iter().flatten() {
            let Some(reading) = reading else {
                continue;
            };
            let lines = done
                .iter()
                .flat_map(|(_, segments)| segments)
                .any(|s| s.source == source);
            self.watch_track(source, reading, lines);
        }

        self.persist_transcript();
        self.write_checkpoint();
        for (chunk_id, segments) in done {
            self.emit(MeetingEvent::ChunkProcessed { chunk_id, segments });
        }
        first_error
    }

    /// Note what one chunk of a track showed, and log it when the track
    /// turns out to have sound but no lines, or gets its lines back.
    fn watch_track(
        &mut self,
        source: AudioSource,
        reading: silent_track::ChunkReading,
        lines: bool,
    ) {
        let Some(change) = self.silent_tracks.observe(source, reading, lines) else {
            return;
        };
        match &change {
            silent_track::Change::Raised { track, .. } => tracing::warn!(
                track = ?track.track,
                level = track.level,
                noise = reading.noise,
                vad_threshold = track.threshold,
                suggested_threshold = %track.suggested_threshold(),
                "Meeting track is not being transcribed: {}",
                track.summary()
            ),
            silent_track::Change::Cleared(track) => {
                tracing::info!(?track, "Meeting track is being transcribed again")
            }
        }
        self.track_changes.push(change);
    }

    /// What the watch for tracks with sound and no lines found since the
    /// last call, for the caller to tell the user. Not sent from here: a
    /// chunk is being transcribed.
    pub fn take_track_changes(&mut self) -> Vec<silent_track::Change> {
        std::mem::take(&mut self.track_changes)
    }

    /// The tracks that have sound and no lines right now.
    pub fn silent_tracks(&self) -> Vec<silent_track::SilentTrack> {
        self.silent_tracks.active()
    }

    /// Whether the running meeting's audio is being kept, so `meeting
    /// retranscribe` can make up for lines it missed.
    pub fn keeps_audio(&self) -> bool {
        self.audio.is_some()
    }

    /// Rename a speaker in the segments already transcribed, carry over any
    /// name `meeting label` gave it, and tell the daemon so the HUD's
    /// backlog follows.
    fn rename_speaker(&mut self, from: &str, to: &str) {
        let Some(ref mut meeting) = self.current_meeting else {
            return;
        };
        let renamed = meeting.transcript.rename_speaker(from, to);
        if renamed == 0 {
            return;
        }
        tracing::info!(
            "Renamed speaker {} to {} in {} segment(s)",
            from,
            to,
            renamed
        );
        let meeting_id = meeting.metadata.id;
        let owners = match self.storage.rename_speaker_key(&meeting_id, from, to) {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(
                    "Failed to carry speaker label from {} to {}: {}",
                    from,
                    to,
                    e
                );
                0
            }
        };
        self.emit(MeetingEvent::SpeakerRenamed {
            from: from.to_string(),
            to: to.to_string(),
        });
        if owners > 0 {
            self.emit(MeetingEvent::SummaryUpdated { meeting_id });
        }
    }

    /// Give lines the speaker the diarizer now has for them: lines of the
    /// chunk in hand directly, earlier ones unless moved by hand, which are
    /// published again.
    fn relabel_lines(
        &mut self,
        relabels: Vec<(u32, diarization::SpeakerId)>,
        current: &mut [TranscriptSegment],
    ) {
        let mut updated = Vec::new();
        for (id, speaker) in relabels {
            let name = speaker.display_name();
            if let Some(seg) = current.iter_mut().find(|s| s.id == id) {
                seg.speaker_id = Some(name);
                continue;
            }
            let Some(ref mut meeting) = self.current_meeting else {
                continue;
            };
            let Some(seg) = meeting.transcript.segments.iter_mut().find(|s| s.id == id) else {
                continue;
            };
            if seg.original_speaker.is_some()
                || seg.deleted
                || seg.speaker_id.as_deref() == Some(name.as_str())
            {
                continue;
            }
            seg.speaker_id = Some(name);
            updated.push(seg.clone());
        }
        if updated.is_empty() {
            return;
        }
        let labels = self
            .current_meeting
            .as_ref()
            .and_then(|m| self.storage.get_speaker_labels(&m.metadata.id).ok())
            .unwrap_or_default();
        self.persist_transcript();
        tracing::info!("Diarization relabelled {} earlier line(s)", updated.len());
        for mut segment in updated {
            segment.speaker_label = labels.get(&segment.speaker_key()).cloned();
            self.emit(MeetingEvent::SegmentUpdated { segment });
        }
    }

    /// Re-read what the user changed line by line (`meeting reassign`,
    /// `annotate`, `edit`, `delete-line`), apply it to the running meeting,
    /// save, and publish each line that changed: `SegmentDeleted` for a line
    /// just deleted, `SegmentUpdated` for any other change, a restored line
    /// included. Returns how many lines changed.
    pub async fn apply_segment_edits(&mut self) -> usize {
        self.apply_segment_edits_except(&std::collections::HashSet::new())
    }

    /// [`Self::apply_segment_edits`], publishing nothing for the lines in
    /// `unpublished`: lines of the chunk in hand, which go out whole once it
    /// is done.
    fn apply_segment_edits_except(
        &mut self,
        unpublished: &std::collections::HashSet<u32>,
    ) -> usize {
        let Some(ref mut meeting) = self.current_meeting else {
            return 0;
        };
        let id = meeting.metadata.id;
        let read = || -> std::result::Result<_, StorageError> {
            Ok((
                self.storage.get_speaker_overrides(&id)?,
                self.storage.get_speaker_labels(&id)?,
                self.storage.get_annotations(&id)?,
                self.storage.get_text_edits(&id)?,
                self.storage.get_deletions(&id)?,
            ))
        };
        let (overrides, labels, annotations, edits, deletions) = match read() {
            Ok(all) => all,
            Err(e) => {
                tracing::warn!("Failed to read transcript edits: {}", e);
                return 0;
            }
        };

        let before = meeting.transcript.segments.clone();
        meeting.transcript.apply_speaker_overrides(&overrides);
        // Names given with `meeting label` since a line was sent: without
        // this, lines from before the name keep the bare ID in the saved
        // transcript and in the hello backlog a reopened view starts from.
        // A name taken back (an automatic one the evidence stopped
        // supporting) goes from the lines too.
        for segment in &mut meeting.transcript.segments {
            segment.speaker_label = None;
        }
        meeting.transcript.apply_speaker_labels(&labels);
        meeting.transcript.apply_annotations(&annotations);
        meeting.transcript.apply_text_edits(&edits);
        meeting.transcript.apply_deletions(&deletions);

        let mut events = Vec::new();
        let mut changed_lines = 0;
        for (now, was) in meeting.transcript.segments.iter().zip(&before) {
            if unpublished.contains(&now.id) {
                changed_lines += (now.speaker_label != was.speaker_label
                    || now.speaker_id != was.speaker_id) as usize;
                continue;
            }
            if now.deleted {
                if !was.deleted {
                    events.push(MeetingEvent::SegmentDeleted { segment_id: now.id });
                }
                continue;
            }
            let changed = was.deleted
                || now.speaker_label != was.speaker_label
                || now.speaker_id != was.speaker_id
                || now.original_speaker != was.original_speaker
                || now.annotation != was.annotation
                || now.text != was.text;
            if changed {
                // Names the line now carries are applied to this copy alone.
                let mut segment = now.clone();
                segment.speaker_label = labels.get(&segment.speaker_key()).cloned();
                events.push(MeetingEvent::SegmentUpdated { segment });
            }
        }

        if events.is_empty() {
            if changed_lines > 0 {
                self.persist_transcript();
            }
            return 0;
        }
        self.persist_transcript();
        let count = events.len();
        for event in events {
            self.emit(event);
        }
        tracing::info!("{} transcript line(s) changed", count);
        count
    }

    /// Name the remote lines of the chunk in hand from the browser
    /// extension's events, and bring every speaker's name up to date with
    /// what the events show so far (see [`speaker_names::apply`]). Lines
    /// already published that change are published again; the chunk's own
    /// lines go out with their names. Does nothing until the extension has
    /// sent something.
    async fn name_from_speaker_events(&mut self, done: &mut [(u32, Vec<TranscriptSegment>)]) {
        let (Some(live), Some(meeting)) = (self.speaker_names.as_mut(), &self.current_meeting)
        else {
            return;
        };
        let new_ids: std::collections::HashSet<u32> = done
            .iter()
            .flat_map(|(_, segments)| segments)
            .map(|s| s.id)
            .collect();
        let mut lines: Vec<speaker_names::mapping::Line> = meeting
            .transcript
            .segments
            .iter()
            .map(speaker_names::line_of)
            .collect();
        let mut decisions = live.decide(&lines, &new_ids);
        if !live.heard() {
            return;
        }
        if decisions.several_people && !self.several_people {
            tracing::info!("Speaker names: the call has more than one other person");
        }
        self.several_people |= decisions.several_people;
        let id = meeting.metadata.id;
        if decisions.roster != self.roster {
            self.note_roster(&decisions.roster);
            self.roster = decisions.roster.clone();
            // Lines kept on the one remote voice after a third person joined
            // go back to the diarizer's speakers, and every key is judged
            // again without them.
            if self.split_after_the_pair(done, &new_ids) {
                let (Some(live), Some(meeting)) =
                    (self.speaker_names.as_mut(), &self.current_meeting)
                else {
                    return;
                };
                lines = meeting
                    .transcript
                    .segments
                    .iter()
                    .map(speaker_names::line_of)
                    .collect();
                decisions = live.decide(&lines, &Default::default());
            }
        }
        match speaker_names::apply::apply(&self.storage, &id, &lines, &decisions) {
            Ok(applied) if applied.any() => tracing::info!(
                "Speaker names from the call: {} name(s) and {} line move(s) updated (lag {} ms)",
                applied.labels,
                applied.moves,
                decisions.lag_ms
            ),
            Ok(_) => return,
            Err(e) => {
                tracing::warn!("Failed to name speakers from the call: {}", e);
                return;
            }
        }
        self.apply_segment_edits_except(&new_ids);
        let Some(ref meeting) = self.current_meeting else {
            return;
        };
        for seg in done.iter_mut().flat_map(|(_, segments)| segments) {
            if let Some(now) = meeting.transcript.segments.iter().find(|s| s.id == seg.id) {
                seg.speaker_id = now.speaker_id.clone();
                seg.speaker_label = now.speaker_label.clone();
                seg.original_speaker = now.original_speaker.clone();
            }
        }
    }

    /// Log what the participant list now says, and when it names someone
    /// other than the title's other person, that it wins.
    fn note_roster(&self, roster: &speaker_names::roster::Roster) {
        use speaker_names::roster::Roster;
        match roster {
            Roster::Pair { other, until_ms } => {
                tracing::info!(
                    "Speaker names: the participant list shows a 1:1 with {:?}{}; \
                     every remote voice is named after them",
                    other,
                    until_ms
                        .map(|t| format!(" until a third person joined at {} s", t / 1000))
                        .unwrap_or_default()
                );
                if let Some(title) = self
                    .title_labels
                    .as_ref()
                    .filter(|t| !same_person(&t.other, other))
                {
                    tracing::info!(
                        "Speaker names: the title names {:?} but the participant list shows \
                         {:?}; naming from the participant list",
                        title.other,
                        other
                    );
                }
            }
            Roster::Crowd => {
                tracing::info!(
                    "Speaker names: the participant list shows more than one other person"
                )
            }
            Roster::Unknown => {}
        }
    }

    /// Who the one remote voice is, and up to when (meeting ms): a call the
    /// participant list shows as a 1:1, until anyone else joined, or, when
    /// the list says nothing, a 1:1 title on a call where nobody else was
    /// seen talking. `None` when the call is not known to be a 1:1.
    fn one_remote_voice(&self) -> Option<(String, i64)> {
        use speaker_names::roster::Roster;
        let roster = self
            .known_roster
            .as_ref()
            .filter(|r| **r != Roster::Unknown)
            .unwrap_or(&self.roster);
        match roster {
            Roster::Pair { other, until_ms } => Some((other.clone(), until_ms.unwrap_or(i64::MAX))),
            Roster::Crowd => None,
            Roster::Unknown => self
                .title_labels
                .as_ref()
                .filter(|_| !self.several_people)
                .map(|t| (t.other.clone(), i64::MAX)),
        }
    }

    /// What the call's kept events say about its participant list, for a
    /// re-run (`meeting retranscribe`) to split the remote side as the
    /// first run would have.
    pub fn assume_roster(&mut self, roster: speaker_names::roster::Roster) {
        self.known_roster = Some(roster);
    }

    /// In a call known to be a 1:1, the loopback is one person, so the
    /// diarizer's split of it is noise: `segments`, this chunk's lines, go
    /// to the remote speaker with the most speech so far, and any other
    /// remote speaker heard only while the call was the pair is merged into
    /// it, with its name carried over. A speaker whose name differs from
    /// that speaker's (the user told them apart) is left alone, and so is
    /// anything after a third person joined. The microphone is untouched.
    fn keep_one_remote_voice(&mut self, segments: &mut [TranscriptSegment]) {
        use speaker_names::roster;
        let Some((other, until)) = self.one_remote_voice() else {
            return;
        };
        let Some(ref meeting) = self.current_meeting else {
            return;
        };
        let id = meeting.metadata.id;
        let before: Vec<speaker_names::mapping::Line> = meeting
            .transcript
            .segments
            .iter()
            .filter(|s| !s.deleted)
            .map(speaker_names::line_of)
            .collect();
        // A remote voice the user named someone else: the call is not the
        // 1:1 it looks like, and the user's word wins.
        let hand = self
            .storage
            .get_speaker_labels_sourced(&id)
            .unwrap_or_default();
        let remote_keys: std::collections::HashSet<&str> = before
            .iter()
            .filter(|l| !l.mic)
            .map(|l| l.key.as_str())
            .collect();
        if hand.iter().any(|(key, (label, source))| {
            *source == NameSource::Hand
                && remote_keys.contains(key.as_str())
                && !same_person(label, &other)
        }) {
            return;
        }
        let remote = |s: &TranscriptSegment| {
            s.source == AudioSource::Loopback && (s.start_ms as i64) < until
        };
        let Some(voice) = roster::speech(&before)
            .into_iter()
            .filter(|(_, s)| s.remote())
            .max_by(|a, b| {
                a.1.loopback_ms
                    .cmp(&b.1.loopback_ms)
                    .then_with(|| b.0.cmp(&a.0))
            })
            .map(|(k, _)| k)
            .or_else(|| {
                segments
                    .iter()
                    .filter(|s| remote(s))
                    .map(TranscriptSegment::speaker_key)
                    .find(|k| k != data::MY_SPEAKER_KEY)
            })
        else {
            return;
        };
        for seg in segments.iter_mut().filter(|s| remote(s)) {
            if seg.speaker_key() != voice {
                self.kept_whole.insert(seg.id, seg.speaker_key());
                seg.speaker_id = Some(voice.clone());
            }
        }

        let now: Vec<speaker_names::mapping::Line> = segments
            .iter()
            .map(speaker_names::line_of)
            .chain(before)
            .collect();
        let labels = self.storage.get_speaker_labels(&id).unwrap_or_default();
        let same_name = |a: &str, b: &str| match (labels.get(a), labels.get(b)) {
            (Some(x), Some(y)) => x.eq_ignore_ascii_case(y),
            _ => true,
        };
        let merge: Vec<String> = roster::speech(&now)
            .into_iter()
            .filter(|(k, s)| {
                *k != voice && s.remote() && s.last_start_ms < until && same_name(k, &voice)
            })
            .map(|(k, _)| k)
            .collect();
        for key in merge {
            tracing::info!(
                "The call is a 1:1, so {} is the same remote voice as {}",
                key,
                voice
            );
            self.rename_speaker(&key, &voice);
        }
    }

    /// Give the lines [`Self::keep_one_remote_voice`] moved back to the
    /// diarizer's speakers when they come after the 1:1 ended (or the call
    /// turned out never to be one). `done` is the chunk in hand, whose lines
    /// (`unpublished`) go out later; earlier lines are published again.
    /// Returns whether any line moved.
    fn split_after_the_pair(
        &mut self,
        done: &mut [(u32, Vec<TranscriptSegment>)],
        unpublished: &std::collections::HashSet<u32>,
    ) -> bool {
        let until = self.one_remote_voice().map_or(i64::MIN, |(_, until)| until);
        let Some(ref mut meeting) = self.current_meeting else {
            return false;
        };
        let mut events = Vec::new();
        let mut restored = 0;
        for seg in &mut meeting.transcript.segments {
            if (seg.start_ms as i64) < until {
                continue;
            }
            let Some(key) = self.kept_whole.remove(&seg.id) else {
                continue;
            };
            restored += 1;
            match seg.original_speaker {
                // Moved by hand: only the speaker it came from changes.
                Some(ref mut original) => *original = key,
                None => {
                    seg.speaker_id = Some(key);
                    seg.speaker_label = None;
                }
            }
            if let Some(copy) = done
                .iter_mut()
                .flat_map(|(_, segments)| segments)
                .find(|c| c.id == seg.id)
            {
                copy.speaker_id = seg.speaker_id.clone();
                copy.speaker_label = seg.speaker_label.clone();
                copy.original_speaker = seg.original_speaker.clone();
            }
            if !unpublished.contains(&seg.id) {
                events.push(MeetingEvent::SegmentUpdated {
                    segment: seg.clone(),
                });
            }
        }
        if restored > 0 {
            tracing::info!(
                "Speaker names: the call is no longer a 1:1; {} remote line(s) go back to the diarizer's speakers",
                restored
            );
        }
        for event in events {
            self.emit(event);
        }
        restored > 0
    }

    /// Name the speakers the title names (see [`title_labels`]) among
    /// the meeting so far and `new` segments, leaving any speaker that has a
    /// name alone. A speaker heard before but only named now has its earlier
    /// lines updated on the live feed.
    /// The speaker names `title` gives, logged when it gives any.
    fn labels_for_title(&self, title: Option<&str>) -> Option<title_labels::TitleLabels> {
        let labels = title_labels::labels_for(title?, self.me.as_ref()?)?;
        tracing::info!(
            "Naming speakers from the title: You as {:?}, every remote voice as {:?}",
            labels.you,
            labels.other
        );
        Some(labels)
    }

    /// Give the running meeting a new title (and its call link, when it has
    /// none): stored at once, and the speakers the new title names are
    /// labelled from now on and on the lines already there, unless they
    /// have a name. The folder keeps its name. Returns false when no
    /// meeting is running.
    pub async fn retitle(&mut self, title: &str, url: Option<&str>) -> bool {
        let Some(ref mut meeting) = self.current_meeting else {
            return false;
        };
        meeting.metadata.title = Some(title.to_string());
        if meeting.metadata.url.is_none() {
            meeting.metadata.url = url.map(str::to_string);
        }
        if let Err(e) = self.storage.update_meeting(&meeting.metadata) {
            tracing::warn!("Failed to store the meeting's new title: {}", e);
        }
        tracing::info!("Meeting {} retitled {:?}", meeting.metadata.id, title);
        self.title_labels = self.labels_for_title(Some(title));
        // Rewrites transcript.md under the new title, and names the
        // speakers already heard.
        self.label_from_title(&[]).await;
        self.persist_transcript();
        true
    }

    async fn label_from_title(&mut self, new: &[TranscriptSegment]) {
        let (Some(labels), Some(meeting)) = (&self.title_labels, &self.current_meeting) else {
            return;
        };
        let id = meeting.metadata.id;
        let several = self.several_people;
        let pairs: Vec<(String, String)> =
            title_labels::assignments(labels, meeting.transcript.segments.iter().chain(new))
                .into_iter()
                // The call has more people than the title names.
                .filter(|(key, _)| !several || key == data::MY_SPEAKER_KEY)
                .collect();
        let mut earlier = false;
        for (key, label) in pairs {
            match self
                .storage
                .label_speaker_if_unlabeled(&id, &key, &label, NameSource::Title)
            {
                Ok(true) => {
                    tracing::info!("Named {} as {} from the meeting title", key, label);
                    earlier |= meeting
                        .transcript
                        .segments
                        .iter()
                        .any(|s| s.speaker_key() == key);
                }
                Ok(false) => {}
                Err(e) => tracing::warn!("Failed to name {} from the title: {}", key, e),
            }
        }
        if earlier {
            self.apply_segment_edits().await;
        }
    }

    /// Persist after every chunk, not just on stop(): a crash mid-meeting
    /// would otherwise lose the whole transcript, and `meeting show --json`
    /// would report nothing while a meeting is in progress. One small JSON
    /// write per chunk is negligible next to the transcription.
    fn persist_transcript(&mut self) {
        let reached = self.source_offsets.values().copied().max().unwrap_or(0);
        if let Some(ref mut meeting) = self.current_meeting {
            meeting.transcript.audio_ms = meeting.transcript.audio_ms.max(reached);
            if let Err(e) = self
                .storage
                .save_transcript(&meeting.metadata.id, &meeting.transcript)
            {
                tracing::warn!("Failed to persist transcript incrementally: {}", e);
            }
        }
    }

    /// Another handle on this meeting's event channel.
    pub fn event_sender(&self) -> MeetingEventSender {
        self.event_tx.clone()
    }

    /// Publish an event without ever waiting for it to be read: see
    /// [`event_channel`] for why waiting here stops the daemon. With nobody
    /// listening (an import, a retranscribe) the event is dropped.
    fn emit(&self, event: MeetingEvent) {
        let _ = self.event_tx.send(event);
    }

    /// Transcribe, post-process, diarize and label one chunk of one track
    /// and add it to the transcript. Returns the chunk ID and its segments,
    /// or `None` when no meeting is recording.
    async fn transcribe_track(
        &mut self,
        samples: Vec<f32>,
        source: AudioSource,
        speech_checked: bool,
    ) -> Result<Option<(u32, Vec<TranscriptSegment>)>> {
        // When this chunk was captured: its samples follow the ones before
        // it, paused ones included, from the first sample captured.
        let received = self.received.entry(source).or_insert(0);
        let captured_from = self.capture_epoch_ms.map(|epoch| {
            epoch + *received as f64 * 1000.0 / ChunkConfig::default().sample_rate as f64
        });
        *received += samples.len() as u64;

        if !self.state.is_active() {
            return Ok(None);
        }

        let Some(ref transcriber) = self.transcriber else {
            return Err(MeetingError::TranscriberNotInitialized.into());
        };

        let chunk_id = self.state.chunks_processed();
        let chunk_config = ChunkConfig {
            chunk_duration_secs: self.config.chunk_duration_secs,
            vad_threshold: self.config.vad_threshold,
            ..Default::default()
        };

        // Start offset is tracked per source: each source has its own wall-clock
        // timeline. Deriving this from transcript.duration_ms() would conflate
        // mic and loopback, pushing every new chunk past the other source's end
        // and roughly doubling apparent meeting length on dual-track captures.
        let start_offset_ms = *self.source_offsets.entry(source).or_insert(0);

        // Advance the per-source offset up front, based on the input sample
        // count, so the offset tracks wall-clock even when transcription errors
        // or VAD skips this chunk (the caller has already drained these samples
        // from its buffer, so the time has elapsed regardless).
        let audio_duration_ms =
            (samples.len() as f64 / chunk_config.sample_rate as f64 * 1000.0) as u64;
        if let Some(offset) = self.source_offsets.get_mut(&source) {
            *offset += audio_duration_ms;
        }
        // The browser's events are read against the loopback's timeline,
        // which the remote lines are on.
        if let (Some(live), Some(from), AudioSource::Loopback) =
            (self.speaker_names.as_mut(), captured_from, source)
        {
            live.anchor(from, start_offset_ms as i64);
            live.anchor(
                from + audio_duration_ms as f64,
                (start_offset_ms + audio_duration_ms) as i64,
            );
        }

        let mut processor = ChunkProcessor::new(chunk_config, transcriber.clone())
            .with_first_segment_id(self.next_segment_id);
        let mut buffer = processor.new_buffer(chunk_id, source, start_offset_ms);
        buffer.add_samples(&samples);
        if speech_checked {
            buffer.mark_speech_checked();
        }

        let mut result = processor
            .process_chunk(buffer)
            .map_err(crate::error::VoxtypeError::Transcribe)?;
        self.next_segment_id = processor.next_segment_id();

        // Post-process segment text if configured
        if let Some(ref post_processor) = self.post_processor {
            let context = self.last_chunk_text.get(&source).cloned();
            for segment in &mut result.segments {
                if !segment.text.is_empty() {
                    let processed = post_processor
                        .process_with_context(&segment.text, context.as_deref())
                        .await;
                    if processed != segment.text {
                        segment.text = processed;
                        segment.words.clear();
                    }
                }
            }
            // Update context for next chunk (per source), using the last non-empty
            // segment to avoid losing useful context when a chunk ends with silence
            if let Some(last_seg) = result.segments.iter().rfind(|s| !s.text.is_empty()) {
                self.last_chunk_text.insert(source, last_seg.text.clone());
            }
        }

        // A decoder stuck repeating a phrase, which no one says three
        // times running: keep one instance.
        for segment in &mut result.segments {
            if let Some(collapsed) = repeat::collapse(&segment.text) {
                // What was said stays out of the default log level.
                tracing::info!(
                    "Collapsed a repeated phrase in a {} line ({} words down to {})",
                    source,
                    segment.text.split_whitespace().count(),
                    collapsed.split_whitespace().count()
                );
                tracing::debug!("Collapsed line: {:?}", collapsed);
                segment.text = collapsed;
                segment.words.clear();
            }
        }

        // The recording announcement comes back on the loopback and maybe
        // the mic; it is not something anyone on the call said.
        if let Some(ref window) = self.announcement {
            let changed = window.scrub(&mut result.segments);
            if changed > 0 {
                tracing::info!(
                    "Kept the recording announcement out of {} {} line(s)",
                    changed,
                    source
                );
            }
        }

        // Run diarization on the transcribed segments, allowing frame-level
        // diarizers to split lines at internal speaker changes when word
        // timings are available (#1300).
        if let Some(ref diarizer) = self.diarizer {
            if !result.segments.is_empty() {
                let diarized = diarizer.diarize_segments(
                    &samples,
                    source,
                    start_offset_ms,
                    &mut result.segments,
                    &mut self.next_segment_id,
                );
                for (seg, diar) in result.segments.iter_mut().zip(diarized.iter()) {
                    seg.speaker_id = Some(diar.speaker.display_name());
                    seg.confidence = Some(diar.confidence);
                }
            }
            let renames = diarizer.take_speaker_renames();
            let merges = diarizer.merge_similar_speakers();
            let relabels = diarizer.take_line_relabels();
            let note = diarizer.take_notice();
            for (from, to) in renames {
                self.rename_speaker(&from, &to);
            }
            // Speakers found to be one voice become one, labels included.
            for (from, to) in merges {
                let (from, to) = (from.display_name(), to.display_name());
                // This chunk's own segments are not in the transcript yet.
                for seg in &mut result.segments {
                    if seg.speaker_id.as_deref() == Some(from.as_str()) {
                        seg.speaker_id = Some(to.clone());
                    }
                }
                self.rename_speaker(&from, &to);
            }
            if let Some(note) = note {
                tracing::warn!("{}", note);
                self.diarization_notes.push(note);
            }
            if !relabels.is_empty() {
                self.relabel_lines(relabels, &mut result.segments);
            }
            self.note_backend_change();
            self.keep_one_remote_voice(&mut result.segments);
        }

        self.label_from_title(&result.segments).await;

        // Names given with `meeting label` mid-meeting, so the live feed
        // shows them too. A failed lookup only costs the names.
        if let Some(ref meeting) = self.current_meeting {
            if let Ok(labels) = self.storage.get_speaker_labels(&meeting.metadata.id) {
                for segment in &mut result.segments {
                    if let Some(label) = labels.get(&segment.speaker_key()) {
                        segment.speaker_label = Some(label.clone());
                    }
                }
            }
        }

        // Add segments to transcript
        if let Some(ref mut meeting) = self.current_meeting {
            for segment in &result.segments {
                meeting.transcript.add_segment(segment.clone());
            }
            meeting.transcript.total_chunks = chunk_id + 1;
        }

        // Advance state
        self.state = std::mem::take(&mut self.state).next_chunk();

        Ok(Some((chunk_id, result.segments)))
    }

    /// Get storage access
    pub fn storage(&self) -> &MeetingStorage {
        &self.storage
    }
}

/// List meetings from storage
pub fn list_meetings(
    config: &MeetingConfig,
    limit: Option<u32>,
) -> std::result::Result<Vec<MeetingMetadata>, StorageError> {
    let storage = MeetingStorage::open(config.storage.clone())?;
    storage.list_meetings(limit)
}

/// List meetings with each one's summary flag and speaker count, from the
/// index (see [`MeetingStorage::list_meeting_entries`])
pub fn list_meeting_entries(
    config: &MeetingConfig,
    limit: Option<u32>,
) -> std::result::Result<Vec<storage::MeetingListEntry>, StorageError> {
    let storage = MeetingStorage::open(config.storage.clone())?;
    storage.list_meeting_entries(limit)
}

/// Get a meeting by ID (or "latest")
pub fn get_meeting(
    config: &MeetingConfig,
    id_str: &str,
) -> std::result::Result<MeetingData, StorageError> {
    let storage = MeetingStorage::open(config.storage.clone())?;
    let id = storage.resolve_meeting_id(id_str)?;
    storage.load_meeting_data(&id)
}

/// Export a meeting
pub fn export_meeting_by_id(
    config: &MeetingConfig,
    id_str: &str,
    format: ExportFormat,
    options: &ExportOptions,
) -> std::result::Result<String, StorageError> {
    let meeting = get_meeting(config, id_str)?;
    export_meeting(&meeting, format, options)
        .map_err(|e| StorageError::Io(std::io::Error::other(e.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::TranscribeError;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Numbers each utterance it is given: "u0", "u1", ...
    struct CountingTranscriber(AtomicU32);

    impl Transcriber for CountingTranscriber {
        fn short_clips_are_cheap(&self) -> bool {
            true
        }

        fn transcribe(&self, samples: &[f32]) -> std::result::Result<String, TranscribeError> {
            if samples.iter().all(|s| s.abs() < 0.05) {
                return Ok(String::new());
            }
            Ok(format!("u{}", self.0.fetch_add(1, Ordering::SeqCst)))
        }
    }

    /// `secs` of audio with a 440 Hz tone over each (start, end) span.
    fn track(secs: f32, spans: &[(f32, f32)]) -> Vec<f32> {
        let mut samples = vec![0.0; (secs * 16000.0) as usize];
        for &(start, end) in spans {
            let span = (start * 16000.0) as usize..(end * 16000.0) as usize;
            for (i, s) in samples[span.clone()].iter_mut().enumerate() {
                let t = (span.start + i) as f32 / 16000.0;
                *s = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
            }
        }
        samples
    }

    struct Harness {
        daemon: MeetingDaemon,
        config: MeetingConfig,
        events: MeetingEventReceiver,
        _dir: tempfile::TempDir,
    }

    async fn harness() -> Harness {
        harness_with(|_| {}).await
    }

    async fn harness_with(tweak: impl FnOnce(&mut MeetingConfig)) -> Harness {
        let dir = tempfile::TempDir::new().unwrap();
        let mut config = MeetingConfig {
            enabled: true,
            chunk_duration_secs: 30,
            storage: StorageConfig {
                storage_path: dir.path().to_path_buf(),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            ..Default::default()
        };
        tweak(&mut config);
        let (tx, events) = event_channel();
        let mut daemon = MeetingDaemon::for_test(
            config.clone(),
            Arc::new(CountingTranscriber(AtomicU32::new(0))),
            Some(Box::new(diarization::simple::SimpleDiarizer::new())),
            tx,
        );
        daemon.start(Some("Test".to_string()), None).await.unwrap();
        Harness {
            daemon,
            config,
            events,
            _dir: dir,
        }
    }

    impl Harness {
        /// One chunk of each track, the way the daemon feeds them.
        async fn pair(&mut self, mic: &[(f32, f32)], loopback: &[(f32, f32)]) {
            self.daemon
                .process_pair(track(30.0, mic), track(30.0, loopback))
                .await;
        }

        fn saved(&self) -> MeetingData {
            get_meeting(&self.config, "latest").unwrap()
        }

        fn folder(&self) -> std::path::PathBuf {
            self.saved().metadata.storage_path.unwrap()
        }

        fn manifest(&self) -> manifest::Manifest {
            manifest::Manifest::read(&self.folder()).unwrap()
        }
    }

    /// Seconds of audio in a retained track, decoded the way a player would.
    fn audio_secs(path: &std::path::Path) -> f32 {
        try_audio_secs(path).unwrap_or_else(|| panic!("{} does not decode", path.display()))
    }

    fn try_audio_secs(path: &std::path::Path) -> Option<f32> {
        if path.extension().is_some_and(|e| e == "wav") {
            let reader = hound::WavReader::open(path).ok()?;
            return Some(reader.duration() as f32 / 16000.0);
        }
        let retained_audio::Encoder::Ffmpeg(ffmpeg) = retained_audio::Encoder::detect() else {
            panic!("an Opus file without ffmpeg");
        };
        let out = std::process::Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(path)
            .args(["-f", "s16le", "-ac", "1", "-ar", "16000", "pipe:1"])
            .output()
            .ok()?;
        out.status
            .success()
            .then_some(out.stdout.len() as f32 / 2.0 / 16000.0)
    }

    fn file_names(m: &manifest::Manifest) -> Vec<&str> {
        m.files.iter().map(|f| f.name.as_str()).collect()
    }

    #[tokio::test]
    async fn retain_audio_off_writes_no_audio() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.daemon.stop().await.unwrap();
        assert!(retained_audio::retained_files(&h.folder()).is_empty());
        assert!(!h.saved().metadata.audio_retained);
        let m = h.manifest();
        assert!(!m.audio_retained);
        assert_eq!(file_names(&m), ["transcript.json", "transcript.md"]);
    }

    #[tokio::test]
    async fn retain_audio_keeps_both_tracks_and_a_mix() {
        let mut h = harness_with(|c| c.retain_audio = true).await;
        let ext = retained_audio::Encoder::detect().format().extension();
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        // Paused audio is dropped, as it is from the transcript.
        h.daemon.pause().await.unwrap();
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.daemon.resume().await.unwrap();
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.daemon.stop().await.unwrap();

        let dir = h.folder();
        for stem in ["mic", "loopback", "mixed"] {
            let secs = audio_secs(&dir.join(format!("{stem}.{ext}")));
            assert!((secs - 60.0).abs() < 0.1, "{stem}: {secs}s");
        }
        assert!(h.saved().metadata.audio_retained);
        let m = h.manifest();
        assert!(m.audio_retained);
        let audio: Vec<(&str, &str)> = m
            .files
            .iter()
            .filter(|f| f.kind.starts_with("audio_"))
            .map(|f| (f.name.as_str(), f.kind.as_str()))
            .collect();
        assert_eq!(
            audio,
            [
                (format!("mic.{ext}").as_str(), "audio_mic"),
                (format!("loopback.{ext}").as_str(), "audio_loopback"),
                (format!("mixed.{ext}").as_str(), "audio_mixed"),
            ]
        );
        for f in &m.files {
            assert_eq!(f.bytes, std::fs::metadata(dir.join(&f.name)).unwrap().len());
        }
    }

    #[tokio::test]
    async fn manifest_describes_the_meeting() {
        let mut h = harness().await;
        let m = h.manifest();
        assert_eq!(m.status, "active", "written when the meeting starts");
        assert!(m.ended_at.is_none());

        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let id = h.daemon.current_meeting_id().unwrap();
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        cli.set_speaker_label(&id, "You", "Pete").unwrap();
        h.daemon.stop().await.unwrap();

        let m = h.manifest();
        assert_eq!(m.manifest_version, 1);
        assert_eq!(m.id, id.to_string());
        assert_eq!(m.title.as_deref(), Some("Test"));
        assert_eq!(m.url, None);
        assert_eq!(m.status, "completed");
        assert!(m.ended_at.is_some() && m.duration_secs.is_some());
        assert_eq!(m.engine.as_deref(), Some("test"));
        assert_eq!(m.model.as_deref(), Some("test-model"));
        assert_eq!(m.diarization, None, "the harness config has none");
        let speakers: Vec<(&str, &str)> = m
            .speakers
            .iter()
            .map(|s| (s.id.as_str(), s.name.as_str()))
            .collect();
        assert_eq!(speakers, [("Remote", "Remote"), ("You", "Pete")]);
        assert_eq!(m.voxtype_version, env!("CARGO_PKG_VERSION"));

        // transcript.md sits beside it and carries the same names.
        let md = std::fs::read_to_string(h.folder().join("transcript.md")).unwrap();
        assert!(md.contains("Pete"), "{md}");

        // Human-readable: pretty JSON, keys in a fixed order.
        let raw = std::fs::read_to_string(h.folder().join("meeting.json")).unwrap();
        assert!(raw.starts_with("{\n  \"manifest_version\": 1,\n  \"id\""));
        assert!(raw.ends_with("}\n"));
    }

    /// Engine and model come from the meeting's own transcription config,
    /// with `meeting start --model` applied, and the URL from `--url`.
    #[tokio::test]
    async fn manifest_names_what_the_meeting_was_started_with() {
        let dir = tempfile::TempDir::new().unwrap();
        let config = MeetingConfig {
            enabled: true,
            storage: StorageConfig {
                storage_path: dir.path().to_path_buf(),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            ..Default::default()
        };
        let app = crate::config::Config::default();
        let options = crate::config::MeetingStartOptions {
            model: Some("small.en".to_string()),
            ..Default::default()
        };
        assert_ne!(app.model_name(), "small.en");
        let effective = app.with_meeting_mode_overrides(&options).unwrap();
        let (tx, _events) = event_channel();
        let resident: Arc<dyn Transcriber> = Arc::new(CountingTranscriber(AtomicU32::new(0)));
        let mut daemon =
            MeetingDaemon::new(config.clone(), &effective, tx, Some(resident)).unwrap();
        let url = "https://meet.example.com/abc-defg-hij";
        let id = daemon
            .start(Some("Call".to_string()), Some(url.to_string()))
            .await
            .unwrap();
        daemon.stop().await.unwrap();

        let storage = MeetingStorage::open(config.storage).unwrap();
        let m = manifest::Manifest::read(&storage.get_meeting_path(&id).unwrap()).unwrap();
        assert_eq!(m.engine.as_deref(), Some("whisper"));
        assert_eq!(m.model.as_deref(), Some("small.en"));
        assert_eq!(m.url.as_deref(), Some(url));
    }

    /// Labels and deletions after the meeting reach meeting.json: a speaker
    /// whose only line was deleted is gone from it, while transcript.json
    /// keeps the line as a tombstone.
    #[tokio::test]
    async fn manifest_follows_labels_and_deleted_lines() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let id = h.daemon.stop().await.unwrap();
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let mine = h
            .saved()
            .transcript
            .segments
            .iter()
            .find(|s| s.source == AudioSource::Microphone)
            .unwrap()
            .id;

        cli.set_speaker_label(&id, "Remote", "Dana").unwrap();
        cli.delete_segment(&id, mine, true).unwrap();

        let m = h.manifest();
        let speakers: Vec<(&str, &str)> = m
            .speakers
            .iter()
            .map(|s| (s.id.as_str(), s.name.as_str()))
            .collect();
        assert_eq!(speakers, [("Remote", "Dana")]);
        let raw: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(h.folder().join("transcript.json")).unwrap(),
        )
        .unwrap();
        let tombstone = raw["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == mine)
            .unwrap();
        assert_eq!(tombstone["deleted"], true);
        let listed = m
            .files
            .iter()
            .find(|f| f.name == "transcript.json")
            .unwrap();
        assert_eq!(
            listed.bytes,
            std::fs::metadata(h.folder().join("transcript.json"))
                .unwrap()
                .len()
        );
    }

    #[tokio::test]
    async fn manifest_follows_notes_written_after_the_meeting() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0)], &[]).await;
        let id = h.daemon.stop().await.unwrap();
        assert!(!file_names(&h.manifest()).contains(&"notes.md"));

        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        cli.set_notes(&id, "Ship it.\n").unwrap();
        let m = h.manifest();
        let notes = m.files.iter().find(|f| f.name == "notes.md").unwrap();
        assert_eq!((notes.kind.as_str(), notes.bytes), ("notes", 9));
        assert_eq!(
            file_names(&m),
            ["transcript.json", "transcript.md", "notes.md"]
        );

        // A summary written later (by the meeting assistant) appears on the
        // post-meeting rewrite.
        std::fs::write(h.folder().join("summary.md"), "# Summary\n").unwrap();
        h.daemon.post_meeting(id).run().await;
        assert!(file_names(&h.manifest()).contains(&"summary.md"));
    }

    /// The daemon dies mid-meeting with audio being kept. The next start
    /// marks the meeting interrupted, `meeting recover` lists it with its
    /// lines and audio, and finishing it completes it from the folder and
    /// summarizes it with the usual rules (here a fake Claude).
    #[tokio::test]
    async fn a_crashed_meeting_is_interrupted_on_restart_and_recovered() {
        let sb = assistant::testing::Sandbox::new();
        sb.fake_claude();
        sb.allow("claude");
        sb.claude_replies(&[], SUMMARY_REPLY);
        let mut h = harness_with(|c| c.retain_audio = true).await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let folder = h.folder();
        let id = h.daemon.current_meeting_id().unwrap();
        // The daemon goes away without stopping the meeting.
        drop(h.daemon);
        assert_eq!(manifest::Manifest::read(&folder).unwrap().status, "active");

        // Whatever reached the disk plays; the writer thread drains its
        // queue on its own once the daemon is gone.
        let ext = retained_audio::Encoder::detect().format().extension();
        let mic = folder.join(format!("mic.{ext}"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while try_audio_secs(&mic).unwrap_or(0.0) < 25.0 {
            assert!(std::time::Instant::now() < deadline, "audio never landed");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }

        // The next daemon start.
        let storage = MeetingStorage::open(h.config.storage.clone()).unwrap();
        assert_eq!(storage.interrupt_stale_meetings().unwrap(), 1);
        assert_eq!(
            manifest::Manifest::read(&folder).unwrap().status,
            "interrupted"
        );
        let listed = recover::recoverable(&storage, None, 30).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id.to_string());
        assert_eq!(listed[0].lines, 2);
        assert!(listed[0].has_audio);
        assert_eq!(listed[0].last_chunk_ms, 30_000);
        assert_eq!(listed[0].untranscribed_chunks, 0);

        let done = recover::finish(&storage, &id, None).unwrap();
        assert_eq!(done.status, MeetingStatus::Completed);
        assert!(done.audio_retained);
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = events.clone();
        let ran = assistant::summarize::AutoSummary {
            settings: sb.settings(),
            storage: h.config.storage.clone(),
            meeting_id: id,
        }
        .run(move |e| seen.lock().unwrap().push(e))
        .await;
        assert!(ran);
        assert!(matches!(
            events.lock().unwrap().last(),
            Some(assistant::summarize::SummaryEvent::Ready(_))
        ));

        let m = manifest::Manifest::read(&folder).unwrap();
        assert_eq!(m.status, "completed");
        assert!(m.audio_retained);
        assert!(m.files.iter().any(|f| f.kind == "audio_mic"));
        assert!(folder.join("summary.md").is_file());
        assert!(recover::recoverable(&storage, None, 30).unwrap().is_empty());
    }

    /// The daemon dies while transcribing its second chunk: the audio of
    /// that chunk is on disk, but the transcript saved before it is all
    /// there is. Recovery counts the chunk as untranscribed and finishing
    /// transcribes it, putting its lines after the first chunk's.
    #[tokio::test]
    async fn the_chunk_a_crash_left_untranscribed_is_transcribed_on_finish() {
        if !import::tests::ffmpeg_present() {
            return;
        }
        let mut h = harness_with(|c| c.retain_audio = true).await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let folder = h.folder();
        let id = h.daemon.current_meeting_id().unwrap();
        let first_chunk = std::fs::read(folder.join("transcript.json")).unwrap();
        h.pair(&[(2.0, 4.0)], &[(10.0, 12.0)]).await;
        let audio_done = h
            .daemon
            .audio
            .as_mut()
            .and_then(|r| r.take_done())
            .expect("retained audio writer active");
        drop(h.daemon);
        // As if it died before the second chunk's transcript was saved.
        std::fs::write(folder.join("transcript.json"), &first_chunk).unwrap();
        // Wait for the writer thread to finish draining and closing every
        // track before recovery measures the retained audio.
        audio_done
            .recv_timeout(std::time::Duration::from_secs(15))
            .expect("meeting audio writer never finished closing tracks");
        let ext = retained_audio::Encoder::detect().format().extension();
        let mic = folder.join(format!("mic.{ext}"));
        assert!(
            try_audio_secs(&mic).unwrap_or(0.0) >= 55.0,
            "audio never landed"
        );

        let storage = MeetingStorage::open(h.config.storage.clone()).unwrap();
        storage.interrupt_stale_meetings().unwrap();
        let first_chunks = storage.load_transcript(&id).unwrap().total_chunks;
        let listed = recover::recoverable(&storage, None, 30).unwrap();
        assert_eq!(listed[0].last_chunk_ms, 30_000);
        assert_eq!(listed[0].untranscribed_chunks, 1);
        assert_eq!(listed[0].lines, 2);

        let config = import::tests::config_in(&h.config.storage.storage_path);
        let done =
            recover::transcribe_tail(&config, &storage, &id, None, import::tests::counting())
                .await
                .unwrap();
        assert!(done >= 1, "{done} chunks");
        let t = storage.load_transcript(&id).unwrap();
        let lines: Vec<(u64, &str)> = t
            .segments
            .iter()
            .map(|s| (s.start_ms / 1000, s.text.as_str()))
            .collect();
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(lines[2].0 >= 30 && lines[3].0 >= 30, "{lines:?}");
        assert!(t.total_chunks > first_chunks, "{} chunks", t.total_chunks);
        assert!(t.audio_ms >= 55_000);
        let ids: std::collections::HashSet<u32> = t.segments.iter().map(|s| s.id).collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(
            recover::recoverable(&storage, None, 30).unwrap()[0].untranscribed_chunks,
            0
        );
        // Nothing left: a second pass adds nothing.
        assert_eq!(
            recover::transcribe_tail(&config, &storage, &id, None, import::tests::counting())
                .await
                .unwrap(),
            0
        );
    }

    fn with_command(h: &mut Harness, command: &str, timeout: std::time::Duration) {
        h.daemon.post_meeting = hook::PostMeetingSettings {
            command: Some(command.to_string()),
            timeout,
        };
    }

    #[tokio::test]
    async fn post_meeting_command_gets_the_meeting() {
        let mut h = harness().await;
        with_command(
            &mut h,
            r#"test -f "$VOXTYPE_MEETING_MANIFEST" && printf '%s\n%s\n%s\n%s\n' \
                "$VOXTYPE_MEETING_ID" "$VOXTYPE_MEETING_DIR" \
                "$VOXTYPE_MEETING_MANIFEST" "$PWD" > hook.out"#,
            std::time::Duration::from_secs(10),
        );
        h.pair(&[(1.0, 3.0)], &[]).await;
        let id = h.daemon.stop().await.unwrap();
        let outcome = h.daemon.post_meeting(id).run().await;
        assert_eq!(outcome, Some(hook::HookOutcome::Succeeded));

        let dir = h.folder();
        let out = std::fs::read_to_string(dir.join("hook.out")).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], id.to_string());
        assert_eq!(lines[1], dir.to_str().unwrap());
        assert_eq!(lines[2], dir.join("meeting.json").to_str().unwrap());
        // The shell reports its working directory with links resolved
        // (macOS keeps temporary directories under /private/var).
        assert_eq!(
            std::fs::canonicalize(lines[3]).unwrap(),
            std::fs::canonicalize(&dir).unwrap(),
            "runs in the meeting folder"
        );
    }

    #[tokio::test]
    async fn no_post_meeting_command_still_rewrites_the_manifest() {
        let mut h = harness().await;
        let id = h.daemon.stop().await.unwrap();
        std::fs::remove_file(h.folder().join("meeting.json")).unwrap();
        assert_eq!(h.daemon.post_meeting(id).run().await, None);
        assert_eq!(h.manifest().status, "completed");
    }

    #[tokio::test]
    async fn a_slow_post_meeting_command_is_killed_with_its_children() {
        let mut h = harness().await;
        with_command(
            &mut h,
            "sleep 30 & echo $! > child.pid; wait",
            std::time::Duration::from_millis(500),
        );
        let id = h.daemon.stop().await.unwrap();
        let started = std::time::Instant::now();
        let outcome = h.daemon.post_meeting(id).run().await;
        assert_eq!(outcome, Some(hook::HookOutcome::TimedOut));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));

        let pid: i32 = std::fs::read_to_string(h.folder().join("child.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // Killed; reaped by init or a zombie until then, but never running.
        std::thread::sleep(std::time::Duration::from_millis(200));
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let running = state
            .rsplit(')')
            .next()
            .and_then(|rest| rest.split_whitespace().next())
            .is_some_and(|s| s != "Z");
        assert!(!running, "sleep {pid} outlived its timeout: {state}");
    }

    /// A command that exits but leaves something running with its output
    /// open finishes when it exits, not when the leftover does.
    #[tokio::test]
    async fn a_post_meeting_command_that_leaves_a_child_running_still_finishes() {
        let mut h = harness().await;
        with_command(
            &mut h,
            "sleep 30 & echo $! > child.pid; echo started",
            std::time::Duration::from_millis(800),
        );
        let id = h.daemon.stop().await.unwrap();
        let started = std::time::Instant::now();
        let outcome = h.daemon.post_meeting(id).run().await;
        assert_eq!(outcome, Some(hook::HookOutcome::Succeeded));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let pid = std::fs::read_to_string(h.folder().join("child.pid")).unwrap();
        let _ = std::process::Command::new("kill").arg(pid.trim()).status();
    }

    #[tokio::test]
    async fn a_failing_post_meeting_command_leaves_the_daemon_working() {
        let mut h = harness().await;
        with_command(
            &mut h,
            "echo nope >&2; exit 3",
            std::time::Duration::from_secs(10),
        );
        h.pair(&[(1.0, 3.0)], &[]).await;
        let id = h.daemon.stop().await.unwrap();
        // Spawned the way the daemon does it: stop has already returned.
        let job = tokio::spawn(h.daemon.post_meeting(id).run());
        h.daemon
            .start(Some("Next".to_string()), None)
            .await
            .unwrap();
        h.pair(&[(1.0, 3.0)], &[]).await;
        assert_eq!(job.await.unwrap(), Some(hook::HookOutcome::Failed(Some(3))));
        let next = h.daemon.stop().await.unwrap();
        let saved = MeetingStorage::open(h.config.storage.clone())
            .unwrap()
            .load_meeting_data(&next)
            .unwrap();
        assert_eq!(saved.metadata.title.as_deref(), Some("Next"));
        assert_eq!(saved.transcript.segments.len(), 1);
    }

    #[tokio::test]
    async fn a_missing_post_meeting_program_is_only_logged() {
        let mut h = harness().await;
        with_command(
            &mut h,
            "/nonexistent/voxtype-hook",
            std::time::Duration::from_secs(10),
        );
        let id = h.daemon.stop().await.unwrap();
        assert_eq!(
            h.daemon.post_meeting(id).run().await,
            Some(hook::HookOutcome::Failed(Some(127)))
        );
    }

    #[tokio::test]
    async fn transcript_on_disk_grows_with_each_chunk() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        assert_eq!(h.saved().transcript.segments.len(), 2);
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        assert_eq!(h.saved().transcript.segments.len(), 4);

        let mut chunk_events = 0;
        while let Ok(event) = h.events.try_recv() {
            if let MeetingEvent::ChunkProcessed { segments, .. } = event {
                assert_eq!(segments.len(), 1);
                chunk_events += 1;
            }
        }
        assert_eq!(chunk_events, 4);
    }

    #[tokio::test]
    async fn segments_interleave_and_ids_are_unique() {
        let mut h = harness().await;
        h.pair(&[(2.0, 4.0), (12.0, 14.0)], &[(6.0, 9.0), (20.0, 22.0)])
            .await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;

        let saved = h.saved();
        let order: Vec<(String, u64)> = saved
            .transcript
            .segments
            .iter()
            .map(|s| (s.speaker_display(), s.start_ms / 1000))
            .collect();
        assert_eq!(
            order,
            vec![
                ("You".to_string(), 1),
                ("Remote".to_string(), 5),
                ("You".to_string(), 11),
                ("Remote".to_string(), 19),
                ("You".to_string(), 30),
                ("Remote".to_string(), 34),
            ]
        );

        let mut ids: Vec<u32> = saved.transcript.segments.iter().map(|s| s.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(
            ids.len(),
            6,
            "segment IDs repeat: {:?}",
            saved.transcript.segments
        );
    }

    /// Says one line per loudness: the remote voice at 0.5, ours at 0.3.
    struct TwoVoices;

    impl Transcriber for TwoVoices {
        fn short_clips_are_cheap(&self) -> bool {
            true
        }

        fn transcribe(&self, samples: &[f32]) -> std::result::Result<String, TranscribeError> {
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            Ok(if peak > 0.4 {
                "we should ship the release on friday".to_string()
            } else if peak > 0.2 {
                "agreed".to_string()
            } else {
                String::new()
            })
        }
    }

    /// The remote sentence reaches the microphone through the speakers.
    /// It must not be published, live or on disk, as something You said.
    #[tokio::test]
    async fn echo_on_the_microphone_never_reaches_the_live_feed() {
        let mut h = harness().await;
        h.daemon.transcriber = Some(Arc::new(TwoVoices));

        // The echo, as loud as the remote, plus our own quieter "agreed".
        let mut mic = track(30.0, &[(5.0, 8.0)]);
        for (m, ours) in mic.iter_mut().zip(track(30.0, &[(10.0, 11.0)])) {
            *m += ours * 0.6;
        }
        let loopback = track(30.0, &[(5.0, 8.0)]);
        h.daemon.process_pair(mic, loopback).await;

        let mut live = Vec::new();
        while let Ok(event) = h.events.try_recv() {
            if let MeetingEvent::ChunkProcessed { segments, .. } = event {
                live.extend(segments);
            }
        }
        let said = |segs: &[TranscriptSegment]| {
            segs.iter()
                .map(|s| format!("{}: {}", s.speaker_display(), s.text))
                .collect::<Vec<_>>()
        };
        let expected = vec![
            "Remote: we should ship the release on friday".to_string(),
            "You: agreed".to_string(),
        ];
        let mut live_said = said(&live);
        live_said.sort();
        assert_eq!(live_said, expected);
        assert_eq!(said(&h.saved().transcript.segments), expected);
    }

    /// Hears the announcement at full level (the clip on the loopback and,
    /// through the speakers, the mic) and the user's reply at 0.3.
    struct AnnouncementHeard;

    impl Transcriber for AnnouncementHeard {
        fn short_clips_are_cheap(&self) -> bool {
            true
        }

        fn transcribe(&self, samples: &[f32]) -> std::result::Result<String, TranscribeError> {
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            Ok(if peak > 0.4 {
                "This meeting is being recorded and transcribed with Vox type.".to_string()
            } else if peak > 0.2 {
                "Sounds good, let's get started.".to_string()
            } else {
                String::new()
            })
        }
    }

    /// The recording announcement comes back on both tracks; neither the
    /// live feed nor the saved transcript may hold it, and what was said
    /// after it stays.
    #[tokio::test]
    async fn the_recording_announcement_stays_out_of_the_transcript() {
        let mut h = harness().await;
        h.daemon.transcriber = Some(Arc::new(AnnouncementHeard));
        h.daemon.set_announcement(announce::Window {
            start_ms: 2_000,
            end_ms: 5_200,
            phrase: Some(announce::ANNOUNCEMENT_TEXT.to_string()),
        });

        let mut mic = track(30.0, &[(2.1, 5.3)]);
        for (m, ours) in mic.iter_mut().zip(track(30.0, &[(9.0, 11.0)])) {
            *m += ours * 0.6;
        }
        let loopback = track(30.0, &[(2.0, 5.2)]);
        h.daemon.process_pair(mic, loopback).await;

        let mut live = Vec::new();
        while let Ok(event) = h.events.try_recv() {
            if let MeetingEvent::ChunkProcessed { segments, .. } = event {
                live.extend(segments);
            }
        }
        let said = |segs: &[TranscriptSegment]| {
            segs.iter()
                .map(|s| format!("{}: {}", s.speaker_display(), s.text))
                .collect::<Vec<_>>()
        };
        let expected = vec!["You: Sounds good, let's get started.".to_string()];
        assert_eq!(said(&live), expected);
        assert_eq!(said(&h.saved().transcript.segments), expected);
    }

    /// One line of the demo meeting: the carrier tone that stands for it in
    /// the rebuilt audio, and what the fake engine hears when it finds it.
    struct DemoLine {
        freq: f32,
        text: Option<String>,
    }

    /// The 1.2.1 demo's release sync, rebuilt at 16 kHz from the per-frame
    /// levels in tests/fixtures/meeting_echo/release-sync.json. Every line
    /// gets a carrier of its own, and so does the echo of each remote line
    /// on the microphone, standing in for the engine mishearing it.
    struct ReleaseSync {
        mic: Vec<f32>,
        loopback: Vec<f32>,
        lines: Vec<DemoLine>,
        echoes: Vec<String>,
    }

    impl ReleaseSync {
        const FRAME: usize = 480;

        /// `replies` are short lines of yours added on top: (start in
        /// seconds, text), voiced with the level of the demo's "Good.".
        fn load(replies: &[(f32, &str)]) -> Self {
            let replies: Vec<Reply> = replies
                .iter()
                .map(|&(at, text)| Reply {
                    at,
                    text,
                    from_ms: 18150,
                    frames: 15,
                    gain: 1.0,
                })
                .collect();
            Self::load_in(&Room::demo(), &replies)
        }

        /// The demo meeting played in `room`, with `replies` of yours on top.
        fn load_in(room: &Room, replies: &[Reply]) -> Self {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/meeting_echo/release-sync.json");
            let fixture: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            let rms = |key: &str| -> Vec<f32> {
                fixture[key]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_f64().unwrap() as f32)
                    .collect()
            };
            let (own_rms, remote_rms) = (rms("own_rms"), rms("remote_rms"));
            let frames = own_rms.len();
            let gain = room
                .gain
                .unwrap_or(fixture["bleed_gain"].as_f64().unwrap() as f32);
            let delay = (room
                .delay_ms
                .unwrap_or(fixture["bleed_delay_ms"].as_u64().unwrap())
                / 30) as usize;

            let mut own = vec![0.0f32; frames * Self::FRAME];
            let mut loopback = vec![0.0f32; frames * Self::FRAME];
            let mut bleed = vec![0.0f32; frames * Self::FRAME];
            let mut lines = Vec::new();
            let mut echoes = Vec::new();
            // A frame at its measured level on a carrier.
            let voice = |track: &mut [f32], frame: usize, level: f32, freq: f32| {
                for n in frame * Self::FRAME..((frame + 1) * Self::FRAME).min(track.len()) {
                    let t = n as f32 / 16000.0;
                    track[n] += std::f32::consts::SQRT_2
                        * level
                        * (2.0 * std::f32::consts::PI * freq * t).sin();
                }
            };
            let (mut mics, mut remotes) = (0, 0);
            for u in fixture["utterances"].as_array().unwrap() {
                let first = (u["start_ms"].as_u64().unwrap() / 30) as usize;
                let last = ((u["end_ms"].as_u64().unwrap() / 30) as usize).min(frames);
                let text = u["text"].as_str().unwrap().to_string();
                if u["track"] == "mic" {
                    let freq = 400.0 + 200.0 * mics as f32;
                    mics += 1;
                    for (f, &level) in own_rms.iter().enumerate().take(last).skip(first) {
                        voice(&mut own, f, level, freq);
                    }
                    lines.push(DemoLine {
                        freq,
                        text: Some(text),
                    });
                } else {
                    let freq = 3000.0 + 200.0 * remotes as f32;
                    let echo_freq = 5000.0 + 200.0 * remotes as f32;
                    remotes += 1;
                    for (f, &level) in remote_rms.iter().enumerate().take(last).skip(first) {
                        voice(&mut loopback, f, level, freq);
                        // The room: the direct sound, then reflections
                        // dying away, summing to `gain` in steady state.
                        for (k, w) in room.taps().into_iter().enumerate() {
                            if f + delay + k < frames {
                                voice(&mut bleed, f + delay + k, gain * w * level, echo_freq);
                            }
                        }
                    }
                    let heard = match &room.heard {
                        Some(heard) => heard(remotes - 1, &text),
                        None => u["heard_on_mic"].as_str().map(str::to_string),
                    };
                    echoes.extend(heard.clone());
                    lines.push(DemoLine {
                        freq,
                        text: Some(text),
                    });
                    lines.push(DemoLine {
                        freq: echo_freq,
                        text: heard,
                    });
                }
            }
            for reply in replies {
                let freq = 400.0 + 200.0 * mics as f32;
                mics += 1;
                let at = (reply.at / 0.03) as usize;
                let from = (reply.from_ms / 30) as usize;
                for i in 0..reply.frames {
                    voice(&mut own, at + i, reply.gain * own_rms[from + i], freq);
                }
                lines.push(DemoLine {
                    freq,
                    text: Some(reply.text.to_string()),
                });
            }
            let mic = own.iter().zip(&bleed).map(|(o, b)| o + b).collect();
            Self {
                mic,
                loopback,
                lines,
                echoes,
            }
        }

        /// Feed it in 30 s chunks and return the saved transcript as
        /// "Speaker: text" lines, and what was published live.
        async fn run(self, h: &mut Harness) -> (Vec<String>, Vec<String>) {
            h.daemon.transcriber = Some(Arc::new(DemoEngine {
                lines: self.lines,
                said: std::sync::Mutex::new(std::collections::HashSet::new()),
            }));
            let chunk = 30 * 16000;
            for start in (0..self.mic.len()).step_by(chunk) {
                let end = (start + chunk).min(self.mic.len());
                h.daemon
                    .process_pair(
                        self.mic[start..end].to_vec(),
                        self.loopback[start..end].to_vec(),
                    )
                    .await;
            }
            let said = |segs: &[TranscriptSegment]| {
                let mut segs = segs.to_vec();
                segs.sort_by_key(|s| s.start_ms);
                segs.iter()
                    .map(|s| format!("{}: {}", s.speaker_display(), s.text))
                    .collect::<Vec<_>>()
            };
            let mut live = Vec::new();
            while let Ok(event) = h.events.try_recv() {
                if let MeetingEvent::ChunkProcessed { segments, .. } = event {
                    live.extend(segments);
                }
            }
            (said(&h.saved().transcript.segments), said(&live))
        }
    }

    /// A line of yours added to the demo: said at `at` seconds, with the
    /// level of the demo's own voice from `from_ms` for `frames` frames,
    /// times `gain`.
    #[derive(Clone, Copy)]
    struct Reply<'a> {
        at: f32,
        text: &'a str,
        from_ms: u64,
        frames: usize,
        gain: f32,
    }

    /// How the remote side reaches the microphone.
    #[derive(Default)]
    struct Room {
        /// Echo level relative to the loopback; the demo's 0.12 if unset.
        gain: Option<f32>,
        /// Echo delay; the demo's 30 ms if unset.
        delay_ms: Option<u64>,
        /// Reflections dying away after the direct sound, as speakers in a
        /// room give, instead of one clean copy.
        reverb: bool,
        /// What the engine hears in the echo of remote line `n` (its text
        /// given); the demo's own fragments if unset.
        #[allow(clippy::type_complexity)]
        heard: Option<Box<dyn Fn(usize, &str) -> Option<String>>>,
    }

    impl Room {
        fn demo() -> Self {
            Self::default()
        }

        /// Weights of the direct sound and its reflections, one per 30 ms
        /// frame, adding up to 1.
        fn taps(&self) -> Vec<f32> {
            if !self.reverb {
                return vec![1.0];
            }
            let raw: Vec<f32> = (0..8).map(|k| 0.55f32.powi(k)).collect();
            let sum: f32 = raw.iter().sum();
            raw.iter().map(|w| w / sum).collect()
        }
    }

    /// Hears the demo's carriers: each line once, timed by the frames where
    /// its carrier is the loudest.
    struct DemoEngine {
        lines: Vec<DemoLine>,
        said: std::sync::Mutex<std::collections::HashSet<usize>>,
    }

    impl DemoEngine {
        fn loudest(&self, frame: &[f32]) -> Option<usize> {
            let n = frame.len() as f32;
            let amplitude = |freq: f32| {
                let w = 2.0 * std::f32::consts::PI * freq / 16000.0;
                let (re, im) = frame
                    .iter()
                    .enumerate()
                    .fold((0.0, 0.0), |(re, im), (i, s)| {
                        (re + s * (w * i as f32).cos(), im - s * (w * i as f32).sin())
                    });
                2.0 * (re * re + im * im).sqrt() / n
            };
            self.lines
                .iter()
                .map(|l| amplitude(l.freq))
                .enumerate()
                .filter(|&(_, a)| a > 0.003)
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        }
    }

    impl Transcriber for DemoEngine {
        fn short_clips_are_cheap(&self) -> bool {
            true
        }

        fn transcribe(&self, samples: &[f32]) -> std::result::Result<String, TranscribeError> {
            Ok(self
                .transcribe_timed(samples)?
                .into_iter()
                .map(|s| s.text)
                .collect::<Vec<_>>()
                .join(" "))
        }

        fn transcribe_timed(
            &self,
            samples: &[f32],
        ) -> std::result::Result<Vec<crate::transcribe::TimedSegment>, TranscribeError> {
            // Runs of frames per carrier, bridging pauses shorter than the
            // utterance gap; a line is timed by its longest run.
            let mut runs: Vec<(usize, usize, usize)> = Vec::new();
            for (f, frame) in samples.chunks(ReleaseSync::FRAME).enumerate() {
                let Some(line) = self.loudest(frame) else {
                    continue;
                };
                match runs.last_mut() {
                    Some((l, _, last)) if *l == line && f - *last <= 23 => *last = f,
                    _ => runs.push((line, f, f)),
                }
            }
            let mut said = self.said.lock().unwrap();
            let mut out = Vec::new();
            for line in runs
                .iter()
                .map(|r| r.0)
                .collect::<std::collections::BTreeSet<_>>()
            {
                let Some(text) = &self.lines[line].text else {
                    continue;
                };
                let (_, first, last) = runs
                    .iter()
                    .filter(|r| r.0 == line)
                    .max_by_key(|r| r.2 - r.1)
                    .copied()
                    .unwrap();
                if said.insert(line) {
                    out.push(crate::transcribe::TimedSegment {
                        text: text.clone(),
                        start_secs: first as f32 * 0.03,
                        end_secs: (last + 1) as f32 * 0.03,
                        words: Vec::new(),
                    });
                }
            }
            out.sort_by(|a, b| a.start_secs.total_cmp(&b.start_secs));
            Ok(out)
        }
    }

    /// The demo's own lines, in order, with `replies` slotted in by time.
    fn demo_lines(extra: &[(&str, usize)]) -> Vec<String> {
        let mut lines = vec![
            "You: Okay, let's start the release sync.",
            "You: The build for 1.2.1 passed on every variant last night.",
            "Remote: Great! I tested the Amarky package this morning, and the settings panel opened without any problems.",
            "You: Good. Are there any blockers left before we tag it?",
            "Remote: Only one. The restart banner stays visible after the demon restarts. I think we can ship with that as a known issue.",
            "You: Agreed. Let's put it in the release notes and fix it in the next patch.",
            "Remote: I'll draft the notes today and send them to you by five.",
            "You: Perfect, then we tag tomorrow morning at 10. Thanks, Dana.",
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
        for &(line, at) in extra.iter().rev() {
            lines.insert(at, line.to_string());
        }
        lines
    }

    /// The echo fragments the demo left under "You" ("Omarky problem.",
    /// "after the daemon restarts.", "5.") are misheard, so the exact rules
    /// keep them; the fuzzy rule drops them.
    #[tokio::test]
    async fn misheard_echo_from_the_demo_is_dropped() {
        let mut h = harness().await;
        let demo = ReleaseSync::load(&[]);
        let echoes = demo.echoes.clone();
        assert_eq!(echoes.len(), 3);
        let (saved, live) = demo.run(&mut h).await;
        assert_eq!(saved, demo_lines(&[]), "{saved:#?}");
        assert_eq!(live, saved);

        let mut h = harness().await;
        h.daemon.config.echo_rules.guard = false;
        let (saved, _) = ReleaseSync::load(&[]).run(&mut h).await;
        for echo in &echoes {
            assert!(
                saved.contains(&format!("You: {echo}")),
                "without the fuzzy rule {echo:?} stays: {saved:#?}"
            );
        }
    }

    /// Short replies of yours that repeat the remote's words, one said over
    /// the remote ("Only one?" while Dana says "Only one.") and one just
    /// after it, are kept: the microphone is louder than the echo explains.
    #[tokio::test]
    async fn real_short_replies_over_the_remote_are_kept() {
        let mut h = harness().await;
        let replies = [(16.8, "Problems?"), (23.1, "Only one?")];
        let (saved, live) = ReleaseSync::load(&replies).run(&mut h).await;
        let expected = demo_lines(&[("You: Problems?", 3), ("You: Only one?", 5)]);
        assert_eq!(saved, expected, "{saved:#?}");
        assert_eq!(live, saved);
    }

    /// The demo meeting played through speakers instead of headphones, like
    /// Pete's video in a 1.3.0 meeting: the whole remote side reaches the
    /// microphone at 0.3 of the loopback's level, 60 ms late, with the
    /// room's reflections, and the engine transcribes it at length under
    /// You, misheard enough that no four words in a row match the loopback.
    /// The third remote line's echo comes out as words the loopback never
    /// said. On top, two lines of yours over the remote: a long one at the
    /// demo's own speaking level and a short "Only one?".
    fn speakers_room() -> Room {
        Room {
            gain: Some(0.3),
            delay_ms: Some(60),
            reverb: true,
            heard: Some(Box::new(|n, _| {
                Some(
                    [
                        "great i tasted the omarky package this mourning and the setting panel open without any problem",
                        "only won the restore banner stay visible after the daemon restart i thing we can shit with that as a known issue",
                        "mm hmm yeah yeah okay sure thing",
                    ][n]
                        .to_string(),
                )
            })),
        }
    }

    const LONG_REPLY: Reply<'static> = Reply {
        at: 12.0,
        text: "We should check the Windows build too.",
        from_ms: 31890,
        frames: 100,
        gain: 1.0,
    };
    /// Said over the loudest part of the remote's line. At the demo's own
    /// level it is quieter than the echo there, which no engine (and not
    /// the fake one) would make out; half again as loud, as a voice a foot
    /// from the microphone is against speakers across the desk.
    const SHORT_REPLY: Reply<'static> = Reply {
        at: 23.1,
        text: "Only one?",
        from_ms: 18150,
        frames: 15,
        gain: 1.5,
    };

    #[tokio::test]
    async fn speaker_echo_of_any_length_leaves_your_lines() {
        let mut h = harness().await;
        let (saved, live) = ReleaseSync::load_in(&speakers_room(), &[LONG_REPLY, SHORT_REPLY])
            .run(&mut h)
            .await;
        // The two long echoes are gone: the loopback has the same speech.
        // The one the loopback has no words for moves to the remote side.
        // Both of your lines over the remote stay yours.
        let mut expected = demo_lines(&[
            ("You: We should check the Windows build too.", 3),
            ("You: Only one?", 5),
        ]);
        expected.insert(9, "Remote: mm hmm yeah yeah okay sure thing".to_string());
        assert_eq!(saved, expected, "{saved:#?}");
        assert_eq!(live, saved);
    }

    #[tokio::test]
    async fn without_the_guard_speaker_echo_stays_under_you() {
        let mut h = harness().await;
        h.daemon.config.echo_rules.guard = false;
        let (saved, _) = ReleaseSync::load_in(&speakers_room(), &[LONG_REPLY, SHORT_REPLY])
            .run(&mut h)
            .await;
        // The old phrase rule trims the one run of words that matches the
        // loopback; the rest stays yours.
        for echo in [
            "You: great i tasted the omarky package this mourning and the setting panel open without any problem",
            "You: only won the restore banner stay visible after the daemon restart i thing we can shit",
            "You: mm hmm yeah yeah okay sure thing",
            "You: We should check the Windows build too.",
            "You: Only one?",
        ] {
            assert!(saved.contains(&echo.to_string()), "{echo:?} missing: {saved:#?}");
        }
    }

    /// The demo meeting through speakers with the WebRTC canceller on, as in
    /// Pete's 1.3.0 hardware test: what is left of the remote on the
    /// microphone is a faint residual (0.03 of the loopback, 60 ms late)
    /// that the engine makes no words of.
    fn cancelled_room() -> Room {
        Room {
            gain: Some(0.03),
            delay_ms: Some(60),
            reverb: true,
            heard: Some(Box::new(|_, _| None)),
        }
    }

    /// A "Thank you." on the microphone while the remote talks, at
    /// `gain` times the demo's own "Good.".
    fn thank_you(at: f32, gain: f32) -> Reply<'static> {
        Reply {
            at,
            text: "Thank you.",
            from_ms: 18150,
            frames: 12,
            gain,
        }
    }

    /// Pete's test had two "Thank you." lines under You, 3 s apart, while
    /// he was silent and the remote talked: the engine's no-speech phrase,
    /// made from the canceller's faint residual. Here they come from sound
    /// at a twentieth of the demo's voice, below the meeting's VAD level,
    /// and the guard drops them.
    #[tokio::test]
    async fn a_no_speech_phrase_over_the_remote_is_dropped() {
        let faint = [thank_you(25.0, 0.05), thank_you(28.0, 0.05)];
        let mut h = harness().await;
        let (saved, live) = ReleaseSync::load_in(&cancelled_room(), &faint)
            .run(&mut h)
            .await;
        assert_eq!(saved, demo_lines(&[]), "{saved:#?}");
        assert_eq!(live, saved);

        let mut h = harness().await;
        h.daemon.config.echo_rules.guard = false;
        let (saved, _) = ReleaseSync::load_in(&cancelled_room(), &faint)
            .run(&mut h)
            .await;
        let kept = saved.iter().filter(|l| *l == "You: Thank you.").count();
        assert_eq!(kept, 2, "without the guard both stay: {saved:#?}");
    }

    /// A "Thank you." you really say over the remote is your voice by its
    /// level, and stays, the same words as the dropped phrase above.
    #[tokio::test]
    async fn a_thank_you_you_say_over_the_remote_stays() {
        let mut h = harness().await;
        let (saved, live) = ReleaseSync::load_in(&cancelled_room(), &[thank_you(25.0, 1.0)])
            .run(&mut h)
            .await;
        assert_eq!(saved, demo_lines(&[("You: Thank you.", 5)]), "{saved:#?}");
        assert_eq!(live, saved);
    }

    impl ReleaseSync {
        /// A line on the loopback, `text`, at `at` seconds for `frames`
        /// frames at a steady `level`, with no echo of it on the mic (the
        /// canceller took it out).
        fn with_remote_line(mut self, at: f32, text: &str, frames: usize, level: f32) -> Self {
            let freq = 4100.0 + 200.0 * self.lines.len() as f32;
            let first = (at / 0.03) as usize * Self::FRAME;
            for n in first..(first + frames * Self::FRAME).min(self.loopback.len()) {
                let t = n as f32 / 16000.0;
                self.loopback[n] += std::f32::consts::SQRT_2
                    * level
                    * (2.0 * std::f32::consts::PI * freq * t).sin();
            }
            self.lines.push(DemoLine {
                freq,
                text: Some(text.to_string()),
            });
            self
        }
    }

    /// Pete's Zoom call had a "Thank you." on the far side at 00:56, as the
    /// call was joined, with nobody speaking: the engine's no-speech phrase
    /// for near-silence or a tone on the loopback. Here it comes from sound
    /// just under the meeting's VAD level, between two remote lines, and
    /// the guard drops it; so does a "you" the same way.
    #[tokio::test]
    async fn a_no_speech_phrase_on_a_silent_loopback_is_dropped() {
        let load = || {
            ReleaseSync::load_in(&cancelled_room(), &[])
                .with_remote_line(18.0, "Thank you.", 20, 0.008)
                .with_remote_line(20.5, "you", 10, 0.008)
        };
        let mut h = harness().await;
        let (saved, live) = load().run(&mut h).await;
        assert_eq!(saved, demo_lines(&[]), "{saved:#?}");
        assert_eq!(live, saved);

        let mut h = harness().await;
        h.daemon.config.echo_rules.guard = false;
        let (saved, _) = load().run(&mut h).await;
        assert!(
            saved.contains(&"Remote: Thank you.".to_string()),
            "{saved:#?}"
        );
        assert!(saved.contains(&"Remote: you".to_string()), "{saved:#?}");
    }

    /// A "Thank you." the far side really says, at speaking level, stays.
    #[tokio::test]
    async fn a_thank_you_the_remote_says_stays() {
        let mut h = harness().await;
        let (saved, live) = ReleaseSync::load_in(&cancelled_room(), &[])
            .with_remote_line(18.0, "Thank you.", 20, 0.08)
            .run(&mut h)
            .await;
        let mut expected = demo_lines(&[]);
        expected.insert(3, "Remote: Thank you.".to_string());
        assert_eq!(saved, expected, "{saved:#?}");
        assert_eq!(live, saved);
    }

    /// Pete's call with Chad: the faint echo of Chad's line sent the engine
    /// into a loop on the mic, "I don't know what you're talking about."
    /// six times, sharing only "I don't know" with Chad's line. Here the
    /// echo of Dana's second line (".. I think we can ship with that ..")
    /// comes out as a seven-word phrase five times over, too quiet to read
    /// as echo by level. The loop collapses to one instance, and that opens
    /// with three of Dana's words in a row, so it goes.
    fn looping_room() -> Room {
        Room {
            gain: Some(0.05),
            delay_ms: Some(60),
            reverb: false,
            heard: Some(Box::new(|n, _| {
                (n == 1).then(|| {
                    "I think we should not do that. "
                        .repeat(5)
                        .trim()
                        .to_string()
                })
            })),
        }
    }

    #[tokio::test]
    async fn a_decoder_loop_on_faint_echo_collapses_and_goes() {
        let mut h = harness().await;
        let (saved, live) = ReleaseSync::load_in(&looping_room(), &[]).run(&mut h).await;
        assert_eq!(saved, demo_lines(&[]), "{saved:#?}");
        assert_eq!(live, saved);

        // Without the guard the line stays, collapsed all the same.
        let mut h = harness().await;
        h.daemon.config.echo_rules.guard = false;
        let (saved, _) = ReleaseSync::load_in(&looping_room(), &[]).run(&mut h).await;
        assert!(
            saved.contains(&"You: I think we should not do that.".to_string()),
            "{saved:#?}"
        );
    }

    /// Your own words over the remote stay yours even when they open with
    /// the remote's ("I think we should wait." while Dana says "I think we
    /// can ship"), and a phrase said twice is left as said.
    #[tokio::test]
    async fn your_lines_that_open_like_the_remote_or_repeat_twice_stay() {
        let mut h = harness().await;
        let replies = [
            Reply {
                at: 26.0,
                text: "I think we should wait.",
                from_ms: 18150,
                frames: 15,
                gain: 1.5,
            },
            thank_you(13.0, 1.0),
        ];
        let mut replies = replies.to_vec();
        replies[1].text = "Ship it now. Ship it now.";
        let (saved, live) = ReleaseSync::load_in(&cancelled_room(), &replies)
            .run(&mut h)
            .await;
        let expected = demo_lines(&[
            ("You: Ship it now. Ship it now.", 3),
            ("You: I think we should wait.", 5),
        ]);
        assert_eq!(saved, expected, "{saved:#?}");
        assert_eq!(live, saved);
    }

    // ------------------------------------------------ speaker names

    /// The wall time, epoch ms, the tests' meetings started capturing at.
    const CAPTURE_EPOCH: f64 = 1_800_000_000_000.0;

    /// Append one indicator event as the native messaging host writes it:
    /// `at_ms` after capture started, the names lit, the user marked.
    fn speaker_event(path: &std::path::Path, at_ms: f64, active: &[&str]) {
        speaker_event_on(path, at_ms, active, (7, 0, None));
    }

    /// [`speaker_event`] from a given tab and frame, showing a meeting code.
    fn speaker_event_on(
        path: &std::path::Path,
        at_ms: f64,
        active: &[&str],
        (tab, frame, meeting): (u32, u32, Option<&str>),
    ) {
        use std::io::Write;
        let line = serde_json::json!({
            "kind": "speaker", "source": "zoom-web", "t": CAPTURE_EPOCH + at_ms,
            "active": active, "roster": ["Ana", "Ben", "Cleo", "Pete"], "self": "Pete",
            "confidence": 0.85, "tab": tab, "frame": frame, "meeting": meeting,
            "rt": CAPTURE_EPOCH + at_ms + 60.0,
        });
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(f, "{line}").unwrap();
    }

    /// A meeting that names speakers from `events`, with every remote voice
    /// in one diarized cluster ("Remote"), as simple diarization has it.
    async fn naming_harness(events: std::path::PathBuf) -> Harness {
        let mut h = harness_with(|c| {
            c.speaker_names = Some(speaker_names::Settings {
                events_path: events,
                exclude: vec![],
            })
        })
        .await;
        h.daemon.set_capture_epoch(CAPTURE_EPOCH);
        h
    }

    fn shown_lines(h: &Harness) -> Vec<(String, String)> {
        h.saved()
            .transcript
            .segments
            .iter()
            .map(|s| (s.speaker_display(), s.format_timestamp()))
            .collect()
    }

    fn line_at(h: &Harness, secs: u64) -> TranscriptSegment {
        h.saved()
            .transcript
            .segments
            .into_iter()
            .find(|s| s.start_ms / 1000 <= secs && secs < s.end_ms.div_ceil(1000))
            .unwrap_or_else(|| panic!("no line at {secs}s"))
    }

    /// The whole live path: events from a file, lines named as their chunk
    /// is finalized, the user's own edits kept, a pause that the clock
    /// follows, and the events kept with the meeting for a re-run.
    #[tokio::test]
    async fn the_browser_extension_names_remote_lines_as_they_arrive() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("meeting-speakers.ndjson");
        // From before the meeting: never read.
        speaker_event(&events, 2_640.0, &["Zed"]);
        let mut h = naming_harness(events.clone()).await;

        // Chunk 1 (0-30 s): Ana, Ben and Cleo take turns on the loopback,
        // the user talks on the mic. Zoom lights each ~640 ms in.
        for (at, who) in [
            (2_640.0, "Ana"),
            (10_640.0, "Ben"),
            (18_640.0, "Cleo"),
            (24_640.0, "Pete"),
        ] {
            speaker_event(&events, at, &[who]);
        }
        h.pair(&[(24.0, 28.0)], &[(2.0, 7.0), (10.0, 15.0), (18.0, 23.0)])
            .await;
        assert_eq!(line_at(&h, 4).speaker_display(), "Ana");
        assert_eq!(line_at(&h, 12).speaker_display(), "Ben");
        assert_eq!(line_at(&h, 20).speaker_display(), "Cleo");
        assert_eq!(line_at(&h, 25).speaker_key(), "You", "the user stays You");
        assert!(!shown_lines(&h).iter().any(|(n, _)| n == "Pete"));
        // The live feed got the names with the lines, not after them.
        let mut live = Vec::new();
        while let Ok(event) = h.events.try_recv() {
            if let MeetingEvent::ChunkProcessed { segments, .. } = event {
                live.extend(segments.iter().map(|s| s.speaker_display()));
            }
        }
        assert_eq!(live, ["You", "Ana", "Ben", "Cleo"]);
        let status = h.daemon.speaker_names_status().unwrap();
        assert_eq!(status.state, speaker_names::live::State::Connected);
        assert_eq!(status.source.as_deref(), Some("zoom-web"));
        assert_eq!(status.people, 3);

        // The user moves Ben's line to Dana and renames Cleo.
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        let ben = line_at(&h, 12).id;
        cli.reassign_segment(&id, ben, "Dana", false).unwrap();
        cli.set_speaker_label(&id, "Cleo", "Cleo Smith").unwrap();
        h.daemon.apply_segment_edits().await;

        // Chunk 2 is paused: its audio and the Zed event during it count
        // for nothing.
        h.daemon.pause().await.unwrap();
        speaker_event(&events, 35_000.0, &["Zed"]);
        h.pair(&[], &[(2.0, 7.0)]).await;
        h.daemon.resume().await.unwrap();

        // Chunk 3, captured 60-90 s after the start but 30-60 s into the
        // meeting: Ben, then Cleo again.
        speaker_event(&events, 62_640.0, &["Ben"]);
        speaker_event(&events, 70_640.0, &["Cleo"]);
        h.pair(&[], &[(2.0, 7.0), (10.0, 15.0)]).await;
        assert_eq!(line_at(&h, 34).speaker_display(), "Ben");
        assert_eq!(line_at(&h, 42).speaker_display(), "Cleo Smith");
        // The user's edits held.
        assert_eq!(line_at(&h, 12).speaker_display(), "Dana");
        assert_eq!(line_at(&h, 20).speaker_display(), "Cleo Smith");
        assert!(!shown_lines(&h).iter().any(|(n, _)| n == "Zed"));

        // Stopped, the events stay with the meeting, and naming again (as
        // after `meeting retranscribe`) changes nothing the user did.
        h.daemon.stop().await.unwrap();
        let folder = h.folder();
        assert!(folder.join(speaker_names::live::SAVED_FILE).exists());
        let before = shown_lines(&h);
        let again = speaker_names::rerun_stored(&cli, &id, &[]).unwrap();
        assert!(again.is_some());
        assert_eq!(shown_lines(&h), before);
    }

    /// Zoom reloads mid-call into a new tab and frame. The new page's events
    /// carry on the same call, so the rest of the call is still named
    /// though the old page sent more.
    #[tokio::test]
    async fn names_survive_a_reload_of_the_call_page() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("meeting-speakers.ndjson");
        let mut h = naming_harness(events.clone()).await;
        let call = Some("85173157171");
        for (at, who) in [(2_640.0, "Ana"), (10_640.0, "Ben"), (18_640.0, "Cleo")] {
            speaker_event_on(&events, at, &[who], (7, 0, call));
        }
        h.pair(&[], &[(2.0, 7.0), (10.0, 15.0), (18.0, 23.0)]).await;
        assert_eq!(line_at(&h, 12).speaker_display(), "Ben");

        // The reloaded page: a new tab, its first event before the URL
        // shows the meeting ID.
        speaker_event_on(&events, 32_640.0, &["Cleo"], (9, 3, None));
        speaker_event_on(&events, 40_640.0, &["Ben"], (9, 3, call));
        h.pair(&[], &[(2.0, 7.0), (10.0, 15.0)]).await;
        assert_eq!(line_at(&h, 34).speaker_display(), "Cleo");
        assert_eq!(line_at(&h, 42).speaker_display(), "Ben");
    }

    /// A meeting that never stops (the daemon crashed) has its events in
    /// its folder all the same, so `meeting retranscribe` can name its
    /// lines again.
    #[tokio::test]
    async fn a_meeting_that_never_stopped_keeps_its_speaker_events() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("meeting-speakers.ndjson");
        let mut h = naming_harness(events.clone()).await;
        for (at, who) in [(2_640.0, "Ana"), (10_640.0, "Ben"), (18_640.0, "Cleo")] {
            speaker_event(&events, at, &[who]);
        }
        h.pair(&[], &[(2.0, 7.0), (10.0, 15.0), (18.0, 23.0)]).await;
        let folder = h.folder();
        assert!(folder.join(speaker_names::live::JOURNAL_FILE).exists());
        assert!(!folder.join(speaker_names::live::SAVED_FILE).exists());

        // The daemon dies here. What it named live is undone, as a
        // retranscribe's fresh lines would be.
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        for seg in h.saved().transcript.segments {
            cli.set_auto_segment_speaker(&id, seg.id, None, NameSource::SpeakerEvents)
                .unwrap();
        }
        assert_ne!(line_at(&h, 12).speaker_display(), "Ben");

        let again = speaker_names::rerun_stored(&cli, &id, &[]).unwrap();
        assert!(again.is_some_and(|a| a.any()));
        assert_eq!(line_at(&h, 4).speaker_display(), "Ana");
        assert_eq!(line_at(&h, 12).speaker_display(), "Ben");
        assert_eq!(line_at(&h, 20).speaker_display(), "Cleo");

        // A clean stop replaces the journal with the whole file.
        h.daemon.stop().await.unwrap();
        assert!(folder.join(speaker_names::live::SAVED_FILE).exists());
        assert!(!folder.join(speaker_names::live::JOURNAL_FILE).exists());
    }

    /// No extension, no file: nothing is named and nothing fails, and once
    /// the file appears mid-meeting its events are used.
    #[tokio::test]
    async fn without_the_extension_nothing_changes_until_it_connects() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("later").join("meeting-speakers.ndjson");
        let mut h = naming_harness(events.clone()).await;
        h.pair(&[], &[(2.0, 7.0)]).await;
        assert_eq!(line_at(&h, 4).speaker_display(), "Remote");
        let status = h.daemon.speaker_names_status().unwrap();
        assert_eq!(status.state, speaker_names::live::State::Waiting);
        assert!(status
            .describe(0)
            .contains("waiting for the browser extension"));

        std::fs::create_dir_all(events.parent().unwrap()).unwrap();
        speaker_event(&events, 32_640.0, &["Ana"]);
        h.pair(&[], &[(2.0, 7.0)]).await;
        assert_eq!(line_at(&h, 34).speaker_display(), "Ana");
        // The line from before the extension connected was judged then and
        // never moved; it shows Ana only because the one remote voice so
        // far is Ana's.
        let early = line_at(&h, 4);
        assert_eq!(early.speaker_key(), "Remote");
        assert!(early.original_speaker.is_none());
    }

    /// `speaker_names = "off"`: the file is never read.
    #[tokio::test]
    async fn turned_off_the_extension_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("meeting-speakers.ndjson");
        let mut h = harness().await;
        h.daemon.set_capture_epoch(CAPTURE_EPOCH);
        speaker_event(&events, 2_640.0, &["Ana"]);
        h.pair(&[], &[(2.0, 7.0)]).await;
        assert_eq!(line_at(&h, 4).speaker_display(), "Remote");
        assert_eq!(
            h.daemon.speaker_names_status().unwrap().state,
            speaker_names::live::State::Off
        );
    }

    /// With several people on the call, a two-person title stops naming
    /// every remote voice; the user's side keeps the title's name.
    #[tokio::test]
    async fn several_people_on_the_call_outrank_a_two_person_title() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("meeting-speakers.ndjson");
        let mut h = naming_harness(events.clone()).await;
        h.daemon.me = Some(title_labels::Me::named(&["Pete Jackson"]));
        assert!(h.daemon.retitle("Pete <> Andrew sync", None).await);
        h.pair(&[(24.0, 28.0)], &[(2.0, 7.0)]).await;
        assert_eq!(line_at(&h, 4).speaker_display(), "Andrew");

        speaker_event(&events, 32_640.0, &["Ana"]);
        speaker_event(&events, 40_640.0, &["Ben"]);
        h.pair(&[(24.0, 28.0)], &[(2.0, 7.0), (10.0, 15.0), (20.0, 21.0)])
            .await;
        assert_eq!(line_at(&h, 34).speaker_display(), "Ana");
        assert_eq!(line_at(&h, 42).speaker_display(), "Ben");
        // A line too short to judge no longer carries the title's name.
        assert_eq!(line_at(&h, 50).speaker_display(), "Remote");
        assert_eq!(line_at(&h, 55).speaker_display(), "Pete Jackson");
    }

    /// Append one state event as the extension sends it while a screen
    /// share holds Zoom's frame: nobody lit, `share` set, and only
    /// `speaker` events carrying the roster.
    fn shared_event(path: &std::path::Path, at_ms: f64, roster: Option<&[&str]>) {
        use std::io::Write;
        let mut line = serde_json::json!({
            "kind": if roster.is_some() { "speaker" } else { "heartbeat" },
            "source": "zoom-web", "t": CAPTURE_EPOCH + at_ms, "active": [],
            "share": true, "view": "speaker", "confidence": 0.85, "tab": 7, "frame": 0,
            "meeting": "85173157171", "rt": CAPTURE_EPOCH + at_ms + 60.0,
        });
        if let Some(roster) = roster {
            line["roster"] = serde_json::json!(roster);
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(f, "{line}").unwrap();
    }

    /// A meeting that names speakers from `events` with the user as Pete
    /// Jackson, hybrid-diarized with a new remote voice every chunk: the
    /// diarizer over-splitting one remote voice, as on the 2026-11-21 call.
    async fn oversplit_harness(events: std::path::PathBuf, title: &str) -> Harness {
        let mut h = harness_with(|c| {
            c.speaker_names = Some(speaker_names::Settings {
                events_path: events,
                exclude: vec!["Pete Jackson".into()],
            })
        })
        .await;
        h.daemon.diarizer = Some(Box::new(diarization::hybrid::HybridDiarizer::new(
            Box::new(NewVoicePerChunk(AtomicU32::new(0))),
        )));
        h.daemon.me = Some(title_labels::Me::named(&["Pete Jackson"]));
        assert!(h.daemon.retitle(title, None).await);
        h.daemon.set_capture_epoch(CAPTURE_EPOCH);
        h
    }

    /// Each saved line as (source, speaker key, name shown).
    fn saved_speakers(h: &Harness) -> Vec<(AudioSource, String, String)> {
        h.saved()
            .transcript
            .segments
            .iter()
            .map(|s| (s.source, s.speaker_key(), s.speaker_display()))
            .collect()
    }

    /// The 2026-11-21 call: a 1:1 where the other person shared their
    /// screen all along, so nobody was ever lit and the title names nobody.
    /// The participant list alone names every remote line, and the remote
    /// voice the diarizer kept splitting ends up as one speaker.
    #[tokio::test]
    async fn a_shared_one_on_one_is_named_and_kept_whole_from_the_roster() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("meeting-speakers.ndjson");
        let mut h = oversplit_harness(events.clone(), "TPI checkpoint").await;
        let pair: &[&str] = &["Ana Lee (she/her)", "Pete Jackson"];
        shared_event(&events, 500.0, Some(pair));
        for chunk in 0..4 {
            let start = chunk as f64 * 30_000.0;
            shared_event(&events, start + 29_000.0, None);
            if chunk == 2 {
                // A name shown for 5 s, as Zoom did four times that call.
                shared_event(
                    &events,
                    start + 10_000.0,
                    Some(&[pair[0], pair[1], "Tooltip"]),
                );
                shared_event(&events, start + 15_000.0, Some(pair));
            }
            h.pair(&[(1.0, 3.0)], &[(5.0, 7.0), (12.0, 16.0)]).await;
        }
        h.daemon.stop().await.unwrap();

        let saved = saved_speakers(&h);
        let remote: Vec<_> = saved
            .iter()
            .filter(|(src, _, _)| *src == AudioSource::Loopback)
            .collect();
        assert_eq!(remote.len(), 8, "{saved:?}");
        for (_, key, shown) in &remote {
            assert_eq!(key, "Remote 1", "{saved:?}");
            assert_eq!(shown, "Ana Lee", "{saved:?}");
        }
        for (_, key, _) in saved
            .iter()
            .filter(|(s, _, _)| *s == AudioSource::Microphone)
        {
            assert_eq!(key, "You");
        }

        // Named again from the kept events, as `meeting retranscribe` does,
        // nothing changes, and a name the user gives wins.
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.set_speaker_label(&id, "Remote 1", "Ana").unwrap();
        speaker_names::rerun_stored(&cli, &id, &["Pete Jackson".to_string()]).unwrap();
        let again = saved_speakers(&h);
        assert!(again
            .iter()
            .filter(|(s, _, _)| *s == AudioSource::Loopback)
            .all(|(_, k, n)| k == "Remote 1" && n == "Ana"));
        assert_eq!(
            speaker_names::stored_roster(&h.folder(), &["Pete Jackson".to_string()]).other(),
            Some("Ana Lee")
        );
    }

    /// The participant list outranks a title naming someone else.
    #[tokio::test]
    async fn the_roster_outranks_a_title_naming_someone_else() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("meeting-speakers.ndjson");
        let mut h = oversplit_harness(events.clone(), "Pete <> Chris").await;
        shared_event(&events, 500.0, Some(&["Ana Lee", "Pete Jackson"]));
        for chunk in 0..3 {
            shared_event(&events, chunk as f64 * 30_000.0 + 29_000.0, None);
            h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        }
        h.daemon.stop().await.unwrap();
        let saved = saved_speakers(&h);
        for (src, key, shown) in &saved {
            match src {
                AudioSource::Loopback => {
                    assert_eq!((key.as_str(), shown.as_str()), ("Remote 1", "Ana Lee"))
                }
                _ => assert_eq!((key.as_str(), shown.as_str()), ("You", "Pete Jackson")),
            }
        }
    }

    /// A third person who stays ends the 1:1: their voice is split off and
    /// not named after the other person.
    #[tokio::test]
    async fn a_third_person_joining_ends_the_one_on_one() {
        let dir = tempfile::tempdir().unwrap();
        let events = dir.path().join("meeting-speakers.ndjson");
        let mut h = oversplit_harness(events.clone(), "TPI checkpoint").await;
        shared_event(&events, 500.0, Some(&["Ana Lee", "Pete Jackson"]));
        for chunk in 0..4 {
            let start = chunk as f64 * 30_000.0;
            if chunk == 3 {
                shared_event(
                    &events,
                    start + 1_000.0,
                    Some(&["Ana Lee", "Ben Ode", "Pete Jackson"]),
                );
            }
            shared_event(&events, start + 29_000.0, None);
            h.pair(&[], &[(5.0, 7.0)]).await;
        }
        h.daemon.stop().await.unwrap();
        let saved = saved_speakers(&h);
        let shown: Vec<(&str, &str)> = saved
            .iter()
            .map(|(_, k, n)| (k.as_str(), n.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Remote 1", "Ana Lee"),
                ("Remote 1", "Ana Lee"),
                ("Remote 1", "Ana Lee"),
                ("Remote 4", "Remote 4"),
            ]
        );
    }

    /// Clusters each loopback chunk as the next new voice: Auto(0), then
    /// Auto(1), standing in for ECAPA hearing a second remote speaker.
    struct NewVoicePerChunk(AtomicU32);

    impl diarization::Diarizer for NewVoicePerChunk {
        fn diarize(
            &self,
            _samples: &[f32],
            _source: AudioSource,
            _chunk_start_ms: u64,
            segments: &[TranscriptSegment],
        ) -> Vec<diarization::DiarizedSegment> {
            let voice = self.0.fetch_add(1, Ordering::SeqCst);
            segments
                .iter()
                .map(|seg| diarization::DiarizedSegment {
                    speaker: diarization::SpeakerId::Auto(voice),
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    text: seg.text.clone(),
                    confidence: 0.8,
                })
                .collect()
        }

        fn name(&self) -> &'static str {
            "new-voice-per-chunk"
        }
    }

    /// Hybrid diarization calls the one remote voice "Remote". When a
    /// second voice speaks, earlier segments become "Remote 1", on disk
    /// and on the live feed, and a name given to "Remote" moves with them.
    #[tokio::test]
    async fn a_second_remote_voice_renames_the_first_everywhere() {
        let mut h = harness().await;
        h.daemon.diarizer = Some(Box::new(diarization::hybrid::HybridDiarizer::new(
            Box::new(NewVoicePerChunk(AtomicU32::new(0))),
        )));

        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.set_speaker_label(&id, "Remote", "Dana").unwrap();

        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;

        let mut events = Vec::new();
        while let Ok(event) = h.events.try_recv() {
            match event {
                MeetingEvent::SpeakerRenamed { from, to } => {
                    events.push(format!("rename {from} -> {to}"))
                }
                MeetingEvent::ChunkProcessed { segments, .. } => {
                    for s in segments {
                        events.push(s.speaker_key());
                    }
                }
                _ => {}
            }
        }
        // The rename reaches the live feed before the chunk that caused it.
        assert_eq!(
            events,
            vec![
                "You",
                "Remote",
                "rename Remote -> Remote 1",
                "You",
                "Remote 2"
            ]
        );

        cli.set_speaker_label(&id, "Remote 2", "Sam").unwrap();
        h.daemon.stop().await.unwrap();
        let speakers: Vec<(String, String)> = h
            .saved()
            .transcript
            .segments
            .iter()
            .map(|s| (s.speaker_key(), s.speaker_display()))
            .collect();
        let pairs = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        assert_eq!(
            speakers,
            pairs(&[
                ("You", "You"),
                ("Remote 1", "Dana"),
                ("You", "You"),
                ("Remote 2", "Sam"),
            ])
        );
    }

    /// Voices 0, 1, 1 for three loopback chunks, then decides after the
    /// third that voice 1 was voice 0 all along.
    struct SplitThenMerge(AtomicU32);

    impl diarization::Diarizer for SplitThenMerge {
        fn diarize(
            &self,
            _samples: &[f32],
            _source: AudioSource,
            _chunk_start_ms: u64,
            segments: &[TranscriptSegment],
        ) -> Vec<diarization::DiarizedSegment> {
            let call = self.0.fetch_add(1, Ordering::SeqCst);
            segments
                .iter()
                .map(|seg| diarization::DiarizedSegment {
                    speaker: diarization::SpeakerId::Auto(call.min(1)),
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    text: seg.text.clone(),
                    confidence: 0.8,
                })
                .collect()
        }

        fn merge_similar_speakers(&self) -> Vec<(diarization::SpeakerId, diarization::SpeakerId)> {
            if self.0.load(Ordering::SeqCst) == 3 {
                vec![(
                    diarization::SpeakerId::Auto(1),
                    diarization::SpeakerId::Auto(0),
                )]
            } else {
                Vec::new()
            }
        }

        fn name(&self) -> &'static str {
            "split-then-merge"
        }
    }

    /// One voice split in two (Pete's Chris meeting) is merged back: earlier
    /// lines and the chunk that triggered it both end up on the survivor,
    /// and the name Pete gave the survivor holds for all of them.
    #[tokio::test]
    async fn a_merged_speaker_takes_over_earlier_lines_and_keeps_the_survivors_name() {
        let mut h = harness().await;
        h.daemon.diarizer = Some(Box::new(diarization::hybrid::HybridDiarizer::new(
            Box::new(SplitThenMerge(AtomicU32::new(0))),
        )));
        h.pair(&[], &[(5.0, 7.0)]).await;
        h.pair(&[], &[(5.0, 7.0)]).await;
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.set_speaker_label(&id, "Remote 1", "Chris").unwrap();
        cli.set_speaker_label(&id, "Remote 2", "Chris?").unwrap();
        h.pair(&[], &[(5.0, 7.0)]).await;

        let mut events = Vec::new();
        while let Ok(event) = h.events.try_recv() {
            match event {
                MeetingEvent::SpeakerRenamed { from, to } => {
                    events.push(format!("rename {from} -> {to}"))
                }
                MeetingEvent::ChunkProcessed { segments, .. } => {
                    events.extend(segments.iter().map(|s| s.speaker_key()))
                }
                _ => {}
            }
        }
        assert_eq!(
            events.last().map(String::as_str),
            Some("Remote 1"),
            "{events:?}"
        );
        assert!(
            events.contains(&"rename Remote 2 -> Remote 1".to_string()),
            "{events:?}"
        );

        h.daemon.stop().await.unwrap();
        let speakers: Vec<(String, String)> = h
            .saved()
            .transcript
            .segments
            .iter()
            .map(|s| (s.speaker_key(), s.speaker_display()))
            .collect();
        assert_eq!(
            speakers,
            vec![("Remote 1".to_string(), "Chris".to_string()); 3]
        );
    }

    /// Voice 0 for the first loopback chunk, voice 1 after; after the third
    /// chunk it decides the first two chunks' lines were voice 0.
    #[derive(Default)]
    struct RelabelsEarlier {
        calls: AtomicU32,
        seen: std::sync::Mutex<Vec<u32>>,
    }

    impl diarization::Diarizer for RelabelsEarlier {
        fn diarize(
            &self,
            _samples: &[f32],
            _source: AudioSource,
            _chunk_start_ms: u64,
            segments: &[TranscriptSegment],
        ) -> Vec<diarization::DiarizedSegment> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            self.seen
                .lock()
                .unwrap()
                .extend(segments.iter().map(|s| s.id));
            segments
                .iter()
                .map(|seg| diarization::DiarizedSegment {
                    speaker: diarization::SpeakerId::Auto(call.min(1)),
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    text: seg.text.clone(),
                    confidence: 0.8,
                })
                .collect()
        }

        fn take_line_relabels(&self) -> Vec<(u32, diarization::SpeakerId)> {
            if self.calls.load(Ordering::SeqCst) != 3 {
                return Vec::new();
            }
            let seen = self.seen.lock().unwrap();
            seen[..2]
                .iter()
                .map(|&id| (id, diarization::SpeakerId::Auto(0)))
                .collect()
        }

        fn take_notice(&self) -> Option<String> {
            (self.calls.load(Ordering::SeqCst) == 3).then(|| "a fifth voice".to_string())
        }

        fn name(&self) -> &'static str {
            "relabels-earlier"
        }
    }

    /// A diarizer's relabel reaches lines already published, saved and
    /// live, except a line the user moved by hand.
    #[tokio::test]
    async fn relabels_update_earlier_lines_but_never_hand_moved_ones() {
        let mut h = harness().await;
        h.daemon.diarizer = Some(Box::new(diarization::hybrid::HybridDiarizer::new(
            Box::new(RelabelsEarlier::default()),
        )));
        h.pair(&[], &[(5.0, 7.0)]).await;
        h.pair(&[], &[(5.0, 7.0)]).await;
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        let first = h.saved().transcript.segments[0].id;
        cli.reassign_segment(&id, first, "Dana", false).unwrap();
        h.daemon.apply_segment_edits().await;
        while h.events.try_recv().is_ok() {}

        h.pair(&[], &[(5.0, 7.0)]).await;
        let mut updated = Vec::new();
        while let Ok(event) = h.events.try_recv() {
            if let MeetingEvent::SegmentUpdated { segment } = event {
                updated.push((segment.id, segment.speaker_key()));
            }
        }
        let second = h.saved().transcript.segments[1].id;
        assert_eq!(updated, vec![(second, "Remote 1".to_string())]);
        assert_eq!(
            h.daemon.take_diarization_notes(),
            vec!["a fifth voice".to_string()]
        );

        h.daemon.stop().await.unwrap();
        let speakers: Vec<(String, String)> = h
            .saved()
            .transcript
            .segments
            .iter()
            .map(|s| (s.speaker_key(), s.speaker_display()))
            .collect();
        let pair = |k: &str, d: &str| (k.to_string(), d.to_string());
        assert_eq!(
            speakers,
            vec![
                pair("Person 1", "Dana"),
                pair("Remote 1", "Remote 1"),
                pair("Remote 2", "Remote 2")
            ]
        );
    }

    /// Says it is Sortformer until its third chunk, then ECAPA.
    struct SwitchesAtThree(AtomicU32);

    impl diarization::Diarizer for SwitchesAtThree {
        fn diarize(
            &self,
            _samples: &[f32],
            _source: AudioSource,
            _chunk_start_ms: u64,
            segments: &[TranscriptSegment],
        ) -> Vec<diarization::DiarizedSegment> {
            self.0.fetch_add(1, Ordering::SeqCst);
            segments
                .iter()
                .map(|seg| diarization::DiarizedSegment {
                    speaker: diarization::SpeakerId::Auto(0),
                    start_ms: seg.start_ms,
                    end_ms: seg.end_ms,
                    text: seg.text.clone(),
                    confidence: 0.8,
                })
                .collect()
        }

        fn describe(&self) -> String {
            if self.0.load(Ordering::SeqCst) >= 3 {
                "ecapa after 5+ voices".to_string()
            } else {
                "sortformer".to_string()
            }
        }

        fn name(&self) -> &'static str {
            "switches-at-three"
        }
    }

    /// Status and meeting.json follow the diarizer when a crowded meeting
    /// hands its labels to ECAPA mid-meeting, reported once.
    #[tokio::test]
    async fn a_mid_meeting_diarizer_switch_reaches_status_and_the_record() {
        let mut h = harness_with(|c| {
            c.diarization = Some(diarization::DiarizationConfig {
                backend: "hybrid".to_string(),
                native: diarization::NativeDiarization {
                    sortformer: true,
                    ..Default::default()
                },
                ..Default::default()
            });
        })
        .await;
        h.daemon.diarizer = Some(Box::new(SwitchesAtThree(AtomicU32::new(0))));
        h.pair(&[], &[(5.0, 7.0)]).await;
        // The harness started on another diarizer: this one's name is news.
        assert_eq!(
            h.daemon.take_backend_change().as_deref(),
            Some("sortformer")
        );
        h.pair(&[], &[(5.0, 7.0)]).await;
        assert_eq!(h.daemon.take_backend_change(), None);
        h.pair(&[], &[(5.0, 7.0)]).await;
        assert_eq!(
            h.daemon.take_backend_change().as_deref(),
            Some("ecapa after 5+ voices")
        );
        assert_eq!(h.daemon.take_backend_change(), None, "reported once");
        let id = h.daemon.current_meeting_id().unwrap();
        let context = h.daemon.storage.get_context(&id).unwrap();
        assert_eq!(
            context.diarization.as_deref(),
            Some("ecapa after 5+ voices")
        );
    }

    /// A meeting titled `title`, hybrid-diarized with a new remote voice
    /// every chunk, run by a user named Pete Jackson.
    async fn titled_harness(title: &str) -> Harness {
        let dir = tempfile::TempDir::new().unwrap();
        let config = MeetingConfig {
            enabled: true,
            storage: StorageConfig {
                storage_path: dir.path().to_path_buf(),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            ..Default::default()
        };
        let (tx, events) = event_channel();
        let mut daemon = MeetingDaemon::for_test(
            config.clone(),
            Arc::new(CountingTranscriber(AtomicU32::new(0))),
            Some(Box::new(diarization::hybrid::HybridDiarizer::new(
                Box::new(NewVoicePerChunk(AtomicU32::new(0))),
            ))),
            tx,
        );
        daemon.me = Some(title_labels::Me::named(&["Pete Jackson"]));
        daemon.start(Some(title.to_string()), None).await.unwrap();
        Harness {
            daemon,
            config,
            events,
            _dir: dir,
        }
    }

    /// Each live line as "speaker key: name shown".
    fn live_names(events: &mut MeetingEventReceiver) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(event) = events.try_recv() {
            match event {
                MeetingEvent::ChunkProcessed { segments, .. } => out.extend(
                    segments
                        .iter()
                        .map(|s| format!("{}: {}", s.speaker_key(), s.speaker_display())),
                ),
                MeetingEvent::SegmentUpdated { segment } => out.push(format!(
                    "updated {}: {}",
                    segment.speaker_key(),
                    segment.speaker_display()
                )),
                _ => {}
            }
        }
        out
    }

    /// In a 1:1 every remote voice is the other person, so a voice the
    /// diarizer first hears mid-meeting is named on arrival, and kept on
    /// the one remote speaker rather than split off as a new one.
    #[tokio::test]
    async fn a_one_to_one_title_names_every_remote_voice_as_it_appears() {
        let mut h = titled_harness("Chris <> Pete weekly").await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.pair(&[], &[(5.0, 7.0)]).await;

        assert_eq!(
            live_names(&mut h.events),
            [
                "You: Pete Jackson",
                "Remote: Chris",
                "You: Pete Jackson",
                "Remote 1: Chris",
                "Remote 1: Chris",
            ]
        );
        h.daemon.stop().await.unwrap();
        let saved: Vec<(String, String)> = h
            .saved()
            .transcript
            .segments
            .iter()
            .map(|s| (s.speaker_key(), s.speaker_display()))
            .collect();
        let pairs = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        assert_eq!(
            saved,
            pairs(&[
                ("You", "Pete Jackson"),
                ("Remote 1", "Chris"),
                ("You", "Pete Jackson"),
                ("Remote 1", "Chris"),
                ("Remote 1", "Chris"),
            ])
        );
    }

    /// Retitling mid-call to a 1:1 title names the speakers already heard,
    /// on the live feed and on disk, and every voice heard from then on,
    /// but never a speaker named by hand.
    #[tokio::test]
    async fn retitling_mid_meeting_names_speakers_from_then_and_before() {
        let mut h = titled_harness("Zoom call").await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        assert_eq!(live_names(&mut h.events), ["You: You", "Remote: Remote"]);

        assert!(h.daemon.retitle("Pete <> Chad Bi-Weekly", None).await);
        assert_eq!(
            live_names(&mut h.events),
            ["updated You: Pete Jackson", "updated Remote: Chad"]
        );
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        assert_eq!(
            live_names(&mut h.events),
            ["You: Pete Jackson", "Remote 1: Chad"]
        );
        h.daemon.stop().await.unwrap();
        let saved = h.saved();
        assert_eq!(
            saved.metadata.title.as_deref(),
            Some("Pete <> Chad Bi-Weekly")
        );
        let names: Vec<String> = saved
            .transcript
            .segments
            .iter()
            .map(|s| s.speaker_display())
            .collect();
        assert_eq!(names, ["Pete Jackson", "Chad", "Pete Jackson", "Chad"]);
        let md = std::fs::read_to_string(h.folder().join("transcript.md")).unwrap();
        assert!(md.starts_with("# Pete <> Chad Bi-Weekly"), "{md}");
    }

    #[tokio::test]
    async fn retitling_keeps_hand_labels_and_the_link() {
        let mut h = titled_harness("Zoom call").await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.set_speaker_label(&id, "Remote", "Sam").unwrap();
        h.daemon.apply_segment_edits().await;
        let _ = live_names(&mut h.events);

        assert!(
            h.daemon
                .retitle("Pete / Chad", Some("https://zoom.us/j/9"))
                .await
        );
        assert_eq!(live_names(&mut h.events), ["updated You: Pete Jackson"]);
        h.daemon.stop().await.unwrap();
        let saved = h.saved();
        assert_eq!(saved.metadata.url.as_deref(), Some("https://zoom.us/j/9"));
        let names: Vec<String> = saved
            .transcript
            .segments
            .iter()
            .map(|s| s.speaker_display())
            .collect();
        assert_eq!(names, ["Pete Jackson", "Sam"]);
        // With no meeting running there is nothing to retitle.
        assert!(!h.daemon.retitle("Anything", None).await);
    }

    /// A name given by hand stays, on the speaker it was given to, while
    /// voices heard later still get the title's name.
    #[tokio::test]
    async fn a_hand_label_is_never_replaced_by_the_title() {
        let mut h = titled_harness("Pete / Chris").await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        // The second voice really is someone else, and the user says so.
        cli.set_speaker_label(&id, "Remote", "Sam").unwrap();
        cli.set_speaker_label(&id, "You", "PJ").unwrap();
        h.daemon.apply_segment_edits().await;

        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.daemon.stop().await.unwrap();
        let names: Vec<String> = h
            .saved()
            .transcript
            .segments
            .iter()
            .map(|s| s.speaker_display())
            .collect();
        assert_eq!(names, ["PJ", "Sam", "PJ", "Chris"]);
    }

    /// A title that is not two people, or that does not name the user,
    /// leaves every speaker as the diarizer named it.
    #[tokio::test]
    async fn other_titles_name_nobody() {
        for title in ["Q4 planning", "Andrew <> Chris", "Pete, Andrew, Sam sync"] {
            let mut h = titled_harness(title).await;
            h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
            assert_eq!(live_names(&mut h.events), ["You: You", "Remote: Remote"]);
        }
    }

    /// Off, a qualifying title changes nothing.
    #[tokio::test]
    async fn turned_off_the_title_names_nobody() {
        let dir = tempfile::TempDir::new().unwrap();
        let config = MeetingConfig {
            storage: StorageConfig {
                storage_path: dir.path().to_path_buf(),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            auto_label_from_title: false,
            ..Default::default()
        };
        title_labels::set_account_name_for_test(Some("Pete Jackson"));
        let (tx, _events) = event_channel();
        let mut app = crate::config::Config::default();
        app.whisper.model = "/nonexistent/ggml-model.bin".into();
        // Constructing the real daemon resolves the user only when on.
        let off = MeetingDaemon::new(
            config.clone(),
            &app,
            tx.clone(),
            Some(Arc::new(CountingTranscriber(AtomicU32::new(0)))),
        )
        .unwrap();
        assert!(off.me.is_none());
        let on = MeetingDaemon::new(
            MeetingConfig {
                auto_label_from_title: true,
                ..config
            },
            &app,
            tx,
            Some(Arc::new(CountingTranscriber(AtomicU32::new(0)))),
        )
        .unwrap();
        assert_eq!(on.me, Some(title_labels::Me::named(&["Pete Jackson"])));
    }

    /// `meeting.my_name` is who the title is matched against first, ahead
    /// of the account's full name, and it is the name your side gets.
    #[tokio::test]
    async fn my_name_wins_over_the_account_name_for_title_labels() {
        let dir = tempfile::TempDir::new().unwrap();
        title_labels::set_account_name_for_test(Some("Pete Jackson"));
        let (tx, _events) = event_channel();
        let mut app = crate::config::Config::default();
        app.whisper.model = "/nonexistent/ggml-model.bin".into();
        let daemon = MeetingDaemon::new(
            MeetingConfig {
                storage: StorageConfig {
                    storage_path: dir.path().to_path_buf(),
                    retain_audio: false,
                    max_meetings: 0,
                    my_name: Some("Peter".to_string()),
                },
                auto_label_from_title: true,
                ..Default::default()
            },
            &app,
            tx,
            Some(Arc::new(CountingTranscriber(AtomicU32::new(0)))),
        )
        .unwrap();
        let me = daemon.me.expect("the user is known");
        assert_eq!(me, title_labels::Me::named(&["Peter", "Pete Jackson"]));
        // "Peter <> Andrew" only matches through my_name.
        let labels = title_labels::labels_for("Peter <> Andrew", &me).unwrap();
        assert_eq!(
            (labels.you.as_str(), labels.other.as_str()),
            ("Peter", "Andrew")
        );
    }

    fn drain(events: &mut MeetingEventReceiver) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(event) = events.try_recv() {
            match event {
                MeetingEvent::SpeakerRenamed { from, to } => {
                    out.push(format!("rename {from} -> {to}"))
                }
                MeetingEvent::SegmentUpdated { segment } => out.push(format!(
                    "updated {} {} ({})",
                    segment.id,
                    segment.speaker_display(),
                    segment.speaker_key()
                )),
                MeetingEvent::ChunkProcessed { segments, .. } => out.extend(
                    segments
                        .iter()
                        .map(|s| format!("{} {}", s.id, s.speaker_key())),
                ),
                _ => {}
            }
        }
        out
    }

    /// `meeting reassign` mid-meeting: the daemon moves the line, publishes
    /// it, and neither the next chunk nor hybrid's rename moves it back.
    #[tokio::test]
    async fn a_line_reassigned_mid_meeting_stays_put() {
        let mut h = harness().await;
        h.daemon.diarizer = Some(Box::new(diarization::hybrid::HybridDiarizer::new(
            Box::new(NewVoicePerChunk(AtomicU32::new(0))),
        )));
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        drain(&mut h.events);

        // What the CLI does while the meeting records: store, don't rewrite.
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.reassign_segment(&id, 1, "Casey", false).unwrap();
        assert_eq!(h.daemon.apply_segment_edits().await, 1);
        assert_eq!(drain(&mut h.events), vec!["updated 1 Casey (Person 1)"]);

        // A second remote voice renames Remote; the moved line stays Casey.
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        assert_eq!(
            drain(&mut h.events),
            vec!["rename Remote -> Remote 1", "2 You", "3 Remote 2"]
        );
        h.daemon.stop().await.unwrap();

        let saved = h.saved();
        let line = &saved.transcript.segments[1];
        assert_eq!(line.id, 1);
        assert_eq!(line.speaker_display(), "Casey");
        assert_eq!(line.original_speaker.as_deref(), Some("Remote 1"));

        // --reset after stop gives it back to the renamed diarizer speaker.
        let back = cli.reset_segment_speaker(&id, 1, true).unwrap();
        assert_eq!(back.speaker_key(), "Remote 1");
    }

    /// `meeting label` mid-meeting: lines sent before the name get it too,
    /// published as updates so every view (and the hello backlog a reopened
    /// view starts from) shows it, even for a speaker who never speaks again.
    #[tokio::test]
    async fn a_label_given_mid_meeting_names_the_lines_already_sent() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        drain(&mut h.events);

        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.set_speaker_label(&id, "Remote", "Chris").unwrap();
        assert_eq!(h.daemon.apply_segment_edits().await, 1);
        assert_eq!(drain(&mut h.events), vec!["updated 1 Chris (Remote)"]);
        // Nothing left to name: a second pass publishes nothing.
        assert_eq!(h.daemon.apply_segment_edits().await, 0);

        // Lines after the name carry it as they are sent.
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.daemon.stop().await.unwrap();
        let saved = h.saved();
        let remote: Vec<_> = saved
            .transcript
            .segments
            .iter()
            .filter(|s| s.speaker_key() == "Remote")
            .map(|s| s.speaker_label.as_deref())
            .collect();
        assert_eq!(remote, vec![Some("Chris"), Some("Chris")]);
    }

    /// Naming a speaker who has many lines changes every one of them in a
    /// single call, and the only reader of the events is the daemon's event
    /// loop, the very task that awaits the call. So the call must return with
    /// nobody reading. When the channel was bounded (32 events in the daemon,
    /// 64 in this harness) it waited for room instead, and a live meeting
    /// froze: no more chunks, no dictation, no `meeting stop`.
    #[tokio::test]
    async fn naming_a_speaker_with_many_lines_never_waits_for_a_reader() {
        let mut h = harness().await;
        // Seven remote lines in each of ten chunks.
        let remote: Vec<(f32, f32)> = (0..7)
            .map(|i| (1.0 + 4.0 * i as f32, 3.0 + 4.0 * i as f32))
            .collect();
        for _ in 0..10 {
            h.pair(&[], &remote).await;
        }
        drain(&mut h.events);
        let lines = h
            .saved()
            .transcript
            .segments
            .iter()
            .filter(|s| s.speaker_key() == "Remote")
            .count();
        assert!(lines > 64, "only {lines} remote lines to name");

        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.set_speaker_label(&id, "Remote", "Chris").unwrap();
        // Nothing reads `h.events` while the edit is applied.
        let wait = std::time::Duration::from_secs(5);
        let changed = tokio::time::timeout(wait, h.daemon.apply_segment_edits())
            .await
            .expect("the edit waited for its events to be read: the daemon would hang here");
        assert_eq!(changed, lines);

        // The next command goes through, and every event is there to read.
        tokio::time::timeout(wait, h.daemon.pause())
            .await
            .expect("pause waited for the events to be read")
            .unwrap();
        let events: Vec<MeetingEvent> = std::iter::from_fn(|| h.events.try_recv().ok()).collect();
        assert_eq!(events.len(), lines + 1);
        assert!(events[..lines].iter().all(|event| matches!(
            event,
            MeetingEvent::SegmentUpdated { segment }
                if segment.speaker_label.as_deref() == Some("Chris")
        )));
        assert!(matches!(events[lines], MeetingEvent::Paused));
    }

    /// The same for chunks: the daemon works through a backlog of them, and
    /// flushes the tail at stop, before it reads any of their events.
    #[tokio::test]
    async fn a_backlog_of_chunks_never_waits_for_a_reader() {
        let mut h = harness().await;
        let wait = std::time::Duration::from_secs(5);
        for _ in 0..40 {
            let pair = h
                .daemon
                .process_pair(track(2.0, &[(0.5, 1.5)]), track(2.0, &[(0.5, 1.5)]));
            let error = tokio::time::timeout(wait, pair)
                .await
                .expect("a chunk waited for its events to be read");
            assert_eq!(error, None);
        }
        let chunks = std::iter::from_fn(|| h.events.try_recv().ok())
            .filter(|event| matches!(event, MeetingEvent::ChunkProcessed { .. }))
            .count();
        assert_eq!(chunks, 80);
    }

    /// A client offers "Restore original" from `original_speaker`; after a
    /// reset the published segment must not carry it.
    #[tokio::test]
    async fn a_reset_mid_meeting_publishes_the_line_without_original_speaker() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.reassign_segment(&id, 1, "Casey", false).unwrap();
        h.daemon.apply_segment_edits().await;
        cli.reset_segment_speaker(&id, 1, false).unwrap();
        h.daemon.apply_segment_edits().await;

        let updates: Vec<TranscriptSegment> = std::iter::from_fn(|| h.events.try_recv().ok())
            .filter_map(|e| match e {
                MeetingEvent::SegmentUpdated { segment } => Some(segment),
                _ => None,
            })
            .collect();
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0].original_speaker.as_deref(), Some("Remote"));
        let json = serde_json::to_value(&updates[1]).unwrap();
        assert_eq!(json["speaker_id"], "Remote");
        assert!(json.get("original_speaker").is_none(), "{json}");
    }

    #[tokio::test]
    async fn an_annotation_mid_meeting_is_published_and_kept() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        drain(&mut h.events);
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.annotate_segment(&id, 1, "check this", true, false)
            .unwrap();
        assert_eq!(h.daemon.apply_segment_edits().await, 1);

        let updated: Vec<TranscriptSegment> = std::iter::from_fn(|| h.events.try_recv().ok())
            .filter_map(|e| match e {
                MeetingEvent::SegmentUpdated { segment } => Some(segment),
                _ => None,
            })
            .collect();
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].id, 1);
        assert_eq!(
            updated[0].annotation,
            Some(SegmentAnnotation {
                text: "check this".to_string(),
                highlight: true
            })
        );

        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.daemon.stop().await.unwrap();
        assert!(h.saved().transcript.segments[1].annotation.is_some());
    }

    /// `meeting edit` and `meeting delete-line` mid-meeting: the daemon
    /// publishes them, and the next chunk and stop keep them.
    #[tokio::test]
    async fn edits_and_deletions_mid_meeting_are_published_and_kept() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0), (10.0, 12.0)], &[(5.0, 7.0)]).await;
        drain(&mut h.events);
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.edit_segment_text(&id, 0, "Corrected", false).unwrap();
        cli.delete_segment(&id, 2, false).unwrap();
        assert_eq!(h.daemon.apply_segment_edits().await, 2);

        let events: Vec<MeetingEvent> = std::iter::from_fn(|| h.events.try_recv().ok()).collect();
        assert_eq!(events.len(), 2);
        match &events[0] {
            MeetingEvent::SegmentUpdated { segment } => {
                assert_eq!(segment.id, 0);
                assert_eq!(segment.text, "Corrected");
                assert!(segment.original_text.is_some());
            }
            other => panic!("expected SegmentUpdated, got {other:?}"),
        }
        assert!(matches!(
            events[1],
            MeetingEvent::SegmentDeleted { segment_id: 2 }
        ));

        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.daemon.stop().await.unwrap();
        let saved = h.saved();
        assert_eq!(saved.transcript.segments[0].text, "Corrected");
        assert!(saved.transcript.segments.iter().all(|s| s.id != 2));
        assert_eq!(saved.transcript.segments.len(), 4);

        // --restore after stop brings it back.
        let back = cli.restore_segment(&id, 2, true).unwrap();
        assert!(!back.deleted);
        assert_eq!(h.saved().transcript.segments.len(), 5);
    }

    /// A restored line comes back to a live subscriber as segment_updated.
    #[tokio::test]
    async fn a_line_restored_mid_meeting_is_published_as_updated() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.delete_segment(&id, 1, false).unwrap();
        h.daemon.apply_segment_edits().await;
        drain(&mut h.events);
        cli.restore_segment(&id, 1, false).unwrap();
        assert_eq!(h.daemon.apply_segment_edits().await, 1);
        match h.events.try_recv().unwrap() {
            MeetingEvent::SegmentUpdated { segment } => {
                assert_eq!(segment.id, 1);
                assert!(!segment.deleted);
            }
            other => panic!("expected SegmentUpdated, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_line_moved_onto_a_speaker_follows_its_rename() {
        let mut h = harness().await;
        h.daemon.diarizer = Some(Box::new(diarization::hybrid::HybridDiarizer::new(
            Box::new(NewVoicePerChunk(AtomicU32::new(0))),
        )));
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        // The mic line was really the remote voice.
        cli.reassign_segment(&id, 0, "Remote", false).unwrap();
        h.daemon.apply_segment_edits().await;

        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        h.daemon.stop().await.unwrap();

        let keys: Vec<String> = h
            .saved()
            .transcript
            .segments
            .iter()
            .map(|s| s.speaker_key())
            .collect();
        assert_eq!(keys, vec!["Remote 1", "Remote 1", "You", "Remote 2"]);
    }

    /// What the daemon's dictation path does with a loaded model: transcribe
    /// on another thread while the meeting is mid-chunk.
    struct Shared {
        calls: AtomicU32,
        busy: std::sync::Mutex<()>,
    }

    impl Transcriber for Shared {
        fn short_clips_are_cheap(&self) -> bool {
            true
        }

        fn transcribe(&self, samples: &[f32]) -> std::result::Result<String, TranscribeError> {
            // Like the GGUF worker and the ONNX engines: one call at a time.
            let _turn = self.busy.lock().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(if samples.iter().any(|s| s.abs() > 0.05) {
                "words".to_string()
            } else {
                String::new()
            })
        }
    }

    fn meeting_config(dir: &tempfile::TempDir) -> MeetingConfig {
        MeetingConfig {
            enabled: true,
            storage: StorageConfig {
                storage_path: dir.path().to_path_buf(),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            ..Default::default()
        }
    }

    /// A4: a meeting handed dictation's transcriber uses that instance
    /// rather than loading another, and dictation keeps working on it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_resident_transcriber_serves_the_meeting_and_dictation_together() {
        let dir = tempfile::TempDir::new().unwrap();
        let shared = Arc::new(Shared {
            calls: AtomicU32::new(0),
            busy: std::sync::Mutex::new(()),
        });
        let resident: Arc<dyn Transcriber> = shared.clone();
        let (tx, mut events) = event_channel();
        // An app config whose engine cannot load here: proves no second load.
        let mut app = crate::config::Config::default();
        app.whisper.model = "/nonexistent/ggml-model.bin".into();
        let mut daemon =
            MeetingDaemon::new(meeting_config(&dir), &app, tx, Some(resident.clone())).unwrap();
        assert!(Arc::ptr_eq(daemon.transcriber.as_ref().unwrap(), &resident));
        daemon
            .start(
                Some("Shared".into()),
                Some("https://meet.example.com/x".into()),
            )
            .await
            .unwrap();

        // Dictation transcribes on its own thread while the meeting does.
        let dictation = {
            let resident = resident.clone();
            std::thread::spawn(move || {
                (0..20)
                    .map(|_| resident.transcribe(&[0.5; 1600]).unwrap())
                    .filter(|t| t == "words")
                    .count()
            })
        };
        for _ in 0..3 {
            daemon
                .process_pair(
                    track(30.0, &[(1.0, 3.0), (10.0, 12.0)]),
                    track(30.0, &[(5.0, 7.0)]),
                )
                .await;
        }
        assert_eq!(dictation.join().unwrap(), 20);
        daemon.stop().await.unwrap();

        let mut segments = 0;
        while let Ok(event) = events.try_recv() {
            if let MeetingEvent::ChunkProcessed { segments: s, .. } = event {
                segments += s.len();
            }
        }
        assert_eq!(segments, 9);
        assert_eq!(shared.calls.load(Ordering::SeqCst), 20 + 9);

        let saved = get_meeting(&meeting_config(&dir), "latest").unwrap();
        assert_eq!(
            saved.metadata.url.as_deref(),
            Some("https://meet.example.com/x")
        );
    }

    /// Without a resident transcriber the meeting loads its own: here the
    /// load fails, which is how this test sees it was attempted.
    #[tokio::test]
    async fn without_a_resident_transcriber_the_meeting_loads_its_own() {
        let dir = tempfile::TempDir::new().unwrap();
        let (tx, _events) = event_channel();
        let mut app = crate::config::Config::default();
        app.whisper.model = "/nonexistent/ggml-model.bin".into();
        app.whisper.on_demand_loading = false;
        assert!(MeetingDaemon::new(meeting_config(&dir), &app, tx, None).is_err());
    }

    #[tokio::test]
    async fn label_given_mid_meeting_survives_stop() {
        let mut h = harness().await;
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;

        // What `voxtype meeting label latest Remote Dana` does, from its own process.
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.set_speaker_label(&id, "Remote", "Dana").unwrap();

        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let mut live = Vec::new();
        while let Ok(event) = h.events.try_recv() {
            if let MeetingEvent::ChunkProcessed { segments, .. } = event {
                live.extend(segments);
            }
        }
        h.daemon.stop().await.unwrap();

        let speakers: Vec<String> = h
            .saved()
            .transcript
            .segments
            .iter()
            .map(|s| s.speaker_display())
            .collect();
        assert_eq!(speakers, vec!["You", "Dana", "You", "Dana"]);
        // Segments streamed after the label carry it too.
        assert_eq!(live.last().unwrap().speaker_display(), "Dana");
    }

    use assistant::summarize::SummaryEvent;

    /// Stop the harness meeting and run its auto-summary, returning the
    /// events it emitted.
    async fn stop_and_summarize(h: &mut Harness) -> (bool, Vec<SummaryEvent>) {
        let id = h.daemon.stop().await.unwrap();
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = events.clone();
        let ran = match h.daemon.auto_summary(id) {
            Some(job) => job.run(move |e| sink.lock().unwrap().push(e)).await,
            None => false,
        };
        let events = events.lock().unwrap().clone();
        (ran, events)
    }

    const SUMMARY_REPLY: &str = r#"{"overview": "A short test meeting.", "decisions": [],
        "action_items": [{"description": "Follow up", "owner": "Dana"}],
        "chapters": [{"start": "00:01", "title": "Start"}]}"#;

    #[tokio::test]
    async fn auto_summary_reports_summarizing_then_ready() {
        let sb = assistant::testing::Sandbox::new();
        sb.fake_claude();
        sb.allow("claude");
        sb.claude_replies(&[], SUMMARY_REPLY);
        let mut h = harness().await;
        h.daemon.assistant = Some(sb.settings());
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;
        let cli = MeetingStorage::open(h.config.storage.clone()).unwrap();
        let id = cli.resolve_meeting_id("latest").unwrap();
        cli.set_speaker_label(&id, "Remote", "Dana").unwrap();

        let (ran, events) = stop_and_summarize(&mut h).await;
        assert!(ran);
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(
            matches!(&events[0], SummaryEvent::Summarizing { meeting_id } if *meeting_id == id.to_string())
        );
        let SummaryEvent::Ready(outcome) = &events[1] else {
            panic!("{events:?}")
        };
        assert_eq!(outcome.agent, "claude");
        assert_eq!(
            outcome.summary.action_items[0].assignee.as_deref(),
            Some("Dana")
        );
        let md = std::fs::read_to_string(outcome.path.as_ref().unwrap()).unwrap();
        assert!(md.contains("A short test meeting."));
        assert!(
            sb.claude_stdin(0).contains("Dana: u1"),
            "{}",
            sb.claude_stdin(0)
        );

        let saved = h.saved();
        assert_eq!(saved.metadata.status, MeetingStatus::Completed);
        assert_eq!(saved.metadata.summary.unwrap().chapters[0].title, "Start");
    }

    #[tokio::test]
    async fn a_failing_agent_still_stops_cleanly() {
        let sb = assistant::testing::Sandbox::new();
        sb.fake_claude();
        sb.allow("claude");
        std::fs::write(sb.out().join("claude.fail"), "").unwrap();
        let mut h = harness().await;
        h.daemon.assistant = Some(sb.settings());
        h.pair(&[(1.0, 3.0)], &[(5.0, 7.0)]).await;

        let (ran, events) = stop_and_summarize(&mut h).await;
        assert!(ran);
        assert!(matches!(events[0], SummaryEvent::Summarizing { .. }));
        match &events[1] {
            SummaryEvent::Failed {
                code,
                message,
                backend,
                ..
            } => {
                assert_eq!(*code, "agent_failed");
                assert!(message.contains("Not logged in"), "{message}");
                assert_eq!(backend.as_deref(), Some("Claude"));
            }
            other => panic!("{other:?}"),
        }
        assert!(h.daemon.state().is_idle());
        let saved = h.saved();
        assert_eq!(saved.transcript.segments.len(), 2);
        assert_eq!(saved.metadata.status, MeetingStatus::Completed);
        assert!(saved.metadata.summary.is_none());
        assert!(!saved
            .metadata
            .storage_path
            .unwrap()
            .join(assistant::summarize::SUMMARY_FILE)
            .exists());
    }

    #[tokio::test]
    async fn auto_summary_waits_for_consent_and_honors_auto_false() {
        let sb = assistant::testing::Sandbox::new();
        sb.fake_claude();
        sb.claude_replies(&[], SUMMARY_REPLY);
        let mut h = harness().await;
        h.daemon.assistant = Some(sb.settings());
        h.pair(&[(1.0, 3.0)], &[]).await;
        let (ran, events) = stop_and_summarize(&mut h).await;
        assert!(!ran, "no consent, auto unset: off");
        assert!(events.is_empty());
        assert_eq!(sb.claude_calls(), 0);

        let mut h = harness().await;
        sb.allow("claude");
        let mut settings = sb.settings();
        settings.summary_auto = Some(false);
        h.daemon.assistant = Some(settings);
        let id = h.daemon.stop().await.unwrap();
        assert!(h.daemon.auto_summary(id).is_none());
    }

    /// The incident's microphone: a room at 0.002 and two sentences whose
    /// loudest 30 ms is 0.06 RMS, said while the call is quiet.
    fn incident_mic(seed: u32) -> Vec<f32> {
        silent_track::testing::track(30.0, 0.002, &[(3.0, 6.0, 0.06), (15.0, 18.0, 0.06)], seed)
    }

    /// The call at a normal level, speaking between the user's sentences.
    fn loud_call(seed: u32) -> Vec<f32> {
        silent_track::testing::track(30.0, 0.0, &[(8.0, 12.0, 0.3), (20.0, 25.0, 0.3)], seed)
    }

    fn speakers(h: &Harness) -> Vec<String> {
        h.saved()
            .transcript
            .segments
            .iter()
            .map(|s| s.speaker_display())
            .collect()
    }

    /// `vad_threshold = 0.11` against speech at 0.06: every microphone
    /// chunk fails the speech check and the user's side is missing. The
    /// meeting says so on the third such chunk, once.
    #[tokio::test]
    async fn a_microphone_under_the_threshold_is_raised_once_with_its_numbers() {
        let mut h = harness_with(|c| c.vad_threshold = 0.11).await;
        let mut raised = Vec::new();
        for chunk in 0..8 {
            h.daemon
                .process_pair(incident_mic(chunk), loud_call(100 + chunk))
                .await;
            for change in h.daemon.take_track_changes() {
                raised.push((chunk, change));
            }
            while h.events.try_recv().is_ok() {}
        }

        let lines = speakers(&h);
        assert_eq!(lines.len(), 16, "two lines from the call per chunk");
        assert!(
            lines.iter().all(|speaker| speaker == "Remote"),
            "nothing from the microphone: {lines:?}"
        );

        let [(
            2,
            silent_track::Change::Raised {
                track,
                announce: true,
            },
        )] = raised.as_slice()
        else {
            panic!("one notice, on the third chunk: {raised:?}");
        };
        assert_eq!(track.track, AudioSource::Microphone);
        assert_eq!(track.threshold, 0.11);
        assert!(
            (0.05..=0.062).contains(&track.level),
            "the level of the speech: {}",
            track.level
        );
        assert_eq!(h.daemon.silent_tracks(), std::slice::from_ref(track));
        assert!(!h.daemon.keeps_audio());
        let (_, body) = track.notification(h.daemon.keeps_audio(), None);
        assert!(
            body.contains("voxtype config set meeting.audio.vad_threshold 0.01"),
            "{body}"
        );
    }

    /// The fix the notice gives works: the same audio at the default
    /// threshold puts the user's lines in the transcript and raises nothing.
    #[tokio::test]
    async fn the_same_microphone_at_the_default_threshold_is_transcribed() {
        let mut h = harness().await;
        for chunk in 0..4 {
            h.daemon
                .process_pair(incident_mic(chunk), loud_call(100 + chunk))
                .await;
            assert_eq!(h.daemon.take_track_changes(), []);
            while h.events.try_recv().is_ok() {}
        }
        let lines = speakers(&h);
        assert_eq!(lines.iter().filter(|s| *s == "You").count(), 8, "{lines:?}");
        assert_eq!(h.daemon.silent_tracks(), []);
    }

    /// Someone who only listens, on speakers: the microphone holds the room
    /// and the call's echo, under the threshold. That is not their voice.
    #[tokio::test]
    async fn a_listener_whose_microphone_hears_the_call_is_not_raised() {
        let mut h = harness_with(|c| c.vad_threshold = 0.11).await;
        for chunk in 0..10 {
            let call = loud_call(100 + chunk);
            let mut mic = silent_track::testing::track(30.0, 0.002, &[], chunk);
            let delay = 16000 * 60 / 1000;
            for i in delay..mic.len() {
                mic[i] += call[i - delay] / 5.0;
            }
            h.daemon.process_pair(mic, call).await;
            assert_eq!(h.daemon.take_track_changes(), [], "chunk {chunk}");
            while h.events.try_recv().is_ok() {}
        }
        assert_eq!(h.daemon.silent_tracks(), []);
    }

    /// Both sides under the threshold: one notice each, however long the
    /// meeting runs, and a new meeting starts over.
    #[tokio::test]
    async fn each_track_is_raised_once_per_meeting() {
        let mut h = harness_with(|c| c.vad_threshold = 0.11).await;
        let quiet_call =
            |seed| silent_track::testing::track(30.0, 0.0005, &[(8.0, 12.0, 0.05)], seed);
        for meeting in 0..2 {
            let mut announced = Vec::new();
            for chunk in 0..12 {
                h.daemon
                    .process_pair(incident_mic(chunk), quiet_call(100 + chunk))
                    .await;
                for change in h.daemon.take_track_changes() {
                    match change {
                        silent_track::Change::Raised {
                            track,
                            announce: true,
                        } => announced.push((chunk, track.track)),
                        other => panic!("meeting {meeting}: {other:?}"),
                    }
                }
                while h.events.try_recv().is_ok() {}
            }
            assert_eq!(
                announced,
                [(2, AudioSource::Microphone), (2, AudioSource::Loopback)],
                "meeting {meeting}"
            );
            assert_eq!(h.daemon.silent_tracks().len(), 2);
            assert!(h.saved().transcript.segments.is_empty());

            h.daemon.stop().await.unwrap();
            h.daemon
                .start(Some("Next".to_string()), None)
                .await
                .unwrap();
            assert_eq!(h.daemon.silent_tracks(), [], "a new meeting starts clean");
        }
    }

    /// The user leans in and is heard: the condition clears with their
    /// first line.
    #[tokio::test]
    async fn a_raised_microphone_clears_when_its_lines_arrive() {
        let mut h = harness_with(|c| c.vad_threshold = 0.11).await;
        for chunk in 0..3 {
            h.daemon
                .process_pair(incident_mic(chunk), loud_call(100 + chunk))
                .await;
        }
        assert_eq!(h.daemon.take_track_changes().len(), 1);
        assert_eq!(h.daemon.silent_tracks().len(), 1);

        let loud_mic = silent_track::testing::track(30.0, 0.002, &[(3.0, 6.0, 0.3)], 9);
        h.daemon.process_pair(loud_mic, loud_call(109)).await;
        assert_eq!(
            h.daemon.take_track_changes(),
            [silent_track::Change::Cleared(AudioSource::Microphone)]
        );
        assert_eq!(h.daemon.silent_tracks(), []);
        assert!(speakers(&h).contains(&"You".to_string()));
    }

    #[test]
    fn test_meeting_config_default() {
        let config = MeetingConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.chunk_duration_secs, 30);
        assert_eq!(config.max_duration_mins, 180);
        assert_eq!(config.vad_threshold, 0.01);
    }

    #[test]
    fn test_meeting_state_transitions() {
        let state = MeetingState::Idle;
        assert!(state.is_idle());

        let state = MeetingState::start();
        assert!(state.is_active());

        let state = state.pause();
        assert!(state.is_paused());

        let state = state.resume();
        assert!(state.is_active());

        let state = state.stop();
        assert!(state.is_finalizing());

        let state = state.finalize();
        assert!(state.is_idle());
    }

    /// Issue #1300 end-to-end: a word-timed remote chunk containing an
    /// unpunctuated speaker handoff (< 500 ms pause) splits into two distinct
    /// transcript segments with unique IDs and accurate speaker labels.
    #[tokio::test]
    async fn meeting_daemon_splits_unpunctuated_remote_line_at_speaker_change() {
        use crate::transcribe::lines::{lines_from_words, TimedWord};
        use diarization::hybrid::HybridDiarizer;
        use diarization::sortformer::{tests::FakeStream, SortformerDiarizer};

        struct HandoffTranscriber;

        impl Transcriber for HandoffTranscriber {
            fn short_clips_are_cheap(&self) -> bool {
                true
            }

            fn transcribe(&self, _samples: &[f32]) -> std::result::Result<String, TranscribeError> {
                unreachable!("meeting chunks use transcribe_timed")
            }

            fn transcribe_timed(
                &self,
                _samples: &[f32],
            ) -> std::result::Result<Vec<crate::transcribe::TimedSegment>, TranscribeError>
            {
                let words = vec![
                    TimedWord {
                        text: "Can".into(),
                        start_secs: 0.2,
                        end_secs: 0.5,
                    },
                    TimedWord {
                        text: "you".into(),
                        start_secs: 0.52,
                        end_secs: 0.8,
                    },
                    TimedWord {
                        text: "deploy".into(),
                        start_secs: 0.82,
                        end_secs: 1.3,
                    },
                    TimedWord {
                        text: "today".into(),
                        start_secs: 1.32,
                        end_secs: 1.8,
                    },
                    TimedWord {
                        text: "yes".into(),
                        start_secs: 2.05,
                        end_secs: 2.4,
                    },
                    TimedWord {
                        text: "I".into(),
                        start_secs: 2.42,
                        end_secs: 2.6,
                    },
                    TimedWord {
                        text: "can".into(),
                        start_secs: 2.62,
                        end_secs: 3.0,
                    },
                ];
                Ok(lines_from_words(&words))
            }
        }

        let dir = tempfile::TempDir::new().unwrap();
        let config = MeetingConfig {
            enabled: true,
            chunk_duration_secs: 30,
            storage: StorageConfig {
                storage_path: dir.path().to_path_buf(),
                retain_audio: false,
                max_meetings: 0,
                my_name: None,
            },
            ..Default::default()
        };
        let stream = FakeStream::new(&[(0, 0, 1_900), (1, 2_000, 3_500)]);
        let diarizer = Box::new(HybridDiarizer::new(Box::new(SortformerDiarizer::new(
            Box::new(stream),
        ))));
        let (tx, _events) = event_channel();
        let mut daemon =
            MeetingDaemon::for_test(config, Arc::new(HandoffTranscriber), Some(diarizer), tx);
        daemon
            .start(Some("Deploy Sync".to_string()), None)
            .await
            .unwrap();

        let loopback = track(4.0, &[(0.0, 4.0)]);
        let mic = vec![0.0; loopback.len()];
        daemon.process_pair(mic, loopback).await;

        let meeting = daemon.current_meeting.as_ref().unwrap();
        let segs = &meeting.transcript.segments;
        assert_eq!(segs.len(), 2, "{segs:?}");
        assert_ne!(segs[0].id, segs[1].id);
        assert_eq!(segs[0].speaker_id.as_deref(), Some("Remote 1"));
        assert_eq!(segs[0].text, "Can you deploy today");
        assert_eq!(segs[1].speaker_id.as_deref(), Some("Remote 2"));
        assert_eq!(segs[1].text, "yes I can");
        assert!(segs[0].end_ms < segs[1].start_ms);
    }
}
