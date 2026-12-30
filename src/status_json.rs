//! Waybar / external-consumer status-JSON contract.
//!
//! The shape emitted by `format_state_json` is the API voxtype exposes to
//! every downstream status consumer — Waybar via `voxtype status --follow`,
//! Quickshell, the planned audio bridge, a hypothetical future
//! StatusNotifierItem tray, or anything else that wants to render daemon
//! state without re-implementing the polling logic. It lives in the
//! library (rather than the binary-only `src/app/`) so any caller can
//! emit the same shape.
//!
//! ## Contract
//!
//! - Key order: `text, alt, class, tooltip` (then `model, device, backend,
//!   model_upgrade, osd_frontend_active` when extended, then
//!   `meeting_active, meeting_status[, meeting_id]` when extended *and*
//!   meeting info is supplied). `model_upgrade` is
//!   the `voxtype::model_upgrade::UpgradeStatus` object, or `null` when there
//!   is nothing to offer, no ONNX removal notice and nothing to clean up.
//!   `osd_frontend_active` is `quickshell`, `gtk4`, `native` or `none`.
//! - Whitespace: a single space after each `:` between key and value.
//! - The tooltip is a JSON string with `\n` (the two-byte escape) between
//!   lines, not a real `0x0a` newline — Waybar renders these client-side.
//! - String values are escaped via `serde_json::to_string`, so `"` and `\`
//!   in device or model names cannot break consumer parsers.
//!
//! `format_state_json_pins_byte_exact_output` and
//! `format_state_json_escapes_quotes_and_backslashes` lock this contract.
//! Changing the shape is a breaking change for every consumer.

use crate::config;
use crate::model_upgrade::UpgradeStatus;
use crate::setup;

/// Environment variable naming the file `voxtype-gguf-worker` reports its
/// bound backend in, and that file's name in the runtime directory.
pub const GGUF_STATUS_ENV: &str = "VOXTYPE_GGUF_STATUS_FILE";
pub const GGUF_STATUS_FILE: &str = "gguf_backend.json";
/// The file the daemon's native engine reports its loaded devices in.
pub const NATIVE_STATUS_FILE: &str = "native_backend.json";

/// Tooltip line shown while an offer is open (not declined).
pub const MODEL_UPDATE_LINE: &str = "Model update available";

/// Extended status info for JSON output. Three fields a status consumer
/// typically wants in tooltips alongside the base state: which model,
/// which audio device, and which compute backend.
#[derive(Debug, Clone)]
pub struct ExtendedStatusInfo {
    pub model: String,
    pub device: String,
    pub backend: String,
    /// `None` serializes as `null`: nothing to offer, notice or clean up.
    pub model_upgrade: Option<UpgradeStatus>,
    /// The OSD frontend in use: `quickshell`, `gtk4`, `native` or `none`.
    pub osd_frontend_active: String,
    /// The Local/Cloud setups. `None` leaves the key out (tests that pin
    /// the older shape).
    pub dictation: Option<DictationStatus>,
    /// Why the GPU is off after a crash, when it is (`null` otherwise)
    pub gpu_quarantine: Option<String>,
    /// Consolidated, low-nag tray guidance summary. `None` leaves the key out
    /// (preserves the older byte-exact shape when no guidance is active).
    pub tray_guidance: Option<crate::advisor::TrayGuidance>,
}

/// A report from a daemon that predates `ready` made no claim either way.
fn ready_by_default() -> bool {
    true
}

/// What the idle status says about the dictation source, beyond "Ready".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdleNote {
    /// Ready, on a cloud engine: its label, "Soniox Cloud".
    Ready(String),
    /// Plain dictation cannot run. `label` names a cloud source.
    NotReady {
        label: Option<String>,
        problem: String,
    },
}

impl IdleNote {
    /// The tray's idle line: "Ready (Soniox Cloud)", "Not ready (Soniox
    /// Cloud: no API key)" or "Not ready (model not downloaded)".
    pub fn tray_text(&self) -> String {
        match self {
            IdleNote::Ready(label) => format!("Ready ({label})"),
            IdleNote::NotReady {
                label: Some(label),
                problem,
            } => format!("Not ready ({label}: {problem})"),
            IdleNote::NotReady {
                label: None,
                problem,
            } => format!("Not ready ({problem})"),
        }
    }

    /// Waybar's idle tooltip.
    pub fn waybar_text(&self) -> String {
        match self {
            IdleNote::Ready(label) => {
                format!("Voxtype ready ({label}) - hold hotkey to record")
            }
            not_ready => format!("Voxtype n{}", &not_ready.tray_text()[1..]),
        }
    }
}

/// Runtime-directory file where a running daemon publishes the setup plain
/// dictation uses, as it resolved it (flags, environment and config file
/// together), so `status --extended` reports what the daemon does rather
/// than what config.toml alone says.
pub const DICTATION_STATUS_FILE: &str = "dictation_status.json";

/// Status of one dictation side (Local or Cloud) for the switch, tray and Basics.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SideStatus {
    /// Human-readable label for the side's engine/provider (e.g. "Parakeet",
    /// "ElevenLabs", "Groq"), or empty when no engine is configured on that side.
    pub label: String,
    /// Whether this side can dictate right now.
    pub ready: bool,
    /// Shared Option B state word when not ready ("Needs a key", "Key rejected",
    /// "Not downloaded", "Needs another build", "Not set up"), or `None` when ready.
    pub problem: Option<String>,
}

/// The `dictation` object of extended status: which source plain
/// dictation uses and the engine of each setup.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DictationStatus {
    /// `local` or `cloud`: what the switch says.
    pub source: String,
    /// The engine plain dictation runs now (`remote` for Whisper's remote
    /// mode). With `fell_back`, the local engine.
    pub engine: String,
    /// The model of that engine (the remote model for `remote`).
    #[serde(default)]
    pub model: String,
    /// `null` when that setup has no engine.
    pub local_engine: Option<String>,
    pub cloud_engine: Option<String>,
    /// Cloud is selected but has no engine, so dictation runs locally.
    #[serde(default)]
    pub fell_back: bool,
    /// No local model on disk and no cloud engine: settings surfaces show
    /// the first-run choice (`voxtype setup first-run`).
    pub needs_choice: bool,
    /// Plain dictation's engine can run: a cloud engine has a usable key,
    /// remote Whisper a server, a local engine its model.
    #[serde(default = "ready_by_default")]
    pub ready: bool,
    /// Why it cannot, in a few words ("Needs a key"); `null` when ready.
    #[serde(default)]
    pub problem: Option<String>,
    /// Reported by the running daemon (true), or worked out from the
    /// config file because no daemon is running (false).
    #[serde(default)]
    pub live: bool,
    /// Per-side status for the Local setup (`{label, ready, problem}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<SideStatus>,
    /// Per-side status for the Cloud setup (`{label, ready, problem}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud: Option<SideStatus>,
}

impl DictationStatus {
    /// The setup `config` resolves to, as a daemon started with it would
    /// run it. `live` is false; the daemon's own report sets it.
    pub fn from_config(config: &config::Config) -> Self {
        use config::{DictationSource, SetupEngine};
        let engine = config.legacy_setup_engine();
        let model = match engine {
            SetupEngine::Remote => config.whisper.remote_model.clone().unwrap_or_default(),
            SetupEngine::Engine(_) => config.model_name().to_string(),
        };
        let cloud_configured = config.setup_configured(DictationSource::Cloud);
        let problem = crate::first_run::dictation_problem(config);
        let local = crate::first_run::side_status(config, DictationSource::Local);
        let cloud = crate::first_run::side_status(config, DictationSource::Cloud);
        Self {
            source: config.dictation_source().name().to_string(),
            engine: engine.name().to_string(),
            model,
            local_engine: config
                .setup_engine(DictationSource::Local)
                .map(|e| e.name().to_string()),
            cloud_engine: config
                .setup_engine(DictationSource::Cloud)
                .map(|e| e.name().to_string()),
            fell_back: config.dictation_source() == DictationSource::Cloud && !cloud_configured,
            needs_choice: !cloud_configured && !crate::first_run::local_model_ready(config),
            ready: problem.is_none(),
            problem,
            live: false,
            local: Some(local),
            cloud: Some(cloud),
        }
    }

    /// Write the running daemon's setup for `status --extended`. Atomic, so
    /// a reader never sees half a file.
    pub fn publish(&self, runtime_dir: &std::path::Path) -> std::io::Result<()> {
        let path = runtime_dir.join(DICTATION_STATUS_FILE);
        let tmp = runtime_dir.join(format!("{DICTATION_STATUS_FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(tmp, path)
    }

    /// The running daemon's report, if it published one.
    pub fn read_live(runtime_dir: &std::path::Path) -> Option<Self> {
        let text = std::fs::read_to_string(runtime_dir.join(DICTATION_STATUS_FILE)).ok()?;
        let mut status: Self = serde_json::from_str(&text).ok()?;
        status.live = true;
        Some(status)
    }

    /// What `status --extended` reports: the daemon's own report while one
    /// runs, else the setup the config file resolves to. A daemon that
    /// predates the report also gets the config file's answer, with
    /// `live: false`.
    pub fn current(
        file_config: &config::Config,
        runtime_dir: &std::path::Path,
        daemon_alive: bool,
    ) -> Self {
        daemon_alive
            .then(|| Self::read_live(runtime_dir))
            .flatten()
            .unwrap_or_else(|| Self::from_config(file_config))
    }

    /// The name of a cloud source for the idle text, "Soniox Cloud": the
    /// engine's display name, the preset for remote Whisper ("Groq Cloud")
    /// or "Remote Cloud" without one. `None` for the local setup and for
    /// Cloud with nothing set up, which dictates locally. The tray and
    /// Waybar both use it.
    pub fn cloud_label(&self, remote_preset: Option<&str>) -> Option<String> {
        if self.source != "cloud" || self.fell_back {
            return None;
        }
        let name = if self.engine == config::SetupEngine::REMOTE {
            remote_preset
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(display_preset)
                .unwrap_or_else(|| "Remote".to_string())
        } else {
            self.engine
                .parse::<config::TranscriptionEngine>()
                .map(|engine| engine.info().display_name.to_string())
                .unwrap_or_else(|_| self.engine.clone())
        };
        Some(format!("{name} Cloud"))
    }

    /// What the idle status adds to "Ready": the cloud source, or why
    /// plain dictation cannot run. `None` for a ready local setup.
    pub fn idle_note(&self, remote_preset: Option<&str>) -> Option<IdleNote> {
        let label = self.cloud_label(remote_preset);
        match (&self.problem, label) {
            (Some(problem), label) if !self.ready => Some(IdleNote::NotReady {
                label,
                problem: problem.clone(),
            }),
            (_, label) => label.map(IdleNote::Ready),
        }
    }

    /// The live daemon's idle note, for a status reader without
    /// `--extended`: `None` without a running daemon.
    pub fn live_idle_note(daemon_alive: bool) -> Option<IdleNote> {
        if !daemon_alive {
            return None;
        }
        Self::read_live(&config::Config::runtime_dir())?.idle_note(None)
    }

    /// One tooltip line: "Source: Cloud (soniox)", or that the cloud is
    /// selected without an engine.
    fn tooltip_line(&self) -> String {
        let label = if self.source == "cloud" {
            "Cloud"
        } else {
            "Local"
        };
        if self.fell_back {
            format!("Source: {label} (not set up, dictating locally)")
        } else {
            format!("Source: {label} ({})", self.engine)
        }
    }
}

/// Meeting-mode status, surfaced in extended JSON output so external
/// consumers (Quickshell, a future GNOME extension — issue #518) don't need
/// to separately poll `meeting_state` or shell out to `voxtype meeting
/// status`. Built from the same `meeting_state` file the CLI reads; the
/// caller (`app/status.rs`) does that I/O and hands the parsed result here,
/// matching how the base `state: &str` argument is already handled.
#[derive(Debug, Clone)]
pub struct MeetingStatusInfo {
    pub active: bool,
    /// `idle`, `recording`, `paused`, or `finalizing`.
    pub status: String,
    pub meeting_id: Option<String>,
}

impl ExtendedStatusInfo {
    /// Build an `ExtendedStatusInfo` from the loaded config.
    ///
    /// The backend label describes the *running daemon* when there is one,
    /// resolved through `/proc/<pid>/exe` (`setup::binary::running_variant`).
    /// The package inventory (`active_variant`) only says what the next
    /// process would run: a daemon started before a variant switch, or from
    /// a systemd `ExecStart=` override pointing at a private build, can be
    /// executing something else entirely (#563). When the daemon's binary is
    /// not a packaged variant and not this CLI's own executable, the honest
    /// answer is "custom", not the package-selected backend.
    ///
    /// With no daemon alive, the label falls back to describing the install:
    /// the inventory machinery (wrapper-script aware, so GPU/ONNX exec
    /// wrappers classify correctly), then the legacy Whisper-focused
    /// detection, then Parakeet.
    pub fn from_config(config: &config::Config) -> Self {
        let info = setup::binary::status_binary_info();
        let daemon_exe = info.daemon_pid.and_then(setup::binary::running_binary_path);
        // A GGUF model runs in voxtype-gguf-worker through transcribe.cpp
        // whatever the main binary's variant is, so the variant label (for
        // example "ONNX GPU (MIGraphX)") would describe a runtime that is not
        // serving the model.
        // voxtype's own engine runs GGUF models in the daemon itself when
        // the family's runtime is native; it reports what it loaded on.
        let runtime_dir = config::Config::runtime_dir();
        let backend = native_backend_label(config, info.daemon_pid, &runtime_dir)
            .or_else(|| gguf_backend_label(config, info.daemon_pid.is_some(), &runtime_dir))
            .unwrap_or_else(|| {
                daemon_backend_label(
                    info.running_variant,
                    daemon_exe.as_deref(),
                    &info.binary_path,
                )
                .unwrap_or_else(|| install_backend_label(info.active_variant))
            });

        let model_upgrade = model_upgrade_for(config);
        let config_path = config::Config::resolve_existing_path();
        let tray_guidance = crate::advisor::tray_guidance_for_config(
            config,
            config_path.as_deref(),
            model_upgrade.as_ref(),
        );
        Self {
            model: config.model_name().to_string(),
            device: config.audio.device.clone(),
            backend,
            model_upgrade,
            osd_frontend_active: osd_frontend_active(config, info.daemon_pid.is_some()),
            dictation: Some(DictationStatus::current(
                config,
                &config::Config::runtime_dir(),
                info.daemon_pid.is_some(),
            )),
            gpu_quarantine: crate::gpu_quarantine::cpu_reason(),
            tray_guidance,
        }
    }

    /// Recompute the upgrade object, for `status --follow` after an offer
    /// was accepted, declined or cleaned up.
    pub fn refresh_model_upgrade(&mut self, config: &config::Config) {
        let alive = crate::daemon_status::is_daemon_running();
        self.model_upgrade = model_upgrade_for(config);
        self.osd_frontend_active = osd_frontend_active(config, alive);
        self.gpu_quarantine = crate::gpu_quarantine::cpu_reason();
        let config_path = config::Config::resolve_existing_path();
        self.tray_guidance = crate::advisor::tray_guidance_for_config(
            config,
            config_path.as_deref(),
            self.model_upgrade.as_ref(),
        );
        self.refresh_dictation(config, alive);
    }

    /// Re-read the dictation setup, for `status --follow` after a flip.
    /// Returns whether it changed.
    pub fn refresh_dictation(&mut self, config: &config::Config, daemon_alive: bool) -> bool {
        let next = Some(DictationStatus::current(
            config,
            &config::Config::runtime_dir(),
            daemon_alive,
        ));
        let changed = next != self.dictation;
        self.dictation = next;
        changed
    }
}

/// The frontend the running daemon published at startup. With no daemon
/// (or one that predates publishing), what the current config resolves to
/// on this system, the same answer the next daemon would log.
fn osd_frontend_active(config: &config::Config, daemon_alive: bool) -> String {
    use crate::osd::frontend;
    if daemon_alive {
        if let Some(name) = frontend::read_published(&config::Config::runtime_dir()) {
            return name;
        }
    }
    if !config.osd.enabled {
        return "none".to_string();
    }
    let configured = frontend::effective_configured(config.osd.frontend);
    frontend::resolve(configured, &frontend::SystemProbe)
        .active_name()
        .to_string()
}

fn model_upgrade_for(config: &config::Config) -> Option<UpgradeStatus> {
    Some(crate::model_upgrade::status_for_config(config)).filter(UpgradeStatus::has_anything)
}

/// "GGUF Vulkan (transcribe.cpp)" from a transcribe.cpp backend name.
fn gguf_label(backend: &str) -> String {
    let lower = backend.to_ascii_lowercase();
    let name = if lower.contains("vulkan") {
        "Vulkan"
    } else if lower.contains("cuda") {
        "CUDA"
    } else if lower.contains("rocm") || lower.contains("hip") {
        "ROCm"
    } else if lower.contains("metal") {
        "Metal"
    } else if lower.starts_with("cpu") {
        "CPU"
    } else {
        return "GGUF (transcribe.cpp)".to_string();
    };
    format!("GGUF {name} (transcribe.cpp)")
}

/// "Native Vulkan" or "Native CPU (AVX-512)" from the native engine's
/// device string ("vulkan:0 (AMD ...)", "cpu (avx512)").
fn native_label(device: &str) -> String {
    let lower = device.trim().to_ascii_lowercase();
    if lower.starts_with("vulkan") {
        return "Native Vulkan".to_string();
    }
    if lower.starts_with("metal") {
        return "Native Metal".to_string();
    }
    if lower.starts_with("cpu") {
        let kernels = lower
            .split_once('(')
            .and_then(|(_, rest)| rest.split_once(')'))
            .map(|(k, _)| k.trim().to_string());
        return match kernels.as_deref() {
            Some("avx512") => "Native CPU (AVX-512)".to_string(),
            Some("avx2") => "Native CPU (AVX2)".to_string(),
            Some("neon-i8mm") => "Native CPU (NEON i8mm)".to_string(),
            Some("neon-dotprod") => "Native CPU (NEON dotprod)".to_string(),
            Some("neon") => "Native CPU (NEON)".to_string(),
            Some(k) if !k.is_empty() => format!("Native CPU ({k})"),
            _ => "Native CPU".to_string(),
        };
    }
    "Native".to_string()
}

/// Backend label when voxtype's own engine serves the active GGUF model, or
/// `None` when it does not. A running daemon reports the device each model
/// actually loaded on (a `VOXTYPE_RUNTIME` in its environment, or a GPU
/// fallback, is invisible from here); that report wins. With no report, the
/// config decides whether the runtime is native, and the device setting is
/// the best answer.
fn native_backend_label(
    config: &config::Config,
    daemon_pid: Option<i32>,
    runtime_dir: &std::path::Path,
) -> Option<String> {
    let active = config.active_gguf()?;
    if let Some(pid) = daemon_pid {
        let path = runtime_dir.join(NATIVE_STATUS_FILE);
        if let Some(report) = setup::accel::read_native_report_at(&path).filter(|r| r.pid == pid) {
            let name = |p: &str| {
                std::path::Path::new(p)
                    .file_name()
                    .map(|n| n.to_os_string())
            };
            let wanted = name(active.model);
            if let Some((_, device)) = report.models.iter().find(|(m, _)| name(m) == wanted) {
                return Some(native_label(device));
            }
        }
    }
    let runtime = match active.section {
        "parakeet" => config.parakeet.as_ref().and_then(|p| p.runtime),
        "cohere" => config.cohere.as_ref().and_then(|c| c.runtime),
        _ => return None,
    };
    if config::EngineRuntime::effective(runtime) != config::EngineRuntime::Native {
        return None;
    }
    let device = config
        .inference
        .device
        .as_deref()
        .filter(|d| !d.trim().is_empty())
        .unwrap_or(active.backend)
        .trim()
        .to_ascii_lowercase();
    Some(match device.as_str() {
        "cpu" | "cpu_accel" => "Native CPU".to_string(),
        d if d == "gpu" || d.starts_with("vulkan") => "Native Vulkan".to_string(),
        _ => "Native".to_string(),
    })
}

/// Backend label for a GGUF model, or `None` when the active model is not
/// GGUF. A running daemon's worker reports the backend it bound in the
/// runtime directory; that report wins because `auto` can resolve to Vulkan
/// or fall back to the CPU. Without one, an explicit `gguf_backend` setting
/// is the best answer, and `auto` stays unqualified.
fn gguf_backend_label(
    config: &config::Config,
    daemon_running: bool,
    runtime_dir: &std::path::Path,
) -> Option<String> {
    let active = config.active_gguf()?;
    let (model, configured) = (active.model, active.backend);
    let basename = |path: &str| {
        std::path::Path::new(path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    if daemon_running {
        let reported = std::fs::read_to_string(runtime_dir.join(GGUF_STATUS_FILE))
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .filter(|report| report["model"].as_str().and_then(basename) == basename(model))
            .and_then(|report| report["backend"].as_str().map(str::to_string));
        if let Some(backend) = reported {
            return Some(gguf_label(&backend));
        }
    }
    Some(if configured.eq_ignore_ascii_case("auto") {
        "GGUF (transcribe.cpp)".to_string()
    } else {
        gguf_label(configured)
    })
}

/// Backend label settled by the live daemon, or `None` when the caller
/// should describe the install instead.
///
/// `None` covers three cases that all mean "the daemon's executable does not
/// contradict the install": no daemon alive (`daemon_exe` is `None`),
/// `/proc/<pid>/exe` unreadable (same), or the daemon is running this CLI's
/// own binary (a source install, where the install-describing fallback chain
/// examines the very binary that is running).
fn daemon_backend_label(
    running_variant: Option<setup::binary::Variant>,
    daemon_exe: Option<&std::path::Path>,
    cli_exe: &std::path::Path,
) -> Option<String> {
    if let Some(v) = running_variant {
        return Some(backend_display_for_variant(v).to_string());
    }
    match daemon_exe {
        Some(exe) if exe != cli_exe => Some("custom".to_string()),
        _ => None,
    }
}

/// Backend label describing the install rather than a live process: what a
/// daemon started now would run.
fn install_backend_label(active_variant: Option<setup::binary::Variant>) -> String {
    if let Some(v) = active_variant {
        backend_display_for_variant(v).to_string()
    } else if let Some(b) = setup::gpu::detect_current_backend() {
        match b {
            setup::gpu::Backend::Cpu => "CPU (legacy)",
            setup::gpu::Backend::Baseline => "CPU (baseline x86-64-v2)",
            setup::gpu::Backend::Native => "CPU (native)",
            setup::gpu::Backend::Avx2 => "CPU (AVX2)",
            setup::gpu::Backend::Avx512 => "CPU (AVX-512)",
            setup::gpu::Backend::Vulkan => "GPU (Vulkan)",
        }
        .to_string()
    } else if let Some(pb) = setup::parakeet::detect_current_parakeet_backend() {
        pb.display_name().to_string()
    } else {
        "unknown".to_string()
    }
}

/// User-facing backend label for an active variant. Combines engine family
/// (Whisper vs ONNX) with the EP/acceleration so both pieces of info land in
/// waybar tooltips and `voxtype info` output. Whisper variants get a "CPU"/"GPU"
/// prefix that matches the legacy display strings; ONNX variants spell out the
/// EP name explicitly so users can tell a CUDA-12 install apart from CUDA-13.
pub fn backend_display_for_variant(v: setup::binary::Variant) -> &'static str {
    use setup::binary::Variant;
    match v {
        Variant::WhisperBaseline => "CPU (baseline)",
        Variant::WhisperAvx2 => "CPU (AVX2)",
        Variant::WhisperAvx512 => "CPU (AVX-512)",
        Variant::WhisperVulkan => "GPU (Vulkan)",
        Variant::WhisperNative => "CPU (native)",
        Variant::OnnxAvx2 => "ONNX CPU (AVX2)",
        Variant::OnnxAvx512 => "ONNX CPU (AVX-512)",
        Variant::OnnxCuda12 => "ONNX GPU (CUDA 12)",
        Variant::OnnxCuda13 => "ONNX GPU (CUDA 13)",
        Variant::OnnxCuda => "ONNX GPU (CUDA)",
        Variant::OnnxMigraphx => "ONNX GPU (MIGraphX)",
        Variant::OnnxNative => "ONNX CPU (native)",
    }
}

/// Format state as JSON for Waybar consumption.
///
/// The `alt` field enables Waybar's format-icons feature for custom icon
/// mapping. The output format (key order, space-after-colon, embedded `\n`
/// in the tooltip) is part of the contract with status consumers; the
/// `format_state_json_pins_byte_exact_output` test locks it.
///
/// Values are escaped via `serde_json::to_string` so a device name or model
/// containing `"` or `\` can't produce malformed JSON. The outer template
/// stays hand-rolled to preserve the existing whitespace shape that Waybar's
/// example configs and several user dotfiles match against.
///
/// `meeting` is additive: it only ever appends `meeting_active`,
/// `meeting_status`, and (when a meeting is active) `meeting_id` after the
/// existing keys, and only when `extended` is also `Some` — passing `None`
/// leaves the output byte-identical to before meeting fields existed.
/// Runtime-dir file the daemon keeps while it runs without the model it
/// failed to load at startup. Status still reports `idle` (the state
/// contract is unchanged) but stops calling it ready.
pub const MODEL_UNAVAILABLE_FILE: &str = "model_unavailable";

const IDLE_TOOLTIP: &str = "Voxtype ready - hold hotkey to record";
const IDLE_MODEL_UNAVAILABLE_TOOLTIP: &str =
    "Voxtype is running, but the model failed to load. Run: voxtype doctor";

/// A remote preset id as a name: "groq" reads "Groq", "openai" "OpenAI".
fn display_preset(id: &str) -> String {
    match id {
        "openai" => "OpenAI".to_string(),
        other => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

/// The idle tooltip, naming a cloud source when there is one:
/// "Voxtype ready (Soniox Cloud) - hold hotkey to record". Without one, or
/// when the model is unavailable, the text is exactly what it was.
fn idle_tooltip_with(
    model_unavailable: bool,
    note: Option<&IdleNote>,
) -> std::borrow::Cow<'static, str> {
    match note {
        // A source that cannot run names why ("no API key"), which is more
        // use than the generic failed-to-load line the same failure also
        // leaves behind.
        Some(note @ IdleNote::NotReady { .. }) => note.waybar_text().into(),
        Some(note) if !model_unavailable => note.waybar_text().into(),
        _ => idle_tooltip(model_unavailable).into(),
    }
}

fn idle_tooltip(model_unavailable: bool) -> &'static str {
    if model_unavailable {
        IDLE_MODEL_UNAVAILABLE_TOOLTIP
    } else {
        IDLE_TOOLTIP
    }
}

fn model_unavailable() -> bool {
    config::Config::runtime_dir()
        .join(MODEL_UNAVAILABLE_FILE)
        .exists()
}

pub fn format_state_json(
    state: &str,
    icons: &config::ResolvedIcons,
    extended: Option<&ExtendedStatusInfo>,
    meeting: Option<&MeetingStatusInfo>,
) -> String {
    format_state_json_with_source(state, icons, extended, meeting, None)
}

/// [`format_state_json`] with the live setup's idle note (a cloud source,
/// or why dictation cannot run) for the idle tooltip, for output without
/// `--extended` (Waybar's default exec). With `--extended` the note comes
/// from its `dictation` object. `text`,
/// `alt` and `class` never change, so Waybar icons and CSS keep working.
pub fn format_state_json_with_source(
    state: &str,
    icons: &config::ResolvedIcons,
    extended: Option<&ExtendedStatusInfo>,
    meeting: Option<&MeetingStatusInfo>,
    idle_note: Option<&IdleNote>,
) -> String {
    format_state_json_with(
        state,
        icons,
        extended,
        meeting,
        idle_note,
        state == "idle" && model_unavailable(),
    )
}

/// Format against an explicit marker so formatter tests never read the user's runtime.
fn format_state_json_with(
    state: &str,
    icons: &config::ResolvedIcons,
    extended: Option<&ExtendedStatusInfo>,
    meeting: Option<&MeetingStatusInfo>,
    idle_note: Option<&IdleNote>,
    model_unavailable: bool,
) -> String {
    let extended_note = extended
        .and_then(|info| info.dictation.as_ref())
        .and_then(|dictation| dictation.idle_note(None));
    let note = idle_note.or(extended_note.as_ref());
    let idle = idle_tooltip_with(model_unavailable, note);
    let (text, base_tooltip) = match state {
        "recording" => (&icons.recording, "Recording..."),
        "streaming" => (&icons.streaming, "Streaming live..."),
        "transcribing" => (&icons.transcribing, "Transcribing..."),
        "idle" => (&icons.idle, idle.as_ref()),
        "stopped" => (&icons.stopped, "Voxtype not running"),
        _ => (&icons.idle, "Unknown state"),
    };

    // alt = state name (for Waybar format-icons mapping)
    // class = state name (for CSS styling)
    let alt = state;
    let class = state;

    match extended {
        Some(info) => {
            // Use real newlines in the tooltip — serde_json encodes each as
            // the two-byte `\n` escape, which is what waybar expects.
            let mut tooltip = format!(
                "{}\nModel: {}\nDevice: {}\nBackend: {}",
                base_tooltip, info.model, info.device, info.backend
            );
            if let Some(dictation) = &info.dictation {
                tooltip.push('\n');
                tooltip.push_str(&dictation.tooltip_line());
            }
            if info
                .model_upgrade
                .as_ref()
                .is_some_and(UpgradeStatus::has_open_offer)
            {
                tooltip.push('\n');
                tooltip.push_str(MODEL_UPDATE_LINE);
            }
            if let Some(ref quarantine) = info.gpu_quarantine {
                tooltip.push('\n');
                tooltip.push_str(quarantine);
            }
            let upgrade = info
                .model_upgrade
                .as_ref()
                .and_then(|status| serde_json::to_string(status).ok())
                .unwrap_or_else(|| "null".to_string());
            let mut out = format!(
                r#"{{"text": {}, "alt": {}, "class": {}, "tooltip": {}, "model": {}, "device": {}, "backend": {}, "model_upgrade": {}, "osd_frontend_active": {}, "gpu_quarantine": {}"#,
                json_str(text),
                json_str(alt),
                json_str(class),
                json_str(&tooltip),
                json_str(&info.model),
                json_str(&info.device),
                json_str(&info.backend),
                upgrade,
                json_str(&info.osd_frontend_active),
                info.gpu_quarantine
                    .as_deref()
                    .map(json_str)
                    .unwrap_or_else(|| "null".to_string()),
            );
            if let Some(dictation) = &info.dictation {
                if let Ok(json) = serde_json::to_string(dictation) {
                    out.push_str(&format!(r#", "dictation": {json}"#));
                }
            }
            if let Some(guidance) = &info.tray_guidance {
                if let Ok(json) = serde_json::to_string(guidance) {
                    out.push_str(&format!(r#", "tray_guidance": {json}"#));
                }
            }
            if let Some(m) = meeting {
                out.push_str(&format!(
                    r#", "meeting_active": {}, "meeting_status": {}"#,
                    m.active,
                    json_str(&m.status),
                ));
                if let Some(ref id) = m.meeting_id {
                    out.push_str(&format!(r#", "meeting_id": {}"#, json_str(id)));
                }
            }
            out.push('}');
            out
        }
        None => format!(
            r#"{{"text": {}, "alt": {}, "class": {}, "tooltip": {}}}"#,
            json_str(text),
            json_str(alt),
            json_str(class),
            json_str(base_tooltip),
        ),
    }
}

/// JSON-encode a single string value, returning it with the surrounding
/// double-quotes (e.g. `foo` → `"foo"`, `a"b` → `"a\"b"`). Lets the outer
/// template in `format_state_json` keep its hand-rolled whitespace shape
/// while still getting correct escaping for free.
fn json_str(s: &str) -> String {
    serde_json::to_string(s).expect("serde_json never fails on &str")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Regression for #563: the daemon runs a packaged variant, so its label
    /// wins no matter where /usr/bin/voxtype points. This covers both the
    /// systemd `ExecStart=` override to a different installed variant and the
    /// daemon-started-before-a-variant-switch case.
    #[test]
    fn daemon_variant_settles_the_backend_label() {
        let label = daemon_backend_label(
            Some(setup::binary::Variant::WhisperAvx2),
            Some(Path::new("/usr/lib/voxtype/voxtype-avx2")),
            Path::new("/usr/lib/voxtype/cuda-13/voxtype-onnx-cuda-13"),
        );
        assert_eq!(label.as_deref(), Some("CPU (AVX2)"));
    }

    /// Regression for #563: a daemon executing a binary that is neither a
    /// packaged variant nor this CLI must report "custom", never the
    /// package-selected backend.
    #[test]
    fn foreign_daemon_binary_reports_custom() {
        let label = daemon_backend_label(
            None,
            Some(Path::new(
                "/home/user/.local/opt/voxtype-custom/libexec/voxtype",
            )),
            Path::new("/usr/lib/voxtype/cuda-13/voxtype-onnx-cuda-13"),
        );
        assert_eq!(label.as_deref(), Some("custom"));
    }

    /// A source install typically runs the daemon from the same binary as
    /// the CLI. The install-describing fallback chain examines that binary,
    /// so it must stay in charge — no "custom" downgrade.
    #[test]
    fn daemon_running_the_cli_binary_defers_to_install_detection() {
        let exe = Path::new("/home/user/voxtype/target/release/voxtype");
        assert_eq!(daemon_backend_label(None, Some(exe), exe), None);
    }

    /// No daemon alive (or /proc/<pid>/exe unreadable): fall back to
    /// describing the install.
    #[test]
    fn no_daemon_defers_to_install_detection() {
        let cli = Path::new("/usr/lib/voxtype/voxtype-avx2");
        assert_eq!(daemon_backend_label(None, None, cli), None);
    }

    /// Regression: after `voxtype record cancel` the daemon writes "idle"
    /// to the state file. `format_state_json` must render "idle" as the
    /// idle icon, NOT downgrade or alias it to "stopped". "stopped" is
    /// reserved for "daemon process not running" (state file missing).
    #[test]
    fn record_cancel_leaves_idle_not_stopped() {
        let icons = config::StatusConfig::default().resolve_icons();
        let json = format_state_json_with("idle", &icons, None, None, None, false);
        assert!(
            json.contains("\"alt\": \"idle\""),
            "format_state_json('idle') must keep alt=idle so Waybar shows \
             the idle icon after `record cancel`. Got: {}",
            json
        );
        assert!(
            !json.contains("\"alt\": \"stopped\""),
            "format_state_json('idle') must not alias to 'stopped'. Got: {}",
            json
        );

        // And stopped should still map distinctly so we don't accidentally
        // collapse the two states in the other direction.
        let stopped_json = format_state_json_with("stopped", &icons, None, None, None, false);
        assert!(stopped_json.contains("\"alt\": \"stopped\""));
    }

    /// Pin the exact byte output of `format_state_json` for every state,
    /// with and without extended info. Status consumers parse this JSON via
    /// `jq` / `format-icons`; key order, the literal `\n` escape in tooltips
    /// (NOT a real newline), and the space-after-colon style are part of the
    /// contract. If you switch the implementation (e.g. to serde_json), this
    /// test must still pass byte-for-byte.
    #[test]
    fn idle_status_keeps_its_state_but_stops_saying_ready_without_a_model() {
        let icons = config::ResolvedIcons {
            idle: "I".to_string(),
            recording: "R".to_string(),
            streaming: "S".to_string(),
            transcribing: "T".to_string(),
            stopped: "X".to_string(),
        };
        let json = format_state_json_with("idle", &icons, None, None, None, true);
        assert!(json.contains(r#""alt": "idle""#), "{json}");
        assert!(json.contains("voxtype doctor"), "{json}");
    }

    #[test]
    fn idle_tooltip_stops_saying_ready_when_the_model_is_unavailable() {
        assert_eq!(idle_tooltip(false), "Voxtype ready - hold hotkey to record");
        let broken = idle_tooltip(true);
        assert!(!broken.contains("ready"), "{broken}");
        assert!(broken.contains("voxtype doctor"), "{broken}");
    }

    #[test]
    fn format_state_json_pins_byte_exact_output() {
        // Deterministic icons so the test doesn't depend on which theme is
        // currently the default. Use ASCII placeholders to keep the literal
        // strings readable.
        let icons = config::ResolvedIcons {
            idle: "I".to_string(),
            recording: "R".to_string(),
            streaming: "S".to_string(),
            transcribing: "T".to_string(),
            stopped: "X".to_string(),
        };

        // --- Without extended info ---
        assert_eq!(
            format_state_json_with("recording", &icons, None, None, None, false),
            r#"{"text": "R", "alt": "recording", "class": "recording", "tooltip": "Recording..."}"#,
        );
        assert_eq!(
            format_state_json_with("streaming", &icons, None, None, None, false),
            r#"{"text": "S", "alt": "streaming", "class": "streaming", "tooltip": "Streaming live..."}"#,
        );
        assert_eq!(
            format_state_json_with("transcribing", &icons, None, None, None, false),
            r#"{"text": "T", "alt": "transcribing", "class": "transcribing", "tooltip": "Transcribing..."}"#,
        );
        assert_eq!(
            format_state_json_with("idle", &icons, None, None, None, false),
            r#"{"text": "I", "alt": "idle", "class": "idle", "tooltip": "Voxtype ready - hold hotkey to record"}"#,
        );
        assert_eq!(
            format_state_json_with("stopped", &icons, None, None, None, false),
            r#"{"text": "X", "alt": "stopped", "class": "stopped", "tooltip": "Voxtype not running"}"#,
        );
        // Unknown state falls back to the idle icon but keeps the literal
        // alt/class for the consumer to inspect.
        assert_eq!(
            format_state_json_with("bogus", &icons, None, None, None, false),
            r#"{"text": "I", "alt": "bogus", "class": "bogus", "tooltip": "Unknown state"}"#,
        );

        // --- With extended info ---
        // The tooltip embeds literal `\n` characters (the two-byte escape,
        // not 0x0a). Waybar renders these as newlines client-side.
        let ext = ExtendedStatusInfo {
            model: "base.en".to_string(),
            device: "default".to_string(),
            backend: "CPU (AVX2)".to_string(),
            model_upgrade: None,
            osd_frontend_active: "gtk4".to_string(),
            dictation: None,
            gpu_quarantine: None,
            tray_guidance: None,
        };
        assert_eq!(
            format_state_json_with("recording", &icons, Some(&ext), None, None, false),
            r#"{"text": "R", "alt": "recording", "class": "recording", "tooltip": "Recording...\nModel: base.en\nDevice: default\nBackend: CPU (AVX2)", "model": "base.en", "device": "default", "backend": "CPU (AVX2)", "model_upgrade": null, "osd_frontend_active": "gtk4", "gpu_quarantine": null}"#,
        );
        assert_eq!(
            format_state_json_with("idle", &icons, Some(&ext), None, None, false),
            r#"{"text": "I", "alt": "idle", "class": "idle", "tooltip": "Voxtype ready - hold hotkey to record\nModel: base.en\nDevice: default\nBackend: CPU (AVX2)", "model": "base.en", "device": "default", "backend": "CPU (AVX2)", "model_upgrade": null, "osd_frontend_active": "gtk4", "gpu_quarantine": null}"#,
        );
    }

    #[test]
    fn format_state_json_reports_a_gpu_quarantine() {
        let icons = config::ResolvedIcons {
            idle: "I".to_string(),
            recording: "R".to_string(),
            streaming: "S".to_string(),
            transcribing: "T".to_string(),
            stopped: "X".to_string(),
        };
        let ext = ExtendedStatusInfo {
            model: "base.en".to_string(),
            device: "default".to_string(),
            backend: "Vulkan".to_string(),
            model_upgrade: None,
            osd_frontend_active: "none".to_string(),
            dictation: None,
            gpu_quarantine: Some("GPU paused after a crash".to_string()),
            tray_guidance: None,
        };
        let json: serde_json::Value = serde_json::from_str(&format_state_json_with(
            "idle",
            &icons,
            Some(&ext),
            None,
            None,
            false,
        ))
        .unwrap();
        assert_eq!(json["gpu_quarantine"], "GPU paused after a crash");
        assert!(json["tooltip"]
            .as_str()
            .unwrap()
            .ends_with("\nGPU paused after a crash"));
    }

    #[test]
    fn extended_status_reports_the_dictation_source() {
        let icons = config::ResolvedIcons {
            idle: "I".to_string(),
            recording: "R".to_string(),
            streaming: "S".to_string(),
            transcribing: "T".to_string(),
            stopped: "X".to_string(),
        };
        let mut config: config::Config = toml::from_str(
            "engine = \"parakeet\"\n[dictation]\nsource = \"cloud\"\ncloud_engine = \"soniox\"\n",
        )
        .unwrap();
        config.resolve_dictation();
        let dictation = DictationStatus::from_config(&config);
        assert_eq!(
            dictation,
            DictationStatus {
                source: "cloud".into(),
                engine: "soniox".into(),
                model: config.model_name().to_string(),
                local_engine: Some("parakeet".into()),
                cloud_engine: Some("soniox".into()),
                fell_back: false,
                needs_choice: false,
                ready: false,
                problem: Some("Needs a key".into()),
                live: false,
                local: Some(crate::first_run::side_status(
                    &config,
                    config::DictationSource::Local
                )),
                cloud: Some(SideStatus {
                    label: "Soniox".into(),
                    ready: false,
                    problem: Some("Needs a key".into()),
                }),
            }
        );
        let ext = ExtendedStatusInfo {
            model: "stt-rt-v3".to_string(),
            device: "default".to_string(),
            backend: "cloud".to_string(),
            model_upgrade: None,
            osd_frontend_active: "none".to_string(),
            dictation: Some(dictation),
            gpu_quarantine: None,
            tray_guidance: None,
        };
        let json: serde_json::Value = serde_json::from_str(&format_state_json_with(
            "idle",
            &icons,
            Some(&ext),
            None,
            None,
            false,
        ))
        .unwrap();
        assert_eq!(json["dictation"]["source"], "cloud");
        assert_eq!(json["dictation"]["local_engine"], "parakeet");
        assert!(json["tooltip"]
            .as_str()
            .unwrap()
            .contains("Source: Cloud (soniox)"));

        // Cloud picked with nothing set up says so.
        let mut config: config::Config =
            toml::from_str("[dictation]\nsource = \"cloud\"\n").unwrap();
        config.resolve_dictation();
        let line = DictationStatus::from_config(&config).tooltip_line();
        assert!(line.contains("not set up"), "{line}");
    }

    fn resolved(toml: &str) -> config::Config {
        let mut config: config::Config = toml::from_str(toml).unwrap();
        config.resolve_dictation();
        config
    }

    /// The file says Local, but VOXTYPE_DICTATION_SOURCE=cloud in the
    /// daemon's environment put it on the cloud. While the daemon runs,
    /// status reports the daemon's setup, not the file's.
    #[test]
    fn a_running_daemon_reports_its_env_pinned_setup() {
        let runtime = tempfile::tempdir().unwrap();
        let toml = "engine = \"parakeet\"\n[soniox]\nmodel = \"stt-rt-v3\"\n\
                    [dictation]\nsource = \"local\"\ncloud_engine = \"soniox\"\n";
        let file = resolved(toml);
        let mut daemon = resolved(toml);
        daemon.set_dictation_source(config::DictationSource::Cloud); // the env variable
        DictationStatus::from_config(&daemon)
            .publish(runtime.path())
            .unwrap();

        let live = DictationStatus::current(&file, runtime.path(), true);
        assert!(live.live);
        assert_eq!(live.source, "cloud");
        assert_eq!(live.engine, "soniox");
        assert_eq!(live.model, "stt-rt-v3");

        // No daemon: the config file's answer, marked as such. A stale
        // report from a daemon that has exited is ignored.
        let offline = DictationStatus::current(&file, runtime.path(), false);
        assert!(!offline.live);
        assert_eq!(offline.source, "local");
        assert_eq!(offline.engine, "parakeet");

        // A daemon that predates the report: the file's answer, not live.
        let empty = tempfile::tempdir().unwrap();
        assert!(!DictationStatus::current(&file, empty.path(), true).live);
    }

    /// Waybar's idle text names a cloud source; local and Cloud with
    /// nothing set up keep today's text exactly, and text, alt and class
    /// never change.
    #[test]
    fn the_idle_text_names_a_cloud_source() {
        let icons = config::ResolvedIcons {
            idle: "I".to_string(),
            recording: "R".to_string(),
            streaming: "S".to_string(),
            transcribing: "T".to_string(),
            stopped: "X".to_string(),
        };
        let status = |source: &str, engine: &str, fell_back: bool| DictationStatus {
            source: source.into(),
            engine: engine.into(),
            model: String::new(),
            local_engine: Some("parakeet".into()),
            cloud_engine: (!fell_back && source == "cloud").then(|| engine.into()),
            fell_back,
            needs_choice: false,
            ready: true,
            problem: None,
            live: true,
            local: None,
            cloud: None,
        };
        let plain = |note: Option<IdleNote>| -> serde_json::Value {
            serde_json::from_str(&format_state_json_with(
                "idle",
                &icons,
                None,
                None,
                note.as_ref(),
                false,
            ))
            .unwrap()
        };

        // Local and fell_back: exactly today's output.
        let today = format_state_json_with("idle", &icons, None, None, None, false);
        for local in [
            status("local", "parakeet", false),
            status("cloud", "parakeet", true),
        ] {
            assert_eq!(local.idle_note(None), None);
            assert_eq!(
                format_state_json_with("idle", &icons, None, None, None, false),
                today
            );
        }

        // Cloud: the label in the tooltip, nothing else changes.
        let cloud = plain(status("cloud", "soniox", false).idle_note(None));
        assert_eq!(
            cloud["tooltip"],
            "Voxtype ready (Soniox Cloud) - hold hotkey to record"
        );
        assert_eq!(
            (
                cloud["text"].as_str(),
                cloud["alt"].as_str(),
                cloud["class"].as_str()
            ),
            (Some("I"), Some("idle"), Some("idle"))
        );
        assert_eq!(
            plain(status("cloud", "remote", false).idle_note(None))["tooltip"],
            "Voxtype ready (Remote Cloud) - hold hotkey to record"
        );
        // Other states keep their text.
        let recording: serde_json::Value = serde_json::from_str(&format_state_json_with(
            "recording",
            &icons,
            None,
            None,
            Some(&IdleNote::Ready("Soniox Cloud".into())),
            false,
        ))
        .unwrap();
        assert_eq!(recording["tooltip"], "Recording...");

        // With --extended the label comes from the dictation object.
        let ext = ExtendedStatusInfo {
            model: "stt-rt-v3".to_string(),
            device: "default".to_string(),
            backend: "cloud".to_string(),
            model_upgrade: None,
            osd_frontend_active: "none".to_string(),
            dictation: Some(status("cloud", "soniox", false)),
            gpu_quarantine: None,
            tray_guidance: None,
        };
        let json: serde_json::Value = serde_json::from_str(&format_state_json_with(
            "idle",
            &icons,
            Some(&ext),
            None,
            None,
            false,
        ))
        .unwrap();
        assert!(json["tooltip"]
            .as_str()
            .unwrap()
            .starts_with("Voxtype ready (Soniox Cloud) - hold hotkey to record\n"));
        assert_eq!(json["class"], "idle");
    }

    /// A source that cannot run names its reason even where the same
    /// failure left the generic "model failed to load" marker behind.
    #[test]
    fn a_not_ready_reason_wins_over_the_generic_failure() {
        let not_ready = IdleNote::NotReady {
            label: Some("Soniox Cloud".into()),
            problem: "no API key".into(),
        };
        assert_eq!(
            idle_tooltip_with(true, Some(&not_ready)),
            "Voxtype not ready (Soniox Cloud: no API key)"
        );
        assert_eq!(
            idle_tooltip_with(false, Some(&not_ready)),
            "Voxtype not ready (Soniox Cloud: no API key)"
        );
        let ready = IdleNote::Ready("Soniox Cloud".into());
        assert_eq!(idle_tooltip_with(true, Some(&ready)), idle_tooltip(true));
        assert_eq!(idle_tooltip_with(true, None), idle_tooltip(true));
    }

    /// Cloud with nothing set up dictates locally, and says so.
    #[test]
    fn cloud_with_nothing_set_up_reports_the_fallback() {
        let runtime = tempfile::tempdir().unwrap();
        let config = resolved(
            "engine = \"whisper\"\n[whisper]\nmodel = \"small\"\n[dictation]\nsource = \"cloud\"\n",
        );
        DictationStatus::from_config(&config)
            .publish(runtime.path())
            .unwrap();
        let live = DictationStatus::current(&config, runtime.path(), true);
        assert!(live.live && live.fell_back);
        assert_eq!(live.source, "cloud");
        assert_eq!(
            (live.engine.as_str(), live.model.as_str()),
            ("whisper", "small")
        );
        assert_eq!(live.cloud_engine, None);
        assert!(live
            .tooltip_line()
            .contains("not set up, dictating locally"));

        let json = serde_json::to_value(&live).unwrap();
        for key in [
            "source",
            "engine",
            "model",
            "local_engine",
            "cloud_engine",
            "fell_back",
            "needs_choice",
            "live",
        ] {
            assert!(json.get(key).is_some(), "{key}");
        }
    }

    /// Meeting fields are additive and only appear when both `extended` and
    /// `meeting` are supplied, appended strictly after `backend`. Closes
    /// #518 (no meeting data in `voxtype status --format json`).
    #[test]
    fn format_state_json_appends_meeting_fields_when_extended() {
        let icons = config::ResolvedIcons {
            idle: "I".to_string(),
            recording: "R".to_string(),
            streaming: "S".to_string(),
            transcribing: "T".to_string(),
            stopped: "X".to_string(),
        };
        let ext = ExtendedStatusInfo {
            model: "base.en".to_string(),
            device: "default".to_string(),
            backend: "CPU (AVX2)".to_string(),
            model_upgrade: None,
            osd_frontend_active: "gtk4".to_string(),
            dictation: None,
            gpu_quarantine: None,
            tray_guidance: None,
        };

        // A meeting in progress: meeting_id is present.
        let meeting = MeetingStatusInfo {
            active: true,
            status: "recording".to_string(),
            meeting_id: Some("abc-123".to_string()),
        };
        assert_eq!(
            format_state_json_with("recording", &icons, Some(&ext), Some(&meeting), None, false),
            r#"{"text": "R", "alt": "recording", "class": "recording", "tooltip": "Recording...\nModel: base.en\nDevice: default\nBackend: CPU (AVX2)", "model": "base.en", "device": "default", "backend": "CPU (AVX2)", "model_upgrade": null, "osd_frontend_active": "gtk4", "gpu_quarantine": null, "meeting_active": true, "meeting_status": "recording", "meeting_id": "abc-123"}"#,
        );

        // No meeting running: meeting_id is omitted entirely, not emitted as null.
        let no_meeting = MeetingStatusInfo {
            active: false,
            status: "idle".to_string(),
            meeting_id: None,
        };
        assert_eq!(
            format_state_json_with("idle", &icons, Some(&ext), Some(&no_meeting), None, false),
            r#"{"text": "I", "alt": "idle", "class": "idle", "tooltip": "Voxtype ready - hold hotkey to record\nModel: base.en\nDevice: default\nBackend: CPU (AVX2)", "model": "base.en", "device": "default", "backend": "CPU (AVX2)", "model_upgrade": null, "osd_frontend_active": "gtk4", "gpu_quarantine": null, "meeting_active": false, "meeting_status": "idle"}"#,
        );

        // Non-extended callers see no meeting fields at all, even if passed.
        assert_eq!(
            format_state_json_with("idle", &icons, None, Some(&meeting), None, false),
            r#"{"text": "I", "alt": "idle", "class": "idle", "tooltip": "Voxtype ready - hold hotkey to record"}"#,
        );
    }

    /// The whole point of the serde_json switch in `format_state_json` is
    /// that a device name or model string containing `"` or `\` can't
    /// break the JSON output. Pin the escaping: round-trip the output
    /// through `serde_json::Value` and assert the raw payload survives.
    #[test]
    fn format_state_json_escapes_quotes_and_backslashes() {
        let icons = config::ResolvedIcons {
            idle: "I".to_string(),
            recording: "R".to_string(),
            streaming: "S".to_string(),
            transcribing: "T".to_string(),
            stopped: "X".to_string(),
        };
        let ext = ExtendedStatusInfo {
            model: r#"large-v3-"turbo""#.to_string(),
            device: r#"PulseAudio "Main" \ Loopback"#.to_string(),
            backend: r#"GPU \\ CUDA"#.to_string(),
            model_upgrade: None,
            osd_frontend_active: "gtk4".to_string(),
            dictation: None,
            gpu_quarantine: None,
            tray_guidance: None,
        };

        let json = format_state_json_with("recording", &icons, Some(&ext), None, None, false);

        // Must be valid JSON.
        let parsed: serde_json::Value =
            serde_json::from_str(&json).expect("format_state_json must emit valid JSON");

        // Each round-tripped value must equal the original input byte-for-byte.
        assert_eq!(parsed["model"], r#"large-v3-"turbo""#);
        assert_eq!(parsed["device"], r#"PulseAudio "Main" \ Loopback"#);
        assert_eq!(parsed["backend"], r#"GPU \\ CUDA"#);

        // And the tooltip — built by splicing newlines into the same
        // strings — must still parse as one well-formed JSON string.
        let tooltip = parsed["tooltip"]
            .as_str()
            .expect("tooltip must be a JSON string");
        assert!(tooltip.contains(r#"large-v3-"turbo""#));
        assert!(tooltip.contains(r#"PulseAudio "Main" \ Loopback"#));
    }

    fn upgrade(declined: bool) -> UpgradeStatus {
        use crate::model_upgrade::{CurrentModel, Offer, RemovalNotice};
        UpgradeStatus {
            schema: 1,
            current: CurrentModel {
                engine: "parakeet".into(),
                model: "parakeet-tdt-0.6b-v3".into(),
                format: "onnx".into(),
            },
            offers: vec![Offer {
                id: "parakeet-ultra".into(),
                kind: "model".into(),
                engine: "parakeet".into(),
                model: "parakeet-ultra-Q8_0.gguf".into(),
                title: "Parakeet Ultra is now available".into(),
                detail: "d".into(),
                download_bytes: 740363168,
                recommended: true,
                declined,
            }],
            removal_notice: Some(RemovalNotice {
                version: "2.0".into(),
                message: "m".into(),
                pin_command: "p".into(),
            }),
            cleanup: None,
            profile_offers: Vec::new(),
            models_dir_artifacts: Vec::new(),
        }
    }

    /// Existing keys keep their order and values; `model_upgrade` is
    /// appended, and the tooltip gains one line only while an offer is open.
    #[test]
    fn model_upgrade_is_appended_and_flagged_in_the_tooltip() {
        let icons = config::ResolvedIcons {
            idle: "I".to_string(),
            recording: "R".to_string(),
            streaming: "S".to_string(),
            transcribing: "T".to_string(),
            stopped: "X".to_string(),
        };
        let mut ext = ExtendedStatusInfo {
            model: "parakeet-tdt-0.6b-v3".to_string(),
            device: "default".to_string(),
            backend: "ONNX CPU (AVX2)".to_string(),
            model_upgrade: Some(upgrade(false)),
            osd_frontend_active: "quickshell".to_string(),
            dictation: None,
            gpu_quarantine: None,
            tray_guidance: None,
        };
        let json = format_state_json_with("idle", &icons, Some(&ext), None, None, false);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(value.as_object().unwrap().contains_key("model_upgrade"));
        assert!(json.starts_with(
            r#"{"text": "I", "alt": "idle", "class": "idle", "tooltip": "Voxtype ready - hold hotkey to record\nModel: parakeet-tdt-0.6b-v3\nDevice: default\nBackend: ONNX CPU (AVX2)\nModel update available", "model": "parakeet-tdt-0.6b-v3", "device": "default", "backend": "ONNX CPU (AVX2)", "model_upgrade": {"schema":1,"#
        ));
        assert_eq!(value["model_upgrade"]["offers"][0]["id"], "parakeet-ultra");
        assert_eq!(value["model_upgrade"]["cleanup"], serde_json::Value::Null);

        ext.model_upgrade = Some(upgrade(true));
        let declined = format_state_json_with("idle", &icons, Some(&ext), None, None, false);
        assert!(!declined.contains(MODEL_UPDATE_LINE));
        assert!(declined.contains(r#""declined":true"#));
    }

    fn gguf_config(engine: &str, model: &str, backend: &str) -> config::Config {
        let text = format!(
            "engine = \"{engine}\"\n[{engine}]\nmodel = \"{model}\"\ngguf_backend = \"{backend}\"\n{}",
            if engine == "gguf" { "architecture = \"qwen3_asr\"\nlanguage = \"auto\"\n" } else { "" }
        );
        toml::from_str(&text).unwrap()
    }

    /// Release blocker: a GGUF model served by voxtype-gguf-worker must not be
    /// labelled with the main binary's ONNX execution provider.
    #[test]
    fn gguf_models_report_the_worker_backend_not_the_variant() {
        let runtime = tempfile::tempdir().unwrap();
        let config = gguf_config("parakeet", "parakeet-ultra-Q8_0.gguf", "auto");
        assert_eq!(
            gguf_backend_label(&config, true, runtime.path()).as_deref(),
            Some("GGUF (transcribe.cpp)")
        );
        std::fs::write(
            runtime.path().join(GGUF_STATUS_FILE),
            r#"{"model":"/home/u/.local/share/voxtype/models/parakeet-ultra-Q8_0.gguf","backend":"Vulkan","device":"Vulkan0"}"#,
        )
        .unwrap();
        assert_eq!(
            gguf_backend_label(&config, true, runtime.path()).as_deref(),
            Some("GGUF Vulkan (transcribe.cpp)")
        );
        // A report from a stopped daemon, or about another model, is ignored.
        assert_eq!(
            gguf_backend_label(&config, false, runtime.path()).as_deref(),
            Some("GGUF (transcribe.cpp)")
        );
        let other = gguf_config("cohere", "cohere-transcribe-03-2026-Q4_K_M.gguf", "cpu");
        assert_eq!(
            gguf_backend_label(&other, true, runtime.path()).as_deref(),
            Some("GGUF CPU (transcribe.cpp)")
        );
        let generic = gguf_config("gguf", "Qwen3-ASR-0.6B-Q8_0.gguf", "vulkan");
        assert_eq!(
            gguf_backend_label(&generic, false, runtime.path()).as_deref(),
            Some("GGUF Vulkan (transcribe.cpp)")
        );
        // ONNX and Whisper models keep the variant label.
        let onnx = gguf_config("parakeet", "parakeet-tdt-0.6b-v3", "auto");
        assert_eq!(gguf_backend_label(&onnx, true, runtime.path()), None);
        assert_eq!(gguf_label("cpu"), "GGUF CPU (transcribe.cpp)");
        assert_eq!(gguf_label("CUDA0"), "GGUF CUDA (transcribe.cpp)");
    }

    /// The native engine's own report names the runtime in use, whatever
    /// the config says; a report from another daemon or about another model
    /// is ignored.
    #[test]
    fn native_engine_reports_the_device_it_loaded_on() {
        let runtime = tempfile::tempdir().unwrap();
        let path = runtime.path().join(NATIVE_STATUS_FILE);
        let mut config = gguf_config("parakeet", "parakeet-ultra-Q8_0.gguf", "auto");
        config.parakeet.as_mut().unwrap().runtime = Some(config::EngineRuntime::Legacy);
        // Legacy runtime in the config, no report: not native.
        if std::env::var(config::EngineRuntime::ENV).is_err() {
            assert_eq!(
                native_backend_label(&config, Some(42), runtime.path()),
                None
            );
        }
        setup::accel::publish_native_engine_at(
            &path,
            42,
            "/home/u/.local/share/voxtype/models/parakeet-ultra-Q8_0.gguf",
            "vulkan:0 (AMD Radeon RX 7800 XT (RADV NAVI32))",
        );
        assert_eq!(
            native_backend_label(&config, Some(42), runtime.path()).as_deref(),
            Some("Native Vulkan")
        );
        // The same model on the CPU after a GPU fallback.
        setup::accel::publish_native_engine_at(
            &path,
            42,
            "/home/u/.local/share/voxtype/models/parakeet-ultra-Q8_0.gguf",
            "cpu (avx512)",
        );
        assert_eq!(
            native_backend_label(&config, Some(42), runtime.path()).as_deref(),
            Some("Native CPU (AVX-512)")
        );
        if std::env::var(config::EngineRuntime::ENV).is_err() {
            assert_eq!(native_backend_label(&config, Some(7), runtime.path()), None);
            let mut other = gguf_config("parakeet", "parakeet-tdt-0.6b-v3-Q8_0.gguf", "auto");
            other.parakeet.as_mut().unwrap().runtime = Some(config::EngineRuntime::Legacy);
            assert_eq!(native_backend_label(&other, Some(42), runtime.path()), None);
        }
        assert_eq!(native_label("cpu (avx2)"), "Native CPU (AVX2)");
        assert_eq!(native_label("cpu (neon-i8mm)"), "Native CPU (NEON i8mm)");
        assert_eq!(native_label("cpu (portable)"), "Native CPU (portable)");
    }

    #[test]
    fn native_runtime_from_config_without_a_daemon() {
        if std::env::var(config::EngineRuntime::ENV).is_ok() {
            return;
        }
        let runtime = tempfile::tempdir().unwrap();
        let mut config = gguf_config("parakeet", "parakeet-ultra-Q8_0.gguf", "vulkan");
        config.parakeet.as_mut().unwrap().runtime = Some(config::EngineRuntime::Native);
        assert_eq!(
            native_backend_label(&config, None, runtime.path()).as_deref(),
            Some("Native Vulkan")
        );
        config.inference.device = Some("cpu".to_string());
        assert_eq!(
            native_backend_label(&config, None, runtime.path()).as_deref(),
            Some("Native CPU")
        );
    }

    #[test]
    fn format_state_json_serializes_tray_guidance_when_present() {
        use crate::advisor::{TrayGuidance, TrayGuidanceTarget, TRAY_NUDGE_ADVISOR};

        let icons = config::ResolvedIcons {
            idle: "I".to_string(),
            recording: "R".to_string(),
            streaming: "S".to_string(),
            transcribing: "T".to_string(),
            stopped: "X".to_string(),
        };
        let guidance = TrayGuidance {
            label: "Review 2 suggestions...".to_string(),
            tooltip_summary: "2 suggestions available".to_string(),
            badge: true,
            target: TrayGuidanceTarget::Health,
            fingerprint: "deadbeef01234567".to_string(),
            nudge_id: TRAY_NUDGE_ADVISOR.to_string(),
            urgent: false,
            details: vec![
                "Use 'kwin-type' as the primary output driver".to_string(),
                "Switch to multilingual whisper".to_string(),
            ],
        };
        let ext = ExtendedStatusInfo {
            model: "parakeet-ultra-Q8_0.gguf".to_string(),
            device: "default".to_string(),
            backend: "Native Vulkan".to_string(),
            model_upgrade: None,
            osd_frontend_active: "quickshell".to_string(),
            dictation: None,
            gpu_quarantine: None,
            tray_guidance: Some(guidance),
        };
        let json = format_state_json_with("idle", &icons, Some(&ext), None, None, false);
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        let tg = &parsed["tray_guidance"];
        assert_eq!(tg["label"], "Review 2 suggestions...");
        assert_eq!(tg["tooltip_summary"], "2 suggestions available");
        assert_eq!(tg["badge"], true);
        assert_eq!(tg["target"], "health");
        assert_eq!(tg["fingerprint"], "deadbeef01234567");
        assert_eq!(tg["nudge_id"], TRAY_NUDGE_ADVISOR);
        assert_eq!(tg["urgent"], false);
        assert_eq!(tg["details"].as_array().unwrap().len(), 2);

        // Urgent breakage serializes with urgent = true and target = "model_upgrade"
        let mut ext_urgent = ext.clone();
        ext_urgent.tray_guidance = Some(TrayGuidance {
            label: "Finish 2.0 upgrade...".to_string(),
            tooltip_summary: "finish 2.0 upgrade".to_string(),
            badge: true,
            target: TrayGuidanceTarget::ModelUpgrade,
            fingerprint: "1122334455667788".to_string(),
            nudge_id: crate::advisor::TRAY_NUDGE_UPGRADE_URGENT.to_string(),
            urgent: true,
            details: Vec::new(),
        });
        let urgent_json =
            format_state_json_with("idle", &icons, Some(&ext_urgent), None, None, false);
        let urgent_parsed: serde_json::Value = serde_json::from_str(&urgent_json).unwrap();
        assert_eq!(urgent_parsed["tray_guidance"]["urgent"], true);
        assert_eq!(urgent_parsed["tray_guidance"]["target"], "model_upgrade");

        // When None, tray_guidance key is omitted to keep the base extended shape intact.
        let mut ext_none = ext;
        ext_none.tray_guidance = None;
        let none_json = format_state_json_with("idle", &icons, Some(&ext_none), None, None, false);
        let none_parsed: serde_json::Value = serde_json::from_str(&none_json).unwrap();
        assert!(none_parsed.get("tray_guidance").is_none());
    }
}
