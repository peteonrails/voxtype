//! The first run, with no model on disk and no cloud set up (1.4.0).
//!
//! Installing voxtype downloads no model. When the daemon finds nothing it
//! can dictate with, neither a usable local model nor a cloud engine, it
//! asks once, in one notification with two actions:
//!
//! - **Download a model**: the recommended model for this machine, fetched
//!   in the background with progress, then made the local setup.
//! - **Use the cloud**: opens the settings (the Omarchy panel when it is
//!   there, else `voxtype configure`) on the cloud setup.
//!
//! `voxtype setup first-run` gives settings surfaces the same answer and the
//! same download, so every surface shows one choice.

use serde::Serialize;

use crate::config::{Config, DictationSource, TranscriptionEngine};

/// The model "Download a model" fetches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recommendation {
    pub engine: String,
    pub model: String,
    /// Bytes to download; 0 when the size is unknown or already on disk.
    pub download_bytes: u64,
    pub reason: String,
}

/// What `voxtype setup first-run --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FirstRunStatus {
    /// Nothing to dictate with: show the first-run choice.
    pub needs_choice: bool,
    /// The local setup's model is on disk.
    pub local_model_ready: bool,
    /// A cloud engine is set up.
    pub cloud_configured: bool,
    pub recommended: Recommendation,
}

/// What the machine can run, so the recommendation is testable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hardware {
    /// This binary runs Parakeet GGUF models (compiled in, worker present).
    pub parakeet_gguf: bool,
    /// This binary runs Whisper on a GPU (Vulkan, CUDA, ROCm, Metal) and
    /// the machine has one it can use.
    pub whisper_gpu: bool,
    pub avx2: bool,
    pub avx512: bool,
}

impl Hardware {
    pub fn detect() -> Self {
        let capabilities = crate::model_selection::BackendCapabilities::compiled();
        Self {
            parakeet_gguf: capabilities.parakeet_gguf
                && crate::model_upgrade::gguf_worker_available(),
            whisper_gpu: usable_whisper_gpu(),
            avx2: crate::cpu::cpu_has_avx2(),
            avx512: crate::cpu::cpu_has_avx512f(),
        }
    }
}

/// Whether this machine has a GPU that `voxasr` Vulkan can run on.
fn usable_whisper_gpu() -> bool {
    let gpus = crate::setup::binary::detect_gpus();
    gpus.nvidia || gpus.amd || gpus.intel
}

/// Default local model for new installations on supported European languages
/// (486 MB Q4_K_M quantization of Parakeet Ultra, 25 European languages).
pub const DEFAULT_NEW_INSTALL_MODEL: &str = "parakeet-ultra-Q4_K_M.gguf";

/// The 25 European languages Parakeet Ultra transcribes.
const ULTRA_LANGUAGES: &[&str] = &[
    "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
];

/// The model to download for `language` (the declared dictation language,
/// `None` when not declared) on `hardware`.
///
/// Parakeet Ultra Q4_K_M (486 MB) when this binary runs Parakeet GGUF and the
/// language is one of its 25 European languages. Otherwise Whisper sized to
/// the hardware, as `voxtype info variants` and the configure screen recommend
/// it: large-v3-turbo with a usable GPU, small on a CPU with AVX2 (AVX-512
/// included: a first download stays small), base without AVX2. English or
/// undeclared gets the `.en` model below large.
pub fn recommend_for(hardware: Hardware, language: Option<&str>) -> Recommendation {
    let base = language.map(|code| {
        code.split(['-', '_'])
            .next()
            .unwrap_or(code)
            .to_ascii_lowercase()
    });
    let ultra_language = base
        .as_deref()
        .is_none_or(|code| ULTRA_LANGUAGES.contains(&code));
    if hardware.parakeet_gguf && ultra_language {
        let model = DEFAULT_NEW_INSTALL_MODEL;
        return Recommendation {
            engine: TranscriptionEngine::Parakeet.name().to_string(),
            model: model.to_string(),
            download_bytes: crate::setup::model::find_gguf_model(model).map_or(0, |m| m.size),
            reason: "Parakeet Ultra (Q4_K_M): fast and accurate on this machine (~486 MB), \
                     English and 24 more European languages."
                .to_string(),
        };
    }
    let english = base.as_deref().is_none_or(|code| code == "en");
    let (size, reason) = if hardware.whisper_gpu {
        (
            "large-v3-turbo",
            "GPU build: large-v3-turbo runs in real time.",
        )
    } else if hardware.avx2 || hardware.avx512 {
        (
            "small",
            "No GPU to use: small keeps dictation quick on the CPU.",
        )
    } else {
        ("base", "No AVX2: base is the size that stays responsive.")
    };
    let model = if english && size != "large-v3-turbo" {
        format!("{size}.en")
    } else {
        size.to_string()
    };
    Recommendation {
        engine: TranscriptionEngine::Whisper.name().to_string(),
        download_bytes: crate::setup::model::whisper_model_size_mb(&model)
            .map_or(0, |mb| u64::from(mb) * 1_000_000),
        model,
        reason: reason.to_string(),
    }
}

/// [`recommend_for`] on this machine for `config`'s declared language.
pub fn recommend(config: &Config) -> Recommendation {
    recommend_for(Hardware::detect(), config.text.declared_language())
}

/// Language- and hardware-aware recommendation backed by the Phase 3
/// [`crate::recommend`] matrix and unified [`crate::recommend::HardwareProbe`].
pub fn recommend_with_probe(
    probe: &crate::recommend::HardwareProbe,
    language: Option<&str>,
) -> Recommendation {
    let rec = crate::recommend::recommend_for_language_and_hardware(language, probe);
    Recommendation {
        engine: rec.primary.engine,
        model: rec.primary.model,
        download_bytes: rec.primary.download_bytes,
        reason: rec.explanation,
    }
}

/// First-run status using an explicit language override when provided
/// (`voxtype setup first-run --language <CODE>`).
pub fn status_for_language(config: &Config, language: Option<&str>) -> FirstRunStatus {
    let local_model_ready = local_model_ready(config);
    let cloud_configured = config.setup_configured(DictationSource::Cloud);
    let recommended = match language {
        Some(lang) => recommend_with_probe(&crate::recommend::HardwareProbe::detect(), Some(lang)),
        None => recommend(config),
    };
    FirstRunStatus {
        needs_choice: !local_model_ready && !cloud_configured,
        local_model_ready,
        cloud_configured,
        recommended,
    }
}

/// Whether the local setup of `config` has a usable model on disk. A local
/// engine this binary was built without counts as not ready.
pub fn local_model_ready(config: &Config) -> bool {
    local_model_ready_in(config, &Config::models_dir())
}

/// [`local_model_ready`] against `models_dir`, for tests.
///
/// A model given as a path must exist there. A catalog model must be
/// present and pass the cheap integrity check: a partial or damaged
/// download is not a model to dictate with, and offering the first-run
/// choice beats a failed first recording.
pub fn local_model_ready_in(config: &Config, models_dir: &std::path::Path) -> bool {
    let Ok(local) = config.for_source(DictationSource::Local) else {
        return false;
    };
    let engine = local.engine;
    if !engine.info().compiled {
        return false;
    }
    if engine == TranscriptionEngine::Whisper
        && local.whisper.effective_mode() == crate::config::WhisperMode::Cli
    {
        // whisper-cli finds its model itself.
        return true;
    }
    let model = local.model_name();
    if is_model_path(model) {
        return crate::llm::expand_home(model).exists();
    }
    match crate::model_catalog::model_health_in(models_dir, engine.name(), model) {
        crate::model_catalog::ModelHealth::Present => true,
        crate::model_catalog::ModelHealth::Corrupt(_) => false,
        crate::model_catalog::ModelHealth::Missing => {
            // Preserve compatibility with existing Whisper configs that name a
            // bare *.bin file in models_dir, the current directory, or ./models/.
            engine == TranscriptionEngine::Whisper
                && crate::transcribe::whisper::resolve_model_path_in(models_dir, model).is_ok()
        }
    }
}

/// Why plain dictation with `config` cannot run, in a few words for status
/// lines ("no API key", "model not downloaded"), or `None` when it can.
///
/// A cloud engine needs a key its resolver finds (the check `info engines`
/// reports); remote Whisper needs a server address; a local engine needs
/// Why `engine` cannot dictate right now, using the shared Option B state
/// vocabulary ("Needs a key", "Not downloaded", "Needs another build",
/// "Not set up"), or `None` when it is ready.
pub fn setup_engine_problem(config: &Config, engine: crate::config::SetupEngine) -> Option<String> {
    use crate::config::credentials::KeyError;
    use crate::config::{EngineLocation, SetupEngine};
    match engine {
        SetupEngine::Remote => config
            .whisper
            .remote_endpoint
            .as_deref()
            .map(str::trim)
            .filter(|endpoint| !endpoint.is_empty())
            .is_none()
            .then(|| "Not set up".to_string()),
        SetupEngine::Engine(engine) => {
            let info = engine.info();
            if !info.compiled {
                return Some("Needs another build".to_string());
            }
            if info.location == EngineLocation::Local {
                return (!local_model_ready(config)).then(|| "Not downloaded".to_string());
            }
            // Soniox may also carry an inline [soniox] api_key in config.toml.
            if engine == TranscriptionEngine::Soniox
                && config
                    .soniox
                    .as_ref()
                    .and_then(|s| s.api_key.as_deref())
                    .is_some_and(|key| !key.trim().is_empty())
            {
                return None;
            }
            if let Some(spec) = info.key {
                let key_file = config.section(engine).and_then(|s| s.api_key_file());
                return match spec.resolve(key_file) {
                    Ok(_) => None,
                    Err(KeyError::Missing { .. }) => Some("Needs a key".to_string()),
                    Err(KeyError::File { .. }) => Some("Needs a key".to_string()),
                    Err(KeyError::Unsendable { .. }) => Some("Key rejected".to_string()),
                };
            }
            None
        }
    }
}

/// Why plain dictation cannot run right now, or `None` when it can.
pub fn dictation_problem(config: &Config) -> Option<String> {
    setup_engine_problem(config, config.legacy_setup_engine())
}

/// Per-side `{label, ready, problem}` for `DictationStatus.local` and
/// `DictationStatus.cloud`.
pub fn side_status(config: &Config, source: DictationSource) -> crate::status_json::SideStatus {
    use crate::config::SetupEngine;
    match config.setup_engine(source) {
        None => crate::status_json::SideStatus {
            label: String::new(),
            ready: false,
            problem: Some("Not set up".to_string()),
        },
        Some(engine) => {
            let label = match engine {
                SetupEngine::Remote => "Your own server".to_string(),
                SetupEngine::Engine(e) => e.info().display_name.to_string(),
            };
            let problem = setup_engine_problem(config, engine);
            crate::status_json::SideStatus {
                label,
                ready: problem.is_none(),
                problem,
            }
        }
    }
}

/// A model written as a path rather than a catalog name.
fn is_model_path(model: &str) -> bool {
    model.contains('/') || model.starts_with('~')
}

/// The first-run state of `config` on this machine.
pub fn status(config: &Config) -> FirstRunStatus {
    let local_model_ready = local_model_ready(config);
    let cloud_configured = config.setup_configured(DictationSource::Cloud);
    FirstRunStatus {
        needs_choice: !local_model_ready && !cloud_configured,
        local_model_ready,
        cloud_configured,
        recommended: recommend(config),
    }
}

/// The user's answer to the first-run notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Download,
    Cloud,
    /// Closed without choosing, or no notification server.
    Later,
}

pub const ACTION_DOWNLOAD: &str = "download";
pub const ACTION_CLOUD: &str = "cloud";

/// The notification's wording.
pub fn wording(recommended: &Recommendation) -> (&'static str, String) {
    let display = recommended
        .engine
        .parse::<TranscriptionEngine>()
        .map(|e| e.info().display_name)
        .unwrap_or(recommended.engine.as_str());
    let size = if recommended.download_bytes > 0 {
        format!(" ({})", human_size(recommended.download_bytes))
    } else {
        String::new()
    };
    (
        "Voxtype needs a way to transcribe",
        format!("Download {display}{size} to dictate on this computer, or use the cloud."),
    )
}

/// Notice shown after the first-run cloud path switches dictation to Cloud,
/// encouraging the user to also download a local model for offline/private use.
pub fn post_cloud_notice(recommended: &Recommendation, provider_name: &str) -> (String, String) {
    let display = recommended
        .engine
        .parse::<TranscriptionEngine>()
        .map(|e| e.info().display_name)
        .unwrap_or(recommended.engine.as_str());
    let size = if recommended.download_bytes > 0 {
        format!(" ({})", human_size(recommended.download_bytes))
    } else {
        String::new()
    };
    (
        format!("Dictating with {provider_name}"),
        format!(
            "Cloud dictation is active. Download {display}{size} anytime to dictate locally \
             without sending audio off this computer."
        ),
    )
}

/// The notice where notifications have no buttons (macOS): what to run.
pub fn plain_notice(recommended: &Recommendation) -> (&'static str, String) {
    let size = if recommended.download_bytes > 0 {
        format!(" ({})", human_size(recommended.download_bytes))
    } else {
        String::new()
    };
    (
        "Voxtype needs a way to transcribe",
        format!(
            "No speech model is downloaded and no cloud engine is set up. In Terminal, run \
             `voxtype setup first-run --download` to download {}{size} for this machine, or \
             `voxtype configure` to use the cloud.",
            recommended.model
        ),
    )
}

fn human_size(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}

#[cfg(target_os = "linux")]
pub mod notify {
    //! The first-run notification over `org.freedesktop.Notifications`,
    //! with action buttons, and the progress notification of the download.

    use std::collections::HashMap;

    use futures_util::StreamExt;
    use zbus::{zvariant::Value, Connection, Proxy};

    use super::{Choice, Recommendation, ACTION_CLOUD, ACTION_DOWNLOAD};

    const DEST: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";

    fn hints() -> HashMap<&'static str, Value<'static>> {
        let mut hints: HashMap<&str, Value> = HashMap::new();
        hints.insert("desktop-entry", Value::from("voxtype"));
        hints
    }

    /// Ask, and wait for the answer. A server without action buttons gets
    /// the commands to run instead, and the answer is `Later`.
    pub async fn ask(recommended: &Recommendation) -> anyhow::Result<Choice> {
        let conn = Connection::session().await?;
        let proxy = Proxy::new(&conn, DEST, PATH, DEST).await?;
        let mut invoked = proxy.receive_signal("ActionInvoked").await?;
        let mut closed = proxy.receive_signal("NotificationClosed").await?;
        let with_actions = proxy
            .call::<_, _, Vec<String>>("GetCapabilities", &())
            .await
            .map(|caps| caps.iter().any(|c| c == "actions"))
            .unwrap_or(false);
        let (summary, mut body) = super::wording(recommended);
        let mut actions: Vec<&str> = Vec::new();
        if with_actions {
            actions.extend([
                ACTION_DOWNLOAD,
                "Download a model",
                ACTION_CLOUD,
                "Use the cloud",
            ]);
        } else {
            body.push_str(
                "\nTo download: voxtype setup first-run --download. \
                 To use the cloud: voxtype configure.",
            );
        }
        // Stays until answered: a first-run choice that times out unseen
        // leaves dictation unable to work.
        let id: u32 = proxy
            .call(
                "Notify",
                &(
                    "Voxtype",
                    0u32,
                    "audio-input-microphone",
                    summary,
                    body.as_str(),
                    actions,
                    hints(),
                    0i32,
                ),
            )
            .await?;
        if !with_actions {
            return Ok(Choice::Later);
        }
        loop {
            tokio::select! {
                Some(msg) = invoked.next() => {
                    if let Ok((got, key)) = msg.body().deserialize::<(u32, String)>() {
                        if got == id {
                            let _ = proxy.call::<_, _, ()>("CloseNotification", &(id,)).await;
                            return Ok(match key.as_str() {
                                ACTION_DOWNLOAD => Choice::Download,
                                ACTION_CLOUD => Choice::Cloud,
                                _ => Choice::Later,
                            });
                        }
                    }
                }
                Some(msg) = closed.next() => {
                    if let Ok((got, _reason)) = msg.body().deserialize::<(u32, u32)>() {
                        if got == id {
                            return Ok(Choice::Later);
                        }
                    }
                }
                else => return Ok(Choice::Later),
            }
        }
    }

    /// One notification the download keeps replacing.
    pub struct Progress {
        proxy: Proxy<'static>,
        id: u32,
    }

    impl Progress {
        pub async fn start() -> anyhow::Result<Self> {
            let conn = Connection::session().await?;
            let proxy = Proxy::new(&conn, DEST, PATH, DEST).await?;
            Ok(Self { proxy, id: 0 })
        }

        /// Show `body`, with a progress bar when `pct` is known.
        pub async fn show(&mut self, summary: &str, body: &str, pct: Option<f64>, done: bool) {
            let mut hints = hints();
            if let Some(pct) = pct {
                hints.insert("value", Value::from(pct.clamp(0.0, 100.0) as i32));
            }
            let timeout = if done { 10_000i32 } else { 0i32 };
            let actions: Vec<&str> = Vec::new();
            if let Ok(id) = self
                .proxy
                .call::<_, _, u32>(
                    "Notify",
                    &(
                        "Voxtype",
                        self.id,
                        "folder-download",
                        summary,
                        body,
                        actions,
                        hints,
                        timeout,
                    ),
                )
                .await
            {
                self.id = id;
            }
        }
    }
}

/// One NDJSON event of `setup --progress-format json`.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct ProgressEvent {
    pub event: String,
    #[serde(default)]
    pub pct: Option<f64>,
    #[serde(default)]
    pub message: Option<String>,
}

/// Download `recommended` and make it the local setup, by running
/// `voxtype setup first-run --download --progress-format json` and showing
/// its progress in a notification. Returns the model when it is ready.
pub async fn download_with_progress(
    config_path: Option<&std::path::Path>,
    recommended: &Recommendation,
) -> anyhow::Result<()> {
    use tokio::io::AsyncBufReadExt;

    let bin = std::env::current_exe()?;
    let mut command = tokio::process::Command::new(bin);
    if let Some(path) = config_path {
        command.arg("--config").arg(path);
    }
    command
        .args([
            "setup",
            "first-run",
            "--download",
            "--progress-format",
            "json",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn()?;
    let mut progress = Reporter::start().await;
    let summary = format!("Downloading {}", recommended.model);
    progress
        .show(&summary, "Starting...", Some(0.0), false)
        .await;
    let mut error = None;
    if let Some(stdout) = child.stdout.take() {
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        let mut shown = -1i64;
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(event) = serde_json::from_str::<ProgressEvent>(&line) else {
                continue;
            };
            match event.event.as_str() {
                "progress" => {
                    let pct = event.pct.unwrap_or(0.0);
                    // A notification per whole percent is plenty.
                    if (pct as i64) > shown {
                        shown = pct as i64;
                        progress
                            .show(&summary, &format!("{pct:.0}%"), Some(pct), false)
                            .await;
                    }
                }
                "error" => error = event.message,
                _ => {}
            }
        }
    }
    let status = child.wait().await?;
    if status.success() {
        progress
            .show(
                "Model ready",
                &format!("Dictation uses {} now.", recommended.model),
                Some(100.0),
                true,
            )
            .await;
        Ok(())
    } else {
        let message = error.unwrap_or_else(|| format!("the download exited with {status}"));
        progress
            .show(
                "Model download failed",
                &format!("{message}. Retry with: voxtype setup first-run --download"),
                None,
                true,
            )
            .await;
        anyhow::bail!(message)
    }
}

/// Where download progress goes: on Linux one notification with a
/// progress bar, replaced in place; elsewhere a plain notification at the
/// start, at each quarter and at the end.
struct Reporter {
    #[cfg(target_os = "linux")]
    progress: Option<notify::Progress>,
    #[cfg(not(target_os = "linux"))]
    last_quarter: Option<i64>,
}

impl Reporter {
    async fn start() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            progress: notify::Progress::start().await.ok(),
            #[cfg(not(target_os = "linux"))]
            last_quarter: None,
        }
    }

    async fn show(&mut self, summary: &str, body: &str, pct: Option<f64>, done: bool) {
        #[cfg(target_os = "linux")]
        if let Some(p) = self.progress.as_mut() {
            p.show(summary, body, pct, done).await;
        }
        #[cfg(not(target_os = "linux"))]
        if let Some(quarter) = progress_milestone(self.last_quarter, pct, done) {
            self.last_quarter = Some(quarter);
            crate::notification::send(summary, body).await;
        }
    }
}

/// Whether a plain notification should report this progress: the start,
/// each new quarter, and the end (`done`). Returns the quarter to remember.
pub fn progress_milestone(last: Option<i64>, pct: Option<f64>, done: bool) -> Option<i64> {
    if done {
        return Some(4);
    }
    let quarter = (pct?.clamp(0.0, 100.0) / 25.0).floor() as i64;
    (last.is_none_or(|last| quarter > last) && quarter < 4).then_some(quarter)
}

/// The macOS first-run dialog's buttons, left to right.
pub const DIALOG_LATER: &str = "Later";
pub const DIALOG_CLOUD: &str = "Use the cloud";
pub const DIALOG_DOWNLOAD: &str = "Download a model";

/// A string as an AppleScript literal, quotes included.
fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The AppleScript of the macOS first-run dialog: the Linux notice's title
/// and body, buttons Later, Use the cloud and Download a model (default).
/// No cancel button, so every answer comes back as `button returned:`.
pub fn dialog_script(recommended: &Recommendation) -> String {
    let (title, body) = wording(recommended);
    format!(
        "display dialog {} with title {} buttons {{{}, {}, {}}} default button {} with icon note",
        applescript_string(&body),
        applescript_string(title),
        applescript_string(DIALOG_LATER),
        applescript_string(DIALOG_CLOUD),
        applescript_string(DIALOG_DOWNLOAD),
        applescript_string(DIALOG_DOWNLOAD),
    )
}

/// The choice in `osascript`'s output for [`dialog_script`]
/// (`button returned:Download a model`). Anything else is `Later`.
pub fn choice_from_dialog(stdout: &str) -> Choice {
    let button = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("button returned:"))
        .map(|rest| rest.split(", gave up:").next().unwrap_or(rest).trim());
    match button {
        Some(DIALOG_DOWNLOAD) => Choice::Download,
        Some(DIALOG_CLOUD) => Choice::Cloud,
        _ => Choice::Later,
    }
}

/// The AppleScript that opens `voxtype configure` in Terminal. The binary
/// path is single-quoted for the shell, then made an AppleScript string.
pub fn terminal_configure_script(bin: &std::path::Path) -> String {
    let shell = format!(
        "'{}' configure",
        bin.display().to_string().replace('\'', "'\\''")
    );
    format!(
        "tell application \"Terminal\"\nactivate\ndo script {}\nend tell",
        applescript_string(&shell)
    )
}

/// The macOS first-run dialog and the Use the cloud action. Blocking:
/// run them on a blocking thread.
#[cfg(target_os = "macos")]
pub mod macos {
    use super::{Choice, Recommendation};

    /// Show the dialog and wait for the answer. `Err` when osascript could
    /// not show it; the caller falls back to the plain notification.
    pub fn ask(recommended: &Recommendation) -> anyhow::Result<Choice> {
        let out = std::process::Command::new("osascript")
            .args(["-e", &super::dialog_script(recommended)])
            .stdin(std::process::Stdio::null())
            .output()?;
        if !out.status.success() {
            anyhow::bail!("osascript exited with {}", out.status);
        }
        Ok(super::choice_from_dialog(&String::from_utf8_lossy(
            &out.stdout,
        )))
    }

    /// Open `voxtype configure` in Terminal.
    pub fn open_configure() -> anyhow::Result<()> {
        let bin = std::env::current_exe()?;
        let status = std::process::Command::new("osascript")
            .args(["-e", &super::terminal_configure_script(&bin)])
            .stdin(std::process::Stdio::null())
            .status()?;
        anyhow::ensure!(status.success(), "osascript exited with {status}");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPU_ULTRA: Hardware = Hardware {
        parakeet_gguf: true,
        whisper_gpu: true,
        avx2: true,
        avx512: false,
    };

    #[test]
    fn parakeet_ultra_when_the_binary_runs_it_and_the_language_fits() {
        let pick = recommend_for(GPU_ULTRA, None);
        assert_eq!(pick.engine, "parakeet");
        assert_eq!(pick.model, DEFAULT_NEW_INSTALL_MODEL);
        assert_eq!(recommend_for(GPU_ULTRA, Some("de-AT")).engine, "parakeet");
        // Japanese is not one of Ultra's languages.
        let ja = recommend_for(GPU_ULTRA, Some("ja"));
        assert_eq!(
            (ja.engine.as_str(), ja.model.as_str()),
            ("whisper", "large-v3-turbo")
        );
    }

    #[test]
    fn whisper_sized_to_the_hardware() {
        let cpu = |avx2, avx512| Hardware {
            parakeet_gguf: false,
            whisper_gpu: false,
            avx2,
            avx512,
        };
        // AVX-512 without a GPU still gets a small first download.
        assert_eq!(recommend_for(cpu(true, true), None).model, "small.en");
        assert_eq!(recommend_for(cpu(true, true), Some("de")).model, "small");
        assert_eq!(recommend_for(cpu(true, false), None).model, "small.en");
        assert_eq!(recommend_for(cpu(true, false), Some("fr")).model, "small");
        let baseline = recommend_for(cpu(false, false), Some("en"));
        assert_eq!(baseline.model, "base.en");
        assert!(baseline.download_bytes > 0);
    }

    #[test]
    fn a_cloud_setup_needs_no_choice() {
        let mut config: Config =
            toml::from_str("engine = \"soniox\"\n[soniox]\nmodel = \"stt-rt-v3\"\n").unwrap();
        config.resolve_dictation();
        let status = status(&config);
        assert!(status.cloud_configured);
        assert!(!status.needs_choice);
    }

    fn whisper_config(model: &str) -> Config {
        let mut config: Config =
            toml::from_str(&format!("[whisper]\nmodel = \"{model}\"\n")).unwrap();
        config.resolve_dictation();
        config
    }

    /// A model set as a path is ready when the path exists, whatever the
    /// models directory holds.
    #[test]
    fn a_model_path_must_exist() {
        let models = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let path = elsewhere.path().join("my-finetune.bin");
        let config = whisper_config(path.to_str().unwrap());
        assert!(!local_model_ready_in(&config, models.path()));
        std::fs::write(&path, b"lmgg\x00\x01\x02\x03").unwrap();
        assert!(local_model_ready_in(&config, models.path()));
    }

    /// A catalog model has to be present and intact: a partial download
    /// does not count.
    #[test]
    fn a_catalog_model_must_be_intact() {
        let models = tempfile::tempdir().unwrap();
        let config = whisper_config("base.en");
        assert!(!local_model_ready_in(&config, models.path()));
        let file = models.path().join("ggml-base.en.bin");
        std::fs::write(&file, b"<html>not a model</html>").unwrap();
        assert!(
            !local_model_ready_in(&config, models.path()),
            "a damaged download counted as ready"
        );
        std::fs::write(&file, [b"lmgg".as_slice(), &[0u8; 44]].concat()).unwrap();
        assert!(local_model_ready_in(&config, models.path()));
    }

    /// Existing Whisper configs may name a bare `.bin` filename (such as a
    /// quantized model) rather than a catalog slug; the Whisper loader accepts
    /// it, so readiness must too.
    #[test]
    fn a_bare_whisper_bin_filename_in_models_dir_is_ready() {
        let models = tempfile::tempdir().unwrap();
        let config = whisper_config("ggml-large-v3-turbo-q5_0.bin");
        assert!(!local_model_ready_in(&config, models.path()));
        let file = models.path().join("ggml-large-v3-turbo-q5_0.bin");
        std::fs::write(&file, [b"lmgg".as_slice(), &[0u8; 44]].concat()).unwrap();
        assert!(local_model_ready_in(&config, models.path()));
    }

    fn resolved(toml: &str) -> Config {
        let mut config: Config = toml::from_str(toml).unwrap();
        config.resolve_dictation();
        config
    }

    #[test]
    fn a_cloud_engine_without_a_key_is_not_ready() {
        let without = resolved("engine = \"soniox\"\n[soniox]\nmodel = \"stt-rt-v3\"\n");
        assert_eq!(dictation_problem(&without).as_deref(), Some("Needs a key"));
        let with =
            resolved("engine = \"soniox\"\n[soniox]\nmodel = \"stt-rt-v3\"\napi_key = \"k\"\n");
        assert_eq!(dictation_problem(&with), None);
        // Remote Whisper needs a server; a key is optional for self-hosted.
        let remote = resolved("[whisper]\nmode = \"remote\"\n");
        assert_eq!(dictation_problem(&remote).as_deref(), Some("Not set up"));
        let remote =
            resolved("[whisper]\nmode = \"remote\"\nremote_endpoint = \"http://gpu:8080\"\n");
        assert_eq!(dictation_problem(&remote), None);
    }

    #[test]
    fn a_local_engine_without_its_model_is_not_ready() {
        let missing = whisper_config("/nonexistent/voxtype-test/ggml-missing.bin");
        assert_eq!(
            dictation_problem(&missing).as_deref(),
            Some("Not downloaded")
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("my-finetune.bin");
        std::fs::write(&path, b"lmgg\x00\x01\x02\x03").unwrap();
        assert_eq!(
            dictation_problem(&whisper_config(path.to_str().unwrap())),
            None
        );
    }

    /// Cloud selected with a key-less cloud engine reports the cloud as not
    /// ready rather than falling back to local.
    #[test]
    fn status_reports_the_problem_without_crossing_sources() {
        let config = resolved(
            "engine = \"whisper\"\n[soniox]\nmodel = \"stt-rt-v3\"\n\
             [dictation]\nsource = \"cloud\"\ncloud_engine = \"soniox\"\n",
        );
        let status = crate::status_json::DictationStatus::from_config(&config);
        assert_eq!(
            (status.source.as_str(), status.engine.as_str()),
            ("cloud", "soniox")
        );
        assert!(!status.fell_back);
        assert!(!status.ready);
        assert_eq!(status.problem.as_deref(), Some("Needs a key"));
        assert_eq!(
            status.idle_note(None).unwrap().waybar_text(),
            "Voxtype not ready (Soniox Cloud: Needs a key)"
        );
    }

    #[test]
    fn progress_events_parse() {
        let event: ProgressEvent = serde_json::from_str(
            r#"{"event":"progress","model":"m","file":"f","bytes":1,"total":4,"pct":25.0}"#,
        )
        .unwrap();
        assert_eq!(event.pct, Some(25.0));
        let event: ProgressEvent =
            serde_json::from_str(r#"{"event":"error","model":"m","message":"boom"}"#).unwrap();
        assert_eq!(event.message.as_deref(), Some("boom"));
    }

    #[test]
    fn dialog_buttons_map_to_choices() {
        assert_eq!(
            choice_from_dialog("button returned:Download a model\n"),
            Choice::Download
        );
        assert_eq!(
            choice_from_dialog("button returned:Use the cloud"),
            Choice::Cloud
        );
        assert_eq!(choice_from_dialog("button returned:Later"), Choice::Later);
        assert_eq!(
            choice_from_dialog("button returned:Use the cloud, gave up:false"),
            Choice::Cloud
        );
        assert_eq!(choice_from_dialog(""), Choice::Later);
        assert_eq!(
            choice_from_dialog("button returned:Something"),
            Choice::Later
        );
    }

    #[test]
    fn the_dialog_script_quotes_its_text() {
        let mut pick = recommend_for(GPU_ULTRA, None);
        pick.engine = "odd \"name\" \\ here".into();
        let script = dialog_script(&pick);
        assert!(script.starts_with("display dialog \""));
        assert!(script.contains(r#"odd \"name\" \\ here"#), "{script}");
        assert!(script.contains(
            r#"buttons {"Later", "Use the cloud", "Download a model"} default button "Download a model""#
        ));
        assert!(script.contains(r#"with title "Voxtype needs a way to transcribe""#));
    }

    #[test]
    fn terminal_script_quotes_the_binary() {
        let script = terminal_configure_script(std::path::Path::new(
            "/Applications/Voxtype's.app/Contents/MacOS/voxtype",
        ));
        assert!(script.contains("do script \"'/Applications/Voxtype'\\\\''s.app/Contents/MacOS/voxtype' configure\""), "{script}");
        assert!(script.starts_with("tell application \"Terminal\""));
    }

    #[test]
    fn plain_progress_reports_quarters() {
        let mut last = None;
        let mut shown = Vec::new();
        for pct in [0.0, 3.0, 24.0, 25.0, 40.0, 50.0, 99.0, 100.0] {
            if let Some(q) = progress_milestone(last, Some(pct), false) {
                last = Some(q);
                shown.push(pct);
            }
        }
        // 99 is the first report in the last quarter; 100 waits for done.
        assert_eq!(shown, vec![0.0, 25.0, 50.0, 99.0]);
        assert_eq!(progress_milestone(Some(2), Some(80.0), false), Some(3));
        assert_eq!(progress_milestone(Some(3), Some(100.0), false), None);
        assert_eq!(progress_milestone(Some(3), None, true), Some(4));
        assert_eq!(progress_milestone(None, None, false), None);
    }

    #[test]
    fn the_plain_notice_says_what_to_run() {
        let (_, body) = plain_notice(&recommend_for(GPU_ULTRA, None));
        assert!(body.contains("voxtype setup first-run --download"));
        assert!(body.contains("voxtype configure"));
    }

    #[test]
    fn the_notice_names_the_engine_and_cloud_choice() {
        let (summary, body) = wording(&recommend_for(GPU_ULTRA, None));
        assert!(!summary.is_empty());
        assert!(body.contains("Download Parakeet"));
        assert!(body.contains("to dictate on this computer, or use the cloud."));
        let (post_title, post_body) =
            post_cloud_notice(&recommend_for(GPU_ULTRA, None), "ElevenLabs");
        assert!(post_title.contains("ElevenLabs"));
        assert!(post_body.contains("Download Parakeet"));
    }
}
