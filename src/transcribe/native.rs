//! voxtype's own inference engine (voxasr), in process.
//!
//! One model file loads once per process and device: dictation and each
//! meeting track get their own [`NativeTranscriber`], and they share the
//! weights through a registry of weak references. Each transcriber keeps a
//! few idle sessions (activation arenas and decoder state) so a call never
//! waits for another's buffers.
//!
//! Failure handling, without a helper process:
//!
//! - A panic is caught by [`super::guarded::Guarded`], which every engine
//!   from the factory sits behind; the session in use is dropped with it.
//! - Around every GPU phase (load, prepare, transcribe, free) a breadcrumb
//!   is left for [`crate::gpu_quarantine`], so a driver crash that takes the
//!   process down keeps the next start on the CPU.
//! - A lost device or a GPU hang (`DeviceLost`, `Timeout`) records a GPU
//!   strike, drops the model, reloads it on the CPU and transcribes the same
//!   audio again. The model moves back to the GPU once the quarantine allows.
//!
//! GPU memory goes back to the system when the model's last `Arc` drops:
//! `[inference] gpu_release` decides when this transcriber lets go of it.

use super::cohere_chunking::CohereChunking;
use super::lines::{lines_from_words, TimedWord};
use super::whisper::{DecodeSpec, Decoded, RawSegment, WhisperBackend, WhisperFlow};
use super::{RuntimeMetadata, TimedSegment, Transcriber};
use crate::config::{
    CohereConfig, Config, GgufConfig, GpuRelease, InferenceConfig, ParakeetConfig,
    ParakeetStreamingMode, WhisperConfig,
};
use crate::error::TranscribeError;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Duration, Instant};
use voxasr::device::{Choice, Selected};

/// The models this engine runs are fixed at 16 kHz mono.
const SAMPLE_RATE: usize = 16_000;
/// What `prepare()` sizes a session's arenas for, while the user speaks:
/// a typical dictation. A longer clip re-plans its session once (the engine
/// frees the smaller arenas first), then keeps the larger ones.
const PREPARE_SECS: f64 = 12.0;
/// Idle sessions kept per transcriber; more only while calls overlap.
const POOL_CAP: usize = 2;
/// The engine name in GPU breadcrumbs and strikes.
const ENGINE: &str = "native";

/// Poison-tolerant lock: a panic elsewhere must not wedge transcription (#643).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// Process-wide sharing

#[derive(Clone, PartialEq, Eq, Hash)]
struct ModelKey {
    path: String,
    /// "cpu" or "vulkan:N"
    device: String,
    threads: usize,
}

/// Engine runtimes by thread count and loaded models by file, device and
/// threads. Weak references only: the transcribers own what they use, so
/// the last one to let go frees the memory.
#[derive(Default)]
struct Registry {
    runtimes: Mutex<HashMap<usize, Weak<voxasr::Runtime>>>,
    models: Mutex<HashMap<ModelKey, Weak<voxasr::Model>>>,
}

fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(Registry::default)
}

impl Registry {
    fn runtime(&self, threads: usize) -> Result<Arc<voxasr::Runtime>, TranscribeError> {
        let mut runtimes = lock(&self.runtimes);
        if let Some(rt) = runtimes.get(&threads).and_then(Weak::upgrade) {
            return Ok(rt);
        }
        let rt = Arc::new(
            voxasr::Runtime::new(voxasr::RuntimeOptions {
                threads,
                ..Default::default()
            })
            .map_err(|e| TranscribeError::InitFailed(format!("native engine: {e}")))?,
        );
        runtimes.retain(|_, w| w.strong_count() > 0);
        runtimes.insert(threads, Arc::downgrade(&rt));
        Ok(rt)
    }

    /// The loaded model for `key`, if another transcriber holds one that is
    /// still usable.
    fn shared(&self, key: &ModelKey) -> Option<Arc<voxasr::Model>> {
        lock(&self.models)
            .get(key)
            .and_then(Weak::upgrade)
            .filter(|m| !m.is_lost())
    }

    fn publish(&self, key: ModelKey, model: &Arc<voxasr::Model>) {
        let mut models = lock(&self.models);
        models.retain(|_, w| w.strong_count() > 0);
        models.insert(key, Arc::downgrade(model));
    }
}

/// Meetings in progress: while any runs, no transcriber gives its GPU model
/// back, since a meeting transcribes a chunk every few seconds.
static RESIDENT_HOLDS: AtomicUsize = AtomicUsize::new(0);

/// Keeps GPU models resident while it lives; a meeting holds one.
#[must_use = "the hold ends when this is dropped"]
pub struct ResidentHold(());

impl ResidentHold {
    pub fn new() -> Self {
        RESIDENT_HOLDS.fetch_add(1, Ordering::SeqCst);
        Self(())
    }
}

impl Default for ResidentHold {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ResidentHold {
    fn drop(&mut self) {
        RESIDENT_HOLDS.fetch_sub(1, Ordering::SeqCst);
    }
}

fn resident_held() -> bool {
    RESIDENT_HOLDS.load(Ordering::SeqCst) > 0
}

/// A model on `choice`, shared with every other user of the same file on
/// the same device: for the meeting's diarizer and embedder, which load on
/// the CPU by default and so need no GPU breadcrumbs.
pub(crate) fn shared_model(
    path: &str,
    choice: &Choice,
    threads: usize,
) -> Result<Arc<voxasr::Model>, String> {
    let runtime = registry().runtime(threads).map_err(|e| e.to_string())?;
    // Held until the load below, so it reuses the listing's Vulkan instance.
    let _instance = (*choice != Choice::Cpu).then(|| runtime.hold_instance());
    let selected = runtime.select(choice).map_err(|e| e.to_string())?;
    let (device, pinned) = match &selected {
        Selected::Cpu => ("cpu".to_string(), Choice::Cpu),
        Selected::Vulkan(d) => (format!("vulkan:{}", d.index), Choice::Vulkan(Some(d.index))),
        Selected::Hexagon(_) => ("hexagon".to_string(), Choice::Hexagon),
        Selected::Metal(_) => ("metal".to_string(), Choice::Metal),
    };
    let key = ModelKey {
        path: path.to_string(),
        device,
        threads,
    };
    if let Some(model) = registry().shared(&key) {
        return Ok(model);
    }
    let _phase = match &selected {
        Selected::Vulkan(d) => Some(crate::gpu_quarantine::phase(
            ENGINE,
            &format!("vulkan:{} ({})", d.index, d.name),
            "load",
        )),
        Selected::Hexagon(h) => Some(crate::gpu_quarantine::phase(
            ENGINE,
            &format!("hexagon ({})", h.name),
            "load",
        )),
        Selected::Cpu | Selected::Metal(_) => None,
    };
    let model = runtime
        .load(path, &pinned)
        .map_err(|e| format!("Cannot load {path}: {e}"))?;
    registry().publish(key, &model);
    Ok(model)
}

// ---------------------------------------------------------------------------
// Settings

/// Where the model should run, from `[inference] device` or else the
/// family's `gguf_backend`. Backends voxasr does not have (CUDA, ROCm,
/// Metal) mean "the best device there is".
fn device_choice(family_backend: &str, inference: &InferenceConfig) -> Choice {
    let (raw, source) = match inference.device.as_deref() {
        Some(d) if !d.trim().is_empty() => (d, "[inference] device"),
        _ => (family_backend, "gguf_backend"),
    };
    let value = raw.trim().to_ascii_lowercase();
    let value = match value.as_str() {
        "cpu_accel" => "cpu",
        v => v,
    };
    voxasr::device::parse_choice(value).unwrap_or_else(|_| {
        tracing::warn!(
            "{source} = {raw:?} is not a device the native engine has (auto, cpu, gpu, \
             vulkan, vulkan:N, hexagon, npu); picking the best one"
        );
        Choice::Auto
    })
}

/// `[inference] gpu_release`, or when unset: release when idle on battery,
/// keep the model resident on mains power.
fn gpu_release(inference: &InferenceConfig) -> GpuRelease {
    inference.gpu_release.unwrap_or_else(|| {
        if on_battery(Path::new("/sys/class/power_supply")) {
            GpuRelease::Idle
        } else {
            GpuRelease::Never
        }
    })
}

/// A battery is discharging and no mains supply is online.
fn on_battery(power_supply: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(power_supply) else {
        return false;
    };
    let read = |dir: &Path, name: &str| {
        std::fs::read_to_string(dir.join(name))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let mut discharging = false;
    for entry in entries.flatten() {
        let dir = entry.path();
        match read(&dir, "type").as_str() {
            "Mains" | "USB" if read(&dir, "online") == "1" => return false,
            "Battery" if read(&dir, "status") == "Discharging" => discharging = true,
            _ => {}
        }
    }
    discharging
}

// ---------------------------------------------------------------------------
// The transcriber

struct Loaded {
    // Sessions first: they hold device buffers that must go before the model.
    sessions: Vec<voxasr::Session>,
    /// Whisper models' sessions (whisper.cpp's state: buffers and decoding
    /// state that carries over between calls).
    whisper_sessions: Vec<voxasr::WhisperSession>,
    model: Arc<voxasr::Model>,
    /// For breadcrumbs: "vulkan:0 (AMD Radeon ...)", `None` on the CPU.
    gpu: Option<String>,
}

#[derive(Default)]
struct State {
    loaded: Option<Loaded>,
    /// On the CPU only because the GPU is quarantined (or was lost), so the
    /// model moves back once the quarantine ends.
    quarantined: bool,
    last_use: Option<Instant>,
    /// What the last loaded model reported, kept across releases.
    metadata: RuntimeMetadata,
    /// The last loaded model cuts long audio at pauses itself.
    self_segments: bool,
}

struct Inner {
    /// Display name, e.g. "Parakeet".
    name: &'static str,
    path: String,
    /// The language of models conditioned on one (Nemotron ASR's prompt,
    /// SenseVoice's language query, Cohere's decoder prompt); `None` is
    /// automatic. Other models ignore it.
    language: Option<String>,
    transcript_style: Option<String>,
    /// SenseVoice's text normalization; `false` matches the GGUF worker,
    /// whose transcribe.cpp (0.2.3) runs it off. Other models ignore it.
    text_normalization: bool,
    choice: Choice,
    gpu_required: bool,
    threads: usize,
    release: GpuRelease,
    idle: Duration,
    /// Longest audio sent through the model in one pass, in samples
    /// (0: no windowing), and the overlap between windows.
    max_window: usize,
    window_overlap: usize,
    /// Cohere: cut long audio at quiet points, as the other Cohere paths do.
    chunking: Option<CohereChunking>,
    runtime: Arc<voxasr::Runtime>,
    state: Mutex<State>,
}

/// Stops the idle-release thread when the transcriber goes.
#[derive(Default)]
struct Stop {
    stopped: Mutex<bool>,
    wake: Condvar,
}

/// Active native streaming engine configured on a [`NativeTranscriber`].
#[derive(Clone, Copy, Debug)]
enum NativeStreamMode {
    Parakeet(voxasr::ParakeetStreamConfig),
    Moonshine(voxasr::MoonshineStreamConfig),
}

pub struct NativeTranscriber {
    inner: Arc<Inner>,
    short_clips_are_cheap: bool,
    stream_mode: Option<NativeStreamMode>,
    reaper: Option<Arc<Stop>>,
}

impl Drop for NativeTranscriber {
    fn drop(&mut self) {
        if let Some(stop) = &self.reaper {
            *lock(&stop.stopped) = true;
            stop.wake.notify_all();
        }
    }
}

/// Effective streaming strategy for a Parakeet GGUF checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParakeetStreamingStrategy {
    Batch,
    Native,
    SlidingWindow,
}

/// Whether a Parakeet checkpoint was trained for native cache-aware streaming
/// (Nemotron RNN-T streaming checkpoints or unified streaming exports), rather
/// than a batch-trained Parakeet TDT / Parakeet Ultra checkpoint that runs
/// through `SlidingWindowStreamingTranscriber` when `[parakeet] streaming = true`.
pub(crate) fn is_native_streaming_parakeet_model(model: &str, gguf_head: Option<&str>) -> bool {
    if gguf_head.is_some_and(|head| head.eq_ignore_ascii_case("rnnt")) {
        return true;
    }
    let lower = Path::new(model)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(model)
        .to_ascii_lowercase();
    lower.contains("nemotron")
        || lower.contains("streaming")
        || lower.contains("unified")
        || crate::setup::model::is_streaming_compatible_parakeet(model)
}

/// Resolve how a Parakeet configuration streams: batch, native cache-aware
/// transducer streaming, or shared `[streaming]` sliding-window streaming (#911).
pub(crate) fn resolve_parakeet_streaming_strategy(
    mode: ParakeetStreamingMode,
    model: &str,
    gguf_head: Option<&str>,
    on_demand_loading: bool,
) -> ParakeetStreamingStrategy {
    if on_demand_loading {
        return ParakeetStreamingStrategy::Batch;
    }
    match mode {
        ParakeetStreamingMode::Off => ParakeetStreamingStrategy::Batch,
        ParakeetStreamingMode::Native => ParakeetStreamingStrategy::Native,
        ParakeetStreamingMode::Window => ParakeetStreamingStrategy::SlidingWindow,
        ParakeetStreamingMode::Auto => {
            if is_native_streaming_parakeet_model(model, gguf_head) {
                ParakeetStreamingStrategy::Native
            } else {
                ParakeetStreamingStrategy::SlidingWindow
            }
        }
    }
}

impl NativeTranscriber {
    /// Parakeet TDT from a `.gguf` file.
    pub fn parakeet(
        config: &ParakeetConfig,
        inference: &InferenceConfig,
    ) -> Result<Self, TranscribeError> {
        let validate_native_stream_cfg =
            || -> Result<voxasr::ParakeetStreamConfig, TranscribeError> {
                voxasr::ParakeetStreamConfig {
                    chunk_secs: config.streaming_chunk_secs,
                    left_context_secs: config.streaming_left_context_secs,
                    right_context_secs: config.streaming_right_context_secs,
                }
                .validate()
                .map_err(|e| {
                    TranscribeError::ConfigError(format!("Invalid Parakeet streaming config: {e}"))
                })
            };
        // Validate explicit native streaming parameters before touching disk,
        // so bad chunk/context settings surface as a ConfigError right away.
        let explicit_native =
            config.streaming == ParakeetStreamingMode::Native && !config.on_demand_loading;
        let prevalidated_stream = if explicit_native {
            Some(validate_native_stream_cfg()?)
        } else {
            None
        };
        let path = resolve_model(&config.model)?;
        let info = voxasr::Runtime::inspect(&path).map_err(|e| {
            TranscribeError::InitFailed(format!("Cannot read {path} as a GGUF model: {e}"))
        })?;
        if info.architecture != "parakeet" {
            return Err(TranscribeError::InitFailed(format!(
                "{path} is a '{}' GGUF, not a Parakeet model",
                info.architecture
            )));
        }
        let strategy = resolve_parakeet_streaming_strategy(
            config.streaming,
            &config.model,
            Some(&info.head),
            config.on_demand_loading,
        );
        let parakeet_stream = match strategy {
            ParakeetStreamingStrategy::Native => Some(match prevalidated_stream {
                Some(cfg) => cfg,
                None => validate_native_stream_cfg()?,
            }),
            ParakeetStreamingStrategy::Batch | ParakeetStreamingStrategy::SlidingWindow => None,
        };
        let threads = inference.threads.or(config.threads).unwrap_or(0);
        let inner = Inner {
            name: "Parakeet",
            path,
            language: None,
            text_normalization: false,
            choice: device_choice(&config.gguf_backend, inference),
            gpu_required: false,
            threads,
            release: gpu_release(inference),
            idle: Duration::from_secs(inference.gpu_idle_secs.max(1)),
            max_window: (config.max_window_secs.max(0.0) * SAMPLE_RATE as f32) as usize,
            window_overlap: (config.window_overlap_secs.max(0.0) * SAMPLE_RATE as f32) as usize,
            chunking: None,
            transcript_style: None,
            runtime: registry().runtime(threads)?,
            state: Mutex::new(State::default()),
        };
        let mut this = Self::start(inner, true);
        this.stream_mode = parakeet_stream.map(NativeStreamMode::Parakeet);
        // Load now, like the other engines: a bad file fails at startup
        // rather than mid-recording.
        this.inner.ensure_loaded(&mut lock(&this.inner.state))?;
        Ok(this)
    }

    /// Cohere Transcribe from a `.gguf` file.
    pub fn cohere(
        config: &CohereConfig,
        inference: &InferenceConfig,
    ) -> Result<Self, TranscribeError> {
        let chunking = CohereChunking::new(config)?;
        let is_auto = config.language == "auto";
        if !is_auto && !crate::config::COHERE_LANGUAGES.contains(&config.language.as_str()) {
            return Err(TranscribeError::ConfigError(format!(
                "Unsupported Cohere language '{}'. Supported: auto (2.0 models), {}",
                config.language,
                crate::config::COHERE_LANGUAGES.join(", ")
            )));
        }
        let transcript_mode = config.transcript_mode.trim().to_ascii_lowercase();
        if !crate::config::COHERE_TRANSCRIPT_MODES.contains(&transcript_mode.as_str()) {
            return Err(TranscribeError::ConfigError(format!(
                "Unsupported Cohere transcript_mode '{}'. Supported: {}",
                config.transcript_mode,
                crate::config::COHERE_TRANSCRIPT_MODES.join(", ")
            )));
        }
        let path = resolve_model(&config.model)?;
        let info = voxasr::Runtime::inspect(&path).map_err(|e| {
            TranscribeError::InitFailed(format!("Cannot read {path} as a GGUF model: {e}"))
        })?;
        let is_v2 = matches!(info.architecture.as_str(), "cohere_v2" | "cohere_asr_v2");
        if info.architecture != "cohere_asr" && !is_v2 {
            return Err(TranscribeError::InitFailed(format!(
                "{path} is a '{}' GGUF, not a Cohere Transcribe model",
                info.architecture
            )));
        }
        if is_auto && !is_v2 {
            return Err(TranscribeError::ConfigError(format!(
                "Unsupported Cohere language 'auto': automatic language detection requires \
                 Cohere Transcribe 2.0 or 2.0 Nano. Supported: {}",
                crate::config::COHERE_LANGUAGES.join(", ")
            )));
        }
        let threads = inference.threads.or(config.threads).unwrap_or(0);
        let language = (!is_auto).then(|| config.language.clone());
        let inner = Inner {
            name: "Cohere",
            path,
            text_normalization: false,
            choice: device_choice(&config.gguf_backend, inference),
            gpu_required: false,
            threads,
            release: gpu_release(inference),
            idle: Duration::from_secs(inference.gpu_idle_secs.max(1)),
            max_window: 0,
            window_overlap: 0,
            chunking: Some(chunking),
            language,
            transcript_style: Some(transcript_mode),
            runtime: registry().runtime(threads)?,
            state: Mutex::new(State::default()),
        };
        // The encoder runs on the clip's own length here too.
        let this = Self::start(inner, true);
        this.inner.ensure_loaded(&mut lock(&this.inner.state))?;
        Ok(this)
    }

    /// A `[gguf]` model of an architecture the native engine supports (see
    /// [`transcribes`]): offline inference for all supported checkpoints, plus
    /// true stateful live streaming for `moonshine_streaming` when
    /// `[gguf] streaming = true`.
    pub fn gguf(config: &GgufConfig, inference: &InferenceConfig) -> Result<Self, TranscribeError> {
        if config.streaming {
            let configured_arch = config.architecture.trim();
            if !configured_arch.is_empty()
                && !crate::setup::model::gguf_architecture_supports_streaming(configured_arch)
            {
                return Err(TranscribeError::ConfigError(format!(
                    "[gguf] streaming = true is not supported for '{configured_arch}' checkpoints; \
                     they run offline only. Set streaming = false or choose a streaming-capable \
                     checkpoint (such as moonshine-streaming-small-Q8_0.gguf). Config unchanged."
                )));
            }
            if configured_arch.is_empty() {
                if let Some(meta) = crate::setup::model::find_pending_gguf_model(&config.model) {
                    if !crate::setup::model::gguf_architecture_supports_streaming(meta.arch) {
                        return Err(TranscribeError::ConfigError(format!(
                            "[gguf] streaming = true is not supported for '{}' ({}) checkpoints; \
                             they run offline only. Set streaming = false or choose a \
                             streaming-capable checkpoint. Config unchanged.",
                            meta.name, meta.arch
                        )));
                    }
                }
            }
        }
        let path = resolve_model(&config.model)?;
        let info = voxasr::Runtime::inspect(&path).map_err(|e| {
            TranscribeError::InitFailed(format!("Cannot read {path} as a GGUF model: {e}"))
        })?;
        if !config.architecture.trim().is_empty() && info.architecture != config.architecture {
            return Err(TranscribeError::InitFailed(format!(
                "{path} is a '{}' GGUF, not the configured '{}' architecture",
                info.architecture, config.architecture
            )));
        }
        if !info.transcribes() {
            return Err(TranscribeError::InitFailed(format!(
                "{path}: the native engine has no '{}' {} model",
                info.architecture, info.head
            )));
        }
        let stream_mode = if config.streaming {
            if !crate::setup::model::gguf_architecture_supports_streaming(&info.architecture)
                || !info.supports_streaming()
            {
                return Err(TranscribeError::ConfigError(format!(
                    "[gguf] streaming = true is not supported for '{}' checkpoints; \
                     they run offline only. Set streaming = false or choose a streaming-capable \
                     checkpoint (such as moonshine-streaming-small-Q8_0.gguf). Config unchanged.",
                    info.architecture
                )));
            }
            if config.on_demand_loading {
                None
            } else {
                let cfg = voxasr::MoonshineStreamConfig::default()
                    .validate()
                    .map_err(|e| {
                        TranscribeError::ConfigError(format!(
                            "Invalid Moonshine streaming config: {e}"
                        ))
                    })?;
                Some(NativeStreamMode::Moonshine(cfg))
            }
        } else {
            None
        };
        let language = match config.language.trim() {
            "" | "auto" => None,
            value => Some(value.to_string()),
        };
        let threads = inference.threads.or(config.threads).unwrap_or(0);
        let inner = Inner {
            name: match info.architecture.as_str() {
                "gigaam" => "GigaAM",
                "parakeet" => "Nemotron",
                "sensevoice" => "SenseVoice",
                "moonshine" | "moonshine_streaming" => "Moonshine",
                "paraformer" => "Paraformer",
                "dolphin" => "Dolphin",
                "omnilingual" => "Omnilingual",
                "qwen3_asr" => "Qwen3-ASR",
                "canary" => "Canary",
                "voxtral" => "Voxtral",
                "kyutai" => "Kyutai",
                _ => "GGUF",
            },
            path,
            language,
            text_normalization: false,
            chunking: None,
            choice: device_choice(&config.gguf_backend, inference),
            gpu_required: false,
            threads,
            release: gpu_release(inference),
            idle: Duration::from_secs(inference.gpu_idle_secs.max(1)),
            // The GGUF worker sends the whole clip through these models.
            max_window: 0,
            window_overlap: 0,
            transcript_style: None,
            runtime: registry().runtime(threads)?,
            state: Mutex::new(State::default()),
        };
        let mut this = Self::start(inner, true);
        this.stream_mode = stream_mode;
        {
            // Load now and try the language, so a bad file or an unknown
            // language fails at startup rather than mid-recording.
            let mut state = lock(&this.inner.state);
            this.inner.ensure_loaded(&mut state)?;
            let loaded = state.loaded.as_mut().expect("loaded above");
            let session = this.inner.new_session(&loaded.model).map_err(|e| match e {
                voxasr::Error::Model(m) => {
                    TranscribeError::ConfigError(format!("[gguf] language: {m}"))
                }
                e => TranscribeError::InitFailed(format!("native engine session: {e}")),
            })?;
            loaded.sessions.push(session);
        }
        Ok(this)
    }

    fn start(inner: Inner, short_clips_are_cheap: bool) -> Self {
        let inner = Arc::new(inner);
        let reaper = (inner.release == GpuRelease::Idle).then(|| {
            let stop = Arc::new(Stop::default());
            spawn_reaper(Arc::downgrade(&inner), stop.clone());
            stop
        });
        Self {
            inner,
            // Parakeet's encoder runs on the clip's own length (no 30 s
            // padding), so a short clip costs proportionally less.
            short_clips_are_cheap,
            stream_mode: None,
            reaper,
        }
    }
}

/// Releases the GPU model after `idle` without a transcription.
fn spawn_reaper(inner: Weak<Inner>, stop: Arc<Stop>) {
    let spawned = std::thread::Builder::new()
        .name("voxtype-gpu-release".into())
        .spawn(move || loop {
            let wait = match inner.upgrade() {
                Some(inner) => inner.release_if_idle(),
                None => return,
            };
            let stopped = lock(&stop.stopped);
            if *stopped {
                return;
            }
            let (stopped, _) = stop
                .wake
                .wait_timeout_while(stopped, wait, |s| !*s)
                .unwrap_or_else(|e| e.into_inner());
            if *stopped {
                return;
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("Cannot start the GPU release timer: {e}; the model stays resident");
    }
}

impl Inner {
    /// A new session on `model`, with this transcriber's language prompt.
    fn new_session(&self, model: &Arc<voxasr::Model>) -> Result<voxasr::Session, voxasr::Error> {
        let mut session = model.session()?;
        session.set_language(self.language.as_deref())?;
        session.set_transcript_style(self.transcript_style.as_deref())?;
        session.set_text_normalization(self.text_normalization);
        Ok(session)
    }

    /// Drop a CPU model loaded only because of a quarantine that has ended,
    /// so the next load goes back to the GPU. Checked at `prepare()` only:
    /// it reads the strike record.
    fn end_quarantine(&self, state: &mut State) {
        if state.quarantined && crate::gpu_quarantine::verdict().allows_gpu() {
            tracing::info!(
                "GPU quarantine is over; moving the {} model back to the GPU",
                self.name
            );
            self.release(state, "quarantine over");
            state.quarantined = false;
        }
    }

    /// Load the model unless a usable one is loaded, on the CPU while the
    /// GPU is quarantined.
    fn ensure_loaded(&self, state: &mut State) -> Result<(), TranscribeError> {
        if let Some(loaded) = &state.loaded {
            if !loaded.model.is_lost() {
                return Ok(());
            }
            tracing::warn!("The {} model's GPU was lost; loading it again", self.name);
            self.release(state, "device lost");
        }
        let mut choice = self.choice.clone();
        state.quarantined = false;
        if choice != Choice::Cpu {
            if let Some(reason) = crate::gpu_quarantine::cpu_reason() {
                if self.gpu_required {
                    return Err(TranscribeError::GpuUnavailable(reason));
                }
                tracing::warn!("{reason}; loading the {} model on the CPU", self.name);
                choice = Choice::Cpu;
                state.quarantined = true;
            }
        }
        self.load(state, &choice)
    }

    fn load(&self, state: &mut State, choice: &Choice) -> Result<(), TranscribeError> {
        // One Vulkan instance for the listing and the load.
        let _instance = (*choice != Choice::Cpu).then(|| self.runtime.hold_instance());
        let selected = self.runtime.select(choice).map_err(|e| {
            if self.gpu_required {
                TranscribeError::GpuUnavailable(format!("native engine: {e}"))
            } else {
                TranscribeError::InitFailed(format!("native engine: {e}"))
            }
        })?;
        if self.gpu_required {
            if let Some(reason) = native_cpu_fallback_reason(choice, &selected) {
                return Err(TranscribeError::GpuUnavailable(reason));
            }
        }
        let (device, gpu) = match &selected {
            Selected::Cpu => ("cpu".to_string(), None),
            Selected::Vulkan(d) => (
                format!("vulkan:{}", d.index),
                Some(format!("vulkan:{} ({})", d.index, d.name)),
            ),
            Selected::Hexagon(h) => ("hexagon".to_string(), Some(format!("hexagon ({})", h.name))),
            Selected::Metal(_) => ("metal".to_string(), None),
        };
        let key = ModelKey {
            path: self.path.clone(),
            device: device.clone(),
            threads: self.threads,
        };
        let started = Instant::now();
        let model = match registry().shared(&key) {
            Some(model) => model,
            None => {
                let pinned = match &selected {
                    Selected::Cpu => Choice::Cpu,
                    Selected::Vulkan(d) => Choice::Vulkan(Some(d.index)),
                    Selected::Hexagon(_) => Choice::Hexagon,
                    Selected::Metal(_) => Choice::Metal,
                };
                let _phase = gpu
                    .as_deref()
                    .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "load"));
                let model = self.runtime.load(&self.path, &pinned).map_err(|e| {
                    TranscribeError::InitFailed(format!("Cannot load {}: {e}", self.path))
                })?;
                registry().publish(key, &model);
                model
            }
        };
        let load_ms = started.elapsed().as_millis() as u64;
        tracing::info!(
            "{} model loaded on {} in {:.2}s (native engine)",
            self.name,
            model.device,
            load_ms as f32 / 1000.0
        );
        crate::setup::accel::publish_native_engine(&self.path, &model.device);
        let requested_accel = match self.choice {
            Choice::Vulkan(_) => Some("vulkan"),
            Choice::Hexagon => Some("hexagon"),
            Choice::Metal => Some("metal"),
            Choice::Auto | Choice::Cpu => None,
        };
        crate::setup::accel::publish_native_accel(
            self.name,
            &model.device,
            state.quarantined,
            requested_accel,
        );
        state.self_segments = model.self_segments().is_some();
        state.metadata = RuntimeMetadata {
            model: Path::new(&self.path)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned()),
            backend: Some(model.device.clone()),
            model_load_ms: Some(load_ms),
        };
        state.loaded = Some(Loaded {
            sessions: Vec::new(),
            whisper_sessions: Vec::new(),
            model,
            gpu,
        });
        Ok(())
    }

    /// Let go of the model. On a GPU, the last holder's drop tears the
    /// device down, so it runs as a breadcrumbed phase.
    fn release(&self, state: &mut State, why: &str) {
        let Some(loaded) = state.loaded.take() else {
            return;
        };
        tracing::info!(
            "Releasing the {} model on {} ({why})",
            self.name,
            loaded.model.device
        );
        let _phase = loaded
            .gpu
            .as_deref()
            .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "free"));
        drop(loaded);
    }

    /// Release the GPU model if it sat idle long enough; returns how long
    /// to wait before looking again.
    fn release_if_idle(&self) -> Duration {
        let mut state = lock(&self.state);
        let on_gpu = state.loaded.as_ref().is_some_and(|l| l.gpu.is_some());
        let Some(last) = state.last_use.filter(|_| on_gpu) else {
            return self.idle;
        };
        let elapsed = last.elapsed();
        if resident_held() {
            return self.idle;
        }
        if elapsed >= self.idle {
            self.release(&mut state, "idle");
            self.idle
        } else {
            self.idle - elapsed
        }
    }

    /// A session to transcribe with, loading the model first if needed.
    fn checkout(&self) -> Result<(voxasr::Session, Option<String>), TranscribeError> {
        let mut state = lock(&self.state);
        self.ensure_loaded(&mut state)?;
        state.last_use = Some(Instant::now());
        let loaded = state.loaded.as_mut().expect("loaded above");
        let gpu = loaded.gpu.clone();
        let session = match loaded.sessions.pop() {
            Some(s) => s,
            None => {
                let _phase = gpu
                    .as_deref()
                    .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "prepare"));
                self.new_session(&loaded.model).map_err(|e| {
                    TranscribeError::InferenceFailed(format!("native engine session: {e}"))
                })?
            }
        };
        Ok((session, gpu))
    }

    /// A session on `model`, in this transcriber's language.
    /// Return a session to the pool, unless its model was released or
    /// replaced meanwhile.
    fn checkin(&self, session: voxasr::Session) {
        let mut state = lock(&self.state);
        state.last_use = Some(Instant::now());
        if let Some(loaded) = state.loaded.as_mut() {
            if Arc::ptr_eq(&loaded.model, session.model()) && loaded.sessions.len() < POOL_CAP {
                loaded.sessions.push(session);
                return;
            }
        }
        drop(state);
        drop(session);
    }

    /// After a call: `after_each` gives the GPU memory back now.
    fn after_call(&self) {
        if self.release != GpuRelease::AfterEach || resident_held() {
            return;
        }
        let mut state = lock(&self.state);
        if state.loaded.as_ref().is_some_and(|l| l.gpu.is_some()) {
            self.release(&mut state, "gpu_release = after_each");
        }
    }

    /// One pass through the model; on a lost GPU, the same audio again on
    /// the CPU.
    fn pass(&self, samples: &[f32]) -> Result<Pass, TranscribeError> {
        match self.pass_once(samples) {
            Err(Lost { device, error }) => {
                self.device_lost(&device, &error);
                self.pass_once(samples).map_err(|l| {
                    TranscribeError::InferenceFailed(format!(
                        "native engine: {} failed on the CPU after losing the GPU: {}",
                        self.name, l.error
                    ))
                })?
            }
            Ok(result) => result,
        }
    }

    fn pass_once(&self, samples: &[f32]) -> Result<Result<Pass, TranscribeError>, Lost> {
        let (mut session, gpu) = match self.checkout() {
            Ok(s) => s,
            Err(e) => return Ok(Err(e)),
        };
        let result = {
            let _phase = gpu
                .as_deref()
                .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "transcribe"));
            session.transcribe(samples)
        };
        match result {
            Ok(transcript) => {
                self.checkin(session);
                let words = timed_words(&transcript.words);
                Ok(Ok((transcript.text, words)))
            }
            // Too short to hold a word: nothing was said.
            Err(voxasr::Error::Audio(_)) => {
                self.checkin(session);
                Ok(Ok((String::new(), Vec::new())))
            }
            Err(e) if e.device_lost() => {
                drop(session);
                Err(Lost {
                    device: gpu.unwrap_or_else(|| "cpu".into()),
                    error: e,
                })
            }
            // The session's state is suspect after a failure: drop it.
            Err(e) => Ok(Err(TranscribeError::InferenceFailed(format!(
                "native engine: {e}"
            )))),
        }
    }

    /// Record a strike, drop the model and load it on the CPU for the retry.
    fn device_lost(&self, device: &str, error: &voxasr::Error) {
        let verdict = crate::gpu_quarantine::record_crash(
            ENGINE,
            device,
            "transcribe",
            &format!("the GPU was lost mid-transcription ({error})"),
        );
        let mut state = lock(&self.state);
        tracing::warn!(
            "{}: {error} on {device}; transcribing the same audio again on the CPU",
            self.name
        );
        if let crate::gpu_quarantine::Verdict::Cpu(q) = verdict {
            tracing::warn!("{}", q.summary(unix_now()));
        }
        self.release(&mut state, "device lost");
        state.quarantined = true;
        if let Err(e) = self.load(&mut state, &Choice::Cpu) {
            tracing::error!("Cannot load the {} model on the CPU: {e}", self.name);
        }
    }

    /// The loaded model cuts long audio at pauses itself (Parakeet Ultra),
    /// so overlapping windows would only add seams it doesn't have.
    fn self_segments(&self) -> bool {
        lock(&self.state).self_segments
    }

    /// The transcript and its timed words, stitching both text and word
    /// timestamps across overlapping quiet-boundary windows for long audio
    /// (#1053).
    fn run(&self, samples: &[f32]) -> Result<Pass, TranscribeError> {
        if samples.is_empty() {
            return Ok((String::new(), Vec::new()));
        }
        let started = Instant::now();
        // Window long recordings at quiet boundaries so per-window mel
        // normalization, TDT decoder state, and encoder memory stay bounded
        // while preserving accurate word-level timestamps across every pass.
        let (text, words) = if let Some(chunking) = self.chunking {
            // Cohere: one pass per quiet-boundary chunk (at most
            // max_chunk_secs), joined; a single chunk keeps no words either,
            // as the decoder gives none.
            let text = chunking.transcribe(samples, |chunk| Ok(self.pass(chunk)?.0))?;
            (text, Vec::new())
        } else if self.max_window > 0 && samples.len() > self.max_window && !self.self_segments() {
            let search = (3 * SAMPLE_RATE).min(self.max_window / 4);
            let spans =
                super::window::quiet_windows(samples, self.max_window, self.window_overlap, search);
            tracing::info!(
                "{}: {:.1}s exceeds the {:.0}s window; transcribing in {} overlapping passes",
                self.name,
                samples.len() as f32 / SAMPLE_RATE as f32,
                self.max_window as f32 / SAMPLE_RATE as f32,
                spans.len()
            );
            let mut passes = Vec::with_capacity(spans.len());
            for (begin, end) in spans {
                let slice = &samples[begin..end];
                if super::window::is_digital_silence(slice) {
                    continue;
                }
                let (pass_text, pass_words) = self.pass(slice)?;
                passes.push(((begin, end), pass_text, pass_words));
            }
            super::window::stitch_window_passes(passes, SAMPLE_RATE)
        } else {
            self.pass(samples)?
        };
        self.after_call();
        super::log_transcription(&format!("{} (native)", self.name), started, &text);
        Ok((text.trim().to_string(), words))
    }
}

/// A transcript and its words.
type Pass = (String, Vec<TimedWord>);

/// The engine's words as meeting-line words, blank ones dropped.
fn timed_words(words: &[voxasr::Word]) -> Vec<TimedWord> {
    words
        .iter()
        .filter(|w| !w.text.trim().is_empty())
        .map(|w| TimedWord {
            text: w.text.trim().to_string(),
            start_secs: w.t0_ms as f32 / 1000.0,
            end_secs: w.t1_ms.max(w.t0_ms) as f32 / 1000.0,
        })
        .collect()
}

struct Lost {
    device: String,
    error: voxasr::Error,
}

impl Transcriber for NativeTranscriber {
    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        Ok(self.inner.run(samples)?.0)
    }

    /// A line per sentence/pause from the engine's word times, through
    /// [`lines_from_words`], including stitched multi-window passes.
    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        let (text, words) = self.inner.run(samples)?;
        Ok(lines(
            &text,
            &words,
            samples.len() as f32 / SAMPLE_RATE as f32,
        ))
    }

    fn short_clips_are_cheap(&self) -> bool {
        self.short_clips_are_cheap
    }

    /// Reload a released or lost model and have a session sized while the
    /// user speaks.
    fn prepare(&self) {
        let inner = &self.inner;
        let mut state = lock(&inner.state);
        inner.end_quarantine(&mut state);
        if let Err(e) = inner.ensure_loaded(&mut state) {
            tracing::warn!("{} prepare: {e}", inner.name);
            return;
        }
        state.last_use = Some(Instant::now());
        let loaded = state.loaded.as_mut().expect("loaded above");
        if !loaded.sessions.is_empty() {
            return;
        }
        let _phase = loaded
            .gpu
            .as_deref()
            .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "prepare"));
        let session = inner.new_session(&loaded.model).and_then(|mut s| {
            s.prepare(PREPARE_SECS)?;
            Ok(s)
        });
        match session {
            Ok(s) => loaded.sessions.push(s),
            Err(e) => tracing::warn!("{} prepare: {e}", inner.name),
        }
    }

    fn as_streaming(&self) -> Option<&dyn super::StreamingTranscriber> {
        self.stream_mode
            .is_some()
            .then_some(self as &dyn super::StreamingTranscriber)
    }

    fn runtime_metadata(&self) -> RuntimeMetadata {
        lock(&self.inner.state).metadata.clone()
    }
}

/// Diff two cumulative transcripts and return `(backspace_chars, suffix)` for
/// streaming revision/delta emission.
fn diff_cumulative(prev: &str, next: &str) -> (usize, String) {
    let common_bytes = prev
        .char_indices()
        .zip(next.char_indices())
        .take_while(|((_, a), (_, b))| a == b)
        .last()
        .map(|((idx, ch), _)| idx + ch.len_utf8())
        .unwrap_or(0);
    let backspace = prev[common_bytes..].chars().count();
    let suffix = next[common_bytes..].to_string();
    (backspace, suffix)
}

enum ActiveNativeStream {
    Parakeet(voxasr::ParakeetStream),
    Moonshine(voxasr::MoonshineStream),
}

impl ActiveNativeStream {
    fn open(
        model: &Arc<voxasr::Model>,
        mode: NativeStreamMode,
        language: Option<&str>,
    ) -> Result<Self, voxasr::Error> {
        match mode {
            NativeStreamMode::Parakeet(cfg) => {
                let mut stream = model.parakeet_stream(cfg)?;
                if let Some(lang) = language {
                    stream.set_language(Some(lang))?;
                }
                Ok(Self::Parakeet(stream))
            }
            NativeStreamMode::Moonshine(cfg) => Ok(Self::Moonshine(model.moonshine_stream(cfg)?)),
        }
    }

    fn feed(&mut self, chunk: &[f32]) -> Result<Option<String>, voxasr::Error> {
        match self {
            Self::Parakeet(stream) => stream.feed(chunk),
            Self::Moonshine(stream) => stream.feed(chunk).map(|opt| opt.map(|u| u.text)),
        }
    }

    fn finish(&mut self) -> Result<voxasr::Transcript, voxasr::Error> {
        match self {
            Self::Parakeet(stream) => stream.flush(),
            Self::Moonshine(stream) => stream.finish(),
        }
    }
}

enum NextStreamInput {
    Chunk(Vec<f32>),
    Eof,
    Cancelled,
}

impl NativeTranscriber {
    fn open_stream(
        &self,
        mode: NativeStreamMode,
    ) -> Result<(ActiveNativeStream, Option<String>), TranscribeError> {
        let (model, gpu) = {
            let mut state = lock(&self.inner.state);
            self.inner.end_quarantine(&mut state);
            self.inner.ensure_loaded(&mut state)?;
            state.last_use = Some(Instant::now());
            let loaded = state.loaded.as_ref().expect("loaded above");
            (loaded.model.clone(), loaded.gpu.clone())
        };
        let opened = {
            let _phase = gpu
                .as_deref()
                .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "prepare"));
            ActiveNativeStream::open(&model, mode, self.inner.language.as_deref())
        };
        match opened {
            Ok(stream) => Ok((stream, gpu)),
            Err(e) if e.device_lost() => {
                let device = gpu.unwrap_or_else(|| "cpu".into());
                self.inner.device_lost(&device, &e);
                let cpu_model = {
                    let mut state = lock(&self.inner.state);
                    self.inner.ensure_loaded(&mut state)?;
                    state.last_use = Some(Instant::now());
                    state.loaded.as_ref().expect("loaded above").model.clone()
                };
                let stream =
                    ActiveNativeStream::open(&cpu_model, mode, self.inner.language.as_deref())
                        .map_err(|err| {
                            TranscribeError::InitFailed(format!(
                                "Failed to start {} stream on CPU after losing GPU: {err}",
                                self.inner.name
                            ))
                        })?;
                Ok((stream, None))
            }
            Err(voxasr::Error::Model(msg)) => Err(TranscribeError::ConfigError(format!(
                "Invalid {} stream configuration: {msg}",
                self.inner.name
            ))),
            Err(e) => Err(TranscribeError::InitFailed(format!(
                "Failed to start {} stream: {e}",
                self.inner.name
            ))),
        }
    }
}

impl super::StreamingTranscriber for NativeTranscriber {
    fn start_stream(
        &self,
        mut samples_rx: tokio::sync::mpsc::Receiver<Vec<f32>>,
    ) -> Result<super::StreamHandle, TranscribeError> {
        let stream_mode = self.stream_mode.ok_or_else(|| {
            TranscribeError::ConfigError("Streaming is not enabled on this transcriber".into())
        })?;
        let (stream, gpu) = self.open_stream(stream_mode)?;

        let (events_tx, events_rx) = tokio::sync::mpsc::channel(64);
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
        let inner = self.inner.clone();
        let rt_handle = tokio::runtime::Handle::current();

        let task = tokio::task::spawn_blocking(move || {
            let mut stream = stream;
            let mut cancel_rx = Some(cancel_rx);
            let mut emitted = String::new();
            let mut cancelled = false;
            let mut receiver_dropped = false;

            loop {
                let next = rt_handle.block_on(async {
                    if let Some(rx) = cancel_rx.as_mut() {
                        tokio::select! {
                            biased;
                            res = rx => {
                                cancel_rx = None;
                                if res.is_ok() {
                                    NextStreamInput::Cancelled
                                } else {
                                    match samples_rx.recv().await {
                                        Some(chunk) => NextStreamInput::Chunk(chunk),
                                        None => NextStreamInput::Eof,
                                    }
                                }
                            }
                            chunk = samples_rx.recv() => match chunk {
                                Some(chunk) => NextStreamInput::Chunk(chunk),
                                None => NextStreamInput::Eof,
                            },
                        }
                    } else {
                        match samples_rx.recv().await {
                            Some(chunk) => NextStreamInput::Chunk(chunk),
                            None => NextStreamInput::Eof,
                        }
                    }
                });

                let chunk = match next {
                    NextStreamInput::Chunk(chunk) => chunk,
                    NextStreamInput::Eof => break,
                    NextStreamInput::Cancelled => {
                        cancelled = true;
                        break;
                    }
                };

                let feed_res = {
                    let _phase = gpu
                        .as_deref()
                        .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "transcribe"));
                    stream.feed(&chunk)
                };
                match feed_res {
                    Ok(Some(cumulative)) => {
                        let (bs, suffix) = diff_cumulative(&emitted, &cumulative);
                        if bs > 0 || !suffix.is_empty() {
                            let ev = if bs == 0 {
                                super::StreamingEvent::Partial {
                                    text: suffix,
                                    segment_id: 1,
                                }
                            } else {
                                super::StreamingEvent::RevisePartial {
                                    backspace: bs,
                                    text: suffix,
                                    segment_id: 1,
                                }
                            };
                            emitted = cumulative;
                            if events_tx.blocking_send(ev).is_err() {
                                receiver_dropped = true;
                                break;
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        let lost_device = e
                            .device_lost()
                            .then(|| gpu.clone().unwrap_or_else(|| "cpu".into()));
                        let msg = e.to_string();
                        // Release GPU stream buffers before dropping/reloading the model.
                        drop(stream);
                        if let Some(device) = lost_device {
                            inner.device_lost(&device, &e);
                        }
                        lock(&inner.state).last_use = Some(Instant::now());
                        inner.after_call();
                        let _ = events_tx.blocking_send(super::StreamingEvent::Error(
                            TranscribeError::InferenceFailed(msg.clone()),
                        ));
                        let _ = events_tx.blocking_send(super::StreamingEvent::Ended);
                        return Err(TranscribeError::InferenceFailed(msg));
                    }
                }
            }

            if !cancelled
                && !receiver_dropped
                && cancel_rx.as_mut().is_some_and(|rx| rx.try_recv().is_ok())
            {
                cancelled = true;
            }

            if !cancelled && !receiver_dropped {
                let finish_res = {
                    let _phase = gpu
                        .as_deref()
                        .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "transcribe"));
                    stream.finish()
                };
                match finish_res {
                    Ok(tr) => {
                        let final_text = tr.text.trim().to_string();
                        let (bs, suffix) = diff_cumulative(&emitted, &final_text);
                        let ev = if bs == 0 {
                            super::StreamingEvent::Final {
                                text: suffix,
                                segment_id: 1,
                            }
                        } else {
                            super::StreamingEvent::Replace {
                                backspace: bs,
                                text: suffix,
                                segment_id: 1,
                            }
                        };
                        let _ = events_tx.blocking_send(ev);
                    }
                    Err(e) => {
                        let lost_device = e
                            .device_lost()
                            .then(|| gpu.clone().unwrap_or_else(|| "cpu".into()));
                        let msg = e.to_string();
                        drop(stream);
                        if let Some(device) = lost_device {
                            inner.device_lost(&device, &e);
                        }
                        lock(&inner.state).last_use = Some(Instant::now());
                        inner.after_call();
                        let _ = events_tx.blocking_send(super::StreamingEvent::Error(
                            TranscribeError::InferenceFailed(msg.clone()),
                        ));
                        let _ = events_tx.blocking_send(super::StreamingEvent::Ended);
                        return Err(TranscribeError::InferenceFailed(msg));
                    }
                }
            }

            drop(stream);
            lock(&inner.state).last_use = Some(Instant::now());
            inner.after_call();
            let _ = events_tx.blocking_send(super::StreamingEvent::Ended);
            Ok(())
        });

        Ok(super::StreamHandle {
            events: events_rx,
            cancel: cancel_tx,
            task,
        })
    }

    fn revises_typed_partials(&self) -> Option<&'static str> {
        match self.stream_mode {
            Some(NativeStreamMode::Parakeet(_)) => Some("[parakeet] streaming = false"),
            Some(NativeStreamMode::Moonshine(_)) => Some("[gguf] streaming = false"),
            None => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Whisper

/// Whisper from whisper.cpp's ggml `.bin` files on the engine, decoded as
/// whisper.cpp's `whisper_full` decodes (the engine translates it), with
/// voxtype's Whisper settings applied by the same [`WhisperFlow`] the
/// whisper-rs path uses.
///
/// One deliberate difference from whisper.cpp: the no-speech probability.
/// whisper.cpp reads it from a logits row that any prompt longer than one
/// token leaves stale (an initial prompt or vocabulary, the text carried
/// between 30 s windows, a multilingual model's task prompt), so silence
/// and tones under a prompt come out as "you" or "Beeping.". The engine
/// takes it from the start-of-transcript token as OpenAI's reference
/// does, and such input transcribes to nothing. Speech is unaffected on
/// the engine's parity corpus; whisper.cpp's rule is kept only for parity
/// runs (`VOXASR_WHISPER_CPP_NOSPEECH=1`). An empty transcript the rule
/// produced is final: [`WhisperFlow`] skips its beam-search retry, which
/// would hallucinate on the silence again.
pub struct NativeWhisper {
    flow: WhisperFlow,
    inner: Arc<Inner>,
    reaper: Option<Arc<Stop>>,
}

impl Drop for NativeWhisper {
    fn drop(&mut self) {
        if let Some(stop) = &self.reaper {
            *lock(&stop.stopped) = true;
            stop.wake.notify_all();
        }
    }
}

/// Weight types the native 2.0 Whisper engine reads from a ggml `.bin`
/// (F32, F16, Q4_0, Q4_1, Q4_1_SOME_F16, Q8_0, Q5_0, Q5_1, Q2_K, Q3_K,
/// Q4_K, Q5_K, Q6_K, BF16 — matching `voxasr::whisper::Runtime::load_whisper`).
pub const NATIVE_WHISPER_FTYPES: [i32; 14] = [0, 1, 2, 3, 4, 7, 8, 9, 10, 11, 12, 13, 14, 24];

/// Deprecated 1.x GGML quantization suffixes that `voxasr` does not support.
/// Empty since `voxasr` natively loads `Q4_0`, `Q4_1`, `Q5_0`, `Q5_1`, `Q2_K`,
/// `Q3_K`, `Q4_K`, `Q5_K`, `Q6_K`, `Q8_0`, `BF16`, `F16`, and `F32`; files
/// using unsupported exotic ggml weight types are still caught by
/// [`deprecated_whisper_quant_ftype`].
const DEPRECATED_WHISPER_QUANT_SUFFIXES: &[&str] = &[];

/// If `name` carries a deprecated 1.x Whisper quantization suffix, return the
/// stripped base model name (e.g. `"ggml-base.en-q5_0.bin"` -> `Some("base.en")`).
pub fn strip_deprecated_whisper_quant_name(name: &str) -> Option<String> {
    let base_file = std::path::Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    let stem = base_file
        .strip_suffix(".bin")
        .unwrap_or(base_file)
        .strip_prefix("ggml-")
        .unwrap_or_else(|| base_file.strip_suffix(".bin").unwrap_or(base_file));
    let lower = stem.to_ascii_lowercase();
    for suffix in DEPRECATED_WHISPER_QUANT_SUFFIXES {
        if lower.ends_with(suffix) {
            let cut = stem.len() - suffix.len();
            return Some(stem[..cut].to_string());
        }
    }
    None
}

/// Inspect a Whisper ggml `.bin` header (`lmgg`, LE `i32` `ftype` at offset 44..48).
/// Returns `Some(ftype % 1000)` when the file is a valid `lmgg` binary whose weight
/// type is outside [`NATIVE_WHISPER_FTYPES`].
pub fn deprecated_whisper_quant_ftype(path: &std::path::Path) -> Option<i32> {
    let mut head = [0u8; 48];
    let mut f = std::fs::File::open(path).ok()?;
    std::io::Read::read_exact(&mut f, &mut head).ok()?;
    if &head[..4] != b"lmgg" {
        return None;
    }
    let ftype = i32::from_le_bytes([head[44], head[45], head[46], head[47]]) % 1000;
    (!NATIVE_WHISPER_FTYPES.contains(&ftype)).then_some(ftype)
}

impl NativeWhisper {
    /// Why this Whisper configuration cannot run on voxtype 2.0's native
    /// `voxasr` engine, if it cannot.
    pub fn unsupported(config: &WhisperConfig) -> Option<String> {
        let path = match super::whisper::resolve_model_path_in(&Config::models_dir(), &config.model)
        {
            Ok(p) => p,
            // Loading reports a missing model with the usual message.
            Err(_) => return None,
        };
        let mut head = [0u8; 48];
        let read = std::fs::File::open(&path)
            .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head));
        if read.is_err() || &head[..4] != b"lmgg" {
            return Some(format!(
                "{} is not a whisper.cpp ggml model",
                path.display()
            ));
        }
        let ftype = i32::from_le_bytes([head[44], head[45], head[46], head[47]]) % 1000;
        if !NATIVE_WHISPER_FTYPES.contains(&ftype) {
            return Some(format!(
                "{} uses unsupported ggml weight type {ftype}; run `voxtype setup migrate` to switch to a supported Whisper or Parakeet GGUF model",
                path.display()
            ));
        }
        None
    }

    /// whisper-rs's default: at most 4 threads.
    pub fn threads(config: &WhisperConfig, inference: &InferenceConfig) -> usize {
        inference
            .threads
            .or(config.threads)
            .unwrap_or_else(|| num_cpus::get().min(4))
    }

    /// The engine's runtime for `threads` (shared with every native model).
    pub fn runtime(threads: usize) -> Result<Arc<voxasr::Runtime>, TranscribeError> {
        registry().runtime(threads)
    }

    /// The device to load on: `[inference] device` when set; otherwise
    /// whisper.cpp's device, translated from its numbering (ggml's Vulkan
    /// device list, GGML_VK_VISIBLE_DEVICES included) so both runtimes use
    /// the same GPU: `[whisper] gpu_device`, or when that is unset the
    /// device `VOXTYPE_VULKAN_DEVICE`'s vendor resolves to (whisper.cpp's
    /// default device when it resolves to none); otherwise the best device.
    /// `Err` when whisper.cpp's device cannot be matched exactly: Whisper
    /// then stays on whisper.cpp.
    pub fn device(
        config: &WhisperConfig,
        inference: &InferenceConfig,
        runtime: &voxasr::Runtime,
    ) -> Result<Choice, String> {
        let set = inference
            .device
            .as_deref()
            .is_some_and(|d| !d.trim().is_empty());
        if set {
            if config.gpu_device.is_some() {
                tracing::info!("[inference] device is set, so [whisper] gpu_device is not used");
            } else if crate::setup::gpu::get_selected_gpu_vendor().is_some() {
                tracing::info!("[inference] device is set, so VOXTYPE_VULKAN_DEVICE is not used");
            }
            return Ok(device_choice("auto", inference));
        }
        let (n, what) = match config.gpu_device {
            Some(n) => (n, format!("gpu_device = {n}")),
            None => match crate::setup::gpu::vendor_gpu_device() {
                Some((vendor, Some(n))) => {
                    (n, format!("VOXTYPE_VULKAN_DEVICE={vendor:?} (device {n})"))
                }
                // whisper.cpp then runs on its default device, 0.
                Some((vendor, None)) => (
                    0,
                    format!("VOXTYPE_VULKAN_DEVICE={vendor:?} (unmatched, device 0)"),
                ),
                None => return Ok(device_choice("auto", inference)),
            },
        };
        let (choice, name) = runtime
            .whisper_cpp_gpu(n)
            .map_err(|e| format!("{what} cannot be matched to the same device: {e}"))?;
        match (&choice, name) {
            (Choice::Vulkan(Some(i)), Some(name)) => tracing::info!(
                "{what} is whisper.cpp's {name}; the native engine uses it as vulkan:{i}"
            ),
            _ => tracing::info!(
                "{what}: whisper.cpp lists no GPU there and runs on the CPU; so does the native \
                 engine"
            ),
        }
        Ok(choice)
    }

    /// Fail if `[whisper] gpu_required` is set and loading Whisper on the
    /// native engine would put it on the CPU. Loads nothing.
    pub fn check_gpu(
        config: &WhisperConfig,
        inference: &InferenceConfig,
    ) -> Result<(), TranscribeError> {
        if !config.gpu_required {
            return Ok(());
        }
        if let Some(reason) = crate::gpu_quarantine::cpu_reason() {
            return Err(TranscribeError::GpuUnavailable(reason));
        }
        let runtime = Self::runtime(Self::threads(config, inference))?;
        let _hold = runtime.hold_instance();
        match Self::device(config, inference, &runtime) {
            Ok(choice) => {
                let selected = runtime
                    .select(&choice)
                    .map_err(|e| TranscribeError::GpuUnavailable(format!("native engine: {e}")))?;
                if let Some(reason) = native_cpu_fallback_reason(&choice, &selected) {
                    return Err(TranscribeError::GpuUnavailable(reason));
                }
                Ok(())
            }
            Err(why) => Err(TranscribeError::GpuUnavailable(format!(
                "native engine: {why}"
            ))),
        }
    }

    pub fn new(
        config: &WhisperConfig,
        inference: &InferenceConfig,
        choice: Choice,
    ) -> Result<Self, TranscribeError> {
        let config = config.effective_for_model(&config.model);
        let threads = Self::threads(&config, inference);
        let flow = WhisperFlow::try_new(&config, threads)?;
        let path = super::whisper::resolve_model_path_in(&Config::models_dir(), &config.model)?;
        let path = path.to_string_lossy().into_owned();
        if config.flash_attention {
            tracing::debug!(
                "flash_attention = true: the native engine's attention is always fused"
            );
        }
        let inner = Arc::new(Inner {
            name: "Whisper",
            path,
            choice,
            gpu_required: config.gpu_required,
            threads,
            release: gpu_release(inference),
            idle: Duration::from_secs(inference.gpu_idle_secs.max(1)),
            max_window: 0,
            window_overlap: 0,
            chunking: None,
            language: None,
            transcript_style: None,
            text_normalization: false,
            runtime: registry().runtime(threads)?,
            state: Mutex::new(State::default()),
        });
        let reaper = (inner.release == GpuRelease::Idle).then(|| {
            let stop = Arc::new(Stop::default());
            spawn_reaper(Arc::downgrade(&inner), stop.clone());
            stop
        });
        let this = Self {
            flow,
            inner,
            reaper,
        };
        {
            let mut state = lock(&this.inner.state);
            this.inner.ensure_loaded(&mut state)?;
            let loaded = state.loaded.as_ref().expect("loaded above");
            if !loaded.model.is_whisper() {
                return Err(TranscribeError::InitFailed(format!(
                    "{} is not a Whisper model",
                    this.inner.path
                )));
            }
        }
        Ok(this)
    }

    /// Run `f` on a session; on a lost GPU, record a strike, reload on the
    /// CPU and run it once more there (unless `gpu_required` forbids CPU fallback).
    fn with_session<R>(
        &self,
        f: impl Fn(&mut voxasr::WhisperSession) -> Result<R, voxasr::Error>,
    ) -> Result<R, TranscribeError> {
        match self.with_session_once(&f) {
            Err(Lost { device, error }) => {
                self.inner.device_lost(&device, &error);
                if self.inner.gpu_required {
                    return Err(TranscribeError::GpuUnavailable(format!(
                        "GPU {device} was lost: {error}"
                    )));
                }
                self.with_session_once(&f).map_err(|l| {
                    TranscribeError::InferenceFailed(format!(
                        "native engine: Whisper failed on the CPU after losing the GPU: {}",
                        l.error
                    ))
                })?
            }
            Ok(r) => r,
        }
    }

    fn with_session_once<R>(
        &self,
        f: &impl Fn(&mut voxasr::WhisperSession) -> Result<R, voxasr::Error>,
    ) -> Result<Result<R, TranscribeError>, Lost> {
        let (mut session, gpu) = match self.checkout() {
            Ok(s) => s,
            Err(e) => return Ok(Err(e)),
        };
        let result = {
            let _phase = gpu
                .as_deref()
                .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "transcribe"));
            f(&mut session)
        };
        match result {
            Ok(r) => {
                self.checkin(session);
                Ok(Ok(r))
            }
            Err(e) if e.device_lost() => {
                drop(session);
                Err(Lost {
                    device: gpu.unwrap_or_else(|| "cpu".into()),
                    error: e,
                })
            }
            // The session's state is suspect after a failure: drop it.
            Err(e) => Ok(Err(TranscribeError::InferenceFailed(format!(
                "native engine: {e}"
            )))),
        }
    }

    fn checkout(&self) -> Result<(voxasr::WhisperSession, Option<String>), TranscribeError> {
        let inner = &self.inner;
        let mut state = lock(&inner.state);
        inner.ensure_loaded(&mut state)?;
        state.last_use = Some(Instant::now());
        let loaded = state.loaded.as_mut().expect("loaded above");
        let gpu = loaded.gpu.clone();
        let session = match loaded.whisper_sessions.pop() {
            Some(s) => s,
            None => {
                let _phase = gpu
                    .as_deref()
                    .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "prepare"));
                loaded.model.whisper_session().map_err(|e| {
                    TranscribeError::InferenceFailed(format!("native engine session: {e}"))
                })?
            }
        };
        Ok((session, gpu))
    }

    fn checkin(&self, session: voxasr::WhisperSession) {
        let mut state = lock(&self.inner.state);
        state.last_use = Some(Instant::now());
        if let Some(loaded) = state.loaded.as_mut() {
            if Arc::ptr_eq(&loaded.model, session.model())
                && loaded.whisper_sessions.len() < POOL_CAP
            {
                loaded.whisper_sessions.push(session);
                return;
            }
        }
        drop(state);
        drop(session);
    }
}

impl WhisperBackend for NativeWhisper {
    fn full(&self, samples: &[f32], spec: &DecodeSpec) -> Result<Decoded, TranscribeError> {
        use voxasr::whisper_decode::Params;
        let mut p = if spec.beam {
            Params::beam(5)
        } else {
            Params::greedy(1)
        };
        p.language = spec.language.clone();
        p.translate = spec.translate;
        p.suppress_blank = true;
        p.suppress_nst = true;
        p.no_context = true;
        p.initial_prompt = spec.initial_prompt.as_ref().map(|s| s.as_bytes().to_vec());
        p.single_segment = spec.single_segment;
        if let Some(ctx) = spec.audio_ctx {
            p.audio_ctx = ctx;
        }
        let out = self.with_session(|s| s.full(samples, &p))?;
        let no_speech = out.no_speech_windows > 0;
        let mut segments = Vec::with_capacity(out.segments.len());
        for seg in out.segments {
            // whisper-rs's `to_str` fails on bytes that are not UTF-8.
            let text = String::from_utf8(seg.text).map_err(|e| {
                TranscribeError::InferenceFailed(format!("Invalid UTF-8 in a segment: {e}"))
            })?;
            segments.push(RawSegment {
                start_cs: seg.t0,
                end_cs: seg.t1,
                text,
            });
        }
        Ok(Decoded {
            segments,
            no_speech,
        })
    }

    fn lang_detect(
        &self,
        samples: &[f32],
        _threads: usize,
    ) -> Result<(i32, Vec<f32>), TranscribeError> {
        let (id, probs) = self.with_session(|s| s.lang_detect(samples))?;
        Ok((id as i32, probs))
    }

    fn lang_id(&self, code: &str) -> Option<i32> {
        voxasr::whisper::lang_id(code).map(|i| i as i32)
    }

    fn lang_str(&self, id: i32) -> Option<&'static str> {
        usize::try_from(id).ok().and_then(voxasr::whisper::lang_str)
    }
}

impl Transcriber for NativeWhisper {
    /// Reload a released or lost model and have a session's buffers
    /// allocated while the user speaks.
    fn prepare(&self) {
        let inner = &self.inner;
        let mut state = lock(&inner.state);
        inner.end_quarantine(&mut state);
        if let Err(e) = inner.ensure_loaded(&mut state) {
            tracing::warn!("Whisper prepare: {e}");
            return;
        }
        state.last_use = Some(Instant::now());
        let loaded = state.loaded.as_mut().expect("loaded above");
        if !loaded.whisper_sessions.is_empty() {
            return;
        }
        let _phase = loaded
            .gpu
            .as_deref()
            .map(|g| crate::gpu_quarantine::phase(ENGINE, g, "prepare"));
        match loaded.model.whisper_session().and_then(|mut s| {
            s.prepare()?;
            Ok(s)
        }) {
            Ok(s) => loaded.whisper_sessions.push(s),
            Err(e) => tracing::warn!("Whisper prepare: {e}"),
        }
    }

    fn set_vocabulary(&self, terms: &[String]) {
        self.flow.set_vocabulary(terms);
    }

    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        let r = self.flow.transcribe(self, samples);
        self.inner.after_call();
        r
    }

    fn transcribe_with_hints(
        &self,
        samples: &[f32],
        hints: &super::RequestHints,
    ) -> Result<String, TranscribeError> {
        let r = self.flow.transcribe_with_hints(self, samples, hints);
        self.inner.after_call();
        r
    }

    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        let r = self.flow.transcribe_timed(self, samples);
        self.inner.after_call();
        r
    }

    fn transcribe_timed_with_hints(
        &self,
        samples: &[f32],
        hints: &super::RequestHints,
    ) -> Result<Vec<TimedSegment>, TranscribeError> {
        let r = self.flow.transcribe_timed_with_hints(self, samples, hints);
        self.inner.after_call();
        r
    }

    fn last_detected_language(&self) -> Option<String> {
        self.flow.last_detected_language()
    }

    fn runtime_metadata(&self) -> RuntimeMetadata {
        lock(&self.inner.state).metadata.clone()
    }
}

/// Meeting lines: by the word rules when there are words, else the text as
/// one line over the clip.
fn lines(text: &str, words: &[TimedWord], duration_secs: f32) -> Vec<TimedSegment> {
    let lines = lines_from_words(words);
    if !lines.is_empty() {
        return lines;
    }
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    vec![TimedSegment {
        text: text.to_string(),
        start_secs: 0.0,
        end_secs: duration_secs,
        words: Vec::new(),
    }]
}

/// Whether the native engine transcribes `model` (a `[gguf]` model name or
/// path): its architecture and head are ones voxasr has. An unreadable file
/// is not, so it goes where it went before, the GGUF worker.
#[cfg(test)]
pub(crate) fn transcribes(model: &str) -> bool {
    resolve_model(model)
        .ok()
        .and_then(|path| voxasr::Runtime::inspect(&path).ok())
        .is_some_and(|info| info.transcribes())
}

fn resolve_model(model: &str) -> Result<String, TranscribeError> {
    let path = crate::model_selection::model_path_in(&Config::models_dir(), model);
    std::fs::metadata(&path)
        .map_err(|e| TranscribeError::ModelNotFound(format!("{}: {e}", path.display())))?;
    Ok(path.to_string_lossy().into_owned())
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Why the native engine's selected device fails `[whisper] gpu_required`,
/// or `None` when a Vulkan GPU was selected.
fn native_cpu_fallback_reason(choice: &Choice, selected: &Selected) -> Option<String> {
    match selected {
        Selected::Vulkan(_) | Selected::Hexagon(_) | Selected::Metal(_) => None,
        Selected::Cpu => Some(match choice {
            Choice::Cpu => "Device selection resolved to CPU (no Vulkan GPU selected)".to_string(),
            Choice::Vulkan(Some(index)) => {
                format!("GPU device {index} not found: Vulkan backend selected CPU")
            }
            Choice::Hexagon => "Hexagon NPU selected, but backend fell back to CPU".to_string(),
            Choice::Metal => "Metal GPU selected, but backend fell back to CPU".to_string(),
            Choice::Auto | Choice::Vulkan(None) => {
                "No GPU found: the native engine Vulkan backend enumerated no usable GPU"
                    .to_string()
            }
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inference(device: Option<&str>) -> InferenceConfig {
        InferenceConfig {
            device: device.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn inference_device_wins_over_the_family_backend() {
        assert_eq!(
            device_choice("vulkan", &inference(None)),
            Choice::Vulkan(None)
        );
        assert_eq!(
            device_choice("vulkan", &inference(Some("cpu"))),
            Choice::Cpu
        );
        assert_eq!(device_choice("CPU_ACCEL", &inference(None)), Choice::Cpu);
        assert_eq!(
            device_choice("auto", &inference(Some("vulkan:1"))),
            Choice::Vulkan(Some(1))
        );
        assert_eq!(device_choice("auto", &inference(Some(" "))), Choice::Auto);
        // Backends the engine lacks pick the best device there is.
        assert_eq!(device_choice("cuda", &inference(None)), Choice::Auto);
    }

    #[test]
    fn gpu_release_setting_wins() {
        let set = InferenceConfig {
            gpu_release: Some(GpuRelease::AfterEach),
            ..Default::default()
        };
        assert_eq!(gpu_release(&set), GpuRelease::AfterEach);
    }

    fn supply(dir: &Path, name: &str, files: &[(&str, &str)]) {
        let d = dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        for (f, v) in files {
            std::fs::write(d.join(f), format!("{v}\n")).unwrap();
        }
    }

    #[test]
    fn battery_means_discharging_with_no_mains() {
        let t = tempfile::tempdir().unwrap();
        assert!(!on_battery(t.path()), "no supplies: a desktop");
        supply(
            t.path(),
            "BAT0",
            &[("type", "Battery"), ("status", "Discharging")],
        );
        assert!(on_battery(t.path()));
        supply(t.path(), "AC", &[("type", "Mains"), ("online", "1")]);
        assert!(!on_battery(t.path()));
        assert!(!on_battery(&t.path().join("missing")));
    }

    #[test]
    fn lines_fall_back_to_one_line_over_the_clip() {
        assert!(lines("  ", &[], 2.0).is_empty());
        let one = lines(" Hello there. ", &[], 2.5);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].text, "Hello there.");
        assert_eq!((one[0].start_secs, one[0].end_secs), (0.0, 2.5));
        let words = [
            TimedWord {
                text: "Hello".into(),
                start_secs: 0.1,
                end_secs: 0.4,
            },
            TimedWord {
                text: "there.".into(),
                start_secs: 0.5,
                end_secs: 0.9,
            },
        ];
        let timed = lines("Hello there.", &words, 2.5);
        assert_eq!((timed[0].start_secs, timed[0].end_secs), (0.1, 0.9));
    }

    #[test]
    fn a_missing_model_names_the_path() {
        let cfg = ParakeetConfig {
            model: "/nonexistent/voxtype/parakeet.gguf".into(),
            ..Default::default()
        };
        let err = NativeTranscriber::parakeet(&cfg, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ModelNotFound(_)), "{err}");
        assert!(err
            .to_string()
            .contains("/nonexistent/voxtype/parakeet.gguf"));
    }

    #[test]
    fn cohere_checks_language_and_model_before_loading() {
        let cfg = CohereConfig {
            model: "/nonexistent/voxtype/cohere.gguf".into(),
            language: "xx".into(),
            ..Default::default()
        };
        let err = NativeTranscriber::cohere(&cfg, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ConfigError(_)), "{err}");
        let cfg = CohereConfig {
            model: "/nonexistent/voxtype/cohere.gguf".into(),
            transcript_mode: "formal".into(),
            ..Default::default()
        };
        let err = NativeTranscriber::cohere(&cfg, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ConfigError(_)), "{err}");
        let cfg = CohereConfig {
            model: "/nonexistent/voxtype/cohere.gguf".into(),
            transcript_mode: "clean".into(),
            ..Default::default()
        };
        let err = NativeTranscriber::cohere(&cfg, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ModelNotFound(_)), "{err}");
    }

    /// A ggml header with weight type `ftype`, in a temporary directory.
    fn ggml_header(t: &tempfile::TempDir, ftype: i32) -> String {
        let path = t.path().join(format!("ggml-{ftype}.bin"));
        let mut head = b"lmgg".to_vec();
        for v in [51864i32, 1500, 384, 6, 4, 448, 384, 6, 4, 80, ftype] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&path, &head).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn whisper_settings_the_engine_lacks_stay_on_whisper_cpp() {
        let t = tempfile::tempdir().unwrap();
        // flash_attention is satisfied (the engine's attention is always
        // fused) and gpu_device is translated, so neither keeps a config on
        // whisper.cpp.
        let f16 = ggml_header(&t, 1);
        for cfg in [
            WhisperConfig {
                model: f16.clone(),
                flash_attention: true,
                ..Default::default()
            },
            WhisperConfig {
                model: f16.clone(),
                gpu_device: Some(1),
                ..Default::default()
            },
        ] {
            assert_eq!(NativeWhisper::unsupported(&cfg), None);
        }
        // Q5_0 (ftype 8, with quantization version 1000) is natively supported now.
        let q5 = WhisperConfig {
            model: ggml_header(&t, 1008),
            ..Default::default()
        };
        assert_eq!(NativeWhisper::unsupported(&q5), None);

        // An unsupported exotic quantization (ftype 6 = legacy Q4_2) is rejected.
        let legacy_q4_2 = WhisperConfig {
            model: ggml_header(&t, 1006),
            ..Default::default()
        };
        assert!(NativeWhisper::unsupported(&legacy_q4_2)
            .unwrap()
            .contains("weight type 6"));
    }

    #[test]
    fn inference_device_wins_over_gpu_device() {
        let runtime = voxasr::Runtime::new(voxasr::RuntimeOptions {
            threads: 1,
            ..Default::default()
        })
        .unwrap();
        let config = WhisperConfig {
            gpu_device: Some(7),
            ..Default::default()
        };
        let inference = InferenceConfig {
            device: Some("cpu".into()),
            ..Default::default()
        };
        assert_eq!(
            NativeWhisper::device(&config, &inference, &runtime),
            Ok(Choice::Cpu)
        );
    }

    /// Every code and name in voxasr's Whisper language table resolves cleanly.
    #[test]
    fn whisper_language_table_roundtrips() {
        for &(code, id, name) in voxasr::whisper_model::LANGUAGES.iter() {
            assert_eq!(voxasr::whisper::lang_id(code), Some(id), "{code}");
            assert_eq!(voxasr::whisper::lang_id(name), Some(id), "{name}");
            assert_eq!(voxasr::whisper::lang_str(id), Some(code));
        }
        assert_eq!(voxasr::whisper::lang_id("xx"), None);
    }

    #[test]
    fn native_whisper_rejects_invalid_language_weights_before_model_load() {
        for bad in [-0.25f32, f32::NAN, f32::INFINITY] {
            let mut config = WhisperConfig::default();
            config.language_weights.insert("pl".into(), bad);
            let err = NativeWhisper::new(&config, &InferenceConfig::default(), Choice::Cpu)
                .err()
                .expect("invalid language weight must be rejected");
            assert!(
                matches!(err, TranscribeError::ConfigError(_)),
                "expected ConfigError, got {err}"
            );
            assert!(err.to_string().contains("pl"), "{err}");
        }
    }

    #[test]
    fn gguf_streaming_is_a_config_error() {
        // Explicit offline-only architecture rejects streaming before disk I/O.
        for arch in [
            "sensevoice",
            "moonshine",
            "paraformer",
            "qwen3_asr",
            "voxtral",
        ] {
            let cfg = GgufConfig {
                model: "/nonexistent/x.gguf".into(),
                architecture: arch.into(),
                streaming: true,
                ..Default::default()
            };
            let err = NativeTranscriber::gguf(&cfg, &InferenceConfig::default())
                .err()
                .unwrap();
            assert!(
                matches!(err, TranscribeError::ConfigError(_)),
                "{arch}: {err}"
            );
            assert!(err.to_string().contains("offline only"), "{arch}: {err}");
        }

        // Known offline-only catalog model rejects streaming even when architecture is empty.
        let catalog_offline = GgufConfig {
            model: "moonshine-base-Q8_0.gguf".into(),
            architecture: String::new(),
            streaming: true,
            ..Default::default()
        };
        let err = NativeTranscriber::gguf(&catalog_offline, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ConfigError(_)), "{err}");

        // Valid streaming architecture resolves the model file and reports missing/corrupt files.
        let missing_ms = GgufConfig {
            model: "/nonexistent/moonshine-streaming-small-Q8_0.gguf".into(),
            architecture: "moonshine_streaming".into(),
            streaming: true,
            ..Default::default()
        };
        let err = NativeTranscriber::gguf(&missing_ms, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ModelNotFound(_)), "{err}");

        // Corrupt GGUF file fails cleanly during inspection.
        let dir = tempfile::tempdir().unwrap();
        let corrupt = dir.path().join("corrupt-moonshine.gguf");
        std::fs::write(&corrupt, b"not-a-gguf").unwrap();
        let corrupt_cfg = GgufConfig {
            model: corrupt.to_string_lossy().into_owned(),
            architecture: "moonshine_streaming".into(),
            streaming: true,
            ..Default::default()
        };
        let err = NativeTranscriber::gguf(&corrupt_cfg, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::InitFailed(_)), "{err}");

        // Stub GGUF header whose architecture is offline-only (sensevoice) rejects streaming
        // even when config.architecture is left empty.
        let stub = dir.path().join("custom-offline.gguf");
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(&0u64.to_le_bytes());
        buf.extend_from_slice(&1u64.to_le_bytes());
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes());
        let val = b"sensevoice";
        buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
        buf.extend_from_slice(val);
        std::fs::write(&stub, &buf).unwrap();
        let stub_cfg = GgufConfig {
            model: stub.to_string_lossy().into_owned(),
            architecture: String::new(),
            streaming: true,
            ..Default::default()
        };
        let err = NativeTranscriber::gguf(&stub_cfg, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ConfigError(_)), "{err}");
        assert!(err.to_string().contains("offline only"), "{err}");
    }

    fn apply_streaming_event(buf: &mut String, ev: &super::super::StreamingEvent) {
        match ev {
            super::super::StreamingEvent::Partial { text, .. }
            | super::super::StreamingEvent::Final { text, .. } => {
                buf.push_str(text);
            }
            super::super::StreamingEvent::RevisePartial {
                backspace, text, ..
            }
            | super::super::StreamingEvent::Replace {
                backspace, text, ..
            } => {
                let keep = buf.chars().count().saturating_sub(*backspace);
                *buf = buf.chars().take(keep).collect();
                buf.push_str(text);
            }
            super::super::StreamingEvent::Idle(_)
            | super::super::StreamingEvent::Ended
            | super::super::StreamingEvent::Error(_) => {}
        }
    }

    fn find_real_moonshine_streaming_model() -> Option<std::path::PathBuf> {
        if let Ok(path) = std::env::var("VOXTYPE_TEST_MOONSHINE_STREAMING_GGUF") {
            let p = std::path::PathBuf::from(path);
            if p.is_file() {
                return Some(p);
            }
        }
        let default = Config::models_dir().join("moonshine-streaming-small-Q8_0.gguf");
        default.is_file().then_some(default)
    }

    #[tokio::test]
    async fn moonshine_streaming_real_model_offline_streaming_and_cancel() {
        let Some(model_path) = find_real_moonshine_streaming_model() else {
            eprintln!(
                "skipping real-model Moonshine Streaming test (moonshine-streaming-small-Q8_0.gguf not present)"
            );
            return;
        };

        let wav_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/vad/speech_long.wav");
        let wav_bytes = std::fs::read(&wav_path).expect("read speech_long.wav");
        let pcm = voxasr::wav::parse(&wav_bytes).expect("parse 16 kHz mono WAV");
        assert!(!pcm.is_empty());

        // 1. Offline mode (streaming = false) transcribes on both CPU and auto (Vulkan/CPU)
        //    and does not expose StreamingTranscriber.
        let offline_cfg = GgufConfig {
            model: model_path.to_string_lossy().into_owned(),
            architecture: "moonshine_streaming".into(),
            language: "en".into(),
            streaming: false,
            ..Default::default()
        };
        let cpu_inference = InferenceConfig {
            device: Some("cpu".into()),
            ..Default::default()
        };
        let cpu_offline_tx = NativeTranscriber::gguf(&offline_cfg, &cpu_inference)
            .expect("load moonshine_streaming offline on CPU");
        assert!(cpu_offline_tx.as_streaming().is_none());
        let cpu_offline_text = cpu_offline_tx
            .transcribe(&pcm)
            .expect("CPU offline moonshine_streaming transcribe");
        eprintln!(
            "MOONSHINE OFFLINE [{}]: {cpu_offline_text}",
            cpu_offline_tx
                .runtime_metadata()
                .backend
                .unwrap_or_else(|| "cpu".into())
        );
        assert!(
            !cpu_offline_text.trim().is_empty(),
            "CPU offline transcript must not be empty"
        );

        let offline_tx = NativeTranscriber::gguf(&offline_cfg, &InferenceConfig::default())
            .expect("load moonshine_streaming offline");
        assert!(offline_tx.as_streaming().is_none());
        let offline_text = offline_tx
            .transcribe(&pcm)
            .expect("offline moonshine_streaming transcribe");
        let backend = offline_tx
            .runtime_metadata()
            .backend
            .unwrap_or_else(|| "unknown".into());
        eprintln!("MOONSHINE OFFLINE [{backend}]: {offline_text}");
        assert!(
            !offline_text.trim().is_empty(),
            "offline transcript must not be empty"
        );
        assert_eq!(
            offline_text.trim(),
            cpu_offline_text.trim(),
            "CPU and default/Vulkan offline transcripts should agree"
        );

        // 2. On-demand loading keeps streaming disabled on the transcriber even when streaming = true.
        let on_demand_cfg = GgufConfig {
            model: model_path.to_string_lossy().into_owned(),
            architecture: "moonshine_streaming".into(),
            language: "en".into(),
            streaming: true,
            on_demand_loading: true,
            ..Default::default()
        };
        let on_demand_tx = NativeTranscriber::gguf(&on_demand_cfg, &InferenceConfig::default())
            .expect("load moonshine_streaming on-demand");
        assert!(on_demand_tx.as_streaming().is_none());

        // 3. Live streaming mode (streaming = true): feed 160 ms chunks, verify incremental
        //    partials/revisions arrive before EOF and reconstructed final text matches offline.
        let stream_cfg = GgufConfig {
            model: model_path.to_string_lossy().into_owned(),
            architecture: "moonshine_streaming".into(),
            language: "en".into(),
            streaming: true,
            ..Default::default()
        };
        let stream_tx = NativeTranscriber::gguf(&stream_cfg, &InferenceConfig::default())
            .expect("load moonshine_streaming for live streaming");
        let streaming = stream_tx
            .as_streaming()
            .expect("moonshine_streaming must expose StreamingTranscriber");
        assert_eq!(
            streaming.revises_typed_partials(),
            Some("[gguf] streaming = false")
        );

        let (samples_tx, samples_rx) = tokio::sync::mpsc::channel(64);
        let mut handle = streaming
            .start_stream(samples_rx)
            .expect("start moonshine stream");

        let feed_pcm = pcm.clone();
        let feeder = tokio::spawn(async move {
            for chunk in feed_pcm.chunks(2560) {
                samples_tx.send(chunk.to_vec()).await.unwrap();
            }
            drop(samples_tx);
        });

        let mut reconstructed = String::new();
        let mut partial_events = 0usize;
        let mut final_events = 0usize;
        let mut saw_ended = false;
        while let Some(ev) = handle.events.recv().await {
            match &ev {
                super::super::StreamingEvent::Partial { .. }
                | super::super::StreamingEvent::RevisePartial { .. } => {
                    partial_events += 1;
                    apply_streaming_event(&mut reconstructed, &ev);
                }
                super::super::StreamingEvent::Final { .. }
                | super::super::StreamingEvent::Replace { .. } => {
                    final_events += 1;
                    apply_streaming_event(&mut reconstructed, &ev);
                }
                super::super::StreamingEvent::Idle(event) => {
                    unreachable!("not sent here: {event:?}")
                }
                super::super::StreamingEvent::Ended => {
                    saw_ended = true;
                    break;
                }
                super::super::StreamingEvent::Error(e) => {
                    panic!("unexpected Moonshine streaming error: {e}");
                }
            }
        }
        feeder.await.unwrap();
        handle.task.await.unwrap().expect("stream task succeeded");
        eprintln!(
            "MOONSHINE STREAMING [{backend}] (partials={partial_events}, finals={final_events}): {reconstructed}"
        );
        assert!(
            partial_events > 0,
            "expected incremental Partial/RevisePartial events before EOF"
        );
        assert_eq!(final_events, 1, "expected exactly one Final/Replace commit");
        assert!(saw_ended, "expected Ended event");
        assert_eq!(
            reconstructed.trim(),
            offline_text.trim(),
            "streaming transcript should match offline transcript"
        );

        // 4. Mid-stream cancellation: cancel while audio channel is still open,
        //    verify clean termination (Ended arrives, no Final/Replace after cancel, no panic/hang).
        let (cancel_samples_tx, cancel_samples_rx) = tokio::sync::mpsc::channel(16);
        let mut cancel_handle = streaming
            .start_stream(cancel_samples_rx)
            .expect("start moonshine stream for cancel");
        for chunk in pcm.chunks(2560).take(6) {
            cancel_samples_tx.send(chunk.to_vec()).await.unwrap();
        }
        // Cancel immediately without dropping cancel_samples_tx first.
        let _ = cancel_handle.cancel.send(());
        let mut cancel_saw_ended = false;
        let mut cancel_saw_final = false;
        while let Some(ev) = cancel_handle.events.recv().await {
            match ev {
                super::super::StreamingEvent::Final { .. }
                | super::super::StreamingEvent::Replace { .. } => {
                    cancel_saw_final = true;
                }
                super::super::StreamingEvent::Ended => {
                    cancel_saw_ended = true;
                    break;
                }
                super::super::StreamingEvent::Error(e) => {
                    panic!("unexpected error during cancel: {e}");
                }
                super::super::StreamingEvent::Partial { .. }
                | super::super::StreamingEvent::RevisePartial { .. }
                | super::super::StreamingEvent::Idle(_) => {}
            }
        }
        drop(cancel_samples_tx);
        cancel_handle
            .task
            .await
            .unwrap()
            .expect("cancelled stream task should exit cleanly");
        assert!(cancel_saw_ended, "cancelled stream must emit Ended");
        assert!(
            !cancel_saw_final,
            "cancelled stream must not flush a Final/Replace event"
        );
    }

    #[test]
    fn unreadable_gguf_models_stay_with_the_worker() {
        assert!(!transcribes("/nonexistent/voxtype/gigaam.gguf"));
    }

    #[test]
    fn parakeet_streaming_validates_config_and_resolves_model() {
        let valid = ParakeetConfig {
            model: "/nonexistent/x.gguf".into(),
            streaming: ParakeetStreamingMode::Native,
            ..Default::default()
        };
        let err = NativeTranscriber::parakeet(&valid, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ModelNotFound(_)), "{err}");

        let invalid = ParakeetConfig {
            model: "/nonexistent/x.gguf".into(),
            streaming: ParakeetStreamingMode::Native,
            streaming_chunk_secs: 0.0,
            ..Default::default()
        };
        let err = NativeTranscriber::parakeet(&invalid, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ConfigError(_)), "{err}");

        // Window mode does not touch native ParakeetStreamConfig.
        let window = ParakeetConfig {
            model: "/nonexistent/x.gguf".into(),
            streaming: ParakeetStreamingMode::Window,
            streaming_chunk_secs: 0.0,
            ..Default::default()
        };
        let err = NativeTranscriber::parakeet(&window, &InferenceConfig::default())
            .err()
            .unwrap();
        assert!(matches!(err, TranscribeError::ModelNotFound(_)), "{err}");
    }

    #[test]
    fn parakeet_streaming_strategy_routes_tdt_ultra_and_native_models() {
        use ParakeetStreamingMode as Mode;
        use ParakeetStreamingStrategy as Strategy;

        // Batch-trained Parakeet TDT & Ultra route through sliding window for
        // both streaming = true (Auto) and streaming = "window", while still
        // honoring explicit streaming = "native".
        for model in [
            "parakeet-tdt-0.6b-v3-Q8_0.gguf",
            "parakeet-ultra-Q4_K_M.gguf",
            "parakeet-ultra-Q8_0.gguf",
        ] {
            assert_eq!(
                resolve_parakeet_streaming_strategy(Mode::Off, model, Some("tdt"), false),
                Strategy::Batch,
                "{model}"
            );
            assert_eq!(
                resolve_parakeet_streaming_strategy(Mode::Auto, model, Some("tdt"), false),
                Strategy::SlidingWindow,
                "{model}"
            );
            assert_eq!(
                resolve_parakeet_streaming_strategy(Mode::Window, model, Some("tdt"), false),
                Strategy::SlidingWindow,
                "{model}"
            );
            assert_eq!(
                resolve_parakeet_streaming_strategy(Mode::Native, model, Some("tdt"), false),
                Strategy::Native,
                "{model}"
            );
            assert_eq!(
                resolve_parakeet_streaming_strategy(Mode::Window, model, Some("tdt"), true),
                Strategy::Batch,
                "on_demand_loading disables streaming for {model}"
            );
        }

        // Native streaming checkpoints (Nemotron RNN-T / streaming-trained)
        // keep native cache-aware streaming under streaming = true (Auto),
        // while explicit "window" still forces sliding-window.
        let nemotron = "nemotron-3.5-asr-streaming-0.6b-Q8_0.gguf";
        assert_eq!(
            resolve_parakeet_streaming_strategy(Mode::Auto, nemotron, Some("rnnt"), false),
            Strategy::Native
        );
        assert_eq!(
            resolve_parakeet_streaming_strategy(Mode::Native, nemotron, Some("rnnt"), false),
            Strategy::Native
        );
        assert_eq!(
            resolve_parakeet_streaming_strategy(Mode::Window, nemotron, Some("rnnt"), false),
            Strategy::SlidingWindow
        );
        assert_eq!(
            resolve_parakeet_streaming_strategy(Mode::Off, nemotron, Some("rnnt"), false),
            Strategy::Batch
        );
    }

    #[test]
    fn diff_cumulative_handles_append_and_revision() {
        assert_eq!(diff_cumulative("", "Hello"), (0, "Hello".to_string()));
        assert_eq!(
            diff_cumulative("Hello", "Hello world"),
            (0, " world".to_string())
        );
        assert_eq!(
            diff_cumulative("Hello wrld", "Hello world"),
            (3, "orld".to_string())
        );
    }

    #[test]
    fn diff_cumulative_handles_empty_identical_shrink_and_multibyte_utf8() {
        assert_eq!(diff_cumulative("", ""), (0, String::new()));
        assert_eq!(diff_cumulative("Hello", "Hello"), (0, String::new()));
        assert_eq!(diff_cumulative("Hello", ""), (5, String::new()));
        // Multi-byte Latin: "é" is 2 bytes, 1 char.
        assert_eq!(
            diff_cumulative("café", "café latte"),
            (0, " latte".to_string())
        );
        assert_eq!(diff_cumulative("café", "cafe"), (1, "e".to_string()));
        // CJK: 3-byte chars, backspace count must be chars, not bytes.
        assert_eq!(
            diff_cumulative("日本語テスト", "日本語です"),
            (3, "です".to_string())
        );
        // 4-byte emoji:
        assert_eq!(
            diff_cumulative("hi 👋 world", "hi 🎉 world"),
            (7, "🎉 world".to_string())
        );
    }

    #[test]
    fn device_choice_parses_hexagon_and_npu() {
        assert_eq!(
            device_choice("auto", &inference(Some("hexagon"))),
            Choice::Hexagon
        );
        assert_eq!(
            device_choice("auto", &inference(Some("NPU"))),
            Choice::Hexagon
        );
        assert_eq!(device_choice("hexagon", &inference(None)), Choice::Hexagon);
    }

    #[test]
    fn hexagon_selected_satisfies_gpu_required_and_cpu_fallback_reports_reason() {
        let hex = Selected::Hexagon(voxasr::device::HexagonDevice {
            name: "Qualcomm Hexagon NPU".to_string(),
            soc: Some("Snapdragon X Elite".to_string()),
            caps: voxasr::device::HexagonCaps::default(),
            missing: None,
        });
        assert_eq!(native_cpu_fallback_reason(&Choice::Hexagon, &hex), None);
        assert_eq!(native_cpu_fallback_reason(&Choice::Auto, &hex), None);

        let fallback = native_cpu_fallback_reason(&Choice::Hexagon, &Selected::Cpu)
            .expect("Hexagon fallback to CPU must be reported");
        assert!(fallback.contains("Hexagon NPU"), "{fallback}");
    }

    #[test]
    fn gguf_with_empty_architecture_does_not_reject_valid_gguf_header_on_arch_mismatch() {
        // Minimal GGUF v3 header with general.architecture = "sensevoice".
        // Previously, empty GgufConfig.architecture ("") caused an immediate
        // "is a 'sensevoice' GGUF, not the configured '' architecture" error.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sensevoice-stub.gguf");
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
        buf.extend_from_slice(&0u64.to_le_bytes()); // n_tensors = 0
        buf.extend_from_slice(&1u64.to_le_bytes()); // n_kv = 1
                                                    // key: "general.architecture"
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes()); // GGUF_TYPE_STRING
        let val = b"sensevoice";
        buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
        buf.extend_from_slice(val);
        std::fs::write(&path, &buf).unwrap();

        let cfg = GgufConfig {
            model: path.to_string_lossy().into_owned(),
            architecture: String::new(),
            ..Default::default()
        };
        let err = NativeTranscriber::gguf(&cfg, &InferenceConfig::default())
            .err()
            .expect("stub GGUF without weights cannot load")
            .to_string();
        assert!(
            !err.contains("not the configured '' architecture"),
            "empty architecture should accept file's own arch, got: {err}"
        );
    }

    #[test]
    fn native_gpu_required_rejects_cpu_selection() {
        let auto_reason = native_cpu_fallback_reason(&Choice::Auto, &Selected::Cpu)
            .expect("CPU fallback must be rejected");
        assert!(auto_reason.contains("No GPU found"), "{auto_reason}");

        let explicit_reason = native_cpu_fallback_reason(&Choice::Vulkan(Some(2)), &Selected::Cpu)
            .expect("missing Vulkan index must be rejected");
        assert!(
            explicit_reason.contains("GPU device 2 not found"),
            "{explicit_reason}"
        );

        let cpu_reason = native_cpu_fallback_reason(&Choice::Cpu, &Selected::Cpu)
            .expect("explicit CPU choice must be rejected when gpu_required");
        assert!(cpu_reason.contains("CPU"), "{cpu_reason}");
    }

    #[test]
    fn native_check_gpu_refuses_explicit_cpu_device_when_required() {
        let config = WhisperConfig {
            gpu_required: true,
            ..Default::default()
        };
        let inference = InferenceConfig {
            device: Some("cpu".into()),
            ..Default::default()
        };
        let err = NativeWhisper::check_gpu(&config, &inference).unwrap_err();
        assert!(matches!(err, TranscribeError::GpuUnavailable(_)), "{err}");
    }
}
