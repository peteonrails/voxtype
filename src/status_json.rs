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
    /// Why the GPU is off after a crash, when it is (`null` otherwise)
    pub gpu_quarantine: Option<String>,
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
        let inv = setup::binary::inventory();
        let daemon_exe = inv.daemon_pid.and_then(setup::binary::running_binary_path);
        // A GGUF model runs in voxtype-gguf-worker through transcribe.cpp
        // whatever the main binary's variant is, so the variant label (for
        // example "ONNX GPU (MIGraphX)") would describe a runtime that is not
        // serving the model.
        // voxtype's own engine runs GGUF models in the daemon itself when
        // the family's runtime is native; it reports what it loaded on.
        let runtime_dir = config::Config::runtime_dir();
        let backend = native_backend_label(config, inv.daemon_pid, &runtime_dir)
            .or_else(|| gguf_backend_label(config, inv.daemon_pid.is_some(), &runtime_dir))
            .unwrap_or_else(|| {
                daemon_backend_label(inv.running_variant, daemon_exe.as_deref(), &inv.binary_path)
                    .unwrap_or_else(|| install_backend_label(&inv))
            });

        Self {
            model: config.model_name().to_string(),
            device: config.audio.device.clone(),
            backend,
            model_upgrade: model_upgrade_for(config),
            osd_frontend_active: osd_frontend_active(config, inv.daemon_pid.is_some()),
            gpu_quarantine: crate::gpu_quarantine::cpu_reason(),
        }
    }

    /// Recompute the upgrade object, for `status --follow` after an offer
    /// was accepted, declined or cleaned up.
    pub fn refresh_model_upgrade(&mut self, config: &config::Config) {
        self.model_upgrade = model_upgrade_for(config);
        self.osd_frontend_active =
            osd_frontend_active(config, crate::daemon_status::is_daemon_running());
        self.gpu_quarantine = crate::gpu_quarantine::cpu_reason();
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
    if lower.starts_with("cpu") {
        let kernels = lower
            .split_once('(')
            .and_then(|(_, rest)| rest.split_once(')'))
            .map(|(k, _)| k.trim().to_string());
        return match kernels.as_deref() {
            Some("avx512") => "Native CPU (AVX-512)".to_string(),
            Some("avx2") => "Native CPU (AVX2)".to_string(),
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
    if !cfg!(feature = "native-engine") {
        return None;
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
fn install_backend_label(inv: &setup::binary::Inventory) -> String {
    if let Some(v) = inv.active_variant {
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
    let (text, base_tooltip) = match state {
        "recording" => (&icons.recording, "Recording..."),
        "streaming" => (&icons.streaming, "Streaming live..."),
        "transcribing" => (&icons.transcribing, "Transcribing..."),
        "idle" => (&icons.idle, idle_tooltip(model_unavailable())),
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
        let json = format_state_json("idle", &icons, None, None);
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
        let stopped_json = format_state_json("stopped", &icons, None, None);
        assert!(stopped_json.contains("\"alt\": \"stopped\""));
    }

    /// Pin the exact byte output of `format_state_json` for every state,
    /// with and without extended info. Status consumers parse this JSON via
    /// `jq` / `format-icons`; key order, the literal `\n` escape in tooltips
    /// (NOT a real newline), and the space-after-colon style are part of the
    /// contract. If you switch the implementation (e.g. to serde_json), this
    /// test must still pass byte-for-byte.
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
            format_state_json("recording", &icons, None, None),
            r#"{"text": "R", "alt": "recording", "class": "recording", "tooltip": "Recording..."}"#,
        );
        assert_eq!(
            format_state_json("streaming", &icons, None, None),
            r#"{"text": "S", "alt": "streaming", "class": "streaming", "tooltip": "Streaming live..."}"#,
        );
        assert_eq!(
            format_state_json("transcribing", &icons, None, None),
            r#"{"text": "T", "alt": "transcribing", "class": "transcribing", "tooltip": "Transcribing..."}"#,
        );
        assert_eq!(
            format_state_json("idle", &icons, None, None),
            r#"{"text": "I", "alt": "idle", "class": "idle", "tooltip": "Voxtype ready - hold hotkey to record"}"#,
        );
        assert_eq!(
            format_state_json("stopped", &icons, None, None),
            r#"{"text": "X", "alt": "stopped", "class": "stopped", "tooltip": "Voxtype not running"}"#,
        );
        // Unknown state falls back to the idle icon but keeps the literal
        // alt/class for the consumer to inspect.
        assert_eq!(
            format_state_json("bogus", &icons, None, None),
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
            gpu_quarantine: None,
        };
        assert_eq!(
            format_state_json("recording", &icons, Some(&ext), None),
            r#"{"text": "R", "alt": "recording", "class": "recording", "tooltip": "Recording...\nModel: base.en\nDevice: default\nBackend: CPU (AVX2)", "model": "base.en", "device": "default", "backend": "CPU (AVX2)", "model_upgrade": null, "osd_frontend_active": "gtk4", "gpu_quarantine": null}"#,
        );
        assert_eq!(
            format_state_json("idle", &icons, Some(&ext), None),
            r#"{"text": "I", "alt": "idle", "class": "idle", "tooltip": "Voxtype ready - hold hotkey to record\nModel: base.en\nDevice: default\nBackend: CPU (AVX2)", "model": "base.en", "device": "default", "backend": "CPU (AVX2)", "model_upgrade": null, "osd_frontend_active": "gtk4", "gpu_quarantine": null}"#,
        );
    }

    /// A GPU quarantine reaches `status --format json --extended` as a string
    /// and the tooltip as a line of its own.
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
            gpu_quarantine: Some("GPU paused after a crash".to_string()),
        };
        let json: serde_json::Value =
            serde_json::from_str(&format_state_json("idle", &icons, Some(&ext), None)).unwrap();
        assert_eq!(json["gpu_quarantine"], "GPU paused after a crash");
        assert!(json["tooltip"]
            .as_str()
            .unwrap()
            .ends_with("\nGPU paused after a crash"));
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
            gpu_quarantine: None,
        };

        // A meeting in progress: meeting_id is present.
        let meeting = MeetingStatusInfo {
            active: true,
            status: "recording".to_string(),
            meeting_id: Some("abc-123".to_string()),
        };
        assert_eq!(
            format_state_json("recording", &icons, Some(&ext), Some(&meeting)),
            r#"{"text": "R", "alt": "recording", "class": "recording", "tooltip": "Recording...\nModel: base.en\nDevice: default\nBackend: CPU (AVX2)", "model": "base.en", "device": "default", "backend": "CPU (AVX2)", "model_upgrade": null, "osd_frontend_active": "gtk4", "gpu_quarantine": null, "meeting_active": true, "meeting_status": "recording", "meeting_id": "abc-123"}"#,
        );

        // No meeting running: meeting_id is omitted entirely, not emitted as null.
        let no_meeting = MeetingStatusInfo {
            active: false,
            status: "idle".to_string(),
            meeting_id: None,
        };
        assert_eq!(
            format_state_json("idle", &icons, Some(&ext), Some(&no_meeting)),
            r#"{"text": "I", "alt": "idle", "class": "idle", "tooltip": "Voxtype ready - hold hotkey to record\nModel: base.en\nDevice: default\nBackend: CPU (AVX2)", "model": "base.en", "device": "default", "backend": "CPU (AVX2)", "model_upgrade": null, "osd_frontend_active": "gtk4", "gpu_quarantine": null, "meeting_active": false, "meeting_status": "idle"}"#,
        );

        // Non-extended callers see no meeting fields at all, even if passed.
        assert_eq!(
            format_state_json("idle", &icons, None, Some(&meeting)),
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
            gpu_quarantine: None,
        };

        let json = format_state_json("recording", &icons, Some(&ext), None);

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
            gpu_quarantine: None,
        };
        let json = format_state_json("idle", &icons, Some(&ext), None);
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(value.as_object().unwrap().contains_key("model_upgrade"));
        assert!(json.starts_with(
            r#"{"text": "I", "alt": "idle", "class": "idle", "tooltip": "Voxtype ready - hold hotkey to record\nModel: parakeet-tdt-0.6b-v3\nDevice: default\nBackend: ONNX CPU (AVX2)\nModel update available", "model": "parakeet-tdt-0.6b-v3", "device": "default", "backend": "ONNX CPU (AVX2)", "model_upgrade": {"schema":1,"#
        ));
        assert_eq!(value["model_upgrade"]["offers"][0]["id"], "parakeet-ultra");
        assert_eq!(value["model_upgrade"]["cleanup"], serde_json::Value::Null);

        ext.model_upgrade = Some(upgrade(true));
        let declined = format_state_json("idle", &icons, Some(&ext), None);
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
        let config = gguf_config("parakeet", "parakeet-ultra-Q8_0.gguf", "auto");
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
            let other = gguf_config("parakeet", "parakeet-tdt-0.6b-v3-Q8_0.gguf", "auto");
            assert_eq!(native_backend_label(&other, Some(42), runtime.path()), None);
        }
        assert_eq!(native_label("cpu (avx2)"), "Native CPU (AVX2)");
        assert_eq!(native_label("cpu (portable)"), "Native CPU (portable)");
    }

    #[cfg(feature = "native-engine")]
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
}
