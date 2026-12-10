//! `voxtype doctor`: one health check for everything voxtype depends on.
//!
//! Each check produces a [`Check`] with a severity and, when something is
//! wrong, the exact command or setting that fixes it. The same list drives
//! three surfaces:
//!
//! - `voxtype doctor` (text or `--json`)
//! - `voxtype setup check`, kept as an alias
//! - the daemon's startup summary, which runs the cheap subset
//!   ([`Scope::Startup`]) and sends one grouped notification for errors
//!
//! The decision logic lives in small pure functions that take what was
//! observed (paths, tool lookups, parsed command output) so it can be tested
//! without the tools installed. The `gather_*` functions do the observing.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{Config, OutputMode, TranscriptionEngine, VadBackend, WhisperMode};
use crate::model_catalog::{self, ModelHealth};

use super::distro::{install_command, Distro, Package};
use super::{DisplayServer, OutputChainStatus};

/// `notify-send`.
const LIBNOTIFY: Package = Package {
    arch: "libnotify",
    debian: "libnotify-bin",
    fedora: "libnotify",
    suse: "libnotify-tools",
    other: "libnotify",
};

/// `pactl` and `parec`, for meeting loopback capture.
const PULSE_UTILS: Package = Package {
    arch: "libpulse",
    debian: "pulseaudio-utils",
    fedora: "pulseaudio-utils",
    suse: "pulseaudio-utils",
    other: "pulseaudio-utils",
};

/// `libvulkan.so.1`.
const VULKAN_LOADER: Package = Package {
    arch: "vulkan-icd-loader",
    debian: "libvulkan1",
    fedora: "vulkan-loader",
    suse: "libvulkan1",
    other: "the Vulkan loader",
};

/// How bad a check result is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Ok,
    /// Works, but degraded or likely to surprise the user.
    Warn,
    /// A feature the config asks for will not work until this is fixed.
    Error,
}

/// One health check result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    /// Stable identifier, `<area>.<name>`, for scripts reading `--json`.
    pub id: &'static str,
    pub severity: Severity,
    pub message: String,
    /// What to do about it. Always set for warnings and errors.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

impl Check {
    fn ok(id: &'static str, message: impl Into<String>) -> Self {
        Self {
            id,
            severity: Severity::Ok,
            message: message.into(),
            fix: None,
        }
    }

    fn warn(id: &'static str, message: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            id,
            severity: Severity::Warn,
            message: message.into(),
            fix: Some(fix.into()),
        }
    }

    fn error(id: &'static str, message: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            id,
            severity: Severity::Error,
            message: message.into(),
            fix: Some(fix.into()),
        }
    }
}

/// Which checks to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Everything, for `voxtype doctor`.
    Full,
    /// Only checks that cost a stat, a PATH lookup, an env read or one small
    /// file read, and that nothing else in the daemon already notifies about.
    /// Run once at daemon startup.
    Startup,
}

/// Results of a doctor run, in display order.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub checks: Vec<Check>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legacy_artifacts: Vec<super::legacy_cleanup::LegacyArtifact>,
}

impl Report {
    pub fn count(&self, severity: Severity) -> usize {
        self.checks
            .iter()
            .filter(|c| c.severity == severity)
            .count()
    }

    pub fn has_errors(&self) -> bool {
        self.count(Severity::Error) > 0
    }

    pub fn errors(&self) -> impl Iterator<Item = &Check> {
        self.checks.iter().filter(|c| c.severity == Severity::Error)
    }
}

// ---------------------------------------------------------------------------
// Pure checks
// ---------------------------------------------------------------------------

pub fn cpu_check(warning: Option<String>, in_vm: bool) -> Check {
    match warning {
        Some(w) => Check::warn(
            "system.cpu",
            w,
            if in_vm {
                "Running in a virtual machine: pass the host CPU features through (e.g. host-passthrough)"
            } else {
                "Build voxtype from source for this CPU (e.g. RUSTFLAGS='-C target-cpu=native') or install a matching baseline package"
            },
        ),
        None if in_vm => Check::ok(
            "system.cpu",
            "CPU features compatible (virtual machine: keep CPU features passed through)",
        ),
        None => Check::ok("system.cpu", "CPU features compatible"),
    }
}

/// A directory or file voxtype needs to exist.
pub fn path_check(id: &'static str, label: &str, path: &Path, exists: bool) -> Check {
    if exists {
        Check::ok(id, format!("{label}: {}", path.display()))
    } else {
        Check::error(
            id,
            format!("{label} missing: {}", path.display()),
            "Run: voxtype setup",
        )
    }
}

/// A cloud engine's key file that other users can read: the explicit
/// `api_key_file` or the default key file, whichever the key came from.
/// `None` for a local engine, a key from the environment or a systemd
/// credential, a private file, or no key (which [`engine_model_check`]
/// reports).
pub fn cloud_key_file_check(config: &Config) -> Option<Check> {
    const ID: &str = "transcription.api_key_file";
    let key = config.active_api_key()?.ok()?;
    let path = key.source.user_file()?;
    let mode = crate::config::credentials::loose_permissions(path)?;
    Some(Check::warn(
        ID,
        format!(
            "API key file {} is readable by other users (mode {mode:o})",
            path.display()
        ),
        format!("Run: chmod 600 {}", path.display()),
    ))
}

/// Is the configured transcription model on disk and intact?
///
/// `soniox_env_key` says whether `SONIOX_API_KEY` is set, the alternative to
/// `[soniox] api_key`. The other cloud engines' keys are read here through
/// the shared resolver, as the engines read them: from the environment, the
/// section's `api_key_file`, a systemd credential or the default key file.
pub fn engine_model_check(config: &Config, models_dir: &Path, soniox_env_key: bool) -> Check {
    const ID: &str = "transcription.model";
    let engine = config.engine;
    let name = engine.name();

    // A cloud engine on the shared key resolver runs on its defaults, so
    // its section is never missing.
    if config.section(engine).is_none() {
        return Check::error(
            ID,
            format!("Engine is '{name}' but the [{name}] config section is missing"),
            format!(
                "Run: voxtype config set {name}.model {}",
                model_catalog::default_model(name)
            ),
        );
    }

    if engine == TranscriptionEngine::Soniox {
        let has_key = config.soniox.as_ref().is_some_and(|s| s.api_key.is_some());
        return if has_key || soniox_env_key {
            Check::ok(ID, "Soniox cloud engine: API key configured")
        } else {
            Check::error(
                ID,
                "Soniox engine selected but no API key is configured",
                "Set [soniox] api_key in config.toml or export SONIOX_API_KEY",
            )
        };
    }

    if engine == TranscriptionEngine::ElevenLabs {
        // The check the engine runs at startup: settings and key. Its
        // endpoints are fixed HTTPS and WSS hosts, one per region.
        let elevenlabs = config.elevenlabs.clone().unwrap_or_default();
        return match crate::transcribe::elevenlabs::check_config(&elevenlabs) {
            Ok(()) => {
                let source = elevenlabs
                    .resolve_api_key()
                    .map(|key| key.source.to_string())
                    .unwrap_or_default();
                Check::ok(
                    ID,
                    format!(
                        "ElevenLabs cloud engine ({} region): API key from {source}; audio is \
                         sent to ElevenLabs",
                        elevenlabs.region
                    ),
                )
            }
            Err(error) => Check::error(
                ID,
                format!("ElevenLabs engine cannot start: {error}"),
                "The API key goes in ELEVENLABS_API_KEY, in ~/.config/voxtype/keys/elevenlabs, \
                 or in a file named by [elevenlabs] api_key_file",
            ),
        };
    }

    if engine == TranscriptionEngine::Deepgram {
        // The check the engine runs at startup: endpoint, settings and key.
        let deepgram = config.deepgram.clone().unwrap_or_default();
        return match crate::transcribe::deepgram::check_config(&deepgram) {
            Ok(_) => {
                let source = deepgram
                    .resolve_api_key()
                    .map(|key| key.source.to_string())
                    .unwrap_or_default();
                Check::ok(
                    ID,
                    format!(
                        "Deepgram cloud engine: API key from {source}; audio is sent to Deepgram"
                    ),
                )
            }
            Err(error) => Check::error(
                ID,
                format!("Deepgram engine cannot start: {error}"),
                "Fix the [deepgram] setting named above. The API key goes in DEEPGRAM_API_KEY, \
                 in ~/.config/voxtype/keys/deepgram, or in a file named by [deepgram] api_key_file",
            ),
        };
    }

    if engine == TranscriptionEngine::Xai {
        // The check the engine runs at startup: endpoint and key.
        let xai = config.xai.clone().unwrap_or_default();
        return match crate::transcribe::xai::check_config(&xai) {
            Ok(()) => {
                let source = xai
                    .resolve_api_key()
                    .map(|key| key.source.to_string())
                    .unwrap_or_default();
                Check::ok(
                    ID,
                    format!("xAI cloud engine: API key from {source}; audio is sent to xAI"),
                )
            }
            Err(error) => Check::error(
                ID,
                format!("xAI engine cannot start: {error}"),
                "The API key goes in XAI_API_KEY, in ~/.config/voxtype/keys/xai, or in a file \
                 named by [xai] api_key_file",
            ),
        };
    }

    if engine == TranscriptionEngine::AssemblyAi {
        // The check the engine runs at startup: endpoint and key.
        let assemblyai = config.assemblyai.clone().unwrap_or_default();
        return match crate::transcribe::assemblyai::check_config(&assemblyai) {
            Ok(()) => {
                let source = assemblyai
                    .resolve_api_key()
                    .map(|key| key.source.to_string())
                    .unwrap_or_default();
                Check::ok(
                    ID,
                    format!(
                        "AssemblyAI cloud engine: API key from {source}; audio is sent to AssemblyAI"
                    ),
                )
            }
            Err(error) => Check::error(
                ID,
                format!("AssemblyAI engine cannot start: {error}"),
                "The API key goes in ASSEMBLYAI_API_KEY, in ~/.config/voxtype/keys/assemblyai, \
                 or in a file named by [assemblyai] api_key_file",
            ),
        };
    }

    if engine == TranscriptionEngine::VoxtypeCloud {
        return Check::ok(ID, "Voxtype Cloud engine: no local model needed");
    }

    if engine == TranscriptionEngine::Whisper
        && config.whisper.effective_mode() == WhisperMode::Remote
    {
        // Building the transcriber checks everything it needs before the
        // first dictation: the endpoint (or a preset's), a known preset and,
        // for a preset, an API key. Environment variables are read from
        // this shell, which may differ from the voxtype service's.
        let remote = match crate::transcribe::remote::RemoteTranscriber::new(&config.whisper) {
            Ok(remote) => remote,
            Err(e) => {
                return Check::error(
                    ID,
                    format!("Whisper remote mode is not ready: {e}"),
                    "Run `voxtype setup remote --status`, or set [whisper] remote_endpoint",
                )
            }
        };
        if config.whisper.remote_fallback {
            // The fallback loads [whisper] model when the server is
            // unreachable, which is exactly when it can't be downloaded.
            let local = model_presence_check(
                ID,
                "whisper",
                &config.whisper.model,
                models_dir,
                Severity::Warn,
            );
            if local.severity != Severity::Ok {
                return Check::warn(
                    ID,
                    format!(
                        "Whisper remote mode: {}, but the local fallback model '{}' is not ready",
                        remote.describe(),
                        config.whisper.model
                    ),
                    format!(
                        "Download it while online: {}",
                        model_catalog::download_command("whisper", &config.whisper.model)
                    ),
                );
            }
            return Check::ok(
                ID,
                format!(
                    "Whisper remote mode: {}, falling back to local '{}'",
                    remote.describe(),
                    config.whisper.model
                ),
            );
        }
        return Check::ok(ID, format!("Whisper remote mode: {}", remote.describe()));
    }


    if engine == TranscriptionEngine::Whisper
        && config.whisper.effective_mode() == WhisperMode::Ctranslate2
    {
        return ctranslate2_model_check(
            ID,
            "whisper.model",
            &config.whisper,
            &config.whisper.model,
            Severity::Error,
            true,
        );
    }
    let model = config.model_name();
    let check = model_presence_check(ID, name, model, models_dir, Severity::Error);
    // Bridged: a model still downloading is expected, and dictation works.
    if check.severity == Severity::Error && crate::transcribe::bridge::should_bridge(config) {
        return Check::warn(
            ID,
            format!("{name} model '{model}' is not on disk yet; dictation goes to Voxtype Cloud until it is"),
            check.fix.unwrap_or_default(),
        );
    }
    check
}

/// What `voxtype doctor` knows about Voxtype Cloud, when the engine or the
/// download bridge uses it: the device ID (and what it is), the license key
/// and its permissions, the endpoint, and Opus uploads. Reads files and
/// PATH only; never contacts the service.
pub fn voxtype_cloud_checks(config: &Config) -> Vec<Check> {
    let cloud = config.voxtype_cloud.clone().unwrap_or_default();
    if config.engine != TranscriptionEngine::VoxtypeCloud && !cloud.bridge {
        return Vec::new();
    }
    let mut checks = Vec::new();
    match crate::cloud::device::device_id() {
        Ok(id) => checks.push(Check::ok(
            "cloud.device_id",
            format!(
                "Voxtype Cloud device ID {}...: a one-way hash of /etc/machine-id made only for \
                 voxtype, with no hostname, user name or hardware serial (`voxtype cloud device-id`)",
                crate::cloud::device::short(&id)
            ),
        )),
        Err(e) => checks.push(Check::error(
            "cloud.device_id",
            e.to_string(),
            "Run (as root): systemd-machine-id-setup",
        )),
    }
    match crate::cloud::client::CloudClient::new(cloud.endpoint(), cloud.timeout())
        .and_then(|_| crate::cloud::check_endpoint_allowed(&cloud))
    {
        Ok(()) if !crate::cloud::client::is_official_endpoint(cloud.endpoint()) => {
            checks.push(Check::warn(
                "cloud.endpoint",
                format!(
                    "Your Voxtype Cloud license key is sent to {}, not {} \
                     (allow_custom_endpoint is on)",
                    cloud.endpoint(),
                    crate::config::VOXTYPE_CLOUD_DEFAULT_ENDPOINT
                ),
                "Remove [voxtype-cloud] endpoint and allow_custom_endpoint unless you trust that server",
            ))
        }
        Ok(()) => {}
        Err(e) => checks.push(Check::error(
            "cloud.endpoint",
            e.to_string(),
            "Fix [voxtype-cloud] endpoint, or remove it to use the default service",
        )),
    }
    match cloud.resolve_license_key() {
        Ok(key) => match key
            .source
            .user_file()
            .map(crate::cloud::store::check_private)
        {
            Some(Err(why)) => checks.push(Check::error(
                "cloud.license_key",
                why,
                "Make the key file private to you: chmod 600 <file>",
            )),
            _ => checks.push(Check::ok(
                "cloud.license_key",
                format!("Voxtype Cloud license key from {}", key.source),
            )),
        },
        Err(crate::config::credentials::KeyError::Missing { .. }) => checks.push(Check::error(
            "cloud.license_key",
            "No Voxtype Cloud license key on this computer",
            "Start the free tier: voxtype cloud trial",
        )),
        Err(crate::config::credentials::KeyError::File { path, .. }) if !path.exists() => checks
            .push(Check::error(
                "cloud.license_key",
                format!("No Voxtype Cloud license key at {}", path.display()),
                "Start the free tier: voxtype cloud trial",
            )),
        Err(e) => checks.push(Check::error(
            "cloud.license_key",
            e.to_string(),
            "Fix the key, or start the free tier: voxtype cloud trial",
        )),
    }
    if cloud.upload_format == crate::config::CloudUploadFormat::Opus
        && crate::cloud::opus::find_ffmpeg().is_none()
    {
        checks.push(Check::warn(
            "cloud.upload",
            "ffmpeg is not installed, so recordings are uploaded as WAV, about ten times larger than Opus",
            "Install ffmpeg, or set [voxtype-cloud] upload_format = \"wav\" to silence this",
        ));
    }
    checks
}

fn ctranslate2_model_check(
    id: &'static str,
    field: &str,
    whisper: &crate::config::WhisperConfig,
    model: &str,
    severity: Severity,
    check_options: bool,
) -> Check {
    let fail = |message: String, fix: String| match severity {
        Severity::Error => Check::error(id, message, fix),
        _ => Check::warn(id, message, fix),
    };
    if !cfg!(feature = "ctranslate2") {
        return fail(
            "CTranslate2 is not compiled into this binary".to_string(),
            "Build with --features ctranslate2, or set whisper.mode = \"local\"".to_string(),
        );
    }
    if let Err(message) = crate::model_selection::ctranslate2_model_path_for(field, model) {
        return fail(
            message,
            format!(
                "Provision CTranslate2 weights and set {field} to their absolute directory; GGML .bin models are incompatible"
            ),
        );
    }
    if check_options {
        if let Err(message) = crate::model_selection::validate_ctranslate2_options(whisper) {
            return fail(
                message,
                "Disable incompatible whisper.cpp options in [whisper], or set whisper.mode = \"local\""
                    .to_string(),
            );
        }
    }
    Check::ok(id, format!("CTranslate2 model directory: {model}"))
}

/// One model's presence, shared by the primary and secondary model checks.
fn model_presence_check(
    id: &'static str,
    engine: &str,
    model: &str,
    models_dir: &Path,
    severity: Severity,
) -> Check {
    let fail = |message: String, fix: String| match severity {
        Severity::Error => Check::error(id, message, fix),
        _ => Check::warn(id, message, fix),
    };

    // An explicit path (or a bare .bin file for Whisper) bypasses the catalog.
    let explicit = if model.contains('/') {
        Some(PathBuf::from(model))
    } else if engine == "whisper" && model.ends_with(".bin") {
        Some(models_dir.join(model))
    } else {
        None
    };
    if let Some(path) = explicit {
        return if path.exists() {
            if engine == "whisper" {
                if let Ok(mut f) = std::fs::File::open(&path) {
                    use std::io::Read;
                    let mut head = [0u8; 48];
                    let n = f.read(&mut head).unwrap_or(0);
                    if n >= 4 && &head[..4] == b"lmgg" && n < 48 {
                        return fail(
                            format!(
                                "{engine} model '{}' has a truncated ggml header ({n} of 48 bytes)",
                                path.display()
                            ),
                            "Re-download the model or run: voxtype setup model".to_string(),
                        );
                    }
                }
            }
            Check::ok(id, format!("{engine} model: {}", path.display()))
        } else {
            fail(
                format!("{engine} model not found: {}", path.display()),
                "Fix the model path in config.toml, or pick a model: voxtype setup model"
                    .to_string(),
            )
        };
    }

    let download = model_catalog::download_command(engine, model);
    match model_catalog::model_health_in(models_dir, engine, model) {
        ModelHealth::Present => Check::ok(id, format!("{engine} model '{model}' installed")),
        ModelHealth::Missing => fail(
            format!("{engine} model '{model}' is not downloaded"),
            format!("Run: {download}"),
        ),
        ModelHealth::Corrupt(problems) => fail(
            format!(
                "{engine} model '{model}' is incomplete or damaged ({})",
                problems.join("; ")
            ),
            format!("Re-download it: {download}"),
        ),
    }
}

/// The Whisper secondary model, when one is configured.
pub fn secondary_model_check(config: &Config, models_dir: &Path) -> Option<Check> {
    if config.engine != TranscriptionEngine::Whisper
        || config.whisper.effective_mode() == WhisperMode::Remote
    {
        return None;
    }
    let model = config.whisper.secondary_model.as_deref()?;
    if config.whisper.effective_mode() == WhisperMode::Ctranslate2 {
        return Some(ctranslate2_model_check(
            "transcription.secondary_model",
            "whisper.secondary_model",
            &config.whisper,
            model,
            Severity::Warn,
            false,
        ));
    }
    Some(model_presence_check(
        "transcription.secondary_model",
        "whisper",
        model,
        models_dir,
        Severity::Warn,
    ))
}

/// The Silero model, when VAD is on and resolves to the Whisper backend.
pub fn vad_check(config: &Config, models_dir: &Path) -> Option<Check> {
    if !config.vad.enabled {
        return None;
    }
    if crate::vad::preferred_backend(config) != VadBackend::Whisper {
        return Some(Check::ok(
            "vad.model",
            "VAD enabled (energy backend, no model needed)",
        ));
    }
    let path = crate::vad::whisper_vad_model_path(&config.vad, models_dir);
    Some(if path.exists() {
        Check::ok("vad.model", format!("VAD model: {}", path.display()))
    } else {
        Check::error(
            "vad.model",
            format!(
                "VAD is enabled but its model is missing: {}",
                path.display()
            ),
            "Run: voxtype setup vad   (or set [vad] backend = \"energy\")",
        )
    })
}

/// `[whisper] mode = "cli"` needs the whisper-cli binary, which no voxtype
/// package installs. `problem` is [`crate::transcribe::cli::cli_mode_problem`].
///
/// The id sits under `transcription.` so the daemon's startup summary leaves
/// it to the model-load notice, which says the same thing (Omarchy #18694).
pub fn whisper_cli_check(config: &Config, problem: Option<String>) -> Option<Check> {
    const ID: &str = "transcription.whisper_cli";
    if config.engine != TranscriptionEngine::Whisper
        || config.whisper.effective_mode() != WhisperMode::Cli
    {
        return None;
    }
    Some(match problem {
        None => Check::ok(ID, "Whisper cli mode: whisper-cli found"),
        Some(problem) => Check::error(ID, problem, crate::transcribe::cli::MISSING_CLI_FIX),
    })
}

/// LARD disfluency cleanup, when `text.lard_disfluency` is on.
///
/// The stage fails open: with no model, or a language that is not explicit
/// English, dictation carries on without it. Nothing else notifies about
/// that, so before this check a setting that was on and doing nothing showed
/// only as a warning in the journal (#696). `problem` is what
/// [`super::lard::problem`] found.
pub fn lard_check(config: &Config, problem: Option<&super::lard::Problem>) -> Option<Check> {
    const ID: &str = "text.lard_disfluency";
    if !config.text.lard_disfluency {
        return None;
    }
    Some(match problem {
        None => Check::ok(ID, "LARD disfluency cleanup: model installed and loadable"),
        Some(problem) => Check::error(ID, problem.message(), problem.fix()),
    })
}

/// Can the configured output mode deliver text?
pub fn output_check(status: &OutputChainStatus, config: &Config, distro: Option<Distro>) -> Check {
    output_check_for_compositor(status, config, distro, true)
}

/// Can the configured output mode deliver text, taking compositor virtual
/// keyboard support into account?
pub fn output_check_for_compositor(
    status: &OutputChainStatus,
    config: &Config,
    distro: Option<Distro>,
    compositor_supports_wtype: bool,
) -> Check {
    const ID: &str = "output.method";
    let primary = super::configured_primary_method(status, &config.output);

    let install_hint = match status.display_server {
        DisplayServer::Wayland if !compositor_supports_wtype => {
            "Enable the RemoteDesktop portal: set [output] driver_order = [\"portal\"] \
             (run: voxtype config set output.driver_order \"portal\")"
                .to_string()
        }
        DisplayServer::Wayland => format!(
            "Install wtype: {} (or eitype: cargo install eitype)",
            install_command(distro, &Package::same("wtype"))
        ),
        DisplayServer::MacOS => crate::output::macos_paste::accessibility_remediation(None),
        _ => format!(
            "Install dotool, or ydotool and start ydotoold: {}",
            install_command(distro, &Package::same("ydotool"))
        ),
    };

    match primary.as_deref() {
        None => {
            let mode = match config.output.mode {
                OutputMode::Type => "type",
                OutputMode::Clipboard => "clipboard",
                OutputMode::Paste => "paste",
                OutputMode::File => "file",
            };
            Check::error(
                ID,
                match status.display_server {
                    DisplayServer::Unknown => format!(
                        "No text output method available for mode '{mode}' \
                         (no Wayland or X11 session detected)"
                    ),
                    ds => {
                        format!("No text output method available for mode '{mode}' ({ds} session)")
                    }
                },
                install_hint,
            )
        }
        Some("clipboard") if config.output.mode == OutputMode::Type => Check::warn(
            ID,
            "Only clipboard output available: text is copied, not typed",
            install_hint,
        ),
        Some(method) => Check::ok(ID, format!("Output method: {method}")),
    }
}

/// Check macOS Accessibility permission for typing/paste output and global
/// hotkeys, surfacing clear remediation when ad-hoc signing or a CLI/Homebrew
/// symlink causes a TCC mismatch (#1315).
pub fn macos_accessibility_check(
    trusted: bool,
    exe_path: Option<&Path>,
    mode: OutputMode,
    hotkey_enabled: bool,
) -> Option<Check> {
    const ID: &str = "output.macos_accessibility";
    let needs_accessibility =
        hotkey_enabled || matches!(mode, OutputMode::Type | OutputMode::Paste);
    if !needs_accessibility {
        return None;
    }

    if trusted {
        return Some(Check::ok(ID, "macOS Accessibility permission granted"));
    }

    let message = match exe_path {
        Some(path) => format!(
            "macOS Accessibility permission is not granted for {} (typing, paste, and global hotkeys will fall back or fail)",
            path.display()
        ),
        None => "macOS Accessibility permission is not granted (typing, paste, and global hotkeys will fall back or fail)"
            .to_string(),
    };
    Some(Check::error(
        ID,
        message,
        crate::output::macos_paste::accessibility_remediation(exe_path),
    ))
}

/// The daemon types through tools that need the graphical session's env.
///
/// `wayland`/`x11` say whether WAYLAND_DISPLAY/DISPLAY are set in the
/// environment that matters: the daemon's own at startup, the systemd user
/// manager's for `voxtype doctor`.
pub fn display_env_check(wayland: bool, x11: bool, under_systemd: bool) -> Check {
    const ID: &str = "session.display_env";
    if wayland || x11 {
        let which = match (wayland, x11) {
            (true, true) => "WAYLAND_DISPLAY and DISPLAY",
            (true, false) => "WAYLAND_DISPLAY",
            _ => "DISPLAY",
        };
        let place = if under_systemd {
            "systemd user environment"
        } else {
            "environment"
        };
        return Check::ok(ID, format!("{which} set in the {place}"));
    }
    if under_systemd {
        Check::error(
            ID,
            "Neither WAYLAND_DISPLAY nor DISPLAY is set in the systemd user environment, \
             so typing and clipboard output fail",
            "Import them from your session: systemctl --user import-environment WAYLAND_DISPLAY DISPLAY \
             (Hyprland: exec-once = dbus-update-activation-environment --systemd WAYLAND_DISPLAY DISPLAY), \
             then: systemctl --user restart voxtype",
        )
    } else {
        Check::error(
            ID,
            "Neither WAYLAND_DISPLAY nor DISPLAY is set, so typing and clipboard output fail",
            "Start voxtype from inside your graphical session",
        )
    }
}

/// Parse `systemctl --user show-environment` into (WAYLAND_DISPLAY set,
/// DISPLAY set).
pub fn parse_show_environment(text: &str) -> (bool, bool) {
    let has = |key: &str| {
        text.lines().any(|l| {
            l.strip_prefix(key)
                .and_then(|rest| rest.strip_prefix('='))
                .is_some_and(|v| !v.trim().is_empty())
        })
    };
    (has("WAYLAND_DISPLAY"), has("DISPLAY"))
}

/// Warn when `[hotkey] key` is unsupported or unreliable on macOS (e.g.
/// `INSERT`, `SCROLLLOCK`, `PAUSE`, `F21`–`F24`) (#1317).
pub fn macos_hotkey_check(hotkey_enabled: bool, key: &str) -> Option<Check> {
    const ID: &str = "input.macos_hotkey";
    if !hotkey_enabled {
        return None;
    }
    match crate::config::macos_hotkey_issue(key) {
        Some(issue) => Some(Check::warn(
            ID,
            issue,
            crate::config::MACOS_HOTKEY_RECOMMENDATION,
        )),
        None => Some(Check::ok(ID, format!("Hotkey: {key}"))),
    }
}

/// Validate every configured built-in hotkey name (`key` + `additional_keys`).
///
/// Only runs when `[hotkey] enabled = true`; when disabled the daemon uses
/// compositor keybindings and ignores these key names.
pub fn hotkey_keys_check_with(
    hotkey: &crate::config::HotkeyConfig,
    is_valid: impl Fn(&str) -> bool,
) -> Option<Check> {
    const ID: &str = "input.hotkey_keys";
    if !hotkey.enabled {
        return None;
    }
    let keys = hotkey.all_keys();
    let invalid: Vec<String> = keys.iter().filter(|k| !is_valid(k)).cloned().collect();
    if invalid.is_empty() {
        let message = if keys.len() == 1 {
            format!("Hotkey: {}", keys[0])
        } else {
            format!("Hotkeys: {}", keys.join(", "))
        };
        Some(Check::ok(ID, message))
    } else {
        Some(Check::error(
            ID,
            format!("Unknown hotkey(s): {}", invalid.join(", ")),
            "Fix [hotkey] key / additional_keys in config.toml (run `evtest` on Linux to find key names)",
        ))
    }
}

/// Platform-aware wrapper around [`hotkey_keys_check_with`].
pub fn hotkey_keys_check(hotkey: &crate::config::HotkeyConfig) -> Option<Check> {
    #[cfg(target_os = "linux")]
    {
        hotkey_keys_check_with(hotkey, |k| {
            crate::hotkey::evdev_listener::parse_key_name(k).is_ok()
        })
    }
    #[cfg(target_os = "macos")]
    {
        hotkey_keys_check_with(hotkey, |k| crate::hotkey_macos::parse_key_name(k).is_some())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = hotkey;
        None
    }
}

/// evdev hotkey: the daemon needs to read at least one /dev/input/event*.
///
/// With the built-in hotkey off, the same access only powers the
/// modifier-release guard. Its absence is then informational: compositor
/// submaps do the guard's job, and the `input` group it would need lets every
/// program read every keystroke.
pub fn input_access_check(hotkey_enabled: bool, total: usize, readable: usize) -> Check {
    const ID: &str = "input.evdev";
    match (hotkey_enabled, readable > 0) {
        (true, true) => Check::ok(
            ID,
            format!("Hotkey: {readable} of {total} input devices readable"),
        ),
        (true, false) if total == 0 => Check::error(
            ID,
            "Built-in hotkey is enabled but no /dev/input/event* devices exist",
            "Use compositor keybindings instead: set [hotkey] enabled = false and bind `voxtype record toggle`",
        ),
        (true, false) => Check::error(
            ID,
            "Built-in hotkey is enabled but no input device is readable (not in the 'input' group?)",
            "Bind `voxtype record toggle` in your compositor and set [hotkey] enabled = false. \
             The 'input' group also works but exposes every keystroke to every program \
             (docs/USER_MANUAL.md, \"The input group trade-off\")",
        ),
        (false, true) => Check::ok(
            ID,
            "Input devices readable (modifier-release guard available)",
        ),
        // The normal state with compositor keybindings, and the safer one:
        // no group grant just for the guard. Submaps cover what it did.
        (false, false) => Check::ok(
            ID,
            "Input devices not readable, as expected with compositor keybindings; the \
             modifier-release guard is off. If held modifiers trigger shortcuts while text is \
             typed, `voxtype setup compositor <hyprland|sway|river>` adds submaps that prevent \
             it, with no input group needed",
        ),
    }
}

/// Desktop notifications are how the daemon reports problems.
pub fn notification_check(
    notify_send: bool,
    server: Option<bool>,
    distro: Option<Distro>,
) -> Check {
    const ID: &str = "notifications";
    if !notify_send {
        return Check::warn(
            ID,
            "notify-send not found: voxtype cannot show desktop notifications, including error alerts",
            format!("Install libnotify: {}", install_command(distro, &LIBNOTIFY)),
        );
    }
    match server {
        Some(false) => Check::warn(
            ID,
            "No notification server on the session bus: notifications will not appear",
            "Install and start one, e.g. mako, dunst or swaync",
        ),
        _ => Check::ok(ID, "Desktop notifications available"),
    }
}

/// Is org.freedesktop.Notifications owned or activatable, per
/// `busctl --user list --no-legend`?
pub fn parse_busctl_has_notifications(text: &str) -> bool {
    text.lines()
        .any(|l| l.split_whitespace().next() == Some("org.freedesktop.Notifications"))
}

/// OSD frontend, resolved the way the daemon resolves it
/// ([`crate::osd::frontend::resolve`]), and, for Quickshell, `qs`.
///
/// Warnings only: the OSD is on by default, dictation works without it, and
/// a user who never asked for it should not get an error notification.
pub fn osd_check(config: &Config, probe: &dyn crate::osd::frontend::OsdProbe) -> Option<Check> {
    use crate::osd::config::OsdFrontend;
    use crate::osd::frontend;
    const ID: &str = "osd.frontend";
    const INSTALL: &str =
        "Install a voxtype package that ships the OSD, or set [osd] enabled = false";
    if !config.osd.enabled {
        return None;
    }
    // The daemon always spawns the `voxtype-osd` launcher.
    if probe
        .find_voxtype_binary(OsdFrontend::Auto.binary_name())
        .is_none()
    {
        return Some(Check::warn(
            ID,
            "OSD is enabled but voxtype-osd is not installed",
            INSTALL,
        ));
    }
    let configured = frontend::effective_configured(config.osd.frontend);
    let resolution = frontend::resolve(configured, probe);
    let Some(active) = resolution.active else {
        return Some(Check::warn(
            ID,
            format!(
                "OSD is enabled but no frontend can run ({})",
                resolution.reason
            ),
            INSTALL,
        ));
    };
    // `auto` only picks Quickshell when `qs` is there; an explicit choice
    // does not check.
    if active == OsdFrontend::Quickshell
        && !frontend::QUICKSHELL_PROGRAMS
            .iter()
            .any(|p| probe.on_path(p))
    {
        return Some(Check::warn(
            ID,
            "OSD uses the Quickshell frontend but `qs` (Quickshell) is not installed",
            "Install quickshell, or set [osd] frontend = \"auto\"",
        ));
    }
    Some(if configured == OsdFrontend::Auto || active == configured {
        Check::ok(
            ID,
            format!("OSD frontend: {} ({})", active.as_str(), resolution.reason),
        )
    } else {
        Check::warn(
            ID,
            format!(
                "OSD frontend {} not installed, falling back to {}",
                configured.binary_name(),
                active.binary_name()
            ),
            format!(
                "Install {}, or set [osd] frontend = \"auto\"",
                configured.binary_name()
            ),
        )
    })
}

/// Meeting mode captures the loopback with `parec` and finds it with `pactl`.
pub fn meeting_check(
    config: &Config,
    has_tool: impl Fn(&str) -> bool,
    distro: Option<Distro>,
) -> Option<Check> {
    const ID: &str = "meeting.loopback";
    if !config.meeting.enabled {
        return None;
    }
    let loopback = config.meeting.audio.loopback_device.as_str();
    if loopback == "disabled" {
        return Some(Check::ok(
            ID,
            "Meeting mode: loopback disabled (microphone only)",
        ));
    }
    let mut needed = vec!["parec"];
    if loopback == "auto" {
        needed.push("pactl");
    }
    let missing: Vec<&str> = needed.into_iter().filter(|t| !has_tool(t)).collect();
    Some(if missing.is_empty() {
        Check::ok(ID, "Meeting mode: loopback capture tools available")
    } else {
        Check::warn(
            ID,
            format!(
                "Meeting mode: {} not found, so remote participants will not be recorded",
                missing.join(" and ")
            ),
            format!(
                "Install the PulseAudio utilities ({}), \
                 or set [meeting.audio] loopback_device = \"disabled\"",
                install_command(distro, &PULSE_UTILS)
            ),
        )
    })
}

/// What `voxtype doctor` saw of Omarchy's local text models.
#[derive(Debug, Clone, Default)]
pub struct OmarchyObservation {
    /// `omarchy-models` (or `omarchy`) was found.
    pub detected: bool,
    /// The settings that choose Omarchy's model, e.g. `[meeting.summary] backend`.
    pub used_by: Vec<&'static str>,
    /// The running model (`recipe at endpoint`), or why there is none.
    pub model: Option<Result<String, String>>,
    /// The key file, or why it cannot be opened.
    pub key: Option<Result<PathBuf, String>>,
    /// Whether the model's endpoint answered `/v1/models` with the key.
    pub endpoint: Option<Result<(), String>>,
}

/// Omarchy's local model: found, running, key readable, endpoint answering.
/// Shown on an Omarchy install, or when config chooses Omarchy anywhere.
pub fn omarchy_checks(obs: &OmarchyObservation) -> Vec<Check> {
    let used = !obs.used_by.is_empty();
    if !obs.detected && !used {
        return Vec::new();
    }
    let used_by = obs.used_by.join(" and ");
    let mut checks = Vec::new();
    if !obs.detected {
        checks.push(Check::error(
            "omarchy.detected",
            format!("Omarchy's model command was not found, but {used_by} = \"omarchy\""),
            "Choose another backend there, e.g. `voxtype config set meeting.summary.backend disabled`",
        ));
        return checks;
    }
    checks.push(Check::ok(
        "omarchy.detected",
        if used {
            format!("Omarchy detected; {used_by} uses its local model")
        } else {
            "Omarchy detected; voxtype is not set to use its local model".to_string()
        },
    ));
    match &obs.model {
        Some(Ok(model)) => checks.push(Check::ok(
            "omarchy.model",
            format!("Omarchy text model running: {model}"),
        )),
        Some(Err(why)) if used => checks.push(Check::warn(
            "omarchy.model",
            why.clone(),
            "Start a text model with `omarchy models start <recipe>` or from the local models \
             panel. Until then voxtype falls back as if Omarchy were not chosen.",
        )),
        Some(Err(_)) | None => checks.push(Check::ok(
            "omarchy.model",
            "No Omarchy text model is running",
        )),
    }
    match &obs.key {
        Some(Ok(path)) => checks.push(Check::ok(
            "omarchy.key",
            format!("Omarchy API key file is readable ({})", path.display()),
        )),
        Some(Err(why)) if used => checks.push(Check::warn(
            "omarchy.key",
            why.clone(),
            "Omarchy writes the key when a model is first set up (`omarchy models use best text`)",
        )),
        _ => {}
    }
    match &obs.endpoint {
        Some(Ok(())) => checks.push(Check::ok(
            "omarchy.endpoint",
            "Omarchy model endpoint answers with the key",
        )),
        Some(Err(why)) => checks.push(Check::warn(
            "omarchy.endpoint",
            why.clone(),
            "Restart the model from Omarchy's local models panel, or see `omarchy models status`",
        )),
        None => {}
    }
    checks
}

/// Look at Omarchy's local model the way voxtype uses it. Runs
/// `omarchy-models status --json` and one `/v1/models` request; never
/// starts a model or runs one.
fn observe_omarchy(config: &Config) -> OmarchyObservation {
    use crate::llm::{omarchy, Provider};
    let mut used_by = Vec::new();
    let summary = config.meeting.summary.llm();
    if summary
        .as_ref()
        .is_some_and(|c| c.provider == Provider::Omarchy)
    {
        used_by.push("[meeting.summary] backend");
    }
    let cleanup = config.output.active_post_process().and_then(|p| p.llm());
    if cleanup
        .as_ref()
        .is_some_and(|c| c.provider == Provider::Omarchy)
    {
        used_by.push("[output.post_process] backend");
    }
    let env = omarchy::OmarchyEnv::from_process();
    let detected = env.models_command.is_some() || omarchy::is_omarchy_install();
    if !detected {
        return OmarchyObservation {
            detected,
            used_by,
            ..Default::default()
        };
    }
    let wanted = summary
        .into_iter()
        .chain(cleanup)
        .find(|c| c.provider == Provider::Omarchy)
        .and_then(|c| c.model);
    let key = Some(omarchy::key_readable(&env).map_err(|e| e.to_string()));
    let found = omarchy::discover(&env, wanted.as_deref());
    let endpoint = found.as_ref().ok().map(|e| {
        crate::llm::list_models(e, std::time::Duration::from_secs(3))
            .map_err(|err| err.to_string())
            .and_then(|ids| {
                if ids.contains(&e.model) {
                    Ok(())
                } else {
                    Err(format!(
                        "{} answers but does not list {}",
                        e.label(),
                        e.model
                    ))
                }
            })
    });
    OmarchyObservation {
        detected,
        used_by,
        model: Some(
            found
                .map(|e| format!("{} at {}", e.model, e.base_url))
                .map_err(|e| e.to_string()),
        ),
        key,
        endpoint,
    }
}

/// The configured capture device, matched the way the daemon matches it
/// (exact, case-insensitive, then substring). `devices` is `None` when the
/// probe failed.
pub fn audio_device_check(configured: &str, devices: Option<&[String]>) -> Check {
    const ID: &str = "audio.device";
    let Some(devices) = devices else {
        return Check::warn(
            ID,
            "Could not list audio input devices (probe failed or timed out)",
            "Check that PipeWire or PulseAudio is running: systemctl --user status pipewire",
        );
    };
    let real: Vec<&String> = devices.iter().filter(|d| *d != "default").collect();
    if real.is_empty() {
        return Check::error(
            ID,
            "No audio input devices found",
            "Connect a microphone and check that PipeWire or PulseAudio is running",
        );
    }
    if configured == "default" {
        return Check::ok(
            ID,
            format!("Audio input: default ({} devices available)", real.len()),
        );
    }
    let lower = configured.to_lowercase();
    let found = real.iter().any(|d| {
        *d == configured || d.to_lowercase() == lower || d.to_lowercase().contains(&lower)
    });
    if found {
        Check::ok(ID, format!("Audio input: {configured}"))
    } else {
        Check::error(
            ID,
            format!("Configured audio device '{configured}' not found"),
            "Pick an available device: voxtype info devices, then voxtype config set audio.device <NAME> \
             (or \"default\")",
        )
    }
}

/// The advice `voxtype setup gpu` prints for an unloadable provider, on one
/// line, so doctor and setup say the same thing.
fn provider_fix(variant: &str, missing: &[String]) -> String {
    let lines = super::gpu::provider_fix_lines(variant, missing);
    if lines.is_empty() {
        return "Install the GPU runtime this variant needs".to_string();
    }
    lines
        .iter()
        .map(|line| line.trim())
        .collect::<Vec<_>>()
        .join(" ")
}

/// GPU runtime libraries for the variant `/usr/bin/voxtype` dispatches to.
///
/// `provider_missing` is [`super::gpu::unresolved_provider_deps`] for ONNX
/// GPU variants; `vulkan_ok` is [`super::gpu::check_vulkan_runtime`].
pub fn gpu_check(
    variant: Option<&str>,
    engine: TranscriptionEngine,
    provider_missing: Option<Vec<String>>,
    vulkan_ok: bool,
    distro: Option<Distro>,
) -> Option<Check> {
    const ID: &str = "gpu.runtime";
    let variant = variant?;
    if variant == "voxtype-vulkan" {
        if engine != TranscriptionEngine::Whisper {
            return None;
        }
        return Some(if vulkan_ok {
            Check::ok(ID, "Vulkan runtime available")
        } else {
            Check::error(
                ID,
                "GPU (Vulkan) backend selected but libvulkan.so.1 cannot be loaded",
                format!(
                    "Install the Vulkan loader and your GPU's driver ({}), \
                     or switch to CPU: sudo voxtype setup gpu --disable",
                    install_command(distro, &VULKAN_LOADER)
                ),
            )
        });
    }
    let missing = provider_missing?;
    Some(if missing.is_empty() {
        Check::ok(
            ID,
            format!("{variant}: GPU execution provider libraries resolve"),
        )
    } else {
        Check::error(
            ID,
            format!(
                "{variant}: GPU execution provider cannot load (missing {}), so ONNX Runtime falls back to CPU",
                missing.join(", ")
            ),
            provider_fix(variant, &missing),
        )
    })
}

/// Coding agents that have no voxtype-setup skill, or an outdated one
/// ([`super::skill::needs_attention`]). A hint, never an error; `None` when
/// every detected agent is up to date.
pub fn skill_check(stale: &[(super::skill::Target, super::skill::State)]) -> Option<Check> {
    use super::skill::State;
    if stale.is_empty() {
        return None;
    }
    let message = stale
        .iter()
        .map(|(target, state)| {
            let what = match state {
                State::Outdated => "has an outdated voxtype-setup skill",
                _ => "found, voxtype-setup skill not installed",
            };
            format!("{}: {what}", target.label())
        })
        .collect::<Vec<_>>()
        .join("; ");
    Some(Check::warn(
        "agents.skill",
        message,
        "Install or update it with: voxtype setup skill",
    ))
}

/// State of the `voxtype.service` user unit, from
/// `systemctl --user show voxtype.service -p LoadState -p ActiveState -p UnitFileState`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UnitState {
    pub load: String,
    pub active: String,
    pub unit_file: String,
}

impl UnitState {
    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let v = v.trim().to_string();
                match k.trim() {
                    "LoadState" => s.load = v,
                    "ActiveState" => s.active = v,
                    "UnitFileState" => s.unit_file = v,
                    _ => {}
                }
            }
        }
        s
    }

    pub fn loaded(&self) -> bool {
        self.load == "loaded"
    }
}

pub fn systemd_unit_check(unit: &UnitState, daemon_running: bool) -> Check {
    const ID: &str = "service.systemd";
    if !unit.loaded() {
        return if daemon_running {
            Check::ok(ID, "Daemon running (not managed by systemd)")
        } else {
            Check::warn(
                ID,
                "Daemon is not running and no systemd user service is installed",
                "Run: voxtype setup systemd   (or start `voxtype` from your compositor's autostart)",
            )
        };
    }
    match unit.active.as_str() {
        "failed" => Check::error(
            ID,
            "voxtype.service has failed",
            "See why: journalctl --user -u voxtype -n 50, then: systemctl --user restart voxtype",
        ),
        "active" | "activating" | "reloading" if unit.unit_file == "disabled" => Check::warn(
            ID,
            "voxtype.service is running but will not start at login",
            "Run: systemctl --user enable voxtype",
        ),
        "active" | "activating" | "reloading" => Check::ok(ID, "voxtype.service is active"),
        _ if daemon_running => Check::ok(
            ID,
            "Daemon running outside voxtype.service (the unit is installed but inactive)",
        ),
        _ => Check::warn(
            ID,
            "voxtype.service is installed but not running",
            "Run: systemctl --user enable --now voxtype",
        ),
    }
}

/// On SELinux-enforcing hosts (e.g., Fedora Silverblue/Atomic), `systemd --user`
/// blocks executing AppImages outside `~/.local/bin` with `203/EXEC`.
pub fn selinux_appimage_check(
    exec_path: Option<&Path>,
    is_appimage: bool,
    home: Option<&Path>,
    xdg_bin_home: Option<&Path>,
    selinux_enforcing: bool,
) -> Option<Check> {
    const ID: &str = "service.selinux";
    if !selinux_enforcing || !is_appimage {
        return None;
    }
    let path = exec_path?;
    if !super::systemd::appimage_outside_local_bin(path, is_appimage, home, xdg_bin_home) {
        return None;
    }
    Some(Check::warn(
        ID,
        format!(
            "SELinux is enforcing and AppImage '{}' is outside ~/.local/bin \
             (systemd --user fails with 203/EXEC)",
            path.display()
        ),
        format!(
            "mkdir -p ~/.local/bin && mv {} ~/.local/bin/voxtype.AppImage && \
             restorecon -v ~/.local/bin/voxtype.AppImage && voxtype setup systemd",
            path.display()
        ),
    ))
}

/// The local API (`[api]`): off, listening, or enabled but not answering,
/// and whether it requires a key. Never shows the key.
///
/// `answered` is what `GET /healthz` returned: whether the running daemon
/// requires a key, or why it did not answer. `None` when not probed. `key`
/// is what resolving the key from this shell found; the daemon's own
/// environment can differ, so its answer wins once it is running.
pub fn api_check(
    api: &crate::config::ApiConfig,
    daemon_running: bool,
    answered: Option<Result<bool, String>>,
    key: &Result<Option<crate::stt_api::KeySource>, String>,
) -> Check {
    const ID: &str = "api.server";
    const SET_KEY: &str = "Set a key: put one in ~/.config/voxtype/keys/local-api (chmod 600) \
                           and restart the daemon, or set [api] host = \"127.0.0.1\"";
    if !api.enabled {
        return Check::ok(ID, "Local API is off ([api] enabled = false)");
    }
    if api.host_ip().is_none() {
        return Check::error(
            ID,
            format!("[api] host = {:?} is not an IP address", api.host),
            "Set [api] host = \"127.0.0.1\" (or ::1, or an interface address) and restart the daemon",
        );
    }
    let url = format!("{}/v1", api.base_url());
    let exposed = !api.is_loopback();
    let auth_note = |auth: bool| {
        if auth {
            "bearer key required"
        } else {
            "no key required"
        }
    };
    // When the daemon is already running and answering /healthz, its live
    // auth state wins over a shell-only key lookup error (e.g. when the daemon
    // uses a systemd credential or env var that this shell does not have).
    if daemon_running {
        match answered {
            Some(Ok(false)) if exposed => {
                return Check::warn(
                    ID,
                    format!(
                        "Local API listening on {} with NO KEY and reachable from the network: anyone \
                         who can reach this address can use your model",
                        url
                    ),
                    SET_KEY,
                );
            }
            Some(Ok(auth)) => {
                return Check::ok(
                    ID,
                    format!("Local API listening on {} ({})", url, auth_note(auth)),
                );
            }
            _ => {}
        }
    }
    let key_source = match key {
        Ok(source) => source,
        Err(e) => {
            return Check::error(
                ID,
                format!("{}; the local API does not start", e),
                "Fix the key file, or remove [api] api_key_file to run without a key",
            )
        }
    };
    match answered {
        _ if !daemon_running => {
            let auth = key_source.is_some();
            let message = format!(
                "Local API enabled; it listens on {} once the daemon starts ({}{})",
                url,
                auth_note(auth),
                key_source
                    .as_ref()
                    .map(|source| format!(", from {}", source))
                    .unwrap_or_default()
            );
            if exposed && !auth {
                Check::warn(
                    ID,
                    format!("{message}. It will be open to the network"),
                    SET_KEY,
                )
            } else {
                Check::ok(ID, message)
            }
        }
        Some(Err(e)) => Check::error(
            ID,
            format!("Local API is enabled but nothing answers at {}: {}", url, e),
            "See why: journalctl --user -u voxtype | grep 'Local API'. If another program \
             holds the port, set [api] port and restart the daemon",
        ),
        None => Check::warn(
            ID,
            format!("Local API enabled at {} but was not checked", url),
            "Run voxtype doctor again while the daemon is running",
        ),
        Some(Ok(_)) => unreachable!("handled above when daemon_running is true"),
    }
}

/// A key file other users can read.
pub fn api_key_permissions_check(path: &Path, loose_mode: Option<u32>) -> Option<Check> {
    let mode = loose_mode?;
    Some(Check::warn(
        "api.key_file",
        format!(
            "Local API key file {} is readable by other users (mode {:o})",
            path.display(),
            mode
        ),
        format!("Run: chmod 600 {}", path.display()),
    ))
}

/// `GET /healthz` on the configured API address, answered with
/// `{"status":"ok"}` within two seconds. Returns whether the daemon
/// requires a key.
fn probe_api(api: &crate::config::ApiConfig) -> Result<bool, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(2))
        .build();
    let response = agent
        .get(&format!("{}/healthz", api.base_url()))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("HTTP {}", code),
            ureq::Error::Transport(t) => t.to_string(),
        })?;
    let body: serde_json::Value = response
        .into_json()
        .map_err(|_| "the answer was not voxtype's".to_string())?;
    if body["status"] == "ok" {
        Ok(body["auth"].as_bool().unwrap_or(false))
    } else {
        Err("the answer was not voxtype's".into())
    }
}

/// Check for leftover 1.x multi-binary/shim/systemd artifacts.
pub fn legacy_artifacts_check(report: &super::legacy_cleanup::LegacyReport) -> Check {
    const ID: &str = "binary.legacy_artifacts";
    if report.is_empty() {
        return Check::ok(ID, "No leftover 1.x binaries, shims, or service overrides");
    }
    let count = report.artifacts.len();
    let user_fixable = report.user_fixable_count();
    let mut fixes = Vec::new();
    if user_fixable > 0 {
        fixes.push("Run: voxtype setup migrate --cleanup-binaries".to_string());
    }
    fixes.extend(report.manual_remediations());
    let fix = if fixes.is_empty() {
        "Run: voxtype setup migrate --cleanup-binaries".to_string()
    } else {
        fixes.join("; ")
    };
    let summary = format!(
        "Found {count} leftover 1.x binary/shim/systemd artifact(s) ({})",
        report
            .artifacts
            .iter()
            .take(3)
            .map(|a| a.path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    if report.has_active_unit_or_shim() {
        Check::error(ID, summary, fix)
    } else {
        Check::warn(ID, summary, fix)
    }
}

/// Check KDE Plasma Wayland `kwin-type` readiness when running on KDE Wayland.
pub fn kwin_type_check(
    config: &Config,
    is_kde_wayland: bool,
    kwin_type_installed: bool,
) -> Option<Check> {
    const ID: &str = "output.kwin_type";
    if !is_kde_wayland || config.output.mode == OutputMode::File {
        return None;
    }
    let configured = config
        .output
        .driver_order
        .as_ref()
        .is_some_and(|list| list.contains(&crate::config::OutputDriver::KwinType));
    Some(match (configured, kwin_type_installed) {
        (true, true) => Check::ok(
            ID,
            "KDE Wayland: kwin-type is configured and installed for typing",
        ),
        (true, false) => Check::error(
            ID,
            "KDE Wayland: driver_order configures kwin-type, but `kwin-type` was not found on PATH",
            "Install kwin-type (KWin >= 6.8), or choose another driver: voxtype config set output.driver_order \"eitype, wtype, clipboard\"",
        ),
        (false, true) => Check::ok(
            ID,
            "KDE Wayland: `kwin-type` is installed (opt in via `voxtype config set output.driver_order \"kwin-type, eitype, clipboard\"`)",
        ),
        (false, false) => Check::warn(
            ID,
            "KDE Wayland detected without `kwin-type` installed",
            "Install `kwin-type` (KWin >= 6.8) or ensure `eitype` / `ydotool` is available for typing on KDE Wayland",
        ),
    })
}

/// Check `wl-ime-type` readiness when configured or installed on Wayland.
pub fn wl_ime_type_check(
    config: &Config,
    is_wayland: bool,
    wl_ime_type_installed: bool,
) -> Option<Check> {
    const ID: &str = "output.wl_ime_type";
    if config.output.mode == OutputMode::File {
        return None;
    }
    let configured = config
        .output
        .driver_order
        .as_ref()
        .is_some_and(|list| list.contains(&crate::config::OutputDriver::WlImeType));
    match (configured, is_wayland, wl_ime_type_installed) {
        (true, false, _) => Some(Check::error(
            ID,
            "driver_order configures wl-ime-type, which requires a Wayland session",
            "Use wl-ime-type on Wayland, or choose another driver: voxtype config set output.driver_order \"dotool, ydotool, xclip\"",
        )),
        (true, true, true) => Some(Check::ok(
            ID,
            "Wayland: wl-ime-type is configured and installed (input-method-v2)",
        )),
        (true, true, false) => Some(Check::error(
            ID,
            "driver_order configures wl-ime-type, but `wl-ime-type` was not found on PATH",
            "Install wl-ime-type (https://gitlab.freedesktop.org/emersion/wl-ime-type; Arch AUR: wl-ime-type-git), or choose another driver: voxtype config set output.driver_order \"wtype, clipboard\"",
        )),
        (false, true, true) => Some(Check::ok(
            ID,
            "Wayland: `wl-ime-type` is installed (opt in via `voxtype config set output.driver_order \"wl-ime-type, clipboard\"`)",
        )),
        (false, _, _) => None,
    }
}

/// Check configured engines, profiles, and `models_dir` for retired 1.x ONNX
/// models, deprecated Whisper quantizations, and utility ONNX artifacts.
pub fn model_upgrade_checks(config: &Config, models_dir: &Path) -> Vec<Check> {
    let state = crate::model_upgrade::UpgradeState::load(&crate::model_upgrade::state_path());
    let status = crate::model_upgrade::status_for_config_in(
        config,
        models_dir,
        &state,
        crate::model_upgrade::system_pin_command,
    );
    let mut checks = Vec::new();
    if let Some(notice) = &status.removal_notice {
        let fix = if let Some(first) = status.offers.first() {
            format!(
                "Migrate to {} / {}: voxtype setup migrate --accept {}",
                first.engine, first.model, first.id
            )
        } else {
            "Run: voxtype setup migrate".to_string()
        };
        checks.push(Check::error(
            "transcription.legacy_model",
            notice.message.clone(),
            fix,
        ));
    }
    for prof in &status.profile_offers {
        let target_hint = prof
            .offers
            .first()
            .map(|o| {
                format!(
                    "Migrate [profiles.{}] to {} / {}: voxtype setup migrate --profile {} --accept {}",
                    prof.profile, o.engine, o.model, prof.profile, o.id
                )
            })
            .unwrap_or_else(|| "Run: voxtype setup migrate".to_string());
        checks.push(Check::error(
            "transcription.legacy_profile",
            format!(
                "Profile [profiles.{}] uses 1.x {} model '{}' ({}), which is not supported in 2.0",
                prof.profile, prof.current.engine, prof.current.model, prof.current.format
            ),
            target_hint,
        ));
    }
    if !status.models_dir_artifacts.is_empty() {
        let sample: Vec<&str> = status
            .models_dir_artifacts
            .iter()
            .take(4)
            .map(|a| a.name.as_str())
            .collect();
        checks.push(Check::warn(
            "transcription.legacy_disk_models",
            format!(
                "Found {} unused 1.x model artifact(s) in {}: {} (never auto-deleted)",
                status.models_dir_artifacts.len(),
                models_dir.display(),
                sample.join(", ")
            ),
            "Once migrated to a 2.0 model, clean up explicitly with: voxtype setup migrate --cleanup",
        ));
    }
    checks
}

/// Turn a configured engine the running binary can't serve into a check.
pub fn variant_check(mismatch: Option<&super::variant_check::VariantMismatch>) -> Check {
    const ID: &str = "binary.variant";
    match mismatch {
        None => Check::ok(ID, "Installed binary supports the configured engine"),
        Some(m) => {
            use super::variant_check::Remediation;
            // A source build is judged by its own features, whatever the
            // package symlink points at.
            let binary = match (&m.remediation, m.active_variant_name.as_deref()) {
                (Remediation::Rebuild { .. } | Remediation::NixPackage { .. }, _) | (_, None) => {
                    "this voxtype build"
                }
                (_, Some(name)) => name,
            };
            Check::error(
                ID,
                format!(
                    "Engine '{}' is configured but {binary} cannot run it",
                    m.configured_engine
                ),
                m.explanation(),
            )
        }
    }
}

/// Surface open Configuration Advisor optimization recommendations without
/// duplicating advisor rule logic.
pub fn advisor_check(report: &crate::advisor::AdvisorReport) -> Check {
    const ID: &str = "advisor.recommendations";
    let open: Vec<&crate::advisor::Suggestion> = report
        .suggestions
        .iter()
        .filter(|s| s.status == crate::advisor::SuggestionStatus::Open)
        .collect();
    if open.is_empty() {
        return Check::ok(ID, "No open optimization suggestions");
    }
    let preview: Vec<&str> = open.iter().take(3).map(|s| s.title.as_str()).collect();
    let more = if open.len() > 3 {
        format!(" (+{} more)", open.len() - 3)
    } else {
        String::new()
    };
    let noun = if open.len() == 1 {
        "optimization tip"
    } else {
        "optimization tips"
    };
    Check::warn(
        ID,
        format!(
            "{} {} available: {}{}",
            open.len(),
            noun,
            preview.join("; "),
            more
        ),
        "Review and apply with `voxtype advise` or Settings → Health",
    )
}

/// Turn a GGUF `gguf_backend` the running build's worker lacks into a check.
/// `vulkan_build` says how to get onto the Vulkan build, asked only when
/// there is a mismatch.
pub fn gguf_backend_check(
    mismatch: Option<&super::variant_check::GgufBackendMismatch>,
    section: &str,
    vulkan_build: impl FnOnce() -> super::install_hint::Hint,
) -> Check {
    const ID: &str = "binary.gguf_backend";
    match mismatch {
        None => Check::ok(
            ID,
            format!("GGUF worker supports the configured {section}.gguf_backend"),
        ),
        Some(m) => Check::error(ID, m.summary(), m.fix_with(&vulkan_build())),
    }
}

// ---------------------------------------------------------------------------
// Gathering
// ---------------------------------------------------------------------------

fn on_path(tool: &str) -> bool {
    which::which(tool).is_ok()
}

/// (total, readable) `/dev/input/event*` nodes.
fn input_device_access() -> (usize, usize) {
    let Ok(entries) = std::fs::read_dir("/dev/input") else {
        return (0, 0);
    };
    let events: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"))
        })
        .collect();
    let readable = events
        .iter()
        .filter(|p| std::fs::File::open(p).is_ok())
        .count();
    (events.len(), readable)
}

fn command_stdout(cmd: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(cmd)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn env_set(key: &str) -> bool {
    std::env::var_os(key).is_some_and(|v| !v.is_empty())
}

/// Whether the user explicitly requested the Qualcomm Hexagon NPU in config.
fn hexagon_requested(config: &Config) -> bool {
    if let Some(dev) = config.inference.device.as_deref() {
        let lower = dev.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "hexagon" | "npu") {
            return true;
        }
    }
    config.active_gguf().is_some_and(|g| {
        matches!(
            g.backend.trim().to_ascii_lowercase().as_str(),
            "hexagon" | "htp" | "npu"
        )
    })
}

/// Check Qualcomm Hexagon cDSP NPU readiness when Hexagon hardware is detected
/// or explicitly requested in `[inference] device` / `gguf_backend`.
pub fn hexagon_npu_check(config: &Config, hex: &super::npu::HexagonNpuStatus) -> Option<Check> {
    const ID: &str = "npu.hexagon";
    let requested = hexagon_requested(config);
    if !hex.detected && !requested {
        return None;
    }
    if !hex.detected {
        return Some(Check::error(
            ID,
            "Qualcomm Hexagon NPU is requested in config, but no Hexagon cDSP was detected on this host",
            "Set [inference] device = \"auto\" (or gguf_backend = \"auto\") to use CPU SIMD or Vulkan",
        ));
    }
    let issues = hex.issues();
    if let Some((reason, fix)) = issues.first() {
        let msg = format!("{}: {reason}", hex.label());
        let hint = fix
            .clone()
            .unwrap_or_else(|| "Run `voxtype setup npu --status` for details".to_string());
        return Some(if requested {
            Check::error(ID, msg, hint)
        } else {
            Check::warn(ID, msg, hint)
        });
    }
    let arch = hex.dsp_arch.unwrap_or(73);
    let skel = match &hex.skel_path {
        Some(p) => p.display().to_string(),
        None => format!("embedded v{arch}"),
    };
    let mode = if hex.proven_usable {
        "active"
    } else if requested {
        "configured"
    } else {
        "opt-in via [inference] device = \"hexagon\""
    };
    Some(Check::ok(
        ID,
        format!("{} ready (HVX v{arch} skel: {skel}; {mode})", hex.label()),
    ))
}

/// Run the checks for `scope`. `config_path` is the `--config` file, if one
/// was given, so the config-file check looks at the file actually in use.
pub async fn run(config: &Config, config_path: Option<&Path>, scope: Scope) -> Report {
    let distro = Distro::current();
    let mut checks = Vec::new();
    let models_dir = Config::models_dir();
    let linux = cfg!(target_os = "linux");

    if scope == Scope::Full {
        checks.push(cpu_check(
            crate::cpu::check_cpu_compatibility(),
            crate::cpu::is_running_in_vm(),
        ));
        if let Some(dir) = Config::config_dir() {
            let exists = dir.exists();
            checks.push(path_check("config.dir", "Config directory", &dir, exists));
        }
        let exists = models_dir.exists();
        checks.push(path_check(
            "config.models_dir",
            "Models directory",
            &models_dir,
            exists,
        ));
        if let Some(path) = config_path
            .map(Path::to_path_buf)
            .or_else(Config::default_path)
        {
            let exists = path.exists();
            checks.push(path_check("config.file", "Config file", &path, exists));
        }
        let legacy_report =
            super::legacy_cleanup::inspect(&super::legacy_cleanup::SystemPaths::live());
        checks.push(legacy_artifacts_check(&legacy_report));

        if linux {
            let needs_vulkan_hint = matches!(
                config.engine,
                TranscriptionEngine::Whisper
                    | TranscriptionEngine::Parakeet
                    | TranscriptionEngine::Cohere
                    | TranscriptionEngine::Gguf
            );
            if needs_vulkan_hint {
                let vulkan_ok = super::gpu::check_vulkan_runtime();
                checks.push(if vulkan_ok {
                    Check::ok("gpu.runtime", "Vulkan runtime available")
                } else {
                    Check::warn(
                        "gpu.runtime",
                        "Vulkan runtime (libvulkan.so.1) not detected; GPU acceleration falls back to CPU",
                        format!(
                            "Install the Vulkan loader and your GPU driver ({}) for GPU acceleration",
                            install_command(distro, &VULKAN_LOADER)
                        ),
                    )
                });
            }
            let accel_report = super::accel::report(config);
            let hex = super::npu::probe_hexagon_npu().with_active_accel(&accel_report);
            checks.extend(hexagon_npu_check(config, &hex));
        }
    }

    let legacy_report = super::legacy_cleanup::inspect(&super::legacy_cleanup::SystemPaths::live());
    if scope == Scope::Startup && !legacy_report.is_empty() {
        checks.push(legacy_artifacts_check(&legacy_report));
    }

    checks.push(engine_model_check(
        config,
        &models_dir,
        env_set("SONIOX_API_KEY"),
    ));
    checks.extend(model_upgrade_checks(config, &models_dir));
    checks.extend(cloud_key_file_check(config));
    checks.extend(secondary_model_check(config, &models_dir));
    checks.extend(voxtype_cloud_checks(config));
    checks.extend(vad_check(config, &models_dir));
    checks.extend(lard_check(config, super::lard::problem(config).as_ref()));
    checks.extend(whisper_cli_check(
        config,
        crate::transcribe::cli::cli_mode_problem(&config.whisper),
    ));

    if scope == Scope::Full {
        // Probed in a child process that is killed if the sound server hangs.
        let devices =
            tokio::task::spawn_blocking(|| crate::audio::devices::enumerate_input_devices().ok())
                .await
                .ok()
                .flatten();
        checks.push(audio_device_check(&config.audio.device, devices.as_deref()));
    }

    // `None` when systemctl is unavailable (non-systemd systems, macOS).
    let unit = (scope == Scope::Full && linux)
        .then(|| {
            command_stdout(
                "systemctl",
                &[
                    "--user",
                    "show",
                    "voxtype.service",
                    "-p",
                    "LoadState",
                    "-p",
                    "ActiveState",
                    "-p",
                    "UnitFileState",
                ],
            )
        })
        .flatten()
        .map(|s| UnitState::parse(&s));

    if linux && config.output.mode != OutputMode::File {
        match scope {
            Scope::Startup => checks.push(display_env_check(
                env_set("WAYLAND_DISPLAY"),
                env_set("DISPLAY"),
                env_set("INVOCATION_ID"),
            )),
            // The terminal's env says nothing about the service's; ask the
            // user manager when voxtype runs under it.
            Scope::Full if unit.as_ref().is_some_and(UnitState::loaded) => {
                if let Some(env) = command_stdout("systemctl", &["--user", "show-environment"]) {
                    let (wayland, x11) = parse_show_environment(&env);
                    checks.push(display_env_check(wayland, x11, true));
                }
            }
            Scope::Full => {}
        }
    }

    if config.output.mode != OutputMode::File {
        #[cfg_attr(any(not(feature = "portal"), target_os = "macos"), allow(unused_mut))]
        let mut status = match scope {
            Scope::Full => super::detect_output_chain().await,
            Scope::Startup => super::detect_output_chain_quick(),
        };
        #[cfg(all(feature = "portal", not(target_os = "macos")))]
        if scope == Scope::Startup
            && status.display_server == DisplayServer::Wayland
            && config
                .output
                .driver_order
                .as_deref()
                .is_some_and(|o| o.contains(&crate::config::OutputDriver::Portal))
        {
            // Startup skips D-Bus probes; assume the configured portal driver is available
            // rather than emitting a false-positive error notification.
            status.portal.available = true;
        }
        checks.push(output_check_for_compositor(
            &status,
            config,
            distro,
            super::compositor_supports_virtual_keyboard(),
        ));
        if linux {
            if let Some(kwin_check) = kwin_type_check(
                config,
                crate::output::kwtype::is_kde_wayland(),
                status.kwin_type.installed,
            ) {
                checks.push(kwin_check);
            }
            if let Some(wl_ime_check) = wl_ime_type_check(
                config,
                status.display_server == DisplayServer::Wayland,
                status.wl_ime_type.installed,
            ) {
                checks.push(wl_ime_check);
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        checks.extend(macos_hotkey_check(
            config.hotkey.enabled,
            &config.hotkey.key,
        ));
        if scope == Scope::Full {
            let exe = std::env::current_exe().ok();
            checks.extend(macos_accessibility_check(
                crate::output::macos_paste::is_accessibility_trusted(),
                exe.as_deref(),
                config.output.mode.clone(),
                config.hotkey.enabled,
            ));
        }
    }

    // At startup the evdev listener reports its own failure (and exits), so
    // only the full report covers input access, hotkey names, and notifications.
    if scope == Scope::Full {
        if let Some(check) = hotkey_keys_check(&config.hotkey) {
            checks.push(check);
        }
    }
    if scope == Scope::Full && linux {
        let (total, readable) = input_device_access();
        checks.push(input_access_check(config.hotkey.enabled, total, readable));

        let server = on_path("busctl")
            .then(|| command_stdout("busctl", &["--user", "list", "--no-legend", "--no-pager"]))
            .flatten()
            .map(|s| parse_busctl_has_notifications(&s));
        checks.push(notification_check(on_path("notify-send"), server, distro));
    }

    checks.extend(osd_check(config, &crate::osd::frontend::SystemProbe));
    if linux {
        checks.extend(meeting_check(config, on_path, distro));
    }
    if scope == Scope::Full && linux {
        let config = config.clone();
        let observed = tokio::task::spawn_blocking(move || observe_omarchy(&config))
            .await
            .unwrap_or_default();
        checks.extend(omarchy_checks(&observed));
    }

    if let Some(unit) = &unit {
        checks.push(systemd_unit_check(
            unit,
            crate::daemon_status::is_daemon_running(),
        ));
    }

    if linux && scope == Scope::Full {
        let service_exec = super::systemd::installed_service_exec_start();
        let persistent_exe = super::persistent_exe_path().ok();
        let (exec_path, is_appimage) = if let Some(svc) = service_exec.as_deref() {
            let running_as_same =
                persistent_exe.as_deref() == Some(svc) && super::is_running_in_own_appimage();
            (
                Some(svc),
                super::systemd::has_appimage_extension(svc) || running_as_same,
            )
        } else {
            let exe = persistent_exe.as_deref();
            let appimage = super::is_running_in_own_appimage()
                || exe.is_some_and(super::systemd::has_appimage_extension);
            (exe, appimage)
        };
        let home = directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf());
        let xdg_bin_home = std::env::var_os("XDG_BIN_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        checks.extend(selinux_appimage_check(
            exec_path,
            is_appimage,
            home.as_deref(),
            xdg_bin_home.as_deref(),
            super::systemd::is_selinux_enforcing(),
        ));
    }

    if scope == Scope::Full {
        let running = crate::daemon_status::is_daemon_running();
        let api = config.api.clone();
        let answered = if api.enabled && running && api.host_ip().is_some() {
            tokio::task::spawn_blocking(move || probe_api(&api))
                .await
                .ok()
        } else {
            None
        };
        let key = if config.api.enabled {
            crate::stt_api::key::resolve(config.api.api_key_file.as_deref())
                .map(|key| key.map(|key| key.source))
                .map_err(|e| e.to_string())
        } else {
            Ok(None)
        };
        checks.push(api_check(&config.api, running, answered, &key));
        if let Ok(Some(path)) = key.as_ref().map(|s| s.as_ref().and_then(|s| s.user_file())) {
            checks.extend(api_key_permissions_check(
                path,
                crate::stt_api::key::loose_permissions(path),
            ));
        }
    }

    if scope == Scope::Full {
        checks.extend(skill_check(&super::skill::needs_attention()));

        let config_owned = config.clone();
        let config_path_owned = config_path.map(Path::to_path_buf);
        let advisor_report = tokio::task::spawn_blocking(move || {
            let state_path = crate::advisor::default_state_path();
            let input = crate::advisor::gather_input(
                &config_owned,
                config_path_owned.as_deref(),
                &crate::advisor::CliOverrides::default(),
                &state_path,
            );
            crate::advisor::analyze(&input, false)
        })
        .await
        .ok();
        if let Some(advisor_report) = advisor_report {
            checks.push(advisor_check(&advisor_report));
        }
    }

    Report {
        checks,
        legacy_artifacts: legacy_report.artifacts,
    }
}

// ---------------------------------------------------------------------------
// Presentation
// ---------------------------------------------------------------------------

/// Section heading for a check id's area.
fn heading(id: &str) -> &'static str {
    match id.split('.').next().unwrap_or("") {
        "system" => "System",
        "config" => "Configuration",
        "binary" | "gpu" | "npu" => "Binary and GPU",
        "transcription" | "vad" => "Transcription",
        "text" => "Text cleanup",
        "audio" => "Audio",
        "session" | "output" => "Output",
        "input" => "Input",
        "notifications" => "Notifications",
        "osd" => "OSD",
        "meeting" => "Meeting mode",
        "omarchy" => "Omarchy local AI",
        "service" => "Service",
        "api" => "Local API",
        "agents" => "Coding agents",
        "advisor" => "Optimization tips",
        _ => "Other",
    }
}

/// Render the report for a terminal. `color` adds ANSI colors to the marks.
pub fn render_text(report: &Report, color: bool) -> String {
    let paint = |code: &str, s: &str| {
        if color {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    };
    let mut out = String::from("Voxtype System Check\n====================\n");
    let mut current = "";
    for check in &report.checks {
        let h = heading(check.id);
        if h != current {
            out.push_str(&format!("\n{h}:\n"));
            current = h;
        }
        let mark = match check.severity {
            Severity::Ok => paint("32", "✓"),
            Severity::Warn => paint("33", "!"),
            Severity::Error => paint("31", "✗"),
        };
        out.push_str(&format!("  {mark} {}\n", check.message));
        if let Some(fix) = &check.fix {
            out.push_str(&format!("      Fix: {fix}\n"));
        }
    }

    let errors = report.count(Severity::Error);
    let warnings = report.count(Severity::Warn);
    out.push_str("\n---\n");
    if errors == 0 {
        out.push_str(&paint("32", "✓ All checks passed!"));
        if warnings > 0 {
            out.push_str(&format!(" ({warnings} warning(s) above)"));
        }
    } else {
        out.push_str(&paint("31", "✗ Some checks failed."));
        out.push_str(&format!(
            " {errors} error(s), {warnings} warning(s). Please fix the issues above."
        ));
    }
    out.push('\n');
    out
}

/// Render the report as JSON for scripts.
pub fn render_json(report: &Report) -> String {
    let value = serde_json::json!({
        "ok": !report.has_errors(),
        "errors": report.count(Severity::Error),
        "warnings": report.count(Severity::Warn),
        "checks": report.checks,
        "legacy_artifacts": report.legacy_artifacts,
    });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// Checks the startup notification leaves to someone else. Model load
/// failures get their own notification from the transcriber path at startup
/// and at record time, and VAD model failures from VAD setup, so repeating
/// them here would notify twice. They are still logged at startup and shown
/// by `voxtype doctor`.
fn notified_elsewhere(id: &str) -> bool {
    id.starts_with("transcription.") || id.starts_with("vad.")
}

/// The errors the startup notification reports.
fn notifiable_errors(report: &Report) -> Vec<&Check> {
    report
        .errors()
        .filter(|c| !notified_elsewhere(c.id))
        .collect()
}

/// Identity of a set of failures: the sorted, de-duplicated check ids. The
/// marker file stores this so a systemd restart loop with the same failures
/// notifies once, and a different set of failures notifies again.
fn failure_key(errors: &[&Check]) -> String {
    let mut ids: Vec<&str> = errors.iter().map(|c| c.id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.join(",")
}

/// Marker in the runtime dir holding the last notified [`failure_key`].
/// The runtime dir is per boot (tmpfs), so a reboot notifies again.
fn startup_marker_path() -> PathBuf {
    Config::runtime_dir().join("doctor-startup-notified")
}

/// What to do with the marker and whether to notify, given the previous
/// marker contents and this start's failures.
#[derive(Debug, PartialEq, Eq)]
enum MarkerAction {
    /// Clean start: remove the marker so the next failure notifies.
    Clear,
    /// Same failures as last time: stay quiet.
    Keep,
    /// New or changed failures: notify and record this key.
    Notify(String),
}

fn marker_action(previous: Option<&str>, errors: &[&Check]) -> MarkerAction {
    if errors.is_empty() {
        return MarkerAction::Clear;
    }
    let key = failure_key(errors);
    if previous.map(str::trim) == Some(key.as_str()) {
        MarkerAction::Keep
    } else {
        MarkerAction::Notify(key)
    }
}

/// Title and body of the daemon's grouped startup notification, or `None`
/// when there are no errors to report. Warnings stay in the log and in
/// `voxtype doctor`.
pub fn startup_notification(report: &Report) -> Option<(String, String)> {
    let errors = notifiable_errors(report);
    if errors.is_empty() {
        return None;
    }
    let title = if errors.len() == 1 {
        "Voxtype: 1 problem needs attention".to_string()
    } else {
        format!("Voxtype: {} problems need attention", errors.len())
    };
    let mut body = String::new();
    for check in &errors {
        body.push_str(&format!("• {}", check.message));
        if let Some(fix) = &check.fix {
            body.push_str(&format!("\n  {fix}"));
        }
        body.push('\n');
    }
    body.push_str("Run `voxtype doctor` for details.");
    Some((title, body))
}

/// Daemon startup: run the cheap checks, log every problem, and send one
/// notification for the errors.
pub async fn startup_summary(config: &Config) {
    let report = run(config, None, Scope::Startup).await;
    for check in &report.checks {
        let fix = check.fix.as_deref().unwrap_or("");
        match check.severity {
            Severity::Error => tracing::error!(check = check.id, "{} Fix: {}", check.message, fix),
            Severity::Warn => tracing::warn!(check = check.id, "{} Fix: {}", check.message, fix),
            Severity::Ok => tracing::debug!(check = check.id, "{}", check.message),
        }
    }

    let marker = startup_marker_path();
    let previous = std::fs::read_to_string(&marker).ok();
    match marker_action(previous.as_deref(), &notifiable_errors(&report)) {
        MarkerAction::Clear => {
            let _ = std::fs::remove_file(&marker);
        }
        MarkerAction::Keep => {
            tracing::info!(
                "Startup problems unchanged since the last notification; not notifying again"
            );
        }
        MarkerAction::Notify(key) => {
            if let Some((title, body)) = startup_notification(&report) {
                crate::notification::send_sync(&title, &body);
            }
            if let Some(dir) = marker.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(&marker, key) {
                tracing::debug!("Could not write {:?}: {}", marker, e);
            }
        }
    }
}

/// `voxtype doctor` / `voxtype setup check`. Returns whether any check
/// errored, for the caller to turn into an exit code.
pub async fn run_cli(config: &Config, config_path: Option<&Path>, json: bool) -> bool {
    let report = run(config, config_path, Scope::Full).await;
    if json {
        println!("{}", render_json(&report));
    } else {
        use std::io::IsTerminal;
        print!("{}", render_text(&report, std::io::stdout().is_terminal()));
    }
    report.has_errors()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(display: DisplayServer, tools: &[&str]) -> OutputChainStatus {
        super::super::build_output_chain(
            display,
            true,
            |t| tools.contains(&t).then(|| format!("/usr/bin/{t}")),
            true,
        )
    }

    #[test]
    fn api_check_reports_each_state() {
        use crate::config::ApiConfig;
        use crate::stt_api::KeySource;
        let no_key: Result<Option<KeySource>, String> = Ok(None);
        let keyed: Result<Option<KeySource>, String> =
            Ok(Some(KeySource::Env("VOXTYPE_LOCAL_API_KEY")));
        let mut api = ApiConfig::default();
        let check = api_check(&api, true, None, &no_key);
        assert_eq!(check.severity, Severity::Ok);
        assert!(check.message.contains("off"));

        api.enabled = true;
        let check = api_check(&api, false, None, &keyed);
        assert_eq!(check.severity, Severity::Ok);
        assert!(check.message.contains("once the daemon starts"));
        assert!(check
            .message
            .contains("bearer key required, from environment variable"));

        let check = api_check(&api, true, Some(Ok(false)), &no_key);
        assert_eq!(check.severity, Severity::Ok);
        assert!(check
            .message
            .contains("http://127.0.0.1:8573/v1 (no key required)"));
        let check = api_check(&api, true, Some(Ok(true)), &no_key);
        assert!(check.message.contains("(bearer key required)"));

        let check = api_check(&api, true, Some(Err("connection refused".into())), &no_key);
        assert_eq!(check.severity, Severity::Error);
        assert!(check.message.contains("connection refused"));
        assert!(check.fix.is_some());

        let broken: Result<Option<KeySource>, String> =
            Err("local API key file /k cannot be read: not found".into());
        let check = api_check(&api, true, None, &broken);
        assert_eq!(check.severity, Severity::Error);
        assert!(check.message.contains("does not start"));
        // When the daemon is already running and answering /healthz, its live
        // state wins over a shell-only key error (e.g. systemd credential).
        let check = api_check(&api, true, Some(Ok(true)), &broken);
        assert_eq!(check.severity, Severity::Ok);
        assert!(check.message.contains("bearer key required"));

        api.host = "0.0.0.0".into();
        let check = api_check(&api, true, Some(Ok(false)), &no_key);
        assert_eq!(check.severity, Severity::Warn);
        assert!(check.message.contains("NO KEY"));
        let check = api_check(&api, false, None, &no_key);
        assert_eq!(check.severity, Severity::Warn);
        let check = api_check(&api, true, Some(Ok(true)), &keyed);
        assert_eq!(check.severity, Severity::Ok);

        api.host = "voxtype.lan".into();
        assert_eq!(
            api_check(&api, true, None, &no_key).severity,
            Severity::Error
        );
        assert_eq!(heading("api.server"), "Local API");

        assert!(api_key_permissions_check(Path::new("/k"), None).is_none());
        let check = api_key_permissions_check(Path::new("/k"), Some(0o644)).unwrap();
        assert_eq!(check.severity, Severity::Warn);
        assert!(check.fix.unwrap().contains("chmod 600 /k"));
    }

    #[test]
    fn severity_orders_ok_warn_error() {
        assert!(Severity::Ok < Severity::Warn && Severity::Warn < Severity::Error);
    }

    #[test]
    fn whisper_model_missing_is_an_error_with_download_fix() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::default();
        let check = engine_model_check(&config, dir.path(), false);
        assert_eq!(check.severity, Severity::Error);
        assert!(check.message.contains("base.en"), "{}", check.message);
        assert_eq!(
            check.fix.as_deref(),
            Some("Run: voxtype setup --download --model base.en")
        );
    }

    #[test]
    fn whisper_model_with_bad_magic_is_reported_damaged() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ggml-base.en.bin"), b"<html>nope</html>").unwrap();
        let check = engine_model_check(&Config::default(), dir.path(), false);
        assert_eq!(check.severity, Severity::Error);
        assert!(check.message.contains("damaged"), "{}", check.message);
    }

    #[test]
    fn truncated_lmgg_whisper_model_is_flagged_not_ok() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("ggml-base.en.bin"), b"lmgg\x00\x00").unwrap();
        let check = engine_model_check(&Config::default(), dir.path(), false);
        assert_ne!(check.severity, Severity::Ok);
        assert!(check.message.contains("incomplete"), "{}", check.message);

        let mut explicit_cfg = Config::default();
        let explicit_path = dir.path().join("custom-trunc.bin");
        let mut trunc = b"lmgg".to_vec();
        trunc.resize(47, 0);
        std::fs::write(&explicit_path, trunc).unwrap();
        explicit_cfg.whisper.model = explicit_path.display().to_string();
        let explicit_check = engine_model_check(&explicit_cfg, dir.path(), false);
        assert_ne!(explicit_check.severity, Severity::Ok);
        assert!(
            explicit_check.message.contains("truncated ggml header"),
            "{}",
            explicit_check.message
        );
    }

    #[test]
    fn explicit_model_path_is_checked_directly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("custom.bin");
        std::fs::write(&path, b"x").unwrap();
        let mut config = Config::default();
        config.whisper.model = path.display().to_string();
        assert_eq!(
            engine_model_check(&config, dir.path(), false).severity,
            Severity::Ok
        );
    }

    #[test]
    fn engine_without_section_is_an_error() {
        let config = Config {
            engine: TranscriptionEngine::Parakeet,
            parakeet: None,
            ..Default::default()
        };
        let check = engine_model_check(&config, Path::new("/nonexistent"), false);
        assert_eq!(check.severity, Severity::Error);
        assert!(check.message.contains("[parakeet]"));
    }

    #[test]
    fn soniox_needs_a_key_from_config_or_env() {
        let config = Config {
            engine: TranscriptionEngine::Soniox,
            soniox: Some(Default::default()),
            ..Default::default()
        };
        let dir = Path::new("/nonexistent");
        assert_eq!(
            engine_model_check(&config, dir, false).severity,
            Severity::Error
        );
        assert_eq!(
            engine_model_check(&config, dir, true).severity,
            Severity::Ok
        );
    }

    /// The doctor decides about Deepgram as the engine does at startup: a
    /// missing table is the defaults, a blank key is no key, a key that
    /// cannot be a header or a plain-HTTP endpoint is refused, the default
    /// key file answers without a setting, and either environment variable
    /// counts. Runs alone: it reads the environment.
    #[test]
    fn deepgram_key_check_matches_the_transcriber() {
        let test = "setup::doctor::tests::deepgram_key_check_matches_the_transcriber";
        // No key from the machine running the tests: no variables, no
        // systemd credential, and an empty config home for the default file.
        let config_home = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(test, |command| {
            for var in crate::config::DEEPGRAM_API_KEY_ENV_VARS {
                command.env_remove(var);
            }
            command
                .env_remove("CREDENTIALS_DIRECTORY")
                .env("XDG_CONFIG_HOME", config_home.path());
        }) {
            return;
        }
        let dir = Path::new("/nonexistent");
        let severity = |deepgram: Option<crate::config::DeepgramConfig>| {
            let config = Config {
                engine: TranscriptionEngine::Deepgram,
                deepgram,
                ..Default::default()
            };
            engine_model_check(&config, dir, false).severity
        };
        let keys = tempfile::tempdir().unwrap();
        let with_key = |key: &str| {
            let path = keys.path().join(format!("key-{}", key.len()));
            std::fs::write(&path, key).unwrap();
            crate::config::DeepgramConfig {
                api_key_file: Some(path.display().to_string()),
                ..Default::default()
            }
        };
        assert_eq!(severity(None), Severity::Error);
        assert_eq!(severity(Some(with_key(" "))), Severity::Error);
        assert_eq!(severity(Some(with_key("key"))), Severity::Ok);
        // A trailing `\r` is trimmed, as the engine trims it; a quote is not.
        assert_eq!(severity(Some(with_key("abc\r"))), Severity::Ok);
        assert_eq!(
            severity(Some(with_key("\u{201c}abc\u{201d}"))),
            Severity::Error
        );
        let insecure = crate::config::DeepgramConfig {
            endpoint: "http://example.com/v1/listen".into(),
            ..with_key("key")
        };
        assert_eq!(severity(Some(insecure)), Severity::Error);

        // XDG_CONFIG_HOME is the parent process's config home, not this
        // process's own `config_home`.
        let default_file = std::path::PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap())
            .join("voxtype/keys/deepgram");
        std::fs::create_dir_all(default_file.parent().unwrap()).unwrap();
        std::fs::write(&default_file, "default-key").unwrap();
        assert_eq!(severity(None), Severity::Ok);
        std::fs::remove_file(&default_file).unwrap();

        std::env::set_var("DEEPGRAM_API_KEY", "key");
        assert_eq!(severity(None), Severity::Ok);
    }

    /// A key file others can read gets a warning with the chmod to run,
    /// whether it is the configured file or the default one; a private
    /// file, a key from the environment and a local engine get nothing.
    /// Runs alone: it reads the environment.
    #[test]
    fn a_shared_key_file_is_flagged() {
        use std::os::unix::fs::PermissionsExt;
        let test = "setup::doctor::tests::a_shared_key_file_is_flagged";
        let config_home = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(test, |command| {
            for var in crate::config::DEEPGRAM_API_KEY_ENV_VARS {
                command.env_remove(var);
            }
            command
                .env_remove("CREDENTIALS_DIRECTORY")
                .env("XDG_CONFIG_HOME", config_home.path());
        }) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deepgram-key");
        std::fs::write(&path, "key").unwrap();
        let config = |file: Option<String>| Config {
            engine: TranscriptionEngine::Deepgram,
            deepgram: Some(crate::config::DeepgramConfig {
                api_key_file: file,
                ..Default::default()
            }),
            ..Default::default()
        };
        let with_file = config(Some(path.display().to_string()));

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let check = cloud_key_file_check(&with_file).expect("a shared file is flagged");
        assert_eq!(check.severity, Severity::Warn);
        assert!(check
            .fix
            .as_deref()
            .unwrap_or_default()
            .contains("chmod 600"));

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(cloud_key_file_check(&with_file).is_none());
        assert!(cloud_key_file_check(&config(None)).is_none());
        let local = Config {
            engine: TranscriptionEngine::Whisper,
            ..with_file.clone()
        };
        assert!(cloud_key_file_check(&local).is_none());

        // XDG_CONFIG_HOME is the parent process's config home, not this
        // process's own `config_home`.
        let default_file = std::path::PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap())
            .join("voxtype/keys/deepgram");
        std::fs::create_dir_all(default_file.parent().unwrap()).unwrap();
        std::fs::write(&default_file, "default-key").unwrap();
        std::fs::set_permissions(&default_file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(cloud_key_file_check(&config(None)).is_some());

        // The environment wins over both files, so neither is read.
        std::env::set_var("DEEPGRAM_API_KEY", "env-key");
        assert!(cloud_key_file_check(&config(None)).is_none());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(cloud_key_file_check(&with_file).is_none());
    }

    /// The doctor decides about xAI as the engine does at startup: no key
    /// is an error, a key file is reported by path, a plain-HTTP endpoint
    /// off this machine is refused, and a shared key file gets a warning.
    #[test]
    fn xai_checks_match_the_transcriber() {
        use std::os::unix::fs::PermissionsExt;
        let test = "setup::doctor::tests::xai_checks_match_the_transcriber";
        // No key from the machine running the tests: no variables, no
        // systemd credential, and an empty config home for the default file.
        let config_home = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(test, |command| {
            for var in crate::config::XAI_API_KEY_ENV_VARS {
                command.env_remove(var);
            }
            command
                .env_remove("CREDENTIALS_DIRECTORY")
                .env("XDG_CONFIG_HOME", config_home.path());
        }) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("xai.key");
        std::fs::write(&key, "xai-key\n").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let config = |xai: Option<crate::config::XaiConfig>| Config {
            engine: TranscriptionEngine::Xai,
            xai,
            ..Default::default()
        };
        let with_file = crate::config::XaiConfig {
            api_key_file: Some(key.display().to_string()),
            ..Default::default()
        };
        let models = Path::new("/nonexistent");

        assert_eq!(
            engine_model_check(&config(None), models, false).severity,
            Severity::Error
        );
        let ok = engine_model_check(&config(Some(with_file.clone())), models, false);
        assert_eq!(ok.severity, Severity::Ok);
        assert!(ok.message.contains("xai.key"), "{}", ok.message);
        assert!(!ok.message.contains("xai-key"), "{}", ok.message);
        let insecure = crate::config::XaiConfig {
            endpoint: Some("http://example.com/v1/stt".into()),
            ..with_file.clone()
        };
        assert_eq!(
            engine_model_check(&config(Some(insecure)), models, false).severity,
            Severity::Error
        );

        assert!(cloud_key_file_check(&config(Some(with_file.clone()))).is_none());
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o640)).unwrap();
        let warn = cloud_key_file_check(&config(Some(with_file))).expect("shared file");
        assert_eq!(warn.severity, Severity::Warn);
        assert!(warn
            .fix
            .as_deref()
            .unwrap_or_default()
            .contains("chmod 600"));

        // The default key file answers without any setting, and gets the
        // same permission check.
        let keys = std::path::PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap())
            .join("voxtype/keys");
        std::fs::create_dir_all(&keys).unwrap();
        std::fs::write(keys.join("xai"), "default-key").unwrap();
        std::fs::set_permissions(keys.join("xai"), std::fs::Permissions::from_mode(0o644)).unwrap();
        let ok = engine_model_check(&config(None), models, false);
        assert_eq!(ok.severity, Severity::Ok, "{}", ok.message);
        assert!(ok.message.contains("default key file"), "{}", ok.message);
        assert!(cloud_key_file_check(&config(None)).is_some());

        std::env::set_var("XAI_API_KEY", "env-key");
        let ok = engine_model_check(&config(None), models, false);
        assert_eq!(ok.severity, Severity::Ok);
        assert!(ok.message.contains("XAI_API_KEY"), "{}", ok.message);
        assert!(cloud_key_file_check(&config(None)).is_none());
    }

    /// The doctor decides about ElevenLabs as the engine does at startup,
    /// reports where the key came from without the key, warns about a key
    /// file others can read, and runs on the defaults without a table.
    #[test]
    fn elevenlabs_checks_match_the_transcriber() {
        use std::os::unix::fs::PermissionsExt;
        let test = "setup::doctor::tests::elevenlabs_checks_match_the_transcriber";
        let config_home = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(test, |command| {
            for var in crate::config::ELEVENLABS_API_KEY_ENV_VARS {
                command.env_remove(var);
            }
            command
                .env_remove("CREDENTIALS_DIRECTORY")
                .env("XDG_CONFIG_HOME", config_home.path());
        }) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("elevenlabs.key");
        std::fs::write(&key, "xi-key\n").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let config = |elevenlabs: Option<crate::config::ElevenLabsConfig>| Config {
            engine: TranscriptionEngine::ElevenLabs,
            elevenlabs,
            ..Default::default()
        };
        let with_file = crate::config::ElevenLabsConfig {
            api_key_file: Some(key.display().to_string()),
            region: crate::config::ElevenLabsRegion::Eu,
            ..Default::default()
        };
        let models = Path::new("/nonexistent");

        let missing = engine_model_check(&config(None), models, false);
        assert_eq!(missing.severity, Severity::Error);
        assert!(
            missing.message.contains("ELEVENLABS_API_KEY"),
            "{}",
            missing.message
        );
        let ok = engine_model_check(&config(Some(with_file.clone())), models, false);
        assert_eq!(ok.severity, Severity::Ok, "{}", ok.message);
        assert!(ok.message.contains("elevenlabs.key"), "{}", ok.message);
        assert!(ok.message.contains("eu region"), "{}", ok.message);
        assert!(!ok.message.contains("xi-key"), "{}", ok.message);
        assert!(cloud_key_file_check(&config(Some(with_file.clone()))).is_none());

        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
        let loose = cloud_key_file_check(&config(Some(with_file))).unwrap();
        assert!(loose
            .fix
            .as_deref()
            .unwrap_or_default()
            .contains("chmod 600"));

        // The default key file answers without a table.
        let keys = std::path::PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap())
            .join("voxtype/keys");
        std::fs::create_dir_all(&keys).unwrap();
        std::fs::write(keys.join("elevenlabs"), "default-key").unwrap();
        let ok = engine_model_check(&config(None), models, false);
        assert_eq!(ok.severity, Severity::Ok, "{}", ok.message);
        assert!(ok.message.contains("default key file"), "{}", ok.message);

        std::env::set_var("ELEVENLABS_API_KEY", "env-key");
        let ok = engine_model_check(&config(None), models, false);
        assert!(ok.message.contains("ELEVENLABS_API_KEY"), "{}", ok.message);
        assert!(!ok.message.contains("env-key"), "{}", ok.message);
    }

    /// The doctor decides about AssemblyAI as the engine does at startup,
    /// reports where the key came from without the key, and warns about a
    /// key file others can read.
    #[test]
    fn assemblyai_checks_match_the_transcriber() {
        use std::os::unix::fs::PermissionsExt;
        let test = "setup::doctor::tests::assemblyai_checks_match_the_transcriber";
        // No key from the machine running the tests: no variables, no
        // systemd credential, and an empty config home for the default file.
        let config_home = tempfile::tempdir().unwrap();
        if !crate::test_support::own_process(test, |command| {
            for var in crate::config::ASSEMBLYAI_API_KEY_ENV_VARS {
                command.env_remove(var);
            }
            command
                .env_remove("CREDENTIALS_DIRECTORY")
                .env("XDG_CONFIG_HOME", config_home.path());
        }) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("assemblyai.key");
        std::fs::write(&key, "aai-key\n").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        let config = |assemblyai: Option<crate::config::AssemblyAiConfig>| Config {
            engine: TranscriptionEngine::AssemblyAi,
            assemblyai,
            ..Default::default()
        };
        let with_file = crate::config::AssemblyAiConfig {
            api_key_file: Some(key.display().to_string()),
            ..Default::default()
        };
        let models = Path::new("/nonexistent");

        let missing = engine_model_check(&config(None), models, false);
        assert_eq!(missing.severity, Severity::Error);
        let ok = engine_model_check(&config(Some(with_file.clone())), models, false);
        assert_eq!(ok.severity, Severity::Ok);
        assert!(ok.message.contains("assemblyai.key"), "{}", ok.message);
        assert!(!ok.message.contains("aai-key"), "{}", ok.message);
        let insecure = crate::config::AssemblyAiConfig {
            endpoint: "http://example.com/v1/transcribe".into(),
            ..with_file.clone()
        };
        let refused = engine_model_check(&config(Some(insecure)), models, false);
        assert_eq!(refused.severity, Severity::Error);

        assert!(cloud_key_file_check(&config(Some(with_file.clone()))).is_none());
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o604)).unwrap();
        let warn = cloud_key_file_check(&config(Some(with_file))).expect("shared file");
        assert_eq!(warn.severity, Severity::Warn);

        // The default key file answers without any setting.
        let keys = std::path::PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap())
            .join("voxtype/keys");
        std::fs::create_dir_all(&keys).unwrap();
        std::fs::write(keys.join("assemblyai"), "default-key").unwrap();
        let ok = engine_model_check(&config(None), models, false);
        assert_eq!(ok.severity, Severity::Ok);
        assert!(ok.message.contains("default key file"), "{}", ok.message);

        std::env::set_var("ASSEMBLYAI_API_KEY", "env-key");
        let ok = engine_model_check(&config(None), models, false);
        assert_eq!(ok.severity, Severity::Ok);
        assert!(ok.message.contains("ASSEMBLYAI_API_KEY"), "{}", ok.message);
    }

    #[test]
    fn whisper_remote_needs_no_model() {
        let mut config = Config::default();
        config.whisper.mode = Some(WhisperMode::Remote);
        config.whisper.remote_endpoint = Some("http://localhost:8080".into());
        assert_eq!(
            engine_model_check(&config, Path::new("/nonexistent"), false).severity,
            Severity::Ok
        );
    }

    #[test]
    fn whisper_remote_fallback_warns_when_the_local_model_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.whisper.mode = Some(WhisperMode::Remote);
        config.whisper.remote_endpoint = Some("http://localhost:8080".into());
        config.whisper.remote_fallback = true;
        let check = engine_model_check(&config, dir.path(), false);
        assert_eq!(check.severity, Severity::Warn);
        config.whisper.remote_fallback = false;
        assert_eq!(
            engine_model_check(&config, dir.path(), false).severity,
            Severity::Ok
        );
    }

    #[test]
    fn whisper_remote_without_endpoint_or_preset_is_an_error() {
        let mut config = Config::default();
        config.whisper.mode = Some(WhisperMode::Remote);
        assert_eq!(
            engine_model_check(&config, Path::new("/nonexistent"), false).severity,
            Severity::Error
        );
    }

    #[test]
    fn whisper_remote_preset_with_a_key_file_is_ok() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        std::fs::write(&key, "k").unwrap();
        let mut config = Config::default();
        config.whisper.mode = Some(WhisperMode::Remote);
        config.whisper.remote_provider = Some("groq".into());
        config.whisper.remote_api_key_file = Some(key.display().to_string());
        assert_eq!(
            engine_model_check(&config, Path::new("/nonexistent"), false).severity,
            Severity::Ok
        );
    }

    #[test]
    fn vad_check_only_runs_when_enabled_and_needs_a_model() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        assert!(vad_check(&config, dir.path()).is_none());

        config.vad.enabled = true;
        let check = vad_check(&config, dir.path()).unwrap();
        assert_eq!(check.severity, Severity::Error);
        assert!(check.fix.unwrap().contains("voxtype setup vad"));

        std::fs::write(dir.path().join("ggml-silero-vad.bin"), b"x").unwrap();
        assert_eq!(
            vad_check(&config, dir.path()).unwrap().severity,
            Severity::Ok
        );

        config.vad.backend = VadBackend::Energy;
        std::fs::remove_file(dir.path().join("ggml-silero-vad.bin")).unwrap();
        assert_eq!(
            vad_check(&config, dir.path()).unwrap().severity,
            Severity::Ok
        );
    }

    fn lard_config(model: &Path) -> Config {
        let mut config = Config::default();
        config.text.lard_disfluency = true;
        config.text.lard_model_path = Some(model.to_path_buf());
        config.whisper.language = crate::config::LanguageConfig::Single("en".into());
        config
    }

    #[test]
    fn lard_check_is_silent_while_the_stage_is_off() {
        let mut config = lard_config(Path::new("/nonexistent/voxtype-test/lard.vxdf"));
        config.text.lard_disfluency = false;
        let problem = crate::setup::lard::problem(&config);
        assert_eq!(lard_check(&config, problem.as_ref()), None);
    }

    #[test]
    fn lard_check_errors_when_the_model_is_missing() {
        let config = lard_config(Path::new("/nonexistent/voxtype-test/lard.vxdf"));
        let problem = crate::setup::lard::problem(&config);
        let check = lard_check(&config, problem.as_ref()).unwrap();
        assert_eq!(check.id, "text.lard_disfluency");
        assert_eq!(check.severity, Severity::Error);
        assert!(check
            .message
            .contains("/nonexistent/voxtype-test/lard.vxdf"));
        assert!(check
            .fix
            .unwrap()
            .contains("voxtype config set text.lard_disfluency false"));
    }

    /// What a user with the setting on and no model sees, to the letter.
    #[test]
    fn lard_check_tells_the_user_to_run_setup_lard() {
        let config = lard_config(Path::new("unused"));
        let problem = crate::setup::lard::Problem::ModelMissing {
            path: PathBuf::from("/home/u/.local/share/voxtype/models/lard-disfluency-v1.vxdf"),
            custom: false,
        };
        let check = lard_check(&config, Some(&problem)).unwrap();
        assert_eq!(check.severity, Severity::Error);
        assert_eq!(
            render_text(&report(vec![check.clone()]), false),
            "Voxtype System Check\n\
             ====================\n\
             \n\
             Text cleanup:\n  \
               ✗ LARD disfluency cleanup is on but its model is not installed \
             (/home/u/.local/share/voxtype/models/lard-disfluency-v1.vxdf)\n      \
                   Fix: Run: voxtype setup lard, or turn it off: \
             voxtype config set text.lard_disfluency false\n\
             \n\
             ---\n\
             ✗ Some checks failed. 1 error(s), 0 warning(s). Please fix the issues above.\n"
        );

        let (title, body) = startup_notification(&report(vec![check])).unwrap();
        assert_eq!(title, "Voxtype: 1 problem needs attention");
        assert_eq!(
            body,
            "• LARD disfluency cleanup is on but its model is not installed \
             (/home/u/.local/share/voxtype/models/lard-disfluency-v1.vxdf)\n  \
               Run: voxtype setup lard, or turn it off: \
             voxtype config set text.lard_disfluency false\n\
             Run `voxtype doctor` for details."
        );
    }

    #[test]
    fn lard_check_errors_when_the_language_is_not_english() {
        let model =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(crate::setup::lard::SOURCE_TREE_PATH);
        let mut config = lard_config(&model);
        let problem = crate::setup::lard::problem(&config);
        assert_eq!(
            lard_check(&config, problem.as_ref()).unwrap().severity,
            Severity::Ok
        );

        // A multilingual model on automatic detection: nothing says the
        // dictation is English, and the fix is the command that says so.
        config.whisper.model = "large-v3-turbo".into();
        config.whisper.language = crate::config::LanguageConfig::Single("auto".into());
        let problem = crate::setup::lard::problem(&config);
        let check = lard_check(&config, problem.as_ref()).unwrap();
        assert_eq!(check.severity, Severity::Error);
        assert_eq!(
            check.message,
            "LARD disfluency cleanup is on but is being skipped: it only runs on English, \
             and nothing says whisper dictation with large-v3-turbo is English"
        );
        assert_eq!(
            check.fix.as_deref(),
            Some(
                "If you dictate in English, declare it: voxtype config set text.language en, \
                 or turn it off: voxtype config set text.lard_disfluency false"
            )
        );
        let (_, body) = startup_notification(&report(vec![check])).unwrap();
        assert!(body.contains("voxtype config set text.language en"));

        // Declaring it, or an English-only model, is all it takes.
        config.text.language = "en".into();
        let problem = crate::setup::lard::problem(&config);
        assert_eq!(
            lard_check(&config, problem.as_ref()).unwrap().severity,
            Severity::Ok
        );
        config.text.language = "auto".into();
        config.whisper.model = "base.en".into();
        let problem = crate::setup::lard::problem(&config);
        assert_eq!(
            lard_check(&config, problem.as_ref()).unwrap().severity,
            Severity::Ok
        );
    }

    /// Nothing else in the daemon notifies about a skipped LARD stage, so it
    /// belongs in the grouped startup notification, once per failure set.
    #[test]
    fn lard_problem_is_in_the_startup_notification_until_fixed() {
        let config = lard_config(Path::new("/nonexistent/voxtype-test/lard.vxdf"));
        let problem = crate::setup::lard::problem(&config);
        let check = lard_check(&config, problem.as_ref()).unwrap();
        let r = report(vec![check.clone()]);

        let (title, body) = startup_notification(&r).unwrap();
        assert_eq!(title, "Voxtype: 1 problem needs attention");
        assert!(body.contains("LARD disfluency cleanup is on but"));
        assert!(body.contains("voxtype config set text.lard_disfluency false"));

        assert_eq!(
            marker_action(None, &notifiable_errors(&r)),
            MarkerAction::Notify("text.lard_disfluency".into())
        );
        assert_eq!(
            marker_action(Some("text.lard_disfluency"), &notifiable_errors(&r)),
            MarkerAction::Keep
        );
        // Installing the model (or turning the stage off) clears the marker,
        // so a later regression notifies again.
        let fixed = report(vec![Check::ok(check.id, "ok")]);
        assert_eq!(
            marker_action(Some("text.lard_disfluency"), &notifiable_errors(&fixed)),
            MarkerAction::Clear
        );
    }

    /// Omarchy #18694: cli mode without whisper-cli must show up in doctor
    /// and `setup check` with both fixes, and only in cli mode.
    #[test]
    fn whisper_cli_check_reports_cli_mode_without_the_binary() {
        let mut config = Config::default();
        assert!(whisper_cli_check(&config, Some("x".into())).is_none());

        config.whisper.mode = Some(WhisperMode::Cli);
        let check = whisper_cli_check(&config, Some("whisper-cli missing".into())).unwrap();
        assert_eq!(check.severity, Severity::Error);
        assert_eq!(heading(check.id), "Transcription");
        let fix = check.fix.unwrap();
        assert!(fix.contains("whisper-cpp"), "{fix}");
        assert!(
            fix.contains("voxtype config set whisper.mode local"),
            "{fix}"
        );
        // The model-load notice reports it at startup, so the grouped
        // startup notification must not repeat it.
        assert!(notified_elsewhere(check.id));

        let ok = whisper_cli_check(&config, None).unwrap();
        assert_eq!(ok.severity, Severity::Ok);

        config.engine = TranscriptionEngine::Parakeet;
        assert!(whisper_cli_check(&config, Some("x".into())).is_none());
    }

    #[test]
    fn ctranslate2_checks_weights_options_and_secondary_severity() {
        let dir = tempfile::tempdir().unwrap();
        let model_dir = dir.path().join("ct2");
        std::fs::create_dir(&model_dir).unwrap();
        for name in [
            "model.bin",
            "config.json",
            "tokenizer.json",
            "vocabulary.txt",
        ] {
            std::fs::write(model_dir.join(name), b"fixture").unwrap();
        }
        let mut config = Config::default();
        config.whisper.mode = Some(WhisperMode::Ctranslate2);
        config.whisper.model = model_dir.to_string_lossy().into_owned();
        config.whisper.secondary_model = Some("base.en".into());

        let primary = engine_model_check(&config, dir.path(), false);
        let secondary = secondary_model_check(&config, dir.path()).unwrap();
        if cfg!(feature = "ctranslate2") {
            assert_eq!(primary.severity, Severity::Ok);
            assert_eq!(secondary.severity, Severity::Warn);
            assert!(secondary.message.contains("whisper.secondary_model"));

            config.whisper.gpu_isolation = true;
            let bad_opt = engine_model_check(&config, dir.path(), false);
            assert_eq!(bad_opt.severity, Severity::Error);
            assert!(bad_opt.message.contains("CPU batch"));

            config.whisper.gpu_isolation = false;
            config.whisper.model = "base.en".into();
            let bad_path = engine_model_check(&config, dir.path(), false);
            assert_eq!(bad_path.severity, Severity::Error);
            assert!(bad_path.message.contains("whisper.model"));
        } else {
            assert_eq!(primary.severity, Severity::Error);
            assert_eq!(secondary.severity, Severity::Warn);
        }
    }

    #[test]
    fn lard_check_has_its_own_heading() {
        let r = report(vec![Check::error(
            "text.lard_disfluency",
            "LARD missing",
            "install it",
        )]);
        let text = render_text(&r, false);
        assert!(text.contains("\nText cleanup:\n  ✗ LARD missing\n      Fix: install it"));
    }

    #[test]
    fn output_check_errors_when_nothing_can_type() {
        let config = Config::default();
        let check = output_check(&chain(DisplayServer::Wayland, &[]), &config, None);
        assert_eq!(check.severity, Severity::Error);
        assert!(check.fix.unwrap().contains("wtype"));
    }

    #[test]
    fn output_check_warns_on_clipboard_only() {
        let config = Config::default();
        let check = output_check(&chain(DisplayServer::Wayland, &["wl-copy"]), &config, None);
        assert_eq!(check.severity, Severity::Warn);
    }

    #[test]
    fn output_check_ok_with_wtype() {
        let config = Config::default();
        let check = output_check(&chain(DisplayServer::Wayland, &["wtype"]), &config, None);
        assert_eq!(check.severity, Severity::Ok);
        assert!(check.message.contains("wtype"));
    }

    #[test]
    fn build_output_chain_respects_display_server() {
        // wtype is installed but useless outside Wayland.
        let status = chain(DisplayServer::X11, &["wtype"]);
        assert!(status.wtype.installed && !status.wtype.available);
        assert_eq!(status.primary_method, None);
    }

    #[test]
    fn hotkey_keys_check_validates_primary_and_additional_keys() {
        let mut hotkey = crate::config::HotkeyConfig {
            key: "INSERT".to_string(),
            additional_keys: Vec::new(),
            enabled: true,
            ..Default::default()
        };

        let single = hotkey_keys_check_with(&hotkey, |k| matches!(k, "INSERT" | "RIGHTALT"))
            .expect("enabled hotkey runs check");
        assert_eq!(single.id, "input.hotkey_keys");
        assert_eq!(single.severity, Severity::Ok);
        assert_eq!(single.message, "Hotkey: INSERT");

        hotkey.additional_keys = vec!["RIGHTALT".to_string()];
        let multi = hotkey_keys_check_with(&hotkey, |k| matches!(k, "INSERT" | "RIGHTALT"))
            .expect("enabled multi-hotkey runs check");
        assert_eq!(multi.severity, Severity::Ok);
        assert_eq!(multi.message, "Hotkeys: INSERT, RIGHTALT");

        hotkey.additional_keys = vec!["RIGHTALT".to_string(), "NOT_A_KEY".to_string()];
        let invalid = hotkey_keys_check_with(&hotkey, |k| matches!(k, "INSERT" | "RIGHTALT"))
            .expect("invalid additional key errors");
        assert_eq!(invalid.severity, Severity::Error);
        assert!(invalid.message.contains("NOT_A_KEY"));

        hotkey.enabled = false;
        assert!(hotkey_keys_check_with(&hotkey, |_| false).is_none());
    }

    #[test]
    fn display_env_check_errors_without_display_vars() {
        assert_eq!(display_env_check(true, false, true).severity, Severity::Ok);
        let check = display_env_check(false, false, true);
        assert_eq!(check.severity, Severity::Error);
        assert!(check.fix.unwrap().contains("import-environment"));
        assert_eq!(
            display_env_check(false, false, false).severity,
            Severity::Error
        );
    }

    #[test]
    fn show_environment_parsing() {
        let text = "HOME=/home/u\nWAYLAND_DISPLAY=wayland-1\nXDG_RUNTIME_DIR=/run/user/1000\n";
        assert_eq!(parse_show_environment(text), (true, false));
        assert_eq!(parse_show_environment("DISPLAY=:0\n"), (false, true));
        assert_eq!(parse_show_environment("DISPLAY=\n"), (false, false));
        // A key that merely starts with DISPLAY does not count.
        assert_eq!(parse_show_environment("DISPLAYX=1\n"), (false, false));
    }

    #[test]
    fn input_access_severity_depends_on_hotkey() {
        assert_eq!(input_access_check(true, 10, 3).severity, Severity::Ok);
        assert_eq!(input_access_check(true, 10, 0).severity, Severity::Error);
        assert_eq!(input_access_check(true, 0, 0).severity, Severity::Error);
        // Compositor keybindings without the input group: fine, and the
        // message points at submaps rather than the group.
        let off = input_access_check(false, 10, 0);
        assert_eq!(off.severity, Severity::Ok);
        assert!(off.message.contains("voxtype setup compositor"));
        assert!(!off.message.contains("usermod"));
        let on = input_access_check(true, 10, 0);
        let fix = on.fix.unwrap();
        assert!(fix.starts_with("Bind `voxtype record toggle`"), "{fix}");
        assert!(!fix.contains("usermod"), "{fix}");
        assert_eq!(input_access_check(false, 10, 1).severity, Severity::Ok);
    }

    #[test]
    fn notification_checks() {
        assert_eq!(
            notification_check(false, None, None).severity,
            Severity::Warn
        );
        assert_eq!(
            notification_check(true, Some(false), None).severity,
            Severity::Warn
        );
        assert_eq!(
            notification_check(true, Some(true), None).severity,
            Severity::Ok
        );
        assert_eq!(notification_check(true, None, None).severity, Severity::Ok);
    }

    #[test]
    fn busctl_parsing_finds_notification_service() {
        let text = "org.freedesktop.DBus 1 systemd user - - - -\n\
                    org.freedesktop.Notifications 2345 mako user :1.5 - - -\n";
        assert!(parse_busctl_has_notifications(text));
        assert!(!parse_busctl_has_notifications(
            "org.freedesktop.NotificationsX - - - (activatable) - -\n"
        ));
    }

    /// What the OSD resolver sees: installed voxtype binaries, programs on
    /// PATH, and whether a Wayland session is up.
    struct FakeOsd {
        bins: &'static [&'static str],
        on_path: &'static [&'static str],
        wayland: bool,
    }

    impl crate::osd::frontend::OsdProbe for FakeOsd {
        fn find_voxtype_binary(&self, name: &str) -> Option<PathBuf> {
            self.bins
                .contains(&name)
                .then(|| PathBuf::from(format!("/usr/bin/{name}")))
        }
        fn on_path(&self, name: &str) -> bool {
            self.on_path.contains(&name)
        }
        fn wayland_session(&self) -> bool {
            self.wayland
        }
        fn display_present(&self) -> bool {
            self.wayland
        }
        fn missing_libraries(&self, _binary: &Path) -> Vec<String> {
            Vec::new()
        }
    }

    #[test]
    fn osd_check_resolves_like_the_daemon() {
        use crate::osd::config::OsdFrontend;
        const ALL: &[&str] = &[
            "voxtype-osd",
            "voxtype-osd-gtk4",
            "voxtype-osd-native",
            "voxtype-osd-quickshell",
        ];
        let everything = FakeOsd {
            bins: ALL,
            on_path: &["qs"],
            wayland: true,
        };
        let mut config = Config::default();
        config.osd.enabled = false;
        assert!(osd_check(&config, &everything).is_none(), "OSD disabled");

        config.osd.enabled = true;
        config.osd.frontend = OsdFrontend::Auto;
        assert_eq!(
            osd_check(&config, &everything).unwrap().severity,
            Severity::Ok
        );

        let nothing = FakeOsd {
            bins: &[],
            on_path: &[],
            wayland: true,
        };
        assert_eq!(
            osd_check(&config, &nothing).unwrap().severity,
            Severity::Warn
        );

        // auto falls back to native without a display: works, no warning.
        let native_only = FakeOsd {
            bins: &["voxtype-osd", "voxtype-osd-native"],
            on_path: &[],
            wayland: false,
        };
        assert_eq!(
            osd_check(&config, &native_only).unwrap().severity,
            Severity::Ok
        );

        // Explicit gtk4 missing, native present: works, with a warning.
        config.osd.frontend = OsdFrontend::Gtk4;
        assert_eq!(
            osd_check(&config, &native_only).unwrap().severity,
            Severity::Warn
        );

        // Explicit Quickshell without qs.
        config.osd.frontend = OsdFrontend::Quickshell;
        let qs_launcher_only = FakeOsd {
            bins: &["voxtype-osd", "voxtype-osd-quickshell"],
            on_path: &[],
            wayland: true,
        };
        let check = osd_check(&config, &qs_launcher_only).unwrap();
        assert_eq!(check.severity, Severity::Warn);
        assert!(check.message.contains("qs"));
    }

    #[test]
    fn skill_check_lists_stale_agents_as_a_warning() {
        use crate::setup::skill::{State, Target};
        assert!(skill_check(&[]).is_none());
        let check = skill_check(&[
            (Target::Claude, State::Outdated),
            (Target::Agents, State::NotInstalled),
        ])
        .unwrap();
        assert_eq!(check.severity, Severity::Warn);
        assert!(check.message.contains("Claude Code: has an outdated"));
        assert!(check.message.contains("not installed"));
        assert!(check.fix.unwrap().contains("voxtype setup skill"));
    }

    #[test]
    fn meeting_check_needs_pulse_tools_for_loopback() {
        let mut config = Config::default();
        assert!(meeting_check(&config, |_| false, None).is_none());
        config.meeting.enabled = true;
        config.meeting.audio.loopback_device = "auto".into();
        let check = meeting_check(&config, |t| t == "parec", None).unwrap();
        assert_eq!(check.severity, Severity::Warn);
        assert!(check.message.contains("pactl"));
        assert_eq!(
            meeting_check(&config, |_| true, None).unwrap().severity,
            Severity::Ok
        );
        config.meeting.audio.loopback_device = "disabled".into();
        assert_eq!(
            meeting_check(&config, |_| false, None).unwrap().severity,
            Severity::Ok
        );
    }

    #[test]
    fn audio_device_matching_follows_the_daemon() {
        let devices: Vec<String> = [
            "default",
            "pipewire",
            "alsa_input.usb-Blue_Yeti-00.analog-stereo",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            audio_device_check("default", Some(&devices)).severity,
            Severity::Ok
        );
        assert_eq!(
            audio_device_check("blue_yeti", Some(&devices)).severity,
            Severity::Ok
        );
        assert_eq!(
            audio_device_check("Rode", Some(&devices)).severity,
            Severity::Error
        );
        assert_eq!(
            audio_device_check("default", Some(&["default".to_string()])).severity,
            Severity::Error
        );
        assert_eq!(audio_device_check("default", None).severity, Severity::Warn);
    }

    #[test]
    fn install_fixes_name_this_distros_package_manager() {
        let config = Config::default();
        let fedora = Some(Distro::Fedora);

        let fix = |check: Check| check.fix.unwrap();
        let x11 = fix(output_check(
            &chain(DisplayServer::X11, &[]),
            &config,
            fedora,
        ));
        assert!(x11.contains("sudo dnf install ydotool"), "{x11}");
        assert!(!x11.contains("pacman"), "{x11}");
        let wayland = fix(output_check(
            &chain(DisplayServer::Wayland, &[]),
            &config,
            fedora,
        ));
        assert!(wayland.contains("sudo dnf install wtype"), "{wayland}");

        let notify = fix(notification_check(false, None, Some(Distro::Debian)));
        assert!(
            notify.contains("sudo apt install libnotify-bin"),
            "{notify}"
        );

        let mut meeting = Config::default();
        meeting.meeting.enabled = true;
        meeting.meeting.audio.loopback_device = "auto".into();
        let pulse = fix(meeting_check(&meeting, |_| false, fedora).unwrap());
        assert!(
            pulse.contains("sudo dnf install pulseaudio-utils"),
            "{pulse}"
        );

        let vulkan = fix(gpu_check(
            Some("voxtype-vulkan"),
            TranscriptionEngine::Whisper,
            None,
            false,
            fedora,
        )
        .unwrap());
        assert!(
            vulkan.contains("sudo dnf install vulkan-loader"),
            "{vulkan}"
        );
    }

    #[test]
    fn install_fixes_stay_neutral_on_an_unknown_distro() {
        let check = output_check(&chain(DisplayServer::X11, &[]), &Config::default(), None);
        let fix = check.fix.unwrap();
        assert!(
            fix.contains("install ydotool with your package manager"),
            "{fix}"
        );
        assert!(!fix.contains("sudo"), "{fix}");
    }

    #[test]
    fn gpu_check_reports_missing_provider_libs() {
        let check = gpu_check(
            Some("voxtype-onnx-migraphx"),
            TranscriptionEngine::Parakeet,
            Some(vec!["libmigraphx_c.so.3".into()]),
            false,
            None,
        )
        .unwrap();
        assert_eq!(check.severity, Severity::Error);
        assert!(check.fix.unwrap().contains("migraphx"));

        assert!(gpu_check(None, TranscriptionEngine::Whisper, None, false, None).is_none());
        assert_eq!(
            gpu_check(
                Some("voxtype-vulkan"),
                TranscriptionEngine::Whisper,
                None,
                false,
                None
            )
            .unwrap()
            .severity,
            Severity::Error
        );
        assert_eq!(
            gpu_check(
                Some("voxtype-vulkan"),
                TranscriptionEngine::Whisper,
                None,
                true,
                None
            )
            .unwrap()
            .severity,
            Severity::Ok
        );
        // CPU variants have nothing to check.
        assert!(gpu_check(
            Some("voxtype-avx2"),
            TranscriptionEngine::Whisper,
            None,
            true,
            None
        )
        .is_none());
    }

    #[test]
    fn systemd_unit_states() {
        let parse = |s: &str| UnitState::parse(s);
        let not_found = parse("LoadState=not-found\nActiveState=inactive\nUnitFileState=\n");
        assert_eq!(systemd_unit_check(&not_found, true).severity, Severity::Ok);
        assert_eq!(
            systemd_unit_check(&not_found, false).severity,
            Severity::Warn
        );

        let active = parse("LoadState=loaded\nActiveState=active\nUnitFileState=enabled\n");
        assert_eq!(systemd_unit_check(&active, true).severity, Severity::Ok);

        let failed = parse("LoadState=loaded\nActiveState=failed\nUnitFileState=enabled\n");
        assert_eq!(systemd_unit_check(&failed, false).severity, Severity::Error);

        let disabled = parse("LoadState=loaded\nActiveState=active\nUnitFileState=disabled\n");
        assert_eq!(systemd_unit_check(&disabled, true).severity, Severity::Warn);

        let inactive = parse("LoadState=loaded\nActiveState=inactive\nUnitFileState=enabled\n");
        assert_eq!(
            systemd_unit_check(&inactive, false).severity,
            Severity::Warn
        );
        assert_eq!(systemd_unit_check(&inactive, true).severity, Severity::Ok);
    }

    fn report(checks: Vec<Check>) -> Report {
        Report {
            checks,
            legacy_artifacts: Vec::new(),
        }
    }

    #[test]
    fn legacy_artifacts_check_distinguishes_active_shim_from_inert_binaries() {
        use super::super::legacy_cleanup::{ArtifactKind, LegacyArtifact, LegacyReport};
        assert_eq!(
            legacy_artifacts_check(&LegacyReport::default()).severity,
            Severity::Ok
        );
        let inert = LegacyReport {
            artifacts: vec![LegacyArtifact {
                kind: ArtifactKind::LegacyBinary,
                path: PathBuf::from("/usr/lib/voxtype/voxtype-avx2"),
                detail: "stale".into(),
                writable_by_user: false,
                safe_auto_fix: false,
                remediation_command: "sudo rm -f /usr/lib/voxtype/voxtype-avx2".into(),
                owned_by_package: None,
            }],
        };
        assert_eq!(legacy_artifacts_check(&inert).severity, Severity::Warn);

        let active = LegacyReport {
            artifacts: vec![LegacyArtifact {
                kind: ArtifactKind::SystemdUnit,
                path: PathBuf::from("/home/u/.config/systemd/user/voxtype.service"),
                detail: "stale".into(),
                writable_by_user: true,
                safe_auto_fix: true,
                remediation_command: "voxtype setup migrate --cleanup-binaries --yes".into(),
                owned_by_package: None,
            }],
        };
        assert_eq!(legacy_artifacts_check(&active).severity, Severity::Error);
    }

    #[test]
    fn kwin_type_check_reports_kde_wayland_status() {
        let mut cfg = Config::default();
        assert!(kwin_type_check(&cfg, false, false).is_none());
        let warn = kwin_type_check(&cfg, true, false).unwrap();
        assert_eq!(warn.severity, Severity::Warn);
        let ok = kwin_type_check(&cfg, true, true).unwrap();
        assert_eq!(ok.severity, Severity::Ok);
        cfg.output.driver_order = Some(vec![crate::config::OutputDriver::KwinType]);
        let err = kwin_type_check(&cfg, true, false).unwrap();
        assert_eq!(err.severity, Severity::Error);
    }

    #[test]
    fn wl_ime_type_check_reports_installed_and_configured_states() {
        let mut cfg = Config::default();
        assert!(wl_ime_type_check(&cfg, true, false).is_none());
        assert!(wl_ime_type_check(&cfg, false, true).is_none());

        let installed = wl_ime_type_check(&cfg, true, true).unwrap();
        assert_eq!(installed.severity, Severity::Ok);
        assert!(installed.message.contains("opt in"));

        cfg.output.driver_order = Some(vec![
            crate::config::OutputDriver::WlImeType,
            crate::config::OutputDriver::Clipboard,
        ]);
        assert_eq!(
            wl_ime_type_check(&cfg, true, true).unwrap().severity,
            Severity::Ok
        );
        assert_eq!(
            wl_ime_type_check(&cfg, true, false).unwrap().severity,
            Severity::Error
        );
        assert_eq!(
            wl_ime_type_check(&cfg, false, true).unwrap().severity,
            Severity::Error
        );
    }

    #[test]
    fn startup_notification_groups_errors_only() {
        let r = report(vec![
            Check::ok("a.ok", "fine"),
            Check::warn("b.warn", "meh", "do x"),
        ]);
        assert!(startup_notification(&r).is_none());

        let r = report(vec![
            Check::error("osd.frontend", "OSD broken", "Install the OSD"),
            Check::warn("b.warn", "meh", "do x"),
            Check::error("output.method", "No output", "Install wtype"),
        ]);
        let (title, body) = startup_notification(&r).unwrap();
        assert_eq!(title, "Voxtype: 2 problems need attention");
        assert!(body.contains("OSD broken"));
        assert!(body.contains("Install the OSD"));
        assert!(body.contains("No output"));
        assert!(
            !body.contains("meh"),
            "warnings stay out of the notification"
        );
        assert!(body.ends_with("Run `voxtype doctor` for details."));
    }

    #[test]
    fn model_and_vad_errors_are_left_to_their_own_notifications() {
        let r = report(vec![
            Check::error("transcription.model", "model missing", "download it"),
            Check::error("vad.model", "VAD missing", "voxtype setup vad"),
        ]);
        assert!(startup_notification(&r).is_none());
        assert_eq!(
            marker_action(None, &notifiable_errors(&r)),
            MarkerAction::Clear
        );

        let r = report(vec![
            Check::error("transcription.model", "model missing", "download it"),
            Check::error("vad.model", "VAD missing", "voxtype setup vad"),
            Check::error("output.method", "No output", "Install wtype"),
        ]);
        let (title, body) = startup_notification(&r).unwrap();
        assert_eq!(title, "Voxtype: 1 problem needs attention");
        assert!(body.contains("No output"));
        assert!(!body.contains("model missing") && !body.contains("VAD missing"));
    }

    #[test]
    fn marker_notifies_once_per_distinct_failure_set() {
        let vad = Check::error("vad.model", "VAD missing", "fix");
        let out = Check::error("output.method", "No output", "fix");

        // First failure notifies and records the sorted ids.
        assert_eq!(
            marker_action(None, &[&vad, &out]),
            MarkerAction::Notify("output.method,vad.model".into())
        );
        // A restart with the same failures, in any order, stays quiet.
        assert_eq!(
            marker_action(Some("output.method,vad.model\n"), &[&out, &vad]),
            MarkerAction::Keep
        );
        // A changed set notifies again.
        assert_eq!(
            marker_action(Some("output.method,vad.model"), &[&vad]),
            MarkerAction::Notify("vad.model".into())
        );
        // A clean start clears the marker.
        assert_eq!(marker_action(Some("vad.model"), &[]), MarkerAction::Clear);
    }

    #[test]
    fn text_rendering_marks_and_fixes() {
        let r = report(vec![
            Check::ok("system.cpu", "CPU ok"),
            Check::warn("output.method", "clipboard only", "Install wtype"),
            Check::error("vad.model", "VAD missing", "Run: voxtype setup vad"),
        ]);
        let text = render_text(&r, false);
        assert!(text.contains("  ✓ CPU ok"));
        assert!(text.contains("  ! clipboard only\n      Fix: Install wtype"));
        assert!(text.contains("  ✗ VAD missing\n      Fix: Run: voxtype setup vad"));
        assert!(text.contains("✗ Some checks failed."));
        assert!(!text.contains('\x1b'));

        let ok = render_text(&report(vec![Check::ok("system.cpu", "CPU ok")]), false);
        assert!(ok.contains("✓ All checks passed!"));
    }

    #[test]
    fn json_rendering_is_machine_readable() {
        let r = report(vec![
            Check::ok("system.cpu", "CPU ok"),
            Check::error("vad.model", "VAD missing", "Run: voxtype setup vad"),
        ]);
        let v: serde_json::Value = serde_json::from_str(&render_json(&r)).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(v["errors"], 1);
        assert_eq!(v["checks"][0]["severity"], "ok");
        assert!(v["checks"][0].get("fix").is_none());
        assert_eq!(v["checks"][1]["id"], "vad.model");
        assert_eq!(v["checks"][1]["fix"], "Run: voxtype setup vad");
    }

    #[test]
    fn omarchy_checks_report_the_four_lines() {
        // Not Omarchy and not chosen: nothing to say.
        assert!(omarchy_checks(&OmarchyObservation::default()).is_empty());

        let healthy = OmarchyObservation {
            detected: true,
            used_by: vec!["[meeting.summary] backend"],
            model: Some(Ok("qwen at http://127.0.0.1:11435/v1".into())),
            key: Some(Ok(PathBuf::from("/home/u/.config/omarchy/agent-local/key"))),
            endpoint: Some(Ok(())),
        };
        let checks = omarchy_checks(&healthy);
        let ids: Vec<&str> = checks.iter().map(|c| c.id).collect();
        assert_eq!(
            ids,
            [
                "omarchy.detected",
                "omarchy.model",
                "omarchy.key",
                "omarchy.endpoint"
            ]
        );
        assert!(checks.iter().all(|c| c.severity == Severity::Ok));
        assert_eq!(heading("omarchy.model"), "Omarchy local AI");

        // Chosen but nothing running: a warning that says how to start one.
        let stopped = OmarchyObservation {
            model: Some(Err("No Omarchy text model is running".into())),
            endpoint: None,
            ..healthy.clone()
        };
        let model = omarchy_checks(&stopped)
            .into_iter()
            .find(|c| c.id == "omarchy.model")
            .unwrap();
        assert_eq!(model.severity, Severity::Warn);
        assert!(model.fix.unwrap().contains("omarchy models start"));

        // Not chosen: a stopped model is no problem.
        let unused = OmarchyObservation {
            used_by: Vec::new(),
            ..stopped
        };
        assert!(omarchy_checks(&unused)
            .iter()
            .all(|c| c.severity == Severity::Ok));

        // Chosen without Omarchy: an error.
        let missing = OmarchyObservation {
            detected: false,
            used_by: vec!["[output.post_process] backend"],
            ..Default::default()
        };
        let checks = omarchy_checks(&missing);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].severity, Severity::Error);
    }

    #[test]
    fn gguf_backend_the_worker_lacks_is_an_error_with_a_fix() {
        let mismatch = super::super::variant_check::GgufBackendMismatch {
            section: "cohere",
            requested: "vulkan".to_string(),
            worker: "voxtype-gguf-worker-avx512".to_string(),
            worker_gpu_backends: &[],
        };
        let switch = || super::super::install_hint::Hint::Switch {
            command: "sudo voxtype setup gpu --enable",
        };
        let check = gguf_backend_check(Some(&mismatch), "cohere", switch);
        assert_eq!(check.id, "binary.gguf_backend");
        assert_eq!(check.severity, Severity::Error);
        assert!(
            check.message.contains("runs on the CPU only"),
            "{}",
            check.message
        );
        let fix = check.fix.unwrap();
        assert!(fix.contains("cohere.gguf_backend auto"), "{fix}");
        assert!(fix.contains("sudo voxtype setup gpu --enable"), "{fix}");

        let ok = gguf_backend_check(None, "cohere", || unreachable!());
        assert_eq!(ok.severity, Severity::Ok);
        assert!(ok.message.contains("cohere.gguf_backend"));
    }

    #[test]
    fn the_cloud_engine_needs_no_local_model() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            engine: TranscriptionEngine::VoxtypeCloud,
            voxtype_cloud: Some(crate::config::VoxtypeCloudConfig::default()),
            ..Config::default()
        };
        assert_eq!(
            engine_model_check(&config, dir.path(), false).severity,
            Severity::Ok
        );
    }

    #[test]
    fn a_bridged_missing_model_is_a_warning_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.set_model_for(
            TranscriptionEngine::Whisper,
            &dir.path().join("absent.bin").display().to_string(),
        );
        assert_eq!(
            engine_model_check(&config, dir.path(), false).severity,
            Severity::Error
        );
        config.voxtype_cloud = Some(crate::config::VoxtypeCloudConfig {
            bridge: true,
            ..Default::default()
        });
        let check = engine_model_check(&config, dir.path(), false);
        assert_eq!(check.severity, Severity::Warn);
        assert!(check.message.contains("Voxtype Cloud"), "{}", check.message);
    }

    #[test]
    fn cloud_checks_refuse_an_endpoint_that_was_not_allowed() {
        let config = |endpoint: Option<&str>, allow: bool| Config {
            engine: TranscriptionEngine::VoxtypeCloud,
            voxtype_cloud: Some(crate::config::VoxtypeCloudConfig {
                endpoint: endpoint.map(str::to_string),
                allow_custom_endpoint: allow,
                ..Default::default()
            }),
            ..Config::default()
        };
        let endpoint = |c: &Config| {
            voxtype_cloud_checks(c)
                .into_iter()
                .find(|check| check.id == "cloud.endpoint")
        };
        assert!(
            endpoint(&config(None, false)).is_none(),
            "the default is fine"
        );
        let refused = endpoint(&config(Some("https://cloud.example"), false)).unwrap();
        assert_eq!(refused.severity, Severity::Error);
        assert!(
            refused.message.contains("allow_custom_endpoint"),
            "{}",
            refused.message
        );
        let allowed = endpoint(&config(Some("https://cloud.example"), true)).unwrap();
        assert_eq!(allowed.severity, Severity::Warn);
        assert!(
            allowed.message.contains("cloud.example"),
            "{}",
            allowed.message
        );
    }

    #[test]
    fn cloud_checks_explain_the_device_id_and_the_key() {
        use std::os::unix::fs::PermissionsExt;
        assert!(
            voxtype_cloud_checks(&Config::default()).is_empty(),
            "silent unless the cloud is used"
        );

        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("key");
        let config = Config {
            engine: TranscriptionEngine::VoxtypeCloud,
            voxtype_cloud: Some(crate::config::VoxtypeCloudConfig {
                license_key_file: Some(key.display().to_string()),
                ..Default::default()
            }),
            ..Config::default()
        };
        let find =
            |checks: &[Check], id: &str| checks.iter().find(|c| c.id == id).cloned().unwrap();
        let checks = voxtype_cloud_checks(&config);
        assert!(checks.iter().any(|c| c.id == "cloud.device_id"));
        if let Some(device) = checks
            .iter()
            .find(|c| c.id == "cloud.device_id" && c.severity == Severity::Ok)
        {
            assert!(device.message.contains("no hostname"), "{}", device.message);
        }
        let missing = find(&checks, "cloud.license_key");
        assert_eq!(missing.severity, Severity::Error);
        assert!(missing.fix.unwrap().contains("voxtype cloud trial"));

        std::fs::write(
            &key,
            "vxtrial1_0123456789abcdef0123456789abcdef_k3y5ecretk3y5ecretk3y5ecretk3y5ecretk3y5ecr\n",
        )
        .unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            find(&voxtype_cloud_checks(&config), "cloud.license_key").severity,
            Severity::Ok
        );
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
        let loose = find(&voxtype_cloud_checks(&config), "cloud.license_key");
        assert_eq!(loose.severity, Severity::Error);
        assert!(loose.message.contains("chmod 600"), "{}", loose.message);
    }

    #[test]
    fn advisor_check_surfaces_open_optimization_tips_cleanly() {
        use crate::advisor::{
            AdvisorReport, Category, Confidence, ConfiguredSummary, DetectedEnvironment,
            Suggestion, SuggestionStatus, VerifiedAcceleration, SCHEMA_VERSION,
        };

        let make_report = |suggestions: Vec<Suggestion>| AdvisorReport {
            schema: SCHEMA_VERSION,
            healthy: suggestions
                .iter()
                .all(|s| s.status != SuggestionStatus::Open),
            config_path: None,
            effective_settings: Vec::new(),
            configured: ConfiguredSummary::from_config(&Config::default()),
            detected: DetectedEnvironment {
                display_server: "Wayland".into(),
                desktop: Some("Hyprland".into()),
                cpu_avx2: true,
                cpu_avx512: false,
                gpu_nvidia: false,
                gpu_amd: true,
                gpu_intel: false,
                vulkan_runtime_available: true,
                vulkan_blocker: None,
                intel_npu_detected: false,
                hexagon_npu_detected: false,
                hexagon_npu_issue: None,
                total_memory_mb: Some(16_384),
                available_memory_mb: Some(10_000),
                available_drivers: vec!["wtype".into(), "wl-copy".into()],
                installed_drivers: vec!["wtype".into(), "wl-copy".into()],
                probe_failures: Vec::new(),
            },
            verified_acceleration: VerifiedAcceleration::unknown_not_running(),
            benchmark: None,
            suggestions,
            dismissed_count: 0,
            undo_available: None,
        };

        let make_tip = |id: &str, title: &str, status: SuggestionStatus| Suggestion {
            id: id.into(),
            category: Category::Output,
            title: title.into(),
            summary: title.into(),
            evidence: Vec::new(),
            evidence_fingerprint: "abc".into(),
            benefit: "faster".into(),
            downside: "none".into(),
            confidence: Confidence::High,
            is_estimate: false,
            prerequisites: Vec::new(),
            download_bytes: 0,
            license: None,
            restart_required: true,
            applicable: true,
            unavailable_reason: None,
            changes: Vec::new(),
            status,
        };

        // Healthy report -> Ok check, no fix line
        let ok = advisor_check(&make_report(Vec::new()));
        assert_eq!(ok.id, "advisor.recommendations");
        assert_eq!(ok.severity, Severity::Ok);
        assert_eq!(ok.fix, None);
        assert_eq!(heading(ok.id), "Optimization tips");

        // Dismissed-only suggestions -> still Ok
        let dismissed_only = advisor_check(&make_report(vec![make_tip(
            "vad.silence-trim",
            "Enable VAD",
            SuggestionStatus::Dismissed,
        )]));
        assert_eq!(dismissed_only.severity, Severity::Ok);

        // Open suggestions -> Warn (never Error) pointing to voxtype advise / Settings → Health
        let tips = advisor_check(&make_report(vec![
            make_tip(
                "output.high-type-delay",
                "Remove typing delay",
                SuggestionStatus::Open,
            ),
            make_tip("vad.silence-trim", "Enable VAD", SuggestionStatus::Open),
            make_tip(
                "whisper.context-window",
                "Enable context window",
                SuggestionStatus::Open,
            ),
            make_tip(
                "cloud.opus-upload",
                "Use Opus uploads",
                SuggestionStatus::Open,
            ),
        ]));
        assert_eq!(tips.severity, Severity::Warn);
        assert!(tips.message.contains("4 optimization tips available"));
        assert!(tips.message.contains("Remove typing delay"));
        assert!(tips.message.contains("(+1 more)"));
        let fix = tips.fix.as_deref().unwrap();
        assert!(fix.contains("voxtype advise"), "{fix}");
        assert!(fix.contains("Settings → Health"), "{fix}");

        // Rendered text includes the "Optimization tips:" heading
        let rendered = render_text(
            &Report {
                checks: vec![tips],
                legacy_artifacts: Vec::new(),
            },
            false,
        );
        assert!(rendered.contains("\nOptimization tips:\n"), "{rendered}");
        assert!(rendered.contains("All checks passed!"), "{rendered}");
    }

    #[test]
    fn output_check_for_compositor_recommends_portal_on_gnome_kde_without_typers() {
        let config = Config::default();
        // Simulates Scope::Startup on GNOME/KDE Wayland: portal.available is false,
        // no CLI typers installed, no clipboard.
        let status_none =
            super::super::build_output_chain(DisplayServer::Wayland, false, |_| None, true);
        let check_none =
            output_check_for_compositor(&status_none, &config, Some(Distro::FedoraAtomic), false);
        assert_eq!(check_none.severity, Severity::Error);
        let fix_none = check_none.fix.as_deref().unwrap();
        assert!(
            fix_none.contains("[output] driver_order = [\"portal\"]"),
            "{fix_none}"
        );
        assert!(
            fix_none.contains("voxtype config set output.driver_order \"portal\""),
            "{fix_none}"
        );
        assert!(!fix_none.contains("wtype"), "{fix_none}");

        // Clipboard-only (wl-copy) on GNOME/KDE Wayland also recommends portal.
        let status_clip = super::super::build_output_chain(
            DisplayServer::Wayland,
            false,
            |t| (t == "wl-copy").then(|| "/usr/bin/wl-copy".to_string()),
            true,
        );
        let check_clip =
            output_check_for_compositor(&status_clip, &config, Some(Distro::FedoraAtomic), false);
        assert_eq!(check_clip.severity, Severity::Warn);
        let fix_clip = check_clip.fix.as_deref().unwrap();
        assert!(
            fix_clip.contains("[output] driver_order = [\"portal\"]"),
            "{fix_clip}"
        );

        // On FedoraAtomic with wlroots compositor (compositor_supports_wtype == true),
        // emits rpm-ostree install wtype.
        let check_wlroots =
            output_check_for_compositor(&status_none, &config, Some(Distro::FedoraAtomic), true);
        assert_eq!(check_wlroots.severity, Severity::Error);
        assert!(
            check_wlroots
                .fix
                .as_deref()
                .unwrap()
                .contains("rpm-ostree install wtype"),
            "{:?}",
            check_wlroots.fix
        );
    }

    #[test]
    fn selinux_appimage_check_flags_outside_local_bin_including_renamed() {
        let home = Path::new("/home/alice");
        // Enforcing + .AppImage outside ~/.local/bin -> Warn with 203/EXEC fix.
        let check = selinux_appimage_check(
            Some(Path::new(
                "/home/alice/Downloads/voxtype-2.0.0-x86_64.AppImage",
            )),
            true,
            Some(home),
            None,
            true,
        )
        .expect("should warn");
        assert_eq!(check.id, "service.selinux");
        assert_eq!(heading(check.id), "Service");
        assert_eq!(check.severity, Severity::Warn);
        assert!(check.message.contains("203/EXEC"), "{}", check.message);
        let fix = check.fix.as_deref().unwrap();
        assert!(fix.contains("mkdir -p ~/.local/bin"), "{fix}");
        assert!(
            fix.contains("restorecon -v ~/.local/bin/voxtype.AppImage"),
            "{fix}"
        );
        assert!(fix.contains("voxtype setup systemd"), "{fix}");

        // Renamed AppImage (no .AppImage suffix) still caught via is_appimage = true.
        let renamed = selinux_appimage_check(
            Some(Path::new("/home/alice/Downloads/voxtype")),
            true,
            Some(home),
            None,
            true,
        );
        assert!(renamed.is_some());

        // Inside ~/.local/bin -> Ok (None).
        assert!(selinux_appimage_check(
            Some(Path::new("/home/alice/.local/bin/voxtype.AppImage")),
            true,
            Some(home),
            None,
            true,
        )
        .is_none());

        // Inside XDG_BIN_HOME -> Ok (None).
        assert!(selinux_appimage_check(
            Some(Path::new("/home/alice/bin/voxtype.AppImage")),
            true,
            Some(home),
            Some(Path::new("/home/alice/bin")),
            true,
        )
        .is_none());

        // Not enforcing -> None.
        assert!(selinux_appimage_check(
            Some(Path::new("/home/alice/Downloads/voxtype.AppImage")),
            true,
            Some(home),
            None,
            false,
        )
        .is_none());

        // Not an AppImage -> None.
        assert!(selinux_appimage_check(
            Some(Path::new("/usr/bin/voxtype")),
            false,
            Some(home),
            None,
            true,
        )
        .is_none());
    }

    #[test]
    fn output_check_accepts_macos_paste_mode_with_pbcopy() {
        let mut config = Config::default();
        config.output.mode = OutputMode::Paste;
        let status = chain(DisplayServer::MacOS, &["osascript", "pbcopy"]);
        let check = output_check(&status, &config, None);
        assert_eq!(check.severity, Severity::Ok);
        assert_eq!(check.message, "Output method: paste");
    }

    #[test]
    fn macos_accessibility_check_reports_tcc_and_homebrew_mismatch() {
        // Trusted -> Ok
        let ok = macos_accessibility_check(
            true,
            Some(Path::new(
                "/Applications/Voxtype.app/Contents/MacOS/voxtype-bin",
            )),
            OutputMode::Paste,
            true,
        )
        .unwrap();
        assert_eq!(ok.severity, Severity::Ok);

        // Untrusted via Homebrew CLI -> Error with terminal + tccutil remediation
        let brew = macos_accessibility_check(
            false,
            Some(Path::new("/opt/homebrew/bin/voxtype")),
            OutputMode::Paste,
            false,
        )
        .unwrap();
        assert_eq!(brew.severity, Severity::Error);
        assert!(brew.message.contains("/opt/homebrew/bin/voxtype"));
        let fix = brew.fix.unwrap();
        assert!(fix.contains("terminal"), "{fix}");
        assert!(
            fix.contains("tccutil reset Accessibility io.voxtype.daemon"),
            "{fix}"
        );

        // Clipboard-only with built-in hotkey disabled needs no Accessibility
        assert!(macos_accessibility_check(false, None, OutputMode::Clipboard, false).is_none());
        assert!(macos_accessibility_check(false, None, OutputMode::File, false).is_none());
    }

    #[test]
    fn macos_hotkey_check_warns_on_insert_and_recommends_alternatives() {
        assert!(macos_hotkey_check(false, "INSERT").is_none());

        let insert = macos_hotkey_check(true, "INSERT").unwrap();
        assert_eq!(insert.severity, Severity::Warn);
        assert_eq!(heading(insert.id), "Input");
        assert!(insert.message.contains("INSERT"), "{}", insert.message);
        let fix = insert.fix.unwrap();
        assert!(fix.contains("F13-F20"), "{fix}");
        assert!(fix.contains("FN"), "{fix}");
        assert!(fix.contains("Logitech MX Keys"), "{fix}");
        assert!(fix.contains("voxtype record toggle"), "{fix}");

        let scroll = macos_hotkey_check(true, "SCROLLLOCK").unwrap();
        assert_eq!(scroll.severity, Severity::Warn);

        let f24 = macos_hotkey_check(true, "F24").unwrap();
        assert_eq!(f24.severity, Severity::Warn);

        let f13 = macos_hotkey_check(true, "F13").unwrap();
        assert_eq!(f13.severity, Severity::Ok);

        let fn_key = macos_hotkey_check(true, "FN").unwrap();
        assert_eq!(fn_key.severity, Severity::Ok);
    }

    #[test]
    fn hexagon_npu_check_covers_absent_blocked_requested_and_ready() {
        use super::super::npu::{DeviceNodeState, HexagonNpuStatus, RemoteprocState};

        let absent = HexagonNpuStatus {
            detected: false,
            soc: None,
            fastrpc_node: None,
            fastrpc_state: DeviceNodeState::Missing,
            dma_heap_state: DeviceNodeState::Missing,
            remoteproc: RemoteprocState::Missing,
            libcdsprpc_loaded: false,
            dsp_arch: None,
            skel_available: false,
            skel_path: None,
            auto_eligible: false,
            proven_usable: false,
        };
        let mut cfg = Config::default();
        assert!(hexagon_npu_check(&cfg, &absent).is_none());

        cfg.inference.device = Some("hexagon".to_string());
        let missing_err = hexagon_npu_check(&cfg, &absent).unwrap();
        assert_eq!(missing_err.severity, Severity::Error);
        assert_eq!(heading(missing_err.id), "Binary and GPU");

        let blocked = HexagonNpuStatus {
            detected: true,
            soc: Some("Snapdragon X Elite (X1E80100)".to_string()),
            fastrpc_node: Some(PathBuf::from("/dev/fastrpc-cdsp")),
            fastrpc_state: DeviceNodeState::Present,
            dma_heap_state: DeviceNodeState::Present,
            remoteproc: RemoteprocState::Running("cdsp".to_string()),
            libcdsprpc_loaded: false,
            dsp_arch: Some(73),
            skel_available: true,
            skel_path: None,
            auto_eligible: false,
            proven_usable: false,
        };
        let blocked_err = hexagon_npu_check(&cfg, &blocked).unwrap();
        assert_eq!(blocked_err.severity, Severity::Error);
        assert!(blocked_err.message.contains("libcdsprpc.so"));

        cfg.inference.device = None;
        let blocked_warn = hexagon_npu_check(&cfg, &blocked).unwrap();
        assert_eq!(blocked_warn.severity, Severity::Warn);

        let mut ready = blocked;
        ready.libcdsprpc_loaded = true;
        let ok = hexagon_npu_check(&cfg, &ready).unwrap();
        assert_eq!(ok.severity, Severity::Ok);
        assert!(ok.message.contains("HVX v73"));
    }
}
