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

/// A GPU build on a machine with a GPU it can run on. A Vulkan build on a
/// machine without one runs on the CPU, where large-v3-turbo is too slow
/// for a first model. Metal is every Apple Silicon Mac's GPU.
fn usable_whisper_gpu() -> bool {
    if cfg!(feature = "gpu-metal") {
        return true;
    }
    if !cfg!(any(
        feature = "gpu-vulkan",
        feature = "gpu-cuda",
        feature = "gpu-hipblas"
    )) {
        return false;
    }
    let gpus = crate::setup::binary::detect_gpus();
    gpus.nvidia || gpus.amd
}

/// The 25 European languages Parakeet Ultra transcribes.
const ULTRA_LANGUAGES: &[&str] = &[
    "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
];

/// The model to download for `language` (the declared dictation language,
/// `None` when not declared) on `hardware`.
///
/// Parakeet Ultra when this binary runs Parakeet GGUF and the language is
/// one of its 25: the same pick `setup migrate` recommends. Otherwise
/// Whisper sized to the hardware, as `voxtype info variants` and the
/// configure screen recommend it: large-v3-turbo with a usable GPU, small on
/// a CPU with AVX2 (AVX-512 included: a first download stays small), base
/// without AVX2. English or undeclared gets the `.en` model below large.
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
        let model = crate::model_upgrade::ULTRA_MODEL;
        return Recommendation {
            engine: TranscriptionEngine::Parakeet.name().to_string(),
            model: model.to_string(),
            download_bytes: crate::setup::model::find_gguf_model(model).map_or(0, |m| m.size),
            reason: "Parakeet Ultra: fast and accurate on this machine, English and 24 more \
                     European languages."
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
    crate::model_catalog::model_health_in(models_dir, engine.name(), model)
        == crate::model_catalog::ModelHealth::Present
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
    let size = if recommended.download_bytes > 0 {
        format!(", {}", human_size(recommended.download_bytes))
    } else {
        String::new()
    };
    (
        "Voxtype needs a way to transcribe",
        format!(
            "Download a model to dictate on this machine ({}{size}), or use the cloud, \
             which sends your audio to the provider you choose.",
            recommended.model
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
    let mut progress = notify::Progress::start().await.ok();
    let summary = format!("Downloading {}", recommended.model);
    if let Some(p) = progress.as_mut() {
        p.show(&summary, "Starting...", Some(0.0), false).await;
    }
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
                        if let Some(p) = progress.as_mut() {
                            p.show(&summary, &format!("{pct:.0}%"), Some(pct), false)
                                .await;
                        }
                    }
                }
                "error" => error = event.message,
                _ => {}
            }
        }
    }
    let status = child.wait().await?;
    if status.success() {
        if let Some(p) = progress.as_mut() {
            p.show(
                "Model ready",
                &format!("Dictation uses {} now.", recommended.model),
                Some(100.0),
                true,
            )
            .await;
        }
        Ok(())
    } else {
        let message = error.unwrap_or_else(|| format!("the download exited with {status}"));
        if let Some(p) = progress.as_mut() {
            p.show(
                "Model download failed",
                &format!("{message}. Retry with: voxtype setup first-run --download"),
                None,
                true,
            )
            .await;
        }
        anyhow::bail!(message)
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
        assert_eq!(pick.model, crate::model_upgrade::ULTRA_MODEL);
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
        std::fs::write(&file, b"lmgg\x00\x01\x02\x03").unwrap();
        assert!(local_model_ready_in(&config, models.path()));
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
    fn the_plain_notice_says_what_to_run() {
        let (_, body) = plain_notice(&recommend_for(GPU_ULTRA, None));
        assert!(body.contains("voxtype setup first-run --download"));
        assert!(body.contains("voxtype configure"));
    }

    #[test]
    fn the_notice_names_the_model_and_says_where_audio_goes() {
        let (summary, body) = wording(&recommend_for(GPU_ULTRA, None));
        assert!(!summary.is_empty());
        assert!(body.contains("parakeet-ultra"));
        assert!(body.contains("sends your audio"));
    }
}
