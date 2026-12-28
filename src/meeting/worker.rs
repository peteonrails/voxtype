//! A running meeting's chunk processing, on its own thread.
//!
//! Transcribing a pair of 30-second chunks, cleaning the microphone track
//! with GTCRN and diarizing take seconds. Done inline in the daemon's event
//! loop, they held up everything else: a dictation hotkey pressed during a
//! meeting waited for the chunk. [`MeetingWorker`] owns the
//! [`MeetingDaemon`] and processes pairs on a dedicated thread instead, so
//! the event loop only cuts chunks and hands them over.
//!
//! Ordering is the same as processing inline. Pairs are processed in the
//! order they were cut. Anything else the daemon does to the meeting goes
//! through [`MeetingWorker::lock`], which first waits for every pair handed
//! over before it: a pause, an edit or a stop therefore lands after the
//! audio cut before it, as it did when that audio was processed on the spot.
//!
//! At most [`MAX_PENDING_PAIRS`] pairs are waiting or in progress. When the
//! worker falls behind, [`MeetingWorker::try_submit`] gives the pair back and
//! the daemon keeps its audio buffered until there is room.

use super::{silent_track, MeetingDaemon, MeetingEvent, MeetingId, MeetingState};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::sync::{mpsc, watch, Mutex};

/// Pairs waiting for or in processing before the daemon stops handing more.
pub const MAX_PENDING_PAIRS: usize = 2;

/// Cleans the microphone track of a pair before it is transcribed.
pub type Enhancer = Arc<dyn Fn(&[f32]) -> Result<Vec<f32>, String> + Send + Sync>;

/// One chunk of each track covering the same stretch of time.
pub struct Pair {
    pub mic: Vec<f32>,
    pub loopback: Vec<f32>,
    /// Applied to `mic` on the worker thread, when the meeting uses one at
    /// the time the pair is cut.
    pub enhancer: Option<Enhancer>,
}

impl std::fmt::Debug for Pair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pair")
            .field("mic_samples", &self.mic.len())
            .field("loopback_samples", &self.loopback.len())
            .field("enhanced", &self.enhancer.is_some())
            .finish()
    }
}

/// What processing a pair found that the daemon tells the user about.
#[derive(Debug)]
pub struct PairOutcome {
    /// The first track that failed to transcribe, if one did
    pub error: Option<String>,
    /// Tracks that went silent in the transcript, or came back
    pub track_changes: Vec<silent_track::Change>,
    /// The tracks with sound and no lines after this pair
    pub silent_tracks: Vec<silent_track::SilentTrack>,
    /// Whether the meeting's audio is being kept
    pub keeps_audio: bool,
    /// The meeting the pair belongs to
    pub meeting_id: Option<MeetingId>,
    /// The pair's length per track as handed over, for dropping it from
    /// the meeting's spool
    pub mic_samples: usize,
    pub loopback_samples: usize,
    /// What the diarizer found for the user, such as a fifth remote voice
    pub diarization_notes: Vec<String>,
    /// The diarization backend, when it changed (a crowded meeting
    /// handing its labels to ECAPA)
    pub diarization_backend: Option<String>,
    pub speaker_names_status: Option<Option<super::speaker_names::Status>>,
}

/// What the event loop reads about the meeting every tick, without waiting
/// for a chunk in progress.
#[derive(Debug, Clone, Default)]
struct Status {
    state: MeetingState,
    meeting_id: Option<MeetingId>,
}

impl Status {
    fn of(daemon: &MeetingDaemon) -> Self {
        Self {
            state: daemon.state().clone(),
            meeting_id: daemon.current_meeting_id(),
        }
    }
}

struct Shared {
    /// `None` once [`MeetingWorker::shutdown`] took the meeting back.
    daemon: Mutex<Option<MeetingDaemon>>,
    status: StdMutex<Status>,
    /// Pairs handed over and not yet finished.
    pending: watch::Sender<usize>,
    jobs: StdMutex<Option<mpsc::UnboundedSender<Pair>>>,
    thread: StdMutex<Option<std::thread::JoinHandle<()>>>,
}

/// A running meeting and the thread that processes its audio. Clones share
/// the one meeting.
#[derive(Clone)]
pub struct MeetingWorker {
    shared: Arc<Shared>,
}

/// The meeting, locked for the daemon once every pair before it is done.
pub struct MeetingGuard<'a> {
    guard: tokio::sync::MutexGuard<'a, Option<MeetingDaemon>>,
    status: &'a StdMutex<Status>,
}

impl std::ops::Deref for MeetingGuard<'_> {
    type Target = MeetingDaemon;
    fn deref(&self) -> &MeetingDaemon {
        self.guard.as_ref().expect("meeting is running")
    }
}

impl std::ops::DerefMut for MeetingGuard<'_> {
    fn deref_mut(&mut self) -> &mut MeetingDaemon {
        self.guard.as_mut().expect("meeting is running")
    }
}

impl Drop for MeetingGuard<'_> {
    /// Whatever the daemon changed (a pause, a resume) shows in the next
    /// [`MeetingWorker::state`].
    fn drop(&mut self) {
        if let Some(daemon) = self.guard.as_ref() {
            *lock_status(self.status) = Status::of(daemon);
        }
    }
}

fn lock_status(status: &StdMutex<Status>) -> std::sync::MutexGuard<'_, Status> {
    status.lock().unwrap_or_else(|e| e.into_inner())
}

impl MeetingWorker {
    /// Take over `daemon` and start its processing thread. If the thread
    /// cannot start, the meeting comes back with the error.
    pub fn spawn(daemon: MeetingDaemon) -> Result<Self, Box<(std::io::Error, MeetingDaemon)>> {
        let events = daemon.event_sender();
        let (jobs_tx, jobs_rx) = mpsc::unbounded_channel();
        let (pending, _) = watch::channel(0);
        let shared = Arc::new(Shared {
            status: StdMutex::new(Status::of(&daemon)),
            daemon: Mutex::new(Some(daemon)),
            pending,
            jobs: StdMutex::new(Some(jobs_tx)),
            thread: StdMutex::new(None),
        });
        let spawned = std::thread::Builder::new()
            .name("voxtype-meeting".to_string())
            .spawn({
                let shared = shared.clone();
                move || run(shared, jobs_rx, events)
            });
        match spawned {
            Ok(thread) => {
                *shared.thread.lock().unwrap_or_else(|e| e.into_inner()) = Some(thread);
                Ok(Self { shared })
            }
            Err(e) => {
                let daemon = shared
                    .daemon
                    .try_lock()
                    .ok()
                    .and_then(|mut d| d.take())
                    .expect("no thread ever saw the meeting");
                Err(Box::new((e, daemon)))
            }
        }
    }

    /// The meeting's state as of the last pair or daemon change.
    pub fn state(&self) -> MeetingState {
        lock_status(&self.shared.status).state.clone()
    }

    /// The running meeting's ID.
    pub fn current_meeting_id(&self) -> Option<MeetingId> {
        lock_status(&self.shared.status).meeting_id
    }

    /// Whether the meeting is recording (not paused or stopped).
    pub fn is_active(&self) -> bool {
        lock_status(&self.shared.status).state.is_active()
    }

    /// Pairs handed over and not yet processed.
    pub fn pending(&self) -> usize {
        *self.shared.pending.borrow()
    }

    /// Hand a pair over unless [`MAX_PENDING_PAIRS`] are already pending,
    /// in which case it comes back for the caller to keep.
    pub fn try_submit(&self, pair: Pair) -> Result<(), Pair> {
        if self.pending() >= MAX_PENDING_PAIRS {
            return Err(pair);
        }
        self.send(pair)
    }

    /// Hand a pair over, waiting for room.
    pub async fn submit(&self, pair: Pair) {
        let mut pending = self.shared.pending.subscribe();
        let _ = pending.wait_for(|n| *n < MAX_PENDING_PAIRS).await;
        if self.send(pair).is_err() {
            tracing::error!("Meeting worker has stopped; a chunk of audio was not transcribed");
        }
    }

    fn send(&self, pair: Pair) -> Result<(), Pair> {
        let jobs = self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let Some(tx) = jobs.as_ref() else {
            return Err(pair);
        };
        // Counted before the worker can see it, so it can never count down
        // past zero.
        self.shared.pending.send_modify(|n| *n += 1);
        tx.send(pair).map_err(|e| {
            self.shared.pending.send_modify(|n| *n -= 1);
            e.0
        })
    }

    /// Wait until every pair handed over is processed.
    pub async fn quiesce(&self) {
        let mut pending = self.shared.pending.subscribe();
        let _ = pending.wait_for(|n| *n == 0).await;
    }

    /// The meeting, after every pair handed over before this call.
    pub async fn lock(&self) -> MeetingGuard<'_> {
        self.quiesce().await;
        MeetingGuard {
            guard: self.shared.daemon.lock().await,
            status: &self.shared.status,
        }
    }

    /// Finish every pending pair, stop the thread and give the meeting back.
    /// `None` when another clone already shut it down.
    pub async fn shutdown(&self) -> Option<MeetingDaemon> {
        self.quiesce().await;
        self.shared
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let thread = self
            .shared
            .thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(thread) = thread {
            if tokio::task::spawn_blocking(move || thread.join())
                .await
                .is_err()
            {
                tracing::warn!("Meeting worker thread did not exit cleanly");
            }
        }
        self.shared.daemon.lock().await.take()
    }
}

/// The worker thread: process pairs in order until the daemon hangs up.
fn run(
    shared: Arc<Shared>,
    mut jobs: mpsc::UnboundedReceiver<Pair>,
    events: super::MeetingEventSender,
) {
    // The pipeline's async parts (post-processing commands) run here, on a
    // runtime of the thread's own, so they never wait on the event loop.
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            tracing::error!("Meeting worker could not start a runtime: {}", e);
            return drain_unprocessed(&shared, &mut jobs, &events, &e.to_string());
        }
    };
    while let Some(pair) = jobs.blocking_recv() {
        let lengths = (pair.mic.len(), pair.loopback.len());
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            process(&shared, &runtime, pair)
        }))
        .unwrap_or_else(|panic| {
            let what = panic_message(&panic);
            tracing::error!("Meeting chunk processing panicked: {}", what);
            PairOutcome {
                error: Some(format!("Meeting chunk processing failed: {}", what)),
                track_changes: Vec::new(),
                silent_tracks: Vec::new(),
                keeps_audio: false,
                meeting_id: lock_status(&shared.status).meeting_id,
                mic_samples: 0,
                loopback_samples: 0,
                diarization_notes: Vec::new(),
                diarization_backend: None,
                speaker_names_status: None,
            }
        });
        let mut outcome = outcome;
        (outcome.mic_samples, outcome.loopback_samples) = lengths;
        let _ = events.send(MeetingEvent::PairProcessed(outcome));
        shared.pending.send_modify(|n| *n = n.saturating_sub(1));
    }
}

fn process(shared: &Shared, runtime: &tokio::runtime::Runtime, pair: Pair) -> PairOutcome {
    let Pair {
        mut mic,
        loopback,
        enhancer,
    } = pair;
    let mut mic_speech_checked = false;
    // Enhance mic audio with GTCRN if available (removes noise). The
    // energy gate is applied to the raw chunk first: enhancement can
    // lower a normal mic's level by several times, under the gate's
    // absolute RMS threshold, and whole chunks of speech were then
    // skipped. A chunk without speech is left as it is (and skipped by
    // the gate), which also saves its enhancement.
    if let Some(enhance) = enhancer.filter(|_| !mic.is_empty()) {
        let has_speech = {
            let guard = shared.daemon.blocking_lock();
            guard
                .as_ref()
                .is_some_and(|daemon| daemon.contains_speech(&mic))
        };
        if has_speech {
            match enhance(&mic) {
                Ok(mut enhanced) => {
                    tracing::debug!("GTCRN enhanced mic chunk ({} samples)", enhanced.len());
                    // The timeline advances by the samples handed over, so the
                    // cleaned track keeps the length it came in with.
                    enhanced.resize(mic.len(), 0.0);
                    mic = enhanced;
                    mic_speech_checked = true;
                }
                Err(e) => tracing::warn!("GTCRN enhancement failed, using raw mic: {}", e),
            }
        }
    }

    let mut guard = shared.daemon.blocking_lock();
    let Some(daemon) = guard.as_mut() else {
        return PairOutcome {
            error: None,
            track_changes: Vec::new(),
            silent_tracks: Vec::new(),
            keeps_audio: false,
            meeting_id: None,
            mic_samples: 0,
            loopback_samples: 0,
            diarization_notes: Vec::new(),
            diarization_backend: None,
            speaker_names_status: None,
        };
    };
    let error = runtime.block_on(daemon.process_pair_checked(mic, loopback, mic_speech_checked));
    let outcome = PairOutcome {
        error,
        track_changes: daemon.take_track_changes(),
        silent_tracks: daemon.silent_tracks(),
        keeps_audio: daemon.keeps_audio(),
        meeting_id: daemon.current_meeting_id(),
        mic_samples: 0,
        loopback_samples: 0,
        diarization_notes: daemon.take_diarization_notes(),
        diarization_backend: daemon.take_backend_change(),
        speaker_names_status: Some(daemon.speaker_names_status()),
    };
    *lock_status(&shared.status) = Status::of(daemon);
    outcome
}

/// Without a runtime nothing can be processed: report each pair as failed so
/// the user hears about it and the daemon is not left waiting.
fn drain_unprocessed(
    shared: &Shared,
    jobs: &mut mpsc::UnboundedReceiver<Pair>,
    events: &super::MeetingEventSender,
    why: &str,
) {
    while let Some(pair) = jobs.blocking_recv() {
        let _ = events.send(MeetingEvent::PairProcessed(PairOutcome {
            error: Some(format!("Meeting audio could not be processed: {}", why)),
            track_changes: Vec::new(),
            silent_tracks: Vec::new(),
            keeps_audio: false,
            meeting_id: lock_status(&shared.status).meeting_id,
            mic_samples: pair.mic.len(),
            loopback_samples: pair.loopback.len(),
            diarization_notes: Vec::new(),
            diarization_backend: None,
            speaker_names_status: None,
        }));
        shared.pending.send_modify(|n| *n = n.saturating_sub(1));
    }
}

fn panic_message(panic: &Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::TranscribeError;
    use crate::meeting::{
        diarization, event_channel, MeetingConfig, MeetingEventReceiver, StorageConfig,
    };
    use crate::transcribe::Transcriber;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc as std_mpsc;
    use std::time::Duration;

    /// Numbers each utterance "u0", "u1", ... When gated, every call waits
    /// for the test to release it first, standing in for a slow engine.
    struct Engine {
        next: AtomicU32,
        gate: Option<StdMutex<std_mpsc::Receiver<()>>>,
        panic_on: Option<u32>,
    }

    impl Transcriber for Engine {
        fn short_clips_are_cheap(&self) -> bool {
            true
        }

        fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
            if samples.iter().all(|s| s.abs() < 0.05) {
                return Ok(String::new());
            }
            if let Some(gate) = &self.gate {
                gate.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(20))
                    .expect("the test releases every call");
            }
            let n = self.next.fetch_add(1, Ordering::SeqCst);
            if self.panic_on == Some(n) {
                panic!("engine blew up");
            }
            Ok(format!("u{n}"))
        }
    }

    fn engine() -> Engine {
        Engine {
            next: AtomicU32::new(0),
            gate: None,
            panic_on: None,
        }
    }

    fn gated() -> (Engine, std_mpsc::Sender<()>) {
        let (tx, rx) = std_mpsc::channel();
        (
            Engine {
                gate: Some(StdMutex::new(rx)),
                ..engine()
            },
            tx,
        )
    }

    /// Ten seconds of microphone audio with one utterance in it.
    fn speech() -> Pair {
        let mut mic = vec![0.0f32; 10 * 16_000];
        for (i, s) in mic[16_000..6 * 16_000].iter_mut().enumerate() {
            *s = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin();
        }
        Pair {
            mic,
            loopback: Vec::new(),
            enhancer: None,
        }
    }

    async fn running(engine: Engine) -> (MeetingWorker, MeetingEventReceiver, tempfile::TempDir) {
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
        let (tx, mut events) = event_channel();
        let mut daemon = MeetingDaemon::for_test(
            config,
            Arc::new(engine),
            Some(Box::new(diarization::simple::SimpleDiarizer::new())),
            tx,
        );
        daemon.start(Some("Test".to_string()), None).await.unwrap();
        assert!(matches!(
            events.try_recv(),
            Ok(MeetingEvent::Started { .. })
        ));
        let worker = MeetingWorker::spawn(daemon).map_err(|f| f.0).unwrap();
        (worker, events, dir)
    }

    fn drain(events: &mut MeetingEventReceiver) -> Vec<MeetingEvent> {
        std::iter::from_fn(|| events.try_recv().ok()).collect()
    }

    /// "u0" for a chunk's lines, "done" for the end of a pair, in order.
    fn script(events: &[MeetingEvent]) -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match e {
                MeetingEvent::ChunkProcessed { segments, .. } => Some(
                    segments
                        .iter()
                        .map(|s| s.text.clone())
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                MeetingEvent::PairProcessed(outcome) => Some(match &outcome.error {
                    Some(error) => format!("failed: {error}"),
                    None => "done".to_string(),
                }),
                _ => None,
            })
            .collect()
    }

    /// The event loop hands a pair over and gets straight back to work: a
    /// slow chunk no longer holds up the hotkey.
    #[tokio::test]
    async fn the_caller_is_free_while_a_pair_is_processed() {
        let (engine, release) = gated();
        let (worker, mut events, _dir) = running(engine).await;

        assert!(worker.try_submit(speech()).is_ok());
        // Still blocked in the engine, yet everything here answers at once.
        assert!(worker.is_active());
        assert_eq!(worker.pending(), 1);
        assert!(
            tokio::time::timeout(Duration::from_millis(100), worker.quiesce())
                .await
                .is_err(),
            "the pair cannot be done before the engine is released"
        );

        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), worker.quiesce())
            .await
            .expect("the pair finishes once released");
        assert_eq!(script(&drain(&mut events)), vec!["u0", "done"]);
    }

    #[tokio::test]
    async fn at_most_two_pairs_wait_and_they_are_processed_in_order() {
        let (engine, release) = gated();
        let (worker, mut events, _dir) = running(engine).await;

        assert!(worker.try_submit(speech()).is_ok());
        assert!(worker.try_submit(speech()).is_ok());
        assert!(
            worker.try_submit(speech()).is_err(),
            "a third pair is handed back"
        );
        assert_eq!(worker.pending(), MAX_PENDING_PAIRS);

        release.send(()).unwrap();
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), worker.quiesce())
            .await
            .unwrap();
        let events = drain(&mut events);
        assert_eq!(script(&events), vec!["u0", "done", "u1", "done"]);
        let chunks: Vec<u32> = events
            .iter()
            .filter_map(|e| match e {
                MeetingEvent::ChunkProcessed { chunk_id, .. } => Some(*chunk_id),
                _ => None,
            })
            .collect();
        assert_eq!(chunks, vec![0, 1]);
    }

    /// Audio cut before a pause is transcribed, as when it was processed on
    /// the spot: a pause that overtook it would drop it as paused audio.
    #[tokio::test]
    async fn a_pause_lands_after_the_audio_cut_before_it() {
        let (engine, release) = gated();
        let (worker, mut events, _dir) = running(engine).await;
        worker.try_submit(speech()).unwrap();

        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            release.send(()).unwrap();
        });
        {
            let mut meeting = worker.lock().await;
            meeting.pause().await.unwrap();
            let lines: Vec<String> = meeting
                .current_meeting_mut()
                .unwrap()
                .transcript
                .segments
                .iter()
                .map(|s| s.text.clone())
                .collect();
            assert_eq!(lines, vec!["u0"]);
        }
        releaser.join().unwrap();
        assert!(worker.state().is_paused(), "the cached state follows");
        assert_eq!(script(&drain(&mut events)), vec!["u0", "done"]);
    }

    #[tokio::test]
    async fn a_panic_is_reported_and_the_next_pair_still_processed() {
        let (worker, mut events, _dir) = running(Engine {
            panic_on: Some(0),
            ..engine()
        })
        .await;
        worker.submit(speech()).await;
        worker.submit(speech()).await;
        tokio::time::timeout(Duration::from_secs(10), worker.quiesce())
            .await
            .unwrap();

        let script = script(&drain(&mut events));
        assert_eq!(script.len(), 3, "{script:?}");
        assert!(script[0].starts_with("failed:"), "{script:?}");
        assert!(script[0].contains("engine blew up"), "{script:?}");
        assert_eq!(&script[1..], ["u1", "done"]);
    }

    #[tokio::test]
    async fn shutdown_finishes_every_pair_and_gives_the_meeting_back() {
        let (worker, _events, _dir) = running(engine()).await;
        worker.submit(speech()).await;
        worker.submit(speech()).await;

        let mut daemon = worker.shutdown().await.expect("the meeting comes back");
        assert_eq!(
            daemon
                .current_meeting_mut()
                .unwrap()
                .transcript
                .segments
                .len(),
            2
        );
        daemon.stop().await.unwrap();

        assert!(worker.shutdown().await.is_none(), "only once");
        assert!(
            worker.try_submit(speech()).is_err(),
            "a stopped worker takes no more audio"
        );
    }
}
