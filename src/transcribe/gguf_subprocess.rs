//! Client for `voxtype-gguf-worker`, which runs transcribe.cpp GGUF models
//! (Cohere, Parakeet) in a separate process.
//!
//! transcribe.cpp and whisper-rs vendor colliding copies of ggml, so voxtype
//! never links transcribe.cpp; see `crates/gguf-worker/Cargo.toml` for the
//! measurements behind that. This client keeps the in-process engines'
//! behaviour otherwise:
//!
//! - The worker starts when the transcriber is constructed, so the daemon still
//!   loads the model at startup unless `on_demand_loading` defers construction,
//!   and a bad model path still fails at that point rather than mid-recording.
//! - The worker is long-lived and keeps the model resident across recordings.
//! - A worker that dies is replaced on the next `prepare()` or `transcribe()`.

use super::lines::{lines_from_words, TimedWord};
use super::{TimedSegment, Transcriber};
use crate::config::{CohereConfig, Config, GgufConfig, ParakeetConfig};
use crate::error::TranscribeError;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const READY_SIGNAL: &str = "READY";
const WORKER_BIN: &str = "voxtype-gguf-worker";

#[derive(Debug, PartialEq, Eq)]
enum Health {
    Serving,
    Broken,
}

struct Worker {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    /// The `gguf_backend` it was started with
    backend: String,
}

const WORKER_GRACEFUL_SHUTDOWN: std::time::Duration = std::time::Duration::from_secs(2);

impl Drop for Worker {
    fn drop(&mut self) {
        // Close stdin first so the worker observes EOF and drops its native
        // backend cleanly (releasing GPU/NPU sessions and FastRPC/Vulkan
        // mappings) before falling back to SIGKILL if it wedges.
        drop(self.stdin.take());
        let deadline = std::time::Instant::now() + WORKER_GRACEFUL_SHUTDOWN;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => return,
                Ok(None) if std::time::Instant::now() >= deadline => break,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct GgufSubprocessTranscriber {
    /// `--engine` value and config section name, e.g. "parakeet".
    engine: &'static str,
    /// Display name for messages, e.g. "Parakeet".
    name: &'static str,
    /// The engine's config section, model path already resolved.
    config_json: String,
    worker: Mutex<Option<Worker>>,
    /// The worker runs on the CPU only because a GPU crash quarantined it,
    /// so it moves back once the quarantine ends.
    quarantined: AtomicBool,
}

impl GgufSubprocessTranscriber {
    pub fn cohere(config: &CohereConfig) -> Result<Self, TranscribeError> {
        // Validate chunking here so the error reads the same as the ONNX path's.
        crate::transcribe::cohere_chunking::CohereChunking::new(config)?;
        let mut config = config.clone();
        config.model = resolve_model(&config.model)?;
        Self::start("cohere", "Cohere", serialize(&config)?)
    }

    pub fn parakeet(config: &ParakeetConfig) -> Result<Self, TranscribeError> {
        // Streaming runs on parakeet-rs's cache-aware ONNX pipeline. Loading the
        // GGUF in batch mode instead would quietly drop the live partials the
        // user asked for.
        if config.streaming {
            return Err(TranscribeError::ConfigError(
                "[parakeet] streaming = true needs an ONNX streaming model; GGUF models \
                 run in batch mode only. Set streaming = false, or use an ONNX model \
                 such as parakeet-unified-en-0.6b"
                    .to_string(),
            ));
        }
        let mut config = config.clone();
        config.model = resolve_model(&config.model)?;
        Self::start("parakeet", "Parakeet", serialize(&config)?)
    }

    pub fn generic(config: &GgufConfig) -> Result<Self, TranscribeError> {
        crate::model_selection::validate_gguf_choice(
            &config.model,
            &config.architecture,
            &config.language,
            config.streaming,
        )
        .map_err(TranscribeError::ConfigError)?;
        let mut config = config.clone();
        config.model = resolve_model(&config.model)?;
        Self::start("gguf", "GGUF", serialize(&config)?)
    }

    fn start(
        engine: &'static str,
        name: &'static str,
        config_json: String,
    ) -> Result<Self, TranscribeError> {
        let this = Self {
            engine,
            name,
            config_json,
            worker: Mutex::new(None),
            quarantined: AtomicBool::new(false),
        };
        let start = std::time::Instant::now();
        *this.lock()? = Some(this.spawn()?);
        tracing::info!(
            "{} GGUF worker ready in {:.2}s",
            name,
            start.elapsed().as_secs_f32()
        );
        Ok(this)
    }

    /// The worker, even after a panic while it was held: that worker may be
    /// mid-request, so it is replaced rather than reused (#643).
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Option<Worker>>, TranscribeError> {
        Ok(self.worker.lock().unwrap_or_else(|poisoned| {
            let mut worker = poisoned.into_inner();
            *worker = None;
            self.worker.clear_poison();
            worker
        }))
    }

    /// The backend to start a worker with: the configured one, or the CPU
    /// while a GPU crash keeps the GPU off.
    fn backend_for_spawn(&self) -> (String, String) {
        let requested = requested_backend(&self.config_json);
        if uses_gpu(&requested) {
            if let Some(reason) = crate::gpu_quarantine::cpu_reason() {
                tracing::warn!(
                    "{}; starting the {} GGUF worker on the CPU",
                    reason,
                    self.name
                );
                self.quarantined.store(true, Ordering::SeqCst);
                return ("cpu".to_string(), with_backend(&self.config_json, "cpu"));
            }
        }
        self.quarantined.store(false, Ordering::SeqCst);
        (requested, self.config_json.clone())
    }

    /// Record a GPU strike when `child` died of a crash while on a GPU
    /// backend. Returns what the user should know about the GPU now.
    fn note_crash(&self, child: &mut Child, backend: &str, phase: &str) -> Option<String> {
        if !uses_gpu(backend) {
            return None;
        }
        let signal = crash_signal(child)?;
        let verdict = crate::gpu_quarantine::record_crash(
            "gguf",
            &format!("{backend} (GGUF worker)"),
            phase,
            &format!(
                "the {} GGUF worker was killed by signal {signal}",
                self.name
            ),
        );
        match verdict {
            crate::gpu_quarantine::Verdict::Cpu(q) => Some(q.summary(unix_now())),
            crate::gpu_quarantine::Verdict::Gpu => None,
        }
    }

    fn spawn(&self) -> Result<Worker, TranscribeError> {
        let path = worker_path();
        let (backend, config_json) = self.backend_for_spawn();
        let mut child = Command::new(&path)
            .arg("--engine")
            .arg(self.engine)
            .arg("--config-json")
            .arg(&config_json)
            // The worker reports the backend transcribe.cpp actually bound
            // (Vulkan, or a CPU fallback) here, for `voxtype status`. Workers
            // that predate this ignore it.
            .env(
                crate::status_json::GGUF_STATUS_ENV,
                Config::runtime_dir().join(crate::status_json::GGUF_STATUS_FILE),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| {
                TranscribeError::InitFailed(format!(
                    "Cannot start {}: {e}. It ships alongside voxtype; reinstall voxtype \
                     if it is missing, or set VOXTYPE_GGUF_WORKER to its path.",
                    path.display()
                ))
            })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            TranscribeError::InitFailed(format!("GGUF worker {} stdin unavailable", path.display()))
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            TranscribeError::InitFailed(format!(
                "GGUF worker {} stdout unavailable",
                path.display()
            ))
        })?;
        let mut stdout = BufReader::new(stdout);

        let mut line = String::new();
        let read = stdout.read_line(&mut line).map_err(|e| {
            TranscribeError::InitFailed(format!(
                "{} GGUF worker {} did not start: {e}",
                self.name,
                path.display()
            ))
        })?;
        if line.trim() == READY_SIGNAL {
            self.publish_acceleration(child.id());
            return Ok(Worker {
                child,
                stdin: Some(stdin),
                stdout,
                backend,
            });
        }

        if read == 0 {
            let gpu = self.note_crash(&mut child, &backend, "load");
            let _ = child.wait();
            return Err(TranscribeError::InitFailed(format!(
                "{} GGUF worker {} exited before loading the model; its output is in the log above{}",
                self.name,
                path.display(),
                gpu.map(|g| format!(". {g}")).unwrap_or_default()
            )));
        }
        let _ = child.kill();
        let _ = child.wait();
        // The worker reports a load failure as a protocol line in place of READY.
        Err(protocol_error(&line)
            .map(|error| name_initializing_worker(error, &path))
            .unwrap_or_else(|| {
                TranscribeError::InitFailed(format!(
                    "{} GGUF worker {} sent {line:?} instead of {READY_SIGNAL}",
                    self.name,
                    path.display()
                ))
            }))
    }

    /// Publish what the worker bound for `voxtype info accel`. The worker
    /// wrote its report before READY; the daemon's journal never sees it,
    /// because it logs under its own PID.
    fn publish_acceleration(&self, worker_pid: u32) {
        let Ok(config) = serde_json::from_str::<serde_json::Value>(&self.config_json) else {
            return;
        };
        let (Some(model), Some(backend)) =
            (config["model"].as_str(), config["gguf_backend"].as_str())
        else {
            return;
        };
        crate::setup::accel::publish_gguf_worker(self.engine, model, backend, worker_pid);
    }

    /// One request. The error side carries whether the worker is still usable:
    /// a failure it reported cleanly leaves it serving, while a broken pipe or
    /// an unreadable reply means it has to be replaced.
    fn run(
        &self,
        worker: &mut Worker,
        samples: &[f32],
    ) -> Result<Reply, (TranscribeError, Health)> {
        let broken = |e: TranscribeError| (e, Health::Broken);
        let pipe = |e: std::io::Error| {
            broken(TranscribeError::InferenceFailed(format!(
                "{} GGUF worker pipe: {e}",
                self.name
            )))
        };
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let stdin = worker.stdin.as_mut().ok_or_else(|| {
            broken(TranscribeError::InferenceFailed(format!(
                "{} GGUF worker stdin closed",
                self.name
            )))
        })?;
        stdin
            .write_all(&(samples.len() as u32).to_le_bytes())
            .and_then(|()| stdin.write_all(&bytes))
            .and_then(|()| stdin.flush())
            .map_err(pipe)?;

        let mut line = String::new();
        if worker.stdout.read_line(&mut line).map_err(pipe)? == 0 {
            return Err(broken(TranscribeError::InferenceFailed(format!(
                "{} GGUF worker exited mid-transcription; its output is in the log above",
                self.name
            ))));
        }
        let response: serde_json::Value = serde_json::from_str(&line).map_err(|e| {
            broken(TranscribeError::InferenceFailed(format!(
                "{} GGUF worker sent an unreadable response ({e}): {line:?}",
                self.name
            )))
        })?;
        if response["ok"].as_bool() == Some(true) {
            return Ok(Reply::from_json(&response));
        }
        Err(match protocol_error(&line) {
            Some(e) => (e, Health::Serving),
            None => broken(TranscribeError::InferenceFailed(format!(
                "{} GGUF worker sent a malformed failure: {line:?}",
                self.name
            ))),
        })
    }
}

impl Transcriber for GgufSubprocessTranscriber {
    fn short_clips_are_cheap(&self) -> bool {
        true
    }

    fn prepare(&self) {
        let Ok(mut guard) = self.lock() else { return };
        // Back to the GPU once a crash's quarantine is over.
        if self.quarantined.load(Ordering::SeqCst) && crate::gpu_quarantine::verdict().allows_gpu()
        {
            tracing::info!(
                "GPU quarantine is over; restarting the {} GGUF worker",
                self.name
            );
            *guard = None;
        }
        let alive = guard
            .as_mut()
            .is_some_and(|w| matches!(w.child.try_wait(), Ok(None)));
        if alive {
            return;
        }
        match self.spawn() {
            Ok(worker) => *guard = Some(worker),
            Err(e) => tracing::warn!("{} GGUF worker restart failed: {e}", self.name),
        }
    }

    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        Ok(self.request(samples)?.text)
    }

    /// A line per sentence from the worker's word times when it sends them
    /// (Parakeet GGUF in one pass); otherwise, from Cohere's GGUF, a windowed
    /// pass or a worker that predates word times, one line over the clip.
    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        Ok(self.request(samples)?.lines(samples.len() as f32 / 16000.0))
    }
}

impl GgufSubprocessTranscriber {
    fn request(&self, samples: &[f32]) -> Result<Reply, TranscribeError> {
        if samples.is_empty() {
            return Ok(Reply::default());
        }
        let mut guard = self.lock()?;
        if guard.is_none() {
            *guard = Some(self.spawn()?);
        }
        let worker = guard.as_mut().expect("worker present");
        match self.run(worker, samples) {
            Ok(reply) => Ok(reply),
            Err((e, Health::Serving)) => Err(e),
            Err((e, Health::Broken)) => {
                let backend = worker.backend.clone();
                let gpu = self.note_crash(&mut worker.child, &backend, "transcribe");
                *guard = None;
                Err(match gpu {
                    Some(gpu) => TranscribeError::InferenceFailed(format!("{e}. {gpu}")),
                    None => e,
                })
            }
        }
    }
}

/// A worker's answer: the text, and its words' times when it sent them.
#[derive(Debug, Default, PartialEq)]
struct Reply {
    text: String,
    words: Vec<TimedWord>,
}

impl Reply {
    /// `{"ok":true,"text":..}`, with `"words":[{"text","t0","t1"}]` (ms) from
    /// a worker that times them. A malformed word row is skipped.
    fn from_json(response: &serde_json::Value) -> Self {
        let words = response["words"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(|w| {
                        Some(TimedWord {
                            text: w["text"].as_str()?.to_string(),
                            start_secs: w["t0"].as_i64()? as f32 / 1000.0,
                            end_secs: w["t1"].as_i64()? as f32 / 1000.0,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            text: response["text"].as_str().unwrap_or_default().to_string(),
            words,
        }
    }

    /// Meeting lines for a clip of `duration_secs`: by the word rules when
    /// there are words, else the text as one line over the clip.
    fn lines(self, duration_secs: f32) -> Vec<TimedSegment> {
        let lines = lines_from_words(&self.words);
        if !lines.is_empty() {
            return lines;
        }
        let text = self.text.trim();
        if text.is_empty() {
            return Vec::new();
        }
        vec![TimedSegment {
            text: text.to_string(),
            start_secs: 0.0,
            end_secs: duration_secs,
        }]
    }
}

/// Resolve a bare model name against the models directory, the same way the
/// in-process engines did, and fail here if the file is missing so the error
/// names the path the user configured.
/// The `gguf_backend` a worker config asks for ("auto" when absent).
fn requested_backend(config_json: &str) -> String {
    serde_json::from_str::<serde_json::Value>(config_json)
        .ok()
        .and_then(|v| v["gguf_backend"].as_str().map(str::to_string))
        .unwrap_or_else(|| "auto".to_string())
}

/// Whether a backend may run on a GPU. "auto" may.
fn uses_gpu(backend: &str) -> bool {
    !matches!(backend.trim(), "cpu" | "cpu_accel")
}

/// The worker config with its `gguf_backend` replaced.
fn with_backend(config_json: &str, backend: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(config_json) {
        Ok(mut value) => {
            value["gguf_backend"] = serde_json::Value::from(backend);
            value.to_string()
        }
        Err(_) => config_json.to_string(),
    }
}

/// The signal a dead worker was killed by, when it is one a crashing driver
/// raises (not a kill the daemon or the OOM killer sent).
fn crash_signal(child: &mut Child) -> Option<i32> {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        let signal = child.wait().ok()?.signal()?;
        [libc::SIGSEGV, libc::SIGABRT, libc::SIGBUS, libc::SIGFPE]
            .contains(&signal)
            .then_some(signal)
    }
    #[cfg(not(unix))]
    {
        let _ = child;
        None
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn resolve_model(model: &str) -> Result<String, TranscribeError> {
    let path = crate::model_selection::model_path_in(&Config::models_dir(), model);
    std::fs::metadata(&path)
        .map_err(|e| TranscribeError::ModelNotFound(format!("{}: {e}", path.display())))?;
    Ok(path.to_string_lossy().into_owned())
}

fn serialize<T: serde::Serialize>(config: &T) -> Result<String, TranscribeError> {
    serde_json::to_string(config)
        .map_err(|e| TranscribeError::InitFailed(format!("Cannot serialize GGUF config: {e}")))
}

/// Rebuild the voxtype error a worker reported as `{"ok":false,"kind":..,"error":..}`.
fn protocol_error(line: &str) -> Option<TranscribeError> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    if value["ok"].as_bool() != Some(false) {
        return None;
    }
    let msg = value["error"]
        .as_str()
        .unwrap_or("unknown error")
        .to_string();
    Some(match value["kind"].as_str() {
        Some("model_not_found") => TranscribeError::ModelNotFound(msg),
        Some("init_failed") => TranscribeError::InitFailed(msg),
        Some("config_error") => TranscribeError::ConfigError(msg),
        _ => TranscribeError::InferenceFailed(msg),
    })
}

fn name_initializing_worker(error: TranscribeError, path: &Path) -> TranscribeError {
    let context = |message| {
        format!(
            "GGUF worker {} failed to initialize: {message}",
            path.display()
        )
    };
    match error {
        TranscribeError::InitFailed(message) => TranscribeError::InitFailed(context(message)),
        TranscribeError::ModelNotFound(message) => TranscribeError::ModelNotFound(context(message)),
        TranscribeError::ConfigError(message) => TranscribeError::ConfigError(context(message)),
        TranscribeError::InferenceFailed(message) => {
            TranscribeError::InferenceFailed(context(message))
        }
        other => other,
    }
}

/// `VOXTYPE_GGUF_WORKER` if set, else the variant worker beside the running
/// executable, then the generic worker beside it, else whatever `PATH` finds.
pub(crate) fn worker_path() -> PathBuf {
    select_worker_path(
        std::env::var_os("VOXTYPE_GGUF_WORKER").as_deref(),
        std::env::current_exe().ok().as_deref(),
    )
}

/// Whether the worker [`worker_path`] resolves to exists and is executable,
/// directly or through `PATH`. A package can ship the GGUF client without the
/// worker beside it (a repackaging that dropped the `.gguf-worker` files), and
/// then every GGUF model fails to start.
pub(crate) fn worker_available() -> bool {
    worker_reachable(&worker_path())
}

/// An absolute path must be an executable file; a bare name is looked up on
/// `PATH`, as spawning it would.
fn worker_reachable(path: &Path) -> bool {
    which::which(path).is_ok()
}

fn select_worker_path(worker_override: Option<&OsStr>, executable: Option<&Path>) -> PathBuf {
    if let Some(path) = worker_override {
        return PathBuf::from(path);
    }

    executable
        .and_then(worker_beside_executable)
        .unwrap_or_else(|| PathBuf::from(WORKER_BIN))
}

fn worker_beside_executable(executable: &Path) -> Option<PathBuf> {
    // Linux current_exe() already resolves /proc/self/exe, but canonicalizing
    // here keeps the selection rule correct for callers and makes it explicit
    // that a `voxtype` symlink selects the real binary's variant.
    let resolved = executable
        .canonicalize()
        .unwrap_or_else(|_| executable.to_path_buf());
    let directory = resolved.parent()?;
    let executable_name = resolved.file_name()?.to_str()?;

    if executable_name != WORKER_BIN {
        if let Some(variant) = executable_name.strip_prefix("voxtype-") {
            let variant_worker = directory.join(format!("{WORKER_BIN}-{variant}"));
            if variant_worker.exists() {
                return Some(variant_worker);
            }
        }
    }

    let generic_worker = directory.join(WORKER_BIN);
    generic_worker.exists().then_some(generic_worker)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path) {
        std::fs::write(path, []).unwrap();
    }

    #[test]
    fn a_missing_model_fails_before_spawning_and_names_the_path() {
        let config = ParakeetConfig {
            model: "/nonexistent/voxtype/parakeet.gguf".into(),
            ..ParakeetConfig::default()
        };
        let err = GgufSubprocessTranscriber::parakeet(&config).err().unwrap();
        assert!(matches!(err, TranscribeError::ModelNotFound(_)), "{err}");
        assert!(err
            .to_string()
            .contains("/nonexistent/voxtype/parakeet.gguf"));
    }

    #[test]
    fn streaming_with_a_gguf_model_is_a_config_error() {
        let config = ParakeetConfig {
            model: "/nonexistent/voxtype/parakeet.gguf".into(),
            streaming: true,
            ..ParakeetConfig::default()
        };
        let err = GgufSubprocessTranscriber::parakeet(&config).err().unwrap();
        assert!(matches!(err, TranscribeError::ConfigError(_)), "{err}");
    }

    #[test]
    fn invalid_cohere_chunking_is_rejected_before_spawning() {
        let config = CohereConfig {
            model: "/nonexistent/voxtype/cohere.gguf".into(),
            max_chunk_secs: 99,
            ..CohereConfig::default()
        };
        let err = GgufSubprocessTranscriber::cohere(&config).err().unwrap();
        assert!(matches!(err, TranscribeError::ConfigError(_)), "{err}");
    }

    /// A worker that times words sends them; one that predates word times
    /// (or runs Cohere, which has none) sends text only and the meeting
    /// gets one line over the clip, as before.
    #[test]
    fn the_backend_can_be_swapped_for_the_cpu() {
        let config = r#"{"model":"m.gguf","gguf_backend":"vulkan","threads":4}"#;
        assert_eq!(requested_backend(config), "vulkan");
        let cpu = with_backend(config, "cpu");
        assert_eq!(requested_backend(&cpu), "cpu");
        assert!(cpu.contains("\"threads\":4"), "{cpu}");
        assert_eq!(requested_backend(r#"{"model":"m"}"#), "auto");
        assert!(uses_gpu("auto") && uses_gpu("vulkan"));
        assert!(!uses_gpu("cpu") && !uses_gpu("cpu_accel"));
    }

    #[cfg(unix)]
    #[test]
    fn only_crash_signals_count_as_crashes() {
        let died_of = |signal: &str| {
            let mut child = Command::new("sh")
                .arg("-c")
                .arg(format!("kill -{signal} $$"))
                .spawn()
                .unwrap();
            crash_signal(&mut child)
        };
        assert_eq!(died_of("SEGV"), Some(libc::SIGSEGV));
        assert_eq!(died_of("ABRT"), Some(libc::SIGABRT));
        assert_eq!(died_of("KILL"), None, "a kill is not a driver crash");
        let mut clean = Command::new("true").spawn().unwrap();
        assert_eq!(crash_signal(&mut clean), None);
    }

    #[test]
    fn word_times_make_lines_and_their_absence_one_line() {
        let timed: serde_json::Value = serde_json::from_str(
            r#"{"ok":true,"text":"Okay. The build passed.","words":[
                {"text":"Okay.","t0":400,"t1":820},
                {"text":"The","t0":1520,"t1":1600},
                {"text":"build","t0":1620,"t1":1900},
                {"text":"passed.","t0":1920,"t1":2300},
                {"text":"bad row"}
            ]}"#,
        )
        .unwrap();
        let lines = Reply::from_json(&timed).lines(3.0);
        let spans: Vec<_> = lines
            .iter()
            .map(|l| (l.text.as_str(), l.start_secs, l.end_secs))
            .collect();
        assert_eq!(
            spans,
            vec![("Okay.", 0.4, 0.82), ("The build passed.", 1.52, 2.3)]
        );

        let old: serde_json::Value =
            serde_json::from_str(r#"{"ok":true,"text":" Okay. The build passed. "}"#).unwrap();
        let reply = Reply::from_json(&old);
        assert!(reply.words.is_empty());
        let lines = reply.lines(3.0);
        assert_eq!(lines.len(), 1);
        assert_eq!(
            (
                lines[0].text.as_str(),
                lines[0].start_secs,
                lines[0].end_secs
            ),
            ("Okay. The build passed.", 0.0, 3.0)
        );
        let empty: serde_json::Value = serde_json::from_str(r#"{"ok":true,"text":""}"#).unwrap();
        assert!(Reply::from_json(&empty).lines(3.0).is_empty());
    }

    #[test]
    fn worker_errors_come_back_as_the_same_variant() {
        let line = r#"{"ok":false,"kind":"model_not_found","error":"/m.gguf: gone"}"#;
        assert!(matches!(
            protocol_error(line),
            Some(TranscribeError::ModelNotFound(m)) if m == "/m.gguf: gone"
        ));
        assert!(matches!(
            protocol_error(r#"{"ok":false,"kind":"config_error","error":"x"}"#),
            Some(TranscribeError::ConfigError(_))
        ));
        assert!(protocol_error(r#"{"ok":true,"text":"hi"}"#).is_none());
        assert!(protocol_error("READY").is_none());
    }

    #[test]
    fn vulkan_executable_prefers_its_variant_worker() {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("voxtype-vulkan");
        let generic_worker = dir.path().join(WORKER_BIN);
        let variant_worker = dir.path().join("voxtype-gguf-worker-vulkan");
        touch(&executable);
        touch(&generic_worker);
        touch(&variant_worker);

        assert_eq!(select_worker_path(None, Some(&executable)), variant_worker);
    }

    #[test]
    fn vulkan_executable_falls_back_to_generic_worker() {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("voxtype-vulkan");
        let generic_worker = dir.path().join(WORKER_BIN);
        touch(&executable);
        touch(&generic_worker);

        assert_eq!(select_worker_path(None, Some(&executable)), generic_worker);
    }

    #[test]
    fn plain_executable_uses_generic_worker() {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("voxtype");
        let generic_worker = dir.path().join(WORKER_BIN);
        touch(&executable);
        touch(&generic_worker);

        assert_eq!(select_worker_path(None, Some(&executable)), generic_worker);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_executable_uses_resolved_binary_variant() {
        let dir = tempfile::tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        let link_dir = dir.path().join("links");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(&link_dir).unwrap();
        let executable = bin_dir.join("voxtype-vulkan");
        let variant_worker = bin_dir.join("voxtype-gguf-worker-vulkan");
        let symlink = link_dir.join("voxtype");
        touch(&executable);
        touch(&variant_worker);
        std::os::unix::fs::symlink(&executable, &symlink).unwrap();

        assert_eq!(select_worker_path(None, Some(&symlink)), variant_worker);
    }

    /// Every release variant compiles the GGUF client, so each one must find
    /// the companion that packaging installs under its own name.
    #[test]
    fn every_release_variant_prefers_its_own_worker() {
        for variant in [
            "avx2",
            "avx512",
            "vulkan",
            "onnx-avx2",
            "onnx-avx512",
            "onnx-cuda-12",
            "onnx-cuda-13",
            "onnx-migraphx",
            "cpu",
            "onnx",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let executable = dir.path().join(format!("voxtype-{variant}"));
            let variant_worker = dir.path().join(format!("{WORKER_BIN}-{variant}"));
            touch(&executable);
            touch(&dir.path().join(WORKER_BIN));
            touch(&variant_worker);

            assert_eq!(
                select_worker_path(None, Some(&executable)),
                variant_worker,
                "{variant}"
            );
        }
    }

    /// The baseline binary has no variant worker in the packages; the generic
    /// worker is the v2-floor build it pairs with.
    #[test]
    fn baseline_executable_uses_generic_worker() {
        let dir = tempfile::tempdir().unwrap();
        let executable = dir.path().join("voxtype-baseline");
        let generic_worker = dir.path().join(WORKER_BIN);
        touch(&executable);
        touch(&generic_worker);
        touch(&dir.path().join("voxtype-gguf-worker-vulkan"));

        assert_eq!(select_worker_path(None, Some(&executable)), generic_worker);
    }

    /// GPU ONNX binaries live in provider subdirectories behind top-level
    /// symlinks (and /usr/bin/voxtype or the legacy voxtype-onnx-rocm name
    /// pointing at those). The worker beside the real binary wins.
    #[cfg(unix)]
    #[test]
    fn gpu_subdirectory_symlinks_select_the_nested_variant_worker() {
        for (subdir, variant, alias) in [
            ("cuda-12", "onnx-cuda-12", "voxtype-onnx-cuda"),
            ("cuda-13", "onnx-cuda-13", "voxtype-onnx-cuda"),
            ("migraphx", "onnx-migraphx", "voxtype-onnx-rocm"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let lib = dir.path().join("usr/lib/voxtype");
            let nested = lib.join(subdir);
            std::fs::create_dir_all(&nested).unwrap();
            let executable = nested.join(format!("voxtype-{variant}"));
            let nested_worker = nested.join(format!("{WORKER_BIN}-{variant}"));
            touch(&executable);
            touch(&nested_worker);
            touch(&lib.join(WORKER_BIN));
            std::os::unix::fs::symlink(format!("../{WORKER_BIN}"), nested.join(WORKER_BIN))
                .unwrap();
            let top = lib.join(format!("voxtype-{variant}"));
            std::os::unix::fs::symlink(format!("{subdir}/voxtype-{variant}"), &top).unwrap();
            let aliased = lib.join(alias);
            std::os::unix::fs::symlink(&top, &aliased).unwrap();

            for entry in [&executable, &top, &aliased] {
                assert_eq!(
                    select_worker_path(None, Some(entry)),
                    nested_worker,
                    "{}",
                    entry.display()
                );
            }
        }
    }

    #[test]
    fn worker_availability_follows_the_resolved_path() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let worker = dir.path().join(WORKER_BIN);
        assert!(!worker_reachable(&worker), "missing worker");
        touch(&worker);
        assert!(!worker_reachable(&worker), "not executable");
        std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(worker_reachable(&worker), "executable worker");
        assert!(
            !worker_reachable(Path::new("voxtype-gguf-worker-that-does-not-exist")),
            "bare name not on PATH"
        );
    }

    #[test]
    fn worker_override_takes_priority() {
        let override_path = Path::new("/opt/voxtype/custom-gguf-worker");
        let executable = Path::new("/usr/bin/voxtype-vulkan");

        assert_eq!(
            select_worker_path(Some(override_path.as_os_str()), Some(executable)),
            override_path
        );
    }

    #[test]
    fn initialization_protocol_errors_keep_their_kind_and_name_the_worker() {
        let path = Path::new("/usr/lib/voxtype/voxtype-gguf-worker-vulkan");
        for (kind, original) in [
            (
                "model_not_found",
                TranscribeError::ModelNotFound("missing model".into()),
            ),
            (
                "config_error",
                TranscribeError::ConfigError("bad backend".into()),
            ),
            (
                "inference_failed",
                TranscribeError::InferenceFailed("native failure".into()),
            ),
        ] {
            let expected_kind = std::mem::discriminant(&original);
            let error = name_initializing_worker(original, path);
            assert_eq!(std::mem::discriminant(&error), expected_kind, "{kind}");
            assert!(
                error.to_string().contains(path.to_str().unwrap()),
                "{kind}: {error}"
            );
        }
    }

    #[test]
    fn initialization_errors_name_the_worker_path() {
        let path = Path::new("/usr/bin/voxtype-gguf-worker-vulkan");
        let error = name_initializing_worker(
            TranscribeError::InitFailed("Vulkan device unavailable".into()),
            path,
        );

        assert!(matches!(error, TranscribeError::InitFailed(_)));
        assert!(error.to_string().contains(path.to_str().unwrap()));
        assert!(error.to_string().contains("Vulkan device unavailable"));
    }

    #[test]
    fn worker_drop_closes_stdin_for_clean_eof_shutdown_before_sigkill() {
        let marker = tempfile::NamedTempFile::new().expect("temp marker");
        let marker_path = marker.path().to_path_buf();
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg("cat >/dev/null; printf clean > \"$1\"")
            .arg("sh")
            .arg(&marker_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn sh");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let worker = Worker {
            child,
            stdin: Some(stdin),
            stdout,
            backend: "cpu".to_string(),
        };
        drop(worker);
        assert_eq!(
            std::fs::read_to_string(&marker_path).expect("read marker"),
            "clean",
            "worker should exit via stdin EOF cleanup rather than immediate SIGKILL"
        );
    }
}
