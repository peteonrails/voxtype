//! Remote speech-to-text transcription via OpenAI-compatible API
//!
//! Sends audio to a remote whisper.cpp server or OpenAI-compatible endpoint
//! for transcription, enabling use of GPU servers for faster inference.
//!
//! Note: OpenAI's `gpt-transcribe` family supports repeated `languages[]` and
//! `keywords[]` hint fields. Other OpenAI-compatible remote APIs accept only a
//! single `language` field, so when a language array is configured, the
//! first/primary language is used.
//!
//! Meeting chunks go through [`Transcriber::transcribe_timed`], which asks
//! for `response_format=verbose_json` to get the server's segment
//! timestamps. Not every OpenAI-compatible server has it, so the first
//! timed request doubles as a probe and the answer is kept: a server that
//! rejects the format, or ignores it and sends no `segments`, gets plain
//! `json` from then on and one segment per chunk, as before.

use super::audio::encode_wav_s16le;
use super::{TimedSegment, Transcriber};
use crate::config::{
    remote_provider, AutoLanguage, LanguageConfig, RemoteAudioFormat, RemoteProvider,
    WhisperConfig, REMOTE_PROVIDER_IDS,
};
use crate::error::TranscribeError;
use opus_pure::{Application, OggOpusWriter, OpusEncoder, OpusHead, MAX_PACKET_BYTES};
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use ureq::serde_json;

/// Remote transcriber using OpenAI-compatible Whisper API
pub struct RemoteTranscriber {
    /// Base endpoint URL (e.g., "http://192.168.1.100:8080")
    endpoint: String,
    /// The `remote_provider` preset, if one is configured.
    provider: Option<&'static RemoteProvider>,
    /// Model name to send to server
    model: String,
    /// Keyword hints for OpenAI `gpt-transcribe` models (`keywords[]`)
    remote_keywords: Vec<String>,
    /// Language configuration
    language: LanguageConfig,
    /// Whether to translate to English
    translate: bool,
    /// Optional API key for authentication
    api_key: Option<String>,
    /// Optional initial prompt for transcription context
    initial_prompt: Option<String>,
    /// Vocabulary selected for the current recording.
    active_vocabulary: Mutex<Vec<String>>,
    /// Send an explicit `language=auto` field instead of omitting it
    send_auto_language: bool,
    /// Request path override for servers that don't use the OpenAI paths
    path: Option<String>,
    /// Audio format uploaded to the remote endpoint.
    remote_audio_format: RemoteAudioFormat,
    /// Ogg Opus bitrate in kbps when remote_audio_format is Opus.
    remote_opus_bitrate_kbps: u32,
    /// Request timeout
    timeout: Duration,
    /// Whether the server returns segments for `verbose_json`: unknown
    /// until the first timed request, then kept for the transcriber's life.
    verbose_json: Mutex<Option<bool>>,
    /// Normalized ISO 639-1 language code from the most recent transcription,
    /// exposed via [`Transcriber::last_detected_language`] for XKB layout hints (#495).
    last_detected_language: Mutex<Option<String>>,
}

/// OpenAI's gpt-transcribe family takes `languages[]` (instead of
/// `language`) and `keywords[]` hints. Matched on the model name so both
/// the `openai` preset and custom endpoints serving `gpt-transcribe` get
/// the right fields, without changing requests for `whisper-1`,
/// `gpt-4o-transcribe`, or third-party OpenAI-compatible servers.
fn is_gpt_transcribe_model(model: &str) -> bool {
    let model = model.trim();
    model.starts_with("gpt-transcribe") || model.starts_with("gpt-live-transcribe")
}

/// A configured string, unless it is missing or blank.
fn set(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// The preset `remote_provider` names, `None` when it is unset.
fn resolve_provider(
    config: &WhisperConfig,
) -> Result<Option<&'static RemoteProvider>, TranscribeError> {
    let Some(id) = set(&config.remote_provider) else {
        return Ok(None);
    };
    remote_provider(id).map(Some).ok_or_else(|| {
        TranscribeError::ConfigError(format!(
            "Unknown remote_provider '{}'. Choose one of: {}, or unset it to use \
             remote_endpoint directly.",
            id,
            REMOTE_PROVIDER_IDS.join(", ")
        ))
    })
}

/// The API key.
///
/// Without a preset this is unchanged from before presets existed:
/// `remote_api_key` (which `--remote-api-key` and `VOXTYPE_WHISPER_API_KEY`
/// also set), then `remote_api_key_file` if given, else no key.
///
/// With a preset, an explicit `remote_api_key` still wins, so a config that
/// already names a key keeps working. After that [`preset_key`] looks in the
/// order the other cloud engines use. A preset with no key is an error now
/// rather than a 401 on the first dictation.
/// Whether `endpoint` uses the exact same HTTPS origin (scheme, host, port)
/// as `expected`. Automatic provider credential lookup is restricted to the
/// provider's own HTTPS origin so a stale or custom `remote_endpoint` can
/// never receive a provider's bearer key by accident.
fn same_https_origin(endpoint: &str, expected: &str) -> bool {
    let (Ok(a), Ok(b)) = (reqwest::Url::parse(endpoint), reqwest::Url::parse(expected)) else {
        return false;
    };
    a.scheme() == "https"
        && b.scheme() == "https"
        && a.host_str()
            .zip(b.host_str())
            .is_some_and(|(ha, hb)| ha.eq_ignore_ascii_case(hb))
        && a.port_or_known_default() == b.port_or_known_default()
}

fn resolve_api_key(
    config: &WhisperConfig,
    preset: Option<&RemoteProvider>,
    effective_endpoint: Option<&str>,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<Option<String>, TranscribeError> {
    Ok(resolve_api_key_with_source(config, preset, effective_endpoint, env)?.map(|(key, _)| key))
}

/// [`resolve_api_key`], with where the key came from: "environment
/// variable GROQ_API_KEY", "default key file /home/me/.config/...", and so
/// on. The source never contains the key.
fn resolve_api_key_with_source(
    config: &WhisperConfig,
    preset: Option<&RemoteProvider>,
    effective_endpoint: Option<&str>,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<Option<(String, String)>, TranscribeError> {
    let inline_key = set(&config.remote_api_key);
    let generic_env_key = env("VOXTYPE_WHISPER_API_KEY")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let key_file = set(&config.remote_api_key_file);

    let resolved = match preset {
        None => {
            if let Some(key) = inline_key {
                Some((key.to_string(), "[whisper] remote_api_key".to_string()))
            } else if let Some(key) = generic_env_key {
                Some((
                    key,
                    "environment variable VOXTYPE_WHISPER_API_KEY".to_string(),
                ))
            } else if let Some(file) = key_file {
                let path = crate::llm::expand_home(file);
                let key = crate::llm::read_key(&path).map_err(|e| {
                    TranscribeError::ConfigError(format!("remote_api_key_file: {}", e))
                })?;
                Some((key, format!("key file {}", path.display())))
            } else if let Some(path) = default_key_file_for_id("custom", env) {
                // `voxtype keys set custom` saves to ~/.config/voxtype/keys/custom
                // (or $XDG_CONFIG_HOME/voxtype/keys/custom); use it when no explicit
                // key, env var, or key file is configured (#1288).
                if path.exists() {
                    let key = crate::llm::read_key(&path).map_err(|e| {
                        TranscribeError::ConfigError(format!(
                            "default key file {}: {}",
                            path.display(),
                            e
                        ))
                    })?;
                    Some((key, format!("default key file {}", path.display())))
                } else {
                    None
                }
            } else {
                None
            }
        }
        Some(p) => {
            let origin_ok = effective_endpoint.is_none_or(|ep| same_https_origin(ep, p.endpoint));
            if !origin_ok {
                // Deliberate custom proxy endpoint: block automatic provider
                // keys (never leak Groq/OpenAI keys to another host), while
                // allowing explicit proxy credentials.
                if let Some(key) = inline_key {
                    Some((key.to_string(), "[whisper] remote_api_key".to_string()))
                } else if let Some(key) = generic_env_key {
                    Some((
                        key,
                        "environment variable VOXTYPE_WHISPER_API_KEY".to_string(),
                    ))
                } else if let Some(file) = key_file {
                    let path = match file.strip_prefix("~/") {
                        Some(rest) => {
                            home_dir(env).map_or_else(|| PathBuf::from(file), |h| h.join(rest))
                        }
                        None => PathBuf::from(file),
                    };
                    Some(read_key_file(p, &path, "key file")?)
                } else {
                    let ep = effective_endpoint.unwrap_or("(custom)");
                    return Err(TranscribeError::ConfigError(format!(
                        "{}'s automatic API key lookup is disabled because remote_endpoint \
                         ({}) overrides {}. Unset remote_endpoint to send audio to {}, or \
                         configure remote_api_key_file / VOXTYPE_WHISPER_API_KEY explicitly \
                         for that endpoint.",
                        p.name, ep, p.endpoint, p.name
                    )));
                }
            } else {
                // Built-in preset origin: never silently forward an unscoped
                // persistent `[whisper] remote_api_key` left over from another
                // server or provider. An explicit per-session `VOXTYPE_WHISPER_API_KEY`
                // override still works.
                if inline_key.is_some() {
                    return Err(TranscribeError::ConfigError(format!(
                        "Refusing to send unscoped [whisper] remote_api_key to {} ({}). Use {} \
                         or ~/.config/voxtype/keys/{} for {}, and unset remote_api_key (or set \
                         remote_endpoint if you intend a custom proxy).",
                        p.name,
                        p.endpoint,
                        p.api_key_env(),
                        p.id,
                        p.name,
                    )));
                }
                if let Some(key) = generic_env_key {
                    Some((
                        key,
                        "environment variable VOXTYPE_WHISPER_API_KEY".to_string(),
                    ))
                } else {
                    Some(preset_key(p, key_file, env)?)
                }
            }
        }
    };

    if let (Some(p), Some((ref key, ref source))) = (preset, &resolved) {
        // Every provider takes the key in a header, and a key is visible ASCII.
        // Refuse anything else now rather than on the first request.
        if !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(TranscribeError::ConfigError(format!(
                "{} API key from {} contains characters that cannot be sent in an HTTP \
                 header. Check it for stray quotes, or spaces or line breaks inside the key.",
                p.name, source
            )));
        }
        tracing::debug!("{} API key from {}", p.name, source);
    }
    Ok(resolved)
}

/// Whether `p` would have a usable API key if `[whisper] remote_provider`
/// named it, with everything else in `config` as it is: `Ok` with where the
/// key would come from, or `Err` with why there is none. For settings
/// surfaces; the key itself is never returned.
pub fn preset_key_status(
    config: &WhisperConfig,
    p: &'static RemoteProvider,
) -> Result<String, String> {
    preset_key_status_with(config, p, &|name| std::env::var(name).ok())
}

fn preset_key_status_with(
    config: &WhisperConfig,
    p: &'static RemoteProvider,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<String, String> {
    let effective = set(&config.remote_endpoint).unwrap_or(p.endpoint);
    match resolve_api_key_with_source(config, Some(p), Some(effective), env) {
        Ok(Some((_, source))) => Ok(source),
        Ok(None) => Err(format!("{} needs an API key", p.name)),
        Err(e) => Err(match e {
            TranscribeError::ConfigError(message) => message,
            other => other.to_string(),
        }),
    }
}

/// `$XDG_CONFIG_HOME/voxtype/keys/<id>` (or under `~/.config`), the key
/// file a preset reads without any other setting.
pub fn preset_default_key_file(p: &RemoteProvider) -> Option<PathBuf> {
    default_key_file(p, &|name| std::env::var(name).ok())
}

fn default_key_file(p: &RemoteProvider, env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    default_key_file_for_id(p.id, env)
}

fn default_key_file_for_id(id: &str, env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute())
        .or_else(|| home_dir(env).map(|h| h.join(".config")))
        .map(|d| d.join("voxtype").join("keys").join(id))
}

/// `HOME` from `env`, or the account's home directory.
fn home_dir(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
}

/// A preset's key and where it came from (never logged together), read
/// from the first of:
///
/// 1. `VOXTYPE_<ID>_API_KEY`, then the provider's own variable;
/// 2. the file named by `remote_api_key_file` (an error when unreadable);
/// 3. `$CREDENTIALS_DIRECTORY/voxtype-<id>-api-key`, a systemd credential;
/// 4. `$XDG_CONFIG_HOME/voxtype/keys/<id>` (or under `~/.config`).
///
/// This is the order the shared cloud engine key resolver uses; the remote
/// engine moves onto that resolver once it lands.
fn preset_key(
    p: &RemoteProvider,
    key_file: Option<&str>,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<(String, String), TranscribeError> {
    for var in p.key_env {
        if let Some(key) = env(var).map(|v| v.trim().to_string()) {
            if !key.is_empty() {
                return Ok((key, format!("environment variable {}", var)));
            }
        }
    }
    if let Some(file) = key_file {
        let path = match file.strip_prefix("~/") {
            Some(rest) => home_dir(env).map_or_else(|| PathBuf::from(file), |h| h.join(rest)),
            None => PathBuf::from(file),
        };
        return read_key_file(p, &path, "key file");
    }
    if let Some(dir) = env("CREDENTIALS_DIRECTORY").filter(|d| !d.trim().is_empty()) {
        let path = PathBuf::from(dir).join(format!("voxtype-{}-api-key", p.id));
        if let Some(found) = try_read_optional_key_file(p, &path, "systemd credential")? {
            return Ok(found);
        }
    }
    let default_file = default_key_file(p, env);
    if let Some(path) = default_file.as_deref() {
        if let Some(found) = try_read_optional_key_file(p, path, "default key file")? {
            return Ok(found);
        }
    }
    let default_file = default_file
        .map(|f| f.display().to_string())
        .unwrap_or_else(|| format!("~/.config/voxtype/keys/{}", p.id));
    Err(TranscribeError::ConfigError(format!(
        "{} needs an API key. Put it in {} (or {}) for the voxtype service, \
         in the file {}, or in a file named by [whisper] remote_api_key_file.",
        p.name,
        p.key_env[0],
        p.api_key_env(),
        default_file,
    )))
}

fn open_key_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK);
    }
    opts.open(path)
}

fn try_read_optional_key_file(
    p: &RemoteProvider,
    path: &Path,
    what: &str,
) -> Result<Option<(String, String)>, TranscribeError> {
    match open_key_file(path) {
        Ok(file) => read_opened_key_file(p, file, path, what).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(TranscribeError::ConfigError(format!(
            "{} API key {} {} cannot be read: {}",
            p.name,
            what,
            path.display(),
            e.kind()
        ))),
    }
}

/// The trimmed key in `path`. A file that is there but unreadable, non-regular,
/// oversized, or empty is an error, not a missing key, so a broken file isn't
/// skipped silently and special files (FIFOs) never block startup.
fn read_key_file(
    p: &RemoteProvider,
    path: &Path,
    what: &str,
) -> Result<(String, String), TranscribeError> {
    let file = open_key_file(path).map_err(|e| {
        TranscribeError::ConfigError(format!(
            "{} API key {} {} cannot be read: {}",
            p.name,
            what,
            path.display(),
            e.kind()
        ))
    })?;
    read_opened_key_file(p, file, path, what)
}

fn read_opened_key_file(
    p: &RemoteProvider,
    file: std::fs::File,
    path: &Path,
    what: &str,
) -> Result<(String, String), TranscribeError> {
    use std::io::Read;

    const MAX_KEY_FILE_BYTES: u64 = 16 * 1024;
    let source = format!("{} {}", what, path.display());
    let meta = file.metadata().map_err(|e| {
        TranscribeError::ConfigError(format!(
            "{} API key {} cannot be read: {}",
            p.name,
            source,
            e.kind()
        ))
    })?;
    if !meta.is_file() {
        return Err(TranscribeError::ConfigError(format!(
            "{} API key {} cannot be read: not a regular file",
            p.name, source
        )));
    }
    let mut bytes = Vec::new();
    file.take(MAX_KEY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| {
            TranscribeError::ConfigError(format!(
                "{} API key {} cannot be read: {}",
                p.name,
                source,
                e.kind()
            ))
        })?;
    if bytes.len() as u64 > MAX_KEY_FILE_BYTES {
        return Err(TranscribeError::ConfigError(format!(
            "{} API key {} cannot be read: file exceeds {MAX_KEY_FILE_BYTES} bytes",
            p.name, source
        )));
    }
    let text = String::from_utf8(bytes).map_err(|_| {
        TranscribeError::ConfigError(format!(
            "{} API key {} cannot be read: file is not valid UTF-8",
            p.name, source
        ))
    })?;
    let key = text.trim();
    if key.is_empty() {
        return Err(TranscribeError::ConfigError(format!(
            "{} API key {} cannot be read: the file is empty",
            p.name, source
        )));
    }
    Ok((key.to_string(), source))
}

/// A failed remote request, sorted by whether the server could be used at
/// all. The opt-in local fallback (#843) acts only on [`Unreachable`].
///
/// [`Unreachable`]: RemoteFailure::Unreachable
#[derive(Debug)]
pub enum RemoteFailure {
    /// No usable answer: DNS, connection, TLS and timeout failures, a
    /// connection dropped mid-response, a 5xx answer, or 408 and 429,
    /// which ask the client to come back later.
    Unreachable(TranscribeError),
    /// The server answered and refused the request, or the request was
    /// never sent: a bad key, model or path (the other 4xx answers), a
    /// reply without text, or a local audio or config problem. Falling
    /// back on these would hide a mistake the user has to fix.
    Refused(TranscribeError),
}

impl RemoteFailure {
    pub fn into_error(self) -> TranscribeError {
        match self {
            RemoteFailure::Unreachable(e) | RemoteFailure::Refused(e) => e,
        }
    }
}

impl From<TranscribeError> for RemoteFailure {
    fn from(e: TranscribeError) -> Self {
        RemoteFailure::Refused(e)
    }
}

/// HTTP statuses that mean "not now" rather than "not this request".
fn status_is_unavailable(code: u16) -> bool {
    code >= 500 || code == 408 || code == 429
}

/// Written out so the key never reaches a log line or a test failure.
impl std::fmt::Debug for RemoteTranscriber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            endpoint,
            provider,
            model,
            remote_keywords,
            language,
            translate,
            api_key: _,
            initial_prompt,
            active_vocabulary,
            send_auto_language,
            path,
            remote_audio_format,
            remote_opus_bitrate_kbps,
            timeout,
            verbose_json,
            last_detected_language,
        } = self;
        f.debug_struct("RemoteTranscriber")
            .field("endpoint", endpoint)
            .field("provider", provider)
            .field("model", model)
            .field("remote_keywords", remote_keywords)
            .field("language", language)
            .field("translate", translate)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("initial_prompt", initial_prompt)
            .field("active_vocabulary", active_vocabulary)
            .field("send_auto_language", send_auto_language)
            .field("path", path)
            .field("remote_audio_format", remote_audio_format)
            .field("remote_opus_bitrate_kbps", remote_opus_bitrate_kbps)
            .field("timeout", timeout)
            .field("verbose_json", verbose_json)
            .field("last_detected_language", last_detected_language)
            .finish()
    }
}

/// What came back for a request.
enum Reply {
    Json(serde_json::Value),
    /// A 4xx answer, or a body that is not JSON: the request itself was not
    /// acceptable, which for `verbose_json` means the format is unsupported.
    Rejected(String),
}

impl RemoteTranscriber {
    /// Create a new remote transcriber from config
    pub fn new(config: &WhisperConfig) -> Result<Self, TranscribeError> {
        Self::with_env(config, |name| std::env::var(name).ok())
    }

    /// [`Self::new`] with the environment lookup passed in, so tests don't
    /// depend on the keys exported in the shell that runs them.
    fn with_env(
        config: &WhisperConfig,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, TranscribeError> {
        let preset = resolve_provider(config)?;

        let endpoint = set(&config.remote_endpoint)
            .map(str::to_string)
            .or_else(|| preset.map(|p| p.endpoint.to_string()))
            .ok_or_else(|| {
                TranscribeError::ConfigError(
                    "remote_endpoint is required when mode = 'remote'. Set it, or pick a \
                     hosted provider with remote_provider (see `voxtype setup remote --list`)."
                        .into(),
                )
            })?;

        // Validate endpoint URL format
        if !endpoint.starts_with("http://") && !endpoint.starts_with("https://") {
            return Err(TranscribeError::ConfigError(format!(
                "remote_endpoint must start with http:// or https://, got: {}",
                endpoint
            )));
        }

        // Warn about non-HTTPS for non-localhost endpoints
        if endpoint.starts_with("http://")
            && !endpoint.contains("localhost")
            && !endpoint.contains("127.0.0.1")
            && !endpoint.contains("[::1]")
        {
            tracing::warn!(
                "Remote endpoint uses HTTP without TLS. Audio data will be transmitted unencrypted!"
            );
        }

        let api_key = resolve_api_key(config, preset, Some(&endpoint), &env)?;

        let base_model = match (set(&config.remote_model), preset) {
            (Some(model), _) => model,
            (None, Some(p)) => p.model,
            (None, None) => "whisper-1",
        };
        let effective_translate = config
            .override_for_model(base_model)
            .and_then(|ov| ov.translate)
            .unwrap_or(config.translate);

        if let Some(p) = preset {
            if effective_translate && p.translation_model.is_none() {
                return Err(TranscribeError::ConfigError(format!(
                    "{} has no translation endpoint. Set translate = false, or pick a \
                     provider that translates.",
                    p.name
                )));
            }
        }

        let model = match (set(&config.remote_model), preset) {
            (Some(model), _) => model.to_string(),
            (None, Some(p)) if effective_translate => {
                p.translation_model.unwrap_or(p.model).to_string()
            }
            (None, Some(p)) => p.model.to_string(),
            (None, None) => "whisper-1".to_string(),
        };

        let effective = if config.override_for_model(&model).is_some() {
            config.effective_for_model(&model)
        } else {
            config.effective_for_model(base_model)
        };

        let timeout = Duration::from_secs(config.remote_timeout_secs.unwrap_or(30));

        let remote_keywords: Vec<String> = config
            .remote_keywords
            .iter()
            .map(|kw| kw.trim())
            .filter(|kw| !kw.is_empty())
            .map(str::to_string)
            .collect();

        // Warn if language array is configured on models that only accept a single language
        if effective.language.is_multiple() && !is_gpt_transcribe_model(&model) {
            tracing::warn!(
                "Remote backend doesn't support language arrays. Using primary language '{}' from {:?}",
                effective.language.primary(),
                effective.language.as_vec()
            );
        }

        if !remote_keywords.is_empty() && !is_gpt_transcribe_model(&model) {
            tracing::warn!(
                "remote_keywords is only sent for OpenAI gpt-transcribe models; ignoring for model '{}'",
                model
            );
        }

        tracing::info!(
            "Configured remote transcriber: provider={}, endpoint={}, model={}, timeout={}s, audio_format={}",
            preset.map(|p| p.id).unwrap_or("custom"),
            endpoint,
            model,
            timeout.as_secs(),
            match config.remote_audio_format {
                RemoteAudioFormat::Wav => "wav",
                RemoteAudioFormat::Opus => "opus",
            }
        );

        let initial_prompt = effective
            .initial_prompt
            .as_ref()
            .filter(|s| !s.is_empty())
            .cloned();

        // Known up front for providers without segment timestamps, so the
        // first meeting chunk doesn't spend a request finding out.
        let verbose_known = (preset.is_some_and(|p| !p.segments)
            || is_gpt_transcribe_model(&model))
        .then_some(false);

        Ok(Self {
            endpoint,
            provider: preset,
            model,
            remote_keywords,
            language: effective.language,
            translate: effective.translate,
            api_key,
            initial_prompt,
            active_vocabulary: Mutex::new(Vec::new()),
            send_auto_language: config.remote_send_auto_language,
            path: config
                .remote_path
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(|p| {
                    if p.starts_with('/') {
                        p.to_string()
                    } else {
                        format!("/{}", p)
                    }
                }),
            remote_audio_format: config.remote_audio_format,
            remote_opus_bitrate_kbps: config.remote_opus_bitrate_kbps.clamp(6, 300),
            timeout,
            verbose_json: Mutex::new(verbose_known),
            last_detected_language: Mutex::new(None),
        })
    }

    /// Provider, URL and model, for `voxtype doctor`. Never the key.
    pub fn describe(&self) -> String {
        match self.provider {
            Some(p) => format!("{} ({}, model {})", p.name, self.request_url(), self.model),
            None => format!("{} (model {})", self.request_url(), self.model),
        }
    }

    /// Path to request on the remote server: the `remote_path` override,
    /// or the OpenAI path for transcription or translation.
    fn request_path(&self) -> &str {
        match self.path {
            Some(ref path) => path,
            None if self.translate => "/v1/audio/translations",
            None => "/v1/audio/transcriptions",
        }
    }

    fn request_url(&self) -> String {
        let path = self.request_path();

        let mut url = match reqwest::Url::parse(&self.endpoint) {
            Ok(url) => url,
            // Preserve the existing HTTP client's error handling for malformed URLs.
            Err(_) => return format!("{}{}", self.endpoint.trim_end_matches('/'), path),
        };
        let trimmed = url.path().trim_end_matches('/');
        // An explicit remote_path is appended as written. The OpenAI paths
        // reuse a final /v1 path component without treating a hostname,
        // query value or fragment as part of the API path (#603, #722).
        let base = if self.path.is_some() {
            trimmed
        } else {
            trimmed
                .strip_suffix("/v1")
                .unwrap_or(trimmed)
                .trim_end_matches('/')
        };
        let request_path = format!("{base}{path}");
        url.set_path(&request_path);
        url.to_string()
    }

    /// The language fields to send.
    ///
    /// gpt-transcribe takes `languages[]`, one field per language, in place
    /// of `language`, and OpenAI asks for never both. Everything else takes
    /// one `language`: the primary one, since the other APIs have no list.
    /// For `language = "auto"` the field is left out (OpenAI rejects the
    /// value `auto`) unless the server needs it: whisper.cpp's server falls
    /// back to its own `-l` default without it, and so does Together.
    fn language_fields(&self) -> Vec<(&'static str, String)> {
        // Hosted provider translation endpoints (/v1/audio/translations)
        // translate to English and expect either English or an omitted
        // language field; sending an input language hint (e.g. "fr") or
        // "auto" violates Groq and Together's translation contracts.
        if self.translate && self.provider.is_some() {
            return Vec::new();
        }
        if is_gpt_transcribe_model(&self.model) {
            if self.language.is_auto() {
                return Vec::new();
            }
            return self
                .language
                .as_vec()
                .into_iter()
                .map(|lang| lang.trim().to_string())
                .filter(|lang| !lang.is_empty() && !lang.eq_ignore_ascii_case("auto"))
                .map(|lang| ("languages[]", lang))
                .collect();
        }
        if !self.language.is_auto() {
            return vec![("language", self.language.primary().to_string())];
        }
        let send_auto = match self.provider.map(|p| p.auto_language) {
            Some(AutoLanguage::Send) => true,
            Some(AutoLanguage::Never) => false,
            Some(AutoLanguage::Omit) | None => self.send_auto_language,
        };
        if send_auto {
            vec![("language", "auto".to_string())]
        } else {
            Vec::new()
        }
    }

    /// The `keywords[]` hint fields to send.
    ///
    /// Only OpenAI's `gpt-transcribe` family accepts repeated `keywords[]`
    /// multipart fields; other models and OpenAI-compatible servers never
    /// receive them.
    fn keyword_fields(&self) -> Vec<(&'static str, &str)> {
        if self.translate || !is_gpt_transcribe_model(&self.model) {
            return Vec::new();
        }
        self.remote_keywords
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|kw| !kw.is_empty())
            .map(|kw| ("keywords[]", kw))
            .collect()
    }

    /// Encode f32 samples to an Ogg Opus file for servers that decode it.
    fn encode_opus(&self, samples: &[f32], bitrate_kbps: u32) -> Result<Vec<u8>, TranscribeError> {
        if samples.is_empty() {
            return Err(TranscribeError::AudioFormat("Empty audio buffer".into()));
        }

        let mut encoder =
            OpusEncoder::new(16_000, 1, Application::Voip).map_err(opus_encode_error)?;
        encoder.bitrate_bps = (bitrate_kbps as i32) * 1000;
        let frame_samples = 320; // 20 ms at 16 kHz
        let head = OpusHead::for_encoder(&encoder, 16_000);

        // Strip the encoder delay and end padding so the container reports the
        // input audio exactly (RFC 7845 §4.2 and §4.4).
        let ticks = 48_000 / 16_000;
        let total = samples.len();
        let lookahead = (head.pre_skip as usize).div_ceil(ticks);
        let frames = (total + lookahead).div_ceil(frame_samples);
        let final_granule = u64::from(head.pre_skip) + (total * ticks) as u64;

        let pcm: Vec<i16> = samples
            .iter()
            .map(|&sample| (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
            .collect();
        let mut output = Cursor::new(Vec::new());
        let mut writer = OggOpusWriter::new(&mut output, head).map_err(opus_encode_error)?;
        let mut packet = vec![0u8; MAX_PACKET_BYTES];
        let mut block = vec![0i16; frame_samples];

        for index in 0..frames {
            let start = (index * frame_samples).min(total);
            let end = (start + frame_samples).min(total);
            block[..end - start].copy_from_slice(&pcm[start..end]);
            block[end - start..].fill(0);

            let size = encoder
                .encode_s16(&block, frame_samples, &mut packet)
                .map_err(opus_encode_error)?;
            if index + 1 == frames {
                let duration = final_granule - writer.granule() as u64;
                writer
                    .write_packet_with_duration(&packet[..size], duration as u32)
                    .map_err(opus_encode_error)?;
            } else {
                writer
                    .write_packet(&packet[..size])
                    .map_err(opus_encode_error)?;
            }
        }
        writer.finish().map_err(opus_encode_error)?;
        Ok(output.into_inner())
    }

    /// Build the multipart form body for the API request
    #[cfg(test)]
    fn build_multipart_body(&self, audio_data: &[u8]) -> (String, Vec<u8>) {
        self.build_multipart_body_as(audio_data, "json", "audio.wav", "audio/wav")
    }

    /// The multipart body with the given `response_format` and upload metadata.
    fn build_multipart_body_as(
        &self,
        audio_data: &[u8],
        format: &str,
        filename: &str,
        content_type: &str,
    ) -> (String, Vec<u8>) {
        let boundary = format!(
            "----VoxtypeBoundary{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );

        let mut body = Vec::new();
        let mut field = |name: &str, value: &[u8]| {
            body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
            body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{}\"\r\n\r\n", name).as_bytes(),
            );
            body.extend_from_slice(value);
            body.extend_from_slice(b"\r\n");
        };

        // Model before file: Together reads the model to route the upload
        // and documents this order; other servers take any order.
        field("model", self.model.as_bytes());

        for (name, value) in self.language_fields() {
            field(name, value.as_bytes());
        }

        for (name, value) in self.keyword_fields() {
            field(name, value.as_bytes());
        }

        // Preserve the configured prompt and append the recording's terms.
        if self.provider.is_none_or(|p| p.prompt) {
            let vocabulary = self
                .active_vocabulary
                .lock()
                .map(|terms| terms.clone())
                .unwrap_or_default();
            let prompt = super::prompt_with_vocabulary(self.initial_prompt.as_deref(), &vocabulary);
            if let Some(ref prompt) = prompt {
                field("prompt", prompt.as_bytes());
            }
        }

        if self.provider.is_none_or(|p| p.response_format) {
            field("response_format", format.as_bytes());
        }

        body.extend_from_slice(format!("--{}\r\n", boundary).as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\n",
                filename
            )
            .as_bytes(),
        );
        body.extend_from_slice(format!("Content-Type: {}\r\n\r\n", content_type).as_bytes());
        body.extend_from_slice(audio_data);
        body.extend_from_slice(b"\r\n");

        // End boundary
        body.extend_from_slice(format!("--{}--\r\n", boundary).as_bytes());

        (boundary, body)
    }
}

impl RemoteTranscriber {
    /// Send `samples` asking for `format`. Transport failures and 5xx
    /// answers are errors; a 4xx answer or a non-JSON body is
    /// [`Reply::Rejected`].
    fn request(&self, samples: &[f32], format: &str) -> Result<Reply, RemoteFailure> {
        let (audio_data, filename, content_type, format_name) = match self.remote_audio_format {
            RemoteAudioFormat::Wav => (encode_wav_s16le(samples)?, "audio.wav", "audio/wav", "WAV"),
            RemoteAudioFormat::Opus => (
                self.encode_opus(samples, self.remote_opus_bitrate_kbps)?,
                "audio.opus",
                "audio/ogg",
                "Ogg Opus",
            ),
        };
        tracing::debug!("Encoded {}: {} bytes", format_name, audio_data.len());
        let (boundary, body) =
            self.build_multipart_body_as(&audio_data, format, filename, content_type);
        let url = self.request_url();

        let agent = crate::http::agent_builder_for_url(&url)
            .timeout(self.timeout)
            .build();
        let mut request = agent.post(&url).set(
            "Content-Type",
            &format!("multipart/form-data; boundary={}", boundary),
        );
        if let Some(ref key) = self.api_key {
            request = request.set("Authorization", &format!("Bearer {}", key));
        }

        let response = match request.send_bytes(&body) {
            Ok(response) => response,
            Err(ureq::Error::Status(code, resp)) => {
                let body = resp.into_string().unwrap_or_default();
                let message = format!("Server returned {}: {}", code, body);
                return if status_is_unavailable(code) {
                    Err(RemoteFailure::Unreachable(TranscribeError::RemoteError(
                        message,
                    )))
                } else {
                    Ok(Reply::Rejected(message))
                };
            }
            Err(ureq::Error::Transport(t)) => {
                // Client/config errors (malformed URL, unknown scheme, bad
                // proxy credentials) are not transient server outages and must
                // not silently switch dictation to the local model.
                let is_config_error = matches!(
                    t.kind(),
                    ureq::ErrorKind::InvalidUrl
                        | ureq::ErrorKind::UnknownScheme
                        | ureq::ErrorKind::ProxyUnauthorized
                );
                let err = if is_config_error {
                    RemoteFailure::Refused(TranscribeError::ConfigError(format!(
                        "Request failed: {}",
                        t
                    )))
                } else {
                    RemoteFailure::Unreachable(TranscribeError::NetworkError(format!(
                        "Request failed: {}",
                        t
                    )))
                };
                return Err(err);
            }
        };
        let text = response.into_string().map_err(|e| {
            RemoteFailure::Unreachable(TranscribeError::RemoteError(format!(
                "Failed to read response: {}",
                e
            )))
        })?;
        Ok(match serde_json::from_str(&text) {
            Ok(json) => Reply::Json(json),
            Err(e) => Reply::Rejected(format!("Failed to parse response: {}", e)),
        })
    }

    /// The `text` field of a JSON reply.
    fn reply_text(json: &serde_json::Value) -> Result<String, TranscribeError> {
        Ok(json
            .get("text")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                TranscribeError::RemoteError(format!("Response missing 'text' field: {}", json))
            })?
            .trim()
            .to_string())
    }

    /// Record the detected language from a JSON reply (falling back to an
    /// explicit configured language when the server returns plain JSON without
    /// a `language` field).
    fn record_detected_language(&self, json: &serde_json::Value) {
        let from_reply = json
            .get("language")
            .and_then(|v| v.as_str())
            .and_then(normalize_detected_language);
        let resolved = from_reply.or_else(|| {
            if self.translate || self.language.is_auto() {
                None
            } else {
                normalize_detected_language(self.language.primary())
            }
        });
        if let Ok(mut guard) = self.last_detected_language.lock() {
            *guard = resolved;
        }
    }

    fn clear_detected_language(&self) {
        if let Ok(mut guard) = self.last_detected_language.lock() {
            *guard = None;
        }
    }

    /// A plain `json` request, the way fixed-language dictation asks.
    fn transcribe_json(&self, samples: &[f32]) -> Result<String, RemoteFailure> {
        match self.request(samples, "json")? {
            Reply::Json(json) => {
                self.record_detected_language(&json);
                Ok(Self::reply_text(&json)?)
            }
            Reply::Rejected(message) => Err(TranscribeError::RemoteError(message).into()),
        }
    }

    /// Auto-detect dictation asks for `verbose_json` so OpenAI/Groq-compatible
    /// servers return the detected `language` field (#495). Falls back to plain
    /// `json` and remembers unsupported servers so they are only probed once.
    fn transcribe_auto_detect(&self, samples: &[f32]) -> Result<String, RemoteFailure> {
        if self.verbose_supported() == Some(false) {
            return self.transcribe_json(samples);
        }

        match self.request(samples, "verbose_json")? {
            Reply::Json(json) => {
                if json.get("language").is_none() && json.get("segments").is_none() {
                    self.remember_verbose(false);
                } else {
                    self.remember_verbose(true);
                }
                self.record_detected_language(&json);
                Ok(Self::reply_text(&json)?)
            }
            Reply::Rejected(message) => {
                tracing::debug!("verbose_json rejected during dictation: {}", message);
                let text = self.transcribe_json(samples)?;
                self.remember_verbose(false);
                Ok(text)
            }
        }
    }

    fn verbose_supported(&self) -> Option<bool> {
        self.verbose_json.lock().ok().and_then(|g| *g)
    }

    fn remember_verbose(&self, supported: bool) {
        if let Ok(mut g) = self.verbose_json.lock() {
            if g.is_none() {
                tracing::info!(
                    "Remote server {} segment timestamps (verbose_json)",
                    if supported {
                        "returns"
                    } else {
                        "does not return"
                    }
                );
            }
            *g = Some(supported);
        }
    }
}

/// Normalize a remote server's `language` value (English name like `"arabic"`,
/// ISO 639-1 code like `"ar"`, or BCP-47 tag like `"ar-SA"`) to a lowercase
/// ISO 639-1 code matching `[output.language_to_layout]` keys (#495).
fn normalize_detected_language(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    let candidate = lower.split(['-', '_']).next().unwrap_or("");
    if candidate.is_empty() || candidate == "auto" || candidate == "unknown" {
        return None;
    }
    // Deprecated ISO 639-1 code for Hebrew still returned by some Whisper servers.
    let candidate = if candidate == "iw" { "he" } else { candidate };

    if let Some(code) = whisper_language_name_to_code(candidate) {
        return Some(code.to_string());
    }

    Some(candidate.to_string())
}

/// Map a lowercase English Whisper language name to its ISO 639-1 code.
fn whisper_language_name_to_code(name: &str) -> Option<&'static str> {
    Some(match name {
        "english" => "en",
        "chinese" => "zh",
        "german" => "de",
        "spanish" | "castilian" => "es",
        "russian" => "ru",
        "korean" => "ko",
        "french" => "fr",
        "japanese" => "ja",
        "portuguese" => "pt",
        "turkish" => "tr",
        "polish" => "pl",
        "catalan" | "valencian" => "ca",
        "dutch" | "flemish" => "nl",
        "arabic" => "ar",
        "swedish" => "sv",
        "italian" => "it",
        "indonesian" => "id",
        "hindi" => "hi",
        "finnish" => "fi",
        "vietnamese" => "vi",
        "hebrew" => "he",
        "ukrainian" => "uk",
        "greek" => "el",
        "malay" => "ms",
        "czech" => "cs",
        "romanian" | "moldavian" | "moldovan" => "ro",
        "danish" => "da",
        "hungarian" => "hu",
        "tamil" => "ta",
        "norwegian" => "no",
        "thai" => "th",
        "urdu" => "ur",
        "croatian" => "hr",
        "bulgarian" => "bg",
        "lithuanian" => "lt",
        "latin" => "la",
        "maori" => "mi",
        "malayalam" => "ml",
        "welsh" => "cy",
        "slovak" => "sk",
        "telugu" => "te",
        "persian" => "fa",
        "latvian" => "lv",
        "bengali" => "bn",
        "serbian" => "sr",
        "azerbaijani" => "az",
        "slovenian" => "sl",
        "kannada" => "kn",
        "estonian" => "et",
        "macedonian" => "mk",
        "breton" => "br",
        "basque" => "eu",
        "icelandic" => "is",
        "armenian" => "hy",
        "nepali" => "ne",
        "mongolian" => "mn",
        "bosnian" => "bs",
        "kazakh" => "kk",
        "albanian" => "sq",
        "swahili" => "sw",
        "galician" => "gl",
        "marathi" => "mr",
        "punjabi" | "panjabi" => "pa",
        "sinhala" | "sinhalese" => "si",
        "khmer" => "km",
        "shona" => "sn",
        "yoruba" => "yo",
        "somali" => "so",
        "afrikaans" => "af",
        "occitan" => "oc",
        "georgian" => "ka",
        "belarusian" => "be",
        "tajik" => "tg",
        "sindhi" => "sd",
        "gujarati" => "gu",
        "amharic" => "am",
        "yiddish" => "yi",
        "lao" => "lo",
        "uzbek" => "uz",
        "faroese" => "fo",
        "haitian creole" | "haitian" => "ht",
        "pashto" | "pushto" => "ps",
        "turkmen" => "tk",
        "nynorsk" => "nn",
        "maltese" => "mt",
        "sanskrit" => "sa",
        "luxembourgish" | "letzeburgesch" => "lb",
        "myanmar" | "burmese" => "my",
        "tibetan" => "bo",
        "tagalog" => "tl",
        "malagasy" => "mg",
        "assamese" => "as",
        "tatar" => "tt",
        "hawaiian" => "haw",
        "lingala" => "ln",
        "hausa" => "ha",
        "bashkir" => "ba",
        "javanese" => "jw",
        "sundanese" => "su",
        "cantonese" => "yue",
        _ => return None,
    })
}

fn opus_encode_error(error: opus_pure::Error) -> TranscribeError {
    TranscribeError::AudioFormat(format!("Failed to encode Ogg Opus audio: {}", error))
}

/// The text of a whole chunk as one segment spanning it, the way engines
/// without timestamps report.
fn one_segment(text: String, duration_secs: f32) -> Vec<TimedSegment> {
    let text = text.trim();
    if text.is_empty() {
        Vec::new()
    } else {
        vec![TimedSegment {
            text: text.to_string(),
            start_secs: 0.0,
            end_secs: duration_secs,
            words: Vec::new(),
        }]
    }
}

/// The `segments` of a `verbose_json` reply, or `None` when there are none
/// to read (the server ignored the format or returned an empty `segments`
/// array alongside non-empty `text`). Text is trimmed, times clamped to the
/// audio, and segments without words dropped.
fn verbose_segments(json: &serde_json::Value, duration_secs: f32) -> Option<Vec<TimedSegment>> {
    let raw = json.get("segments")?.as_array()?;
    if raw.is_empty()
        && json
            .get("text")
            .and_then(|v| v.as_str())
            .is_some_and(|t| !t.trim().is_empty())
    {
        return None;
    }
    let mut out = Vec::new();
    for seg in raw {
        let text = seg.get("text")?.as_str()?.trim();
        let start = seg.get("start")?.as_f64()? as f32;
        let end = seg.get("end")?.as_f64()? as f32;
        if !text.chars().any(char::is_alphanumeric) {
            continue;
        }
        let start = start.max(0.0).min(duration_secs);
        out.push(TimedSegment {
            text: text.to_string(),
            start_secs: start,
            end_secs: end.clamp(start, duration_secs),
            words: Vec::new(),
        });
    }
    Some(out)
}

impl RemoteTranscriber {
    /// [`Transcriber::transcribe`], with the failure sorted for the local
    /// fallback.
    pub fn transcribe_reporting(&self, samples: &[f32]) -> Result<String, RemoteFailure> {
        self.clear_detected_language();
        if samples.is_empty() {
            return Err(TranscribeError::AudioFormat("Empty audio buffer".into()).into());
        }

        let duration_secs = samples.len() as f32 / 16000.0;
        tracing::debug!(
            "Sending {:.2}s of audio to remote server ({} samples)",
            duration_secs,
            samples.len()
        );

        let start = std::time::Instant::now();

        let text = if self.language.is_auto() && !self.translate {
            self.transcribe_auto_detect(samples)?
        } else {
            self.transcribe_json(samples)?
        };

        super::log_transcription("Remote transcription", start, &text);

        Ok(text)
    }

    /// [`Transcriber::transcribe_timed`], with the failure sorted for the
    /// local fallback. Asks for the server's segment timestamps
    /// (`verbose_json`), once per call while the server is known or
    /// presumed to have them. See the module docs for how a server without
    /// them is detected and remembered.
    pub fn transcribe_timed_reporting(
        &self,
        samples: &[f32],
    ) -> Result<Vec<TimedSegment>, RemoteFailure> {
        self.transcribe_timed_inner(samples, false)
    }

    fn transcribe_timed_inner(
        &self,
        samples: &[f32],
        retry_unavailable_4xx_as_json: bool,
    ) -> Result<Vec<TimedSegment>, RemoteFailure> {
        self.clear_detected_language();
        if samples.is_empty() {
            return Err(TranscribeError::AudioFormat("Empty audio buffer".into()).into());
        }
        let duration_secs = samples.len() as f32 / 16000.0;
        if self.verbose_supported() == Some(false) {
            return Ok(one_segment(self.transcribe_json(samples)?, duration_secs));
        }

        let start = std::time::Instant::now();
        let reply = match self.request(samples, "verbose_json") {
            Ok(reply) => reply,
            Err(RemoteFailure::Unreachable(TranscribeError::RemoteError(message)))
                if retry_unavailable_4xx_as_json
                    && (message.starts_with("Server returned 408:")
                        || message.starts_with("Server returned 429:")) =>
            {
                Reply::Rejected(message)
            }
            Err(other) => return Err(other),
        };
        match reply {
            Reply::Json(json) => {
                self.record_detected_language(&json);
                match verbose_segments(&json, duration_secs) {
                    Some(segments) => {
                        self.remember_verbose(true);
                        tracing::info!(
                            "Remote timed transcription of {:.2}s completed in {:.2}s: {} segment(s)",
                            duration_secs,
                            start.elapsed().as_secs_f32(),
                            segments.len()
                        );
                        Ok(segments)
                    }
                    None => {
                        // Answered, just without segments: use the text, and ask
                        // for plain json from now on.
                        self.remember_verbose(false);
                        Ok(one_segment(Self::reply_text(&json)?, duration_secs))
                    }
                }
            }
            Reply::Rejected(message) => {
                tracing::debug!("verbose_json rejected: {}", message);
                // Only a server that then takes plain json has shown the
                // format is the problem; a bad key fails both and is not
                // remembered as "no segments".
                let text = self.transcribe_json(samples)?;
                self.remember_verbose(false);
                Ok(one_segment(text, duration_secs))
            }
        }
    }
}

impl Transcriber for RemoteTranscriber {
    fn set_vocabulary(&self, terms: &[String]) {
        if let Ok(mut active) = self.active_vocabulary.lock() {
            active.clear();
            active.extend_from_slice(terms);
        }
    }

    fn transcribe(&self, samples: &[f32]) -> Result<String, TranscribeError> {
        self.transcribe_reporting(samples)
            .map_err(RemoteFailure::into_error)
    }

    fn transcribe_timed(&self, samples: &[f32]) -> Result<Vec<TimedSegment>, TranscribeError> {
        self.transcribe_timed_inner(samples, true)
            .map_err(RemoteFailure::into_error)
    }

    fn last_detected_language(&self) -> Option<String> {
        self.last_detected_language
            .lock()
            .ok()
            .and_then(|g| g.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long the loopback fixtures and their client wait on each other.
    /// A passing request is answered in milliseconds, so only a genuine
    /// hang reaches it; it is generous so a loaded CI machine never turns a
    /// slow round trip into a failure.
    const FIXTURE_TIMEOUT: Duration = Duration::from_secs(60);

    /// Read one HTTP request (headers, then a Content-Length body) from a
    /// fixture connection. An error means the client went away; the fixture
    /// drops that connection rather than panicking, and the client's own
    /// error is what the test reports.
    fn read_request(stream: &mut std::net::TcpStream, max: usize) -> std::io::Result<Vec<u8>> {
        use std::io::{Error, ErrorKind, Read};
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(FIXTURE_TIMEOUT))?;
        stream.set_write_timeout(Some(FIXTURE_TIMEOUT))?;
        let mut request = Vec::new();
        let header_end = loop {
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            request.push(byte[0]);
            if request.len() >= max {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "request headers too long",
                ));
            }
            if request.ends_with(b"\r\n\r\n") {
                break request.len();
            }
        };
        let headers = String::from_utf8_lossy(&request).into_owned();
        let length: usize = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse().ok())?
            })
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "no Content-Length"))?;
        request.resize(header_end + length, 0);
        stream.read_exact(&mut request[header_end..])?;
        Ok(request)
    }

    /// 1.2.2's regression test for a fixture socket accepted in nonblocking
    /// mode (BSD sockets inherit the listener's): read_request must switch
    /// it back to blocking and read a request that arrives in fragments.
    #[test]
    fn fixture_reads_a_fragmented_request_after_a_nonblocking_accept() {
        use std::io::Write;
        use std::net::{TcpListener, TcpStream};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        // Emulate BSD accepted-socket inheritance even on Linux.
        stream.set_nonblocking(true).unwrap();
        client
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let reader = std::thread::spawn(move || read_request(&mut stream, 16_384));
        for fragment in [
            &b"POST / HTTP/1.1\r\nContent-Len"[..],
            &b"gth: 4\r\n\r"[..],
            &b"\n"[..],
            &b"\0\xff"[..],
            &b"\x01\x80"[..],
        ] {
            std::thread::sleep(Duration::from_millis(50));
            client.write_all(fragment).unwrap();
        }
        let request = reader.join().unwrap().unwrap();
        assert_eq!(
            request,
            b"POST / HTTP/1.1\r\nContent-Length: 4\r\n\r\n\0\xff\x01\x80"
        );
    }

    // The listener is loopback-only; release verification runs these tests in
    // the private no-egress NAS container, never against a provider or desktop.
    fn capture_request(endpoint_suffix: &str, translate: bool) -> String {
        capture_request_with_format(endpoint_suffix, translate, RemoteAudioFormat::Wav)
    }

    fn capture_request_with_format(
        endpoint_suffix: &str,
        translate: bool,
        audio_format: RemoteAudioFormat,
    ) -> String {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + FIXTURE_TIMEOUT;
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(std::time::Instant::now() < deadline, "no fixture request");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("fixture accept failed: {error}"),
                }
            };
            let request = read_request(&mut stream, 16_384).expect("fixture request");
            assert!(request.len() < 16_384);
            let response = r#"{"text":" fixture transcript "}"#;
            // The client may already have gone; its error is the failure.
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", response.len(), response);
            String::from_utf8_lossy(&request).into_owned()
        });
        let config = WhisperConfig {
            remote_endpoint: Some(format!("http://{address}{endpoint_suffix}")),
            remote_model: Some("fixture-model".into()),
            remote_api_key: Some("fixture-not-a-secret".into()),
            language: LanguageConfig::Single("fr".into()),
            initial_prompt: Some("Technical discussion.".into()),
            remote_audio_format: audio_format,
            remote_timeout_secs: Some(FIXTURE_TIMEOUT.as_secs()),
            translate,
            ..Default::default()
        };
        let transcriber = RemoteTranscriber::new(&config).unwrap();
        transcriber.set_vocabulary(&["Voxtype".into(), "PipeWire".into()]);
        let result = transcriber.transcribe(&[0.0, 0.0]);
        let request = server.join().unwrap();
        assert_eq!(result.unwrap(), "fixture transcript");
        let headers = request
            .split("\r\n\r\n")
            .next()
            .unwrap()
            .to_ascii_lowercase();
        assert!(headers.contains("authorization: bearer fixture-not-a-secret\r\n"));
        assert!(headers.contains("content-type: multipart/form-data; boundary="));
        for field in [
            "name=\"model\"\r\n\r\nfixture-model\r\n",
            "name=\"language\"\r\n\r\nfr\r\n",
            "Technical discussion.\nVocabulary: Voxtype, PipeWire",
            "name=\"response_format\"\r\n\r\njson\r\n",
        ] {
            assert!(request.contains(field), "missing multipart field: {field}");
        }
        match audio_format {
            RemoteAudioFormat::Wav => {
                assert!(request.contains("filename=\"audio.wav\""));
                assert!(request.contains("Content-Type: audio/wav"));
                assert!(request.contains("RIFF"));
            }
            RemoteAudioFormat::Opus => {
                assert!(request.contains("filename=\"audio.opus\""));
                assert!(request.contains("Content-Type: audio/ogg"));
                assert!(request.contains("OggS"));
                assert!(request.contains("OpusHead"));
            }
        }
        request.lines().next().unwrap().to_string()
    }

    /// A loopback server that answers each request with the next scripted
    /// (status, body) and reports the `response_format` each one asked for.
    /// No provider is ever contacted.
    fn scripted(
        replies: Vec<(u16, &'static str)>,
    ) -> (WhisperConfig, std::thread::JoinHandle<Vec<String>>) {
        use std::io::Write;
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let mut formats = Vec::new();
            for (status, body) in replies {
                let deadline = std::time::Instant::now() + FIXTURE_TIMEOUT;
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            if std::time::Instant::now() > deadline {
                                return formats;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => panic!("fixture accept failed: {e}"),
                    }
                };
                // A client that hung up mid-request gets no reply and is not
                // recorded; the test fails on the client's error instead.
                let Ok(request) = read_request(&mut stream, 16_384) else {
                    continue;
                };
                let text = String::from_utf8_lossy(&request);
                let marker = "name=\"response_format\"\r\n\r\n";
                let at = text.find(marker).unwrap() + marker.len();
                formats.push(text[at..].split("\r\n").next().unwrap().to_string());
                let reason = if status == 200 { "OK" } else { "Error" };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
            }
            formats
        });
        let config = WhisperConfig {
            remote_endpoint: Some(format!("http://{address}")),
            remote_timeout_secs: Some(FIXTURE_TIMEOUT.as_secs()),
            ..Default::default()
        };
        (config, server)
    }

    const VERBOSE: &str = r#"{"text":"We ship. Agreed.","segments":[
        {"id":0,"start":0.0,"end":4.5,"text":" We ship."},
        {"id":1,"start":4.5,"end":13.0,"text":" Agreed."},
        {"id":2,"start":13.0,"end":14.0,"text":" ..."},
        {"id":3,"start":28.0,"end":31.0,"text":" Bye."}]}"#;
    const PLAIN: &str = r#"{"text":" We ship. Agreed. "}"#;

    fn spans(segments: &[TimedSegment]) -> Vec<(&str, f32, f32)> {
        segments
            .iter()
            .map(|s| (s.text.as_str(), s.start_secs, s.end_secs))
            .collect()
    }

    #[test]
    fn verbose_json_segments_are_used_and_remembered() {
        let (config, server) = scripted(vec![(200, VERBOSE), (200, VERBOSE)]);
        let t = RemoteTranscriber::new(&config).unwrap();
        let audio = vec![0.0f32; 30 * 16000];
        let got = t.transcribe_timed(&audio).unwrap();
        assert_eq!(
            spans(&got),
            vec![
                ("We ship.", 0.0, 4.5),
                ("Agreed.", 4.5, 13.0),
                // Clamped to the 30 s of audio; "..." has no words.
                ("Bye.", 28.0, 30.0),
            ]
        );
        assert_eq!(t.transcribe_timed(&audio).unwrap().len(), 3);
        assert_eq!(server.join().unwrap(), vec!["verbose_json", "verbose_json"]);
        assert_eq!(t.verbose_supported(), Some(true));
    }

    #[test]
    fn a_server_that_rejects_verbose_json_gets_plain_json_from_then_on() {
        let (config, server) = scripted(vec![
            (400, r#"{"error":"unsupported response_format"}"#),
            (200, PLAIN),
            (200, PLAIN),
        ]);
        let t = RemoteTranscriber::new(&config).unwrap();
        let audio = vec![0.0f32; 16000 * 10];
        assert_eq!(
            spans(&t.transcribe_timed(&audio).unwrap()),
            vec![("We ship. Agreed.", 0.0, 10.0)]
        );
        assert_eq!(t.transcribe_timed(&audio).unwrap().len(), 1);
        assert_eq!(server.join().unwrap(), vec!["verbose_json", "json", "json"]);
    }

    #[test]
    fn remote_only_timed_retries_plain_json_after_429_on_verbose_json() {
        let (config, server) = scripted(vec![(429, r#"{"error":"try again"}"#), (200, PLAIN)]);
        let t = RemoteTranscriber::new(&config).unwrap();
        let audio = vec![0.0f32; 16000 * 10];
        assert_eq!(
            spans(&t.transcribe_timed(&audio).unwrap()),
            vec![("We ship. Agreed.", 0.0, 10.0)]
        );
        assert_eq!(server.join().unwrap(), vec!["verbose_json", "json"]);
    }

    #[test]
    fn empty_segments_with_non_empty_text_degrades_to_single_clip_segment() {
        let reply = r#"{"text":" Hello from remote. ","segments":[]}"#;
        let (config, server) = scripted(vec![(200, reply)]);
        let t = RemoteTranscriber::new(&config).unwrap();
        let audio = vec![0.0f32; 16000 * 4];
        assert_eq!(
            spans(&t.transcribe_timed(&audio).unwrap()),
            vec![("Hello from remote.", 0.0, 4.0)]
        );
        assert_eq!(server.join().unwrap(), vec!["verbose_json"]);
    }

    #[test]
    fn a_server_that_ignores_verbose_json_is_not_asked_again() {
        let (config, server) = scripted(vec![(200, PLAIN), (200, PLAIN)]);
        let t = RemoteTranscriber::new(&config).unwrap();
        let audio = vec![0.0f32; 16000 * 10];
        assert_eq!(t.transcribe_timed(&audio).unwrap().len(), 1);
        assert_eq!(t.transcribe_timed(&audio).unwrap().len(), 1);
        // One request each: the ignored format cost nothing extra.
        assert_eq!(server.join().unwrap(), vec!["verbose_json", "json"]);
    }

    #[test]
    fn failures_that_are_not_about_the_format_are_not_remembered() {
        let (config, server) = scripted(vec![
            (500, r#"{"error":"busy"}"#),
            (401, r#"{"error":"bad key"}"#),
            (401, r#"{"error":"bad key"}"#),
            (200, VERBOSE),
        ]);
        let t = RemoteTranscriber::new(&config).unwrap();
        let audio = vec![0.0f32; 16000 * 30];
        assert!(t.transcribe_timed(&audio).is_err(), "5xx is an error");
        assert_eq!(t.verbose_supported(), None);
        assert!(t.transcribe_timed(&audio).is_err(), "bad key fails both");
        assert_eq!(t.verbose_supported(), None);
        assert_eq!(t.transcribe_timed(&audio).unwrap().len(), 3);
        assert_eq!(
            server.join().unwrap(),
            vec!["verbose_json", "verbose_json", "json", "verbose_json"]
        );
    }

    #[test]
    fn dictation_still_asks_for_plain_json() {
        let (config, server) = scripted(vec![(200, PLAIN)]);
        let t = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(t.transcribe(&[0.0; 16000]).unwrap(), "We ship. Agreed.");
        assert_eq!(server.join().unwrap(), vec!["json"]);
        // Explicit configured language ("en") is propagated when the server
        // returns plain JSON without a `language` field (#495).
        assert_eq!(t.last_detected_language().as_deref(), Some("en"));
    }

    #[test]
    fn auto_detect_dictation_uses_verbose_json_and_normalizes_detected_language() {
        let (mut config, server) = scripted(vec![(
            200,
            r#"{"text":"السلام عليكم","language":"arabic","segments":[]}"#,
        )]);
        config.language = crate::config::LanguageConfig::Single("auto".into());
        let t = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(t.transcribe(&[0.0; 16000]).unwrap(), "السلام عليكم");
        assert_eq!(t.last_detected_language().as_deref(), Some("ar"));
        assert_eq!(server.join().unwrap(), vec!["verbose_json"]);
    }

    #[test]
    fn auto_detect_dictation_falls_back_to_json_when_verbose_rejected() {
        let (mut config, server) = scripted(vec![
            (400, r#"{"error":"unsupported response_format"}"#),
            (200, PLAIN),
            (200, PLAIN),
        ]);
        config.language = crate::config::LanguageConfig::Single("auto".into());
        let t = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(t.transcribe(&[0.0; 16000]).unwrap(), "We ship. Agreed.");
        assert_eq!(t.last_detected_language(), None);
        assert_eq!(t.transcribe(&[0.0; 16000]).unwrap(), "We ship. Agreed.");
        assert_eq!(server.join().unwrap(), vec!["verbose_json", "json", "json"]);
    }

    #[test]
    fn normalize_detected_language_maps_names_and_tags_to_iso_codes() {
        assert_eq!(normalize_detected_language("arabic").as_deref(), Some("ar"));
        assert_eq!(normalize_detected_language("Arabic").as_deref(), Some("ar"));
        assert_eq!(normalize_detected_language("ar-SA").as_deref(), Some("ar"));
        assert_eq!(normalize_detected_language("hebrew").as_deref(), Some("he"));
        assert_eq!(normalize_detected_language("iw").as_deref(), Some("he"));
        assert_eq!(
            normalize_detected_language("english").as_deref(),
            Some("en")
        );
        assert_eq!(normalize_detected_language("auto"), None);
        assert_eq!(normalize_detected_language(""), None);
    }

    /// A meeting chunk through a remote server with segments: one request,
    /// a line per segment, each fitted to its speech like local Whisper's,
    /// and a segment over silence dropped.
    #[test]
    fn remote_meeting_chunks_get_fitted_lines() {
        use crate::meeting::chunk::{ChunkConfig, ChunkProcessor};
        use crate::meeting::data::AudioSource;

        let (config, server) = scripted(vec![(200, VERBOSE)]);
        let t = std::sync::Arc::new(RemoteTranscriber::new(&config).unwrap());
        let mut audio = vec![0.0f32; 30 * 16000];
        for (start, end) in [(2.0f32, 4.0f32), (10.0, 12.5)] {
            let span = (start * 16000.0) as usize..(end * 16000.0) as usize;
            for (i, sample) in audio[span.clone()].iter_mut().enumerate() {
                let t = (span.start + i) as f32 / 16000.0;
                *sample = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
            }
        }
        let mut processor = ChunkProcessor::new(ChunkConfig::default(), t);
        let mut buffer = processor.new_buffer(1, AudioSource::Loopback, 30_000);
        buffer.add_samples(&audio);
        let segments = processor.process_chunk(buffer).unwrap().segments;
        // Fitted to 2-4 s and 10-12.5 s plus the 200 ms pad (within one
        // 30 ms analysis frame), offset by 30 s; "Bye." at 28-30 s is over
        // silence and dropped.
        let texts: Vec<&str> = segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, vec!["We ship.", "Agreed."], "{segments:?}");
        for (seg, (start, end)) in segments.iter().zip([(31_800, 34_200), (39_800, 42_700)]) {
            assert!(
                seg.start_ms.abs_diff(start) <= 30 && seg.end_ms.abs_diff(end) <= 30,
                "{segments:?}"
            );
        }
        assert_eq!(server.join().unwrap(), vec!["verbose_json"]);
    }

    #[test]
    fn endpoint_compatibility_openrouter_transcription() {
        assert_eq!(
            capture_request("/api/v1", false),
            "POST /api/v1/audio/transcriptions HTTP/1.1"
        );
    }

    #[test]
    fn endpoint_compatibility_versioned_translation() {
        assert_eq!(
            capture_request("/v1/", true),
            "POST /v1/audio/translations HTTP/1.1"
        );
    }

    #[test]
    fn remote_upload_uses_ogg_opus_when_configured() {
        assert_eq!(
            capture_request_with_format("", false, RemoteAudioFormat::Opus),
            "POST /v1/audio/transcriptions HTTP/1.1"
        );
    }

    #[test]
    fn endpoint_compatibility_query_stays_after_request_path() {
        assert_eq!(
            capture_request("/api/v1?route=/v1", false),
            "POST /api/v1/audio/transcriptions?route=/v1 HTTP/1.1"
        );
    }

    #[test]
    fn endpoint_compatibility_url_component_boundaries() {
        for (endpoint, expected) in [
            ("https://v1", "https://v1/v1/audio/transcriptions"),
            (
                "https://example.test/api/v1?route=/v1",
                "https://example.test/api/v1/audio/transcriptions?route=/v1",
            ),
            (
                "https://example.test/api/v1#section/v1",
                "https://example.test/api/v1/audio/transcriptions#section/v1",
            ),
        ] {
            let config = WhisperConfig {
                remote_endpoint: Some(endpoint.into()),
                ..Default::default()
            };
            assert_eq!(
                RemoteTranscriber::new(&config).unwrap().request_url(),
                expected,
                "{endpoint}"
            );
        }
    }

    #[test]
    fn endpoint_compatibility_http_base_matrix() {
        for (suffix, prefix) in [
            ("", ""),
            ("/", ""),
            ("/api", "/api"),
            ("/api/", "/api"),
            ("/v1", ""),
            ("/v1/", ""),
            ("/api/v1", "/api"),
            ("/api/v1/", "/api"),
        ] {
            for translate in [false, true] {
                let task = if translate {
                    "translations"
                } else {
                    "transcriptions"
                };
                assert_eq!(
                    capture_request(suffix, translate),
                    format!("POST {prefix}/v1/audio/{task} HTTP/1.1"),
                    "{suffix}"
                );
            }
        }
    }

    #[test]
    fn endpoint_compatibility_https_path_matrix() {
        for (suffix, prefix) in [
            ("", ""),
            ("/", ""),
            ("/api", "/api"),
            ("/api/", "/api"),
            ("/v1", ""),
            ("/v1/", ""),
            ("/api/v1", "/api"),
            ("/api/v1/", "/api"),
            ("/v10", "/v10"),
            ("/api/v1/resources", "/api/v1/resources"),
            ("/custom/inference", "/custom/inference"),
            ("/api/audio/transcriptions", "/api/audio/transcriptions"),
            ("/api%2Ftenant/v1", "/api%2Ftenant"),
        ] {
            for translate in [false, true] {
                let config = WhisperConfig {
                    remote_endpoint: Some(format!("https://example.test{suffix}")),
                    translate,
                    ..Default::default()
                };
                let task = if translate {
                    "translations"
                } else {
                    "transcriptions"
                };
                assert_eq!(
                    RemoteTranscriber::new(&config).unwrap().request_url(),
                    format!("https://example.test{prefix}/v1/audio/{task}"),
                    "{suffix}"
                );
            }
        }
    }

    #[test]
    fn test_encode_wav_basic() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            ..Default::default()
        };

        let _transcriber = RemoteTranscriber::new(&config).unwrap();

        // Create a simple sine wave
        let samples: Vec<f32> = (0..16000)
            .map(|i| (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / 16000.0).sin() * 0.5)
            .collect();

        let wav = encode_wav_s16le(&samples).unwrap();

        // WAV header is 44 bytes, then 16000 samples * 2 bytes = 32000 bytes
        assert_eq!(wav.len(), 44 + 32000);

        // Check WAV magic
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
    }

    #[test]
    fn test_encode_opus_basic_and_roundtrips() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        let samples: Vec<f32> = (0..16000)
            .map(|i| (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / 16000.0).sin() * 0.5)
            .collect();

        let opus = transcriber.encode_opus(&samples, 32).unwrap();
        let wav = encode_wav_s16le(&samples).unwrap();
        assert_eq!(&opus[..4], b"OggS");
        assert!(opus.windows(8).any(|window| window == b"OpusHead"));
        assert!(
            opus.len() < wav.len() / 2,
            "expected compressed Opus ({} bytes) to be much smaller than WAV ({} bytes)",
            opus.len(),
            wav.len()
        );

        let mut reader = opus_pure::OggOpusReader::new(std::io::Cursor::new(opus)).unwrap();
        let head = reader.head().clone();
        assert_eq!(head.channel_count, 1);
        assert_eq!(head.input_sample_rate, 16000);
        let mut decoder = head.decoder(16000).unwrap();
        let mut trim = opus_pure::Trim::new(&head, 16000, 1).unwrap();
        let mut block = vec![0.0f32; opus_pure::MAX_PACKET_SAMPLES];
        let mut decoded = Vec::new();
        for packet in reader.packets() {
            let packet = packet.unwrap();
            let n = decoder
                .decode(&packet.data, opus_pure::MAX_PACKET_SAMPLES, &mut block)
                .unwrap();
            decoded.extend_from_slice(trim.keep(&packet, &block[..n]));
        }
        assert_eq!(decoded.len(), samples.len());
    }

    #[test]
    fn test_multipart_body_uses_opus_upload_metadata() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            remote_audio_format: RemoteAudioFormat::Opus,
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        let (_, body) =
            transcriber.build_multipart_body_as(b"oggdata", "json", "audio.opus", "audio/ogg");
        let body_str = String::from_utf8_lossy(&body);
        assert!(body_str.contains("filename=\"audio.opus\""));
        assert!(body_str.contains("Content-Type: audio/ogg\r\n\r\n"));
        assert!(body_str.contains("oggdata"));
    }

    #[test]
    fn test_config_validation_missing_endpoint() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: None, // Missing!
            ..Default::default()
        };

        let result = RemoteTranscriber::new(&config);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("remote_endpoint"));
    }

    #[test]
    fn test_endpoint_normalization_bare_host() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("https://api.openai.com".to_string()),
            ..Default::default()
        };
        let transcriber = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(
            transcriber.request_url(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
    }

    #[test]
    fn test_endpoint_normalization_trailing_slash() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("https://api.openai.com/".to_string()),
            ..Default::default()
        };
        let transcriber = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(
            transcriber.request_url(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
    }

    #[test]
    fn test_endpoint_normalization_trailing_v1() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("https://api.openai.com/v1".to_string()),
            ..Default::default()
        };
        let transcriber = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(
            transcriber.request_url(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
    }

    #[test]
    fn test_endpoint_normalization_trailing_v1_with_slash() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("https://api.openai.com/v1/".to_string()),
            ..Default::default()
        };
        let transcriber = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(
            transcriber.request_url(),
            "https://api.openai.com/v1/audio/transcriptions"
        );
    }

    #[test]
    fn test_config_validation_invalid_url() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("not-a-url".to_string()),
            ..Default::default()
        };

        let result = RemoteTranscriber::new(&config);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("http://"));
    }

    #[test]
    fn test_multipart_body_structure() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            remote_model: Some("large-v3".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        let wav_data = vec![0u8; 100]; // Dummy data

        let (boundary, body) = transcriber.build_multipart_body(&wav_data);

        let body_str = String::from_utf8_lossy(&body);

        // Verify boundary is used
        assert!(body_str.contains(&boundary));

        // Verify required fields
        assert!(body_str.contains("name=\"file\""));
        assert!(body_str.contains("filename=\"audio.wav\""));
        assert!(body_str.contains("name=\"model\""));
        assert!(body_str.contains("large-v3"));
        assert!(body_str.contains("name=\"language\""));
        assert!(body_str.contains("name=\"response_format\""));
        assert!(body_str.contains("json"));
    }

    #[test]
    fn test_multipart_body_omits_language_when_auto() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            language: LanguageConfig::Single("auto".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        let wav_data = vec![0u8; 100];

        let (_boundary, body) = transcriber.build_multipart_body(&wav_data);
        let body_str = String::from_utf8_lossy(&body);

        assert!(!body_str.contains("name=\"language\""));
    }

    #[test]
    fn test_multipart_body_sends_auto_language_when_enabled() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            language: LanguageConfig::Single("auto".to_string()),
            remote_send_auto_language: true,
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        let wav_data = vec![0u8; 100];

        let (_boundary, body) = transcriber.build_multipart_body(&wav_data);
        let body_str = String::from_utf8_lossy(&body);

        assert!(body_str.contains("name=\"language\"\r\n\r\nauto\r\n"));
    }

    #[test]
    fn test_multipart_body_includes_prompt() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            initial_prompt: Some("Technical discussion about Rust and Kubernetes.".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        let wav_data = vec![0u8; 100];

        let (_boundary, body) = transcriber.build_multipart_body(&wav_data);
        let body_str = String::from_utf8_lossy(&body);

        assert!(body_str.contains("name=\"prompt\""));
        assert!(body_str.contains("Technical discussion about Rust and Kubernetes."));
    }

    #[test]
    fn multipart_prompt_preserves_configured_prompt_and_adds_profile_vocabulary() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            initial_prompt: Some("Technical discussion.".to_string()),
            ..Default::default()
        };
        let transcriber = RemoteTranscriber::new(&config).unwrap();
        transcriber.set_vocabulary(&["Voxtype".into(), "PipeWire".into()]);

        let (_, body) = transcriber.build_multipart_body(&[0u8; 100]);
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("Technical discussion.\nVocabulary: Voxtype, PipeWire"));
    }

    #[test]
    fn test_multipart_body_excludes_empty_prompt() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            initial_prompt: Some("".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        let wav_data = vec![0u8; 100];

        let (_boundary, body) = transcriber.build_multipart_body(&wav_data);
        let body_str = String::from_utf8_lossy(&body);

        assert!(!body_str.contains("name=\"prompt\""));
    }

    #[test]
    fn test_multipart_body_excludes_prompt_when_none() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            initial_prompt: None,
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        let wav_data = vec![0u8; 100];

        let (_boundary, body) = transcriber.build_multipart_body(&wav_data);
        let body_str = String::from_utf8_lossy(&body);

        assert!(!body_str.contains("name=\"prompt\""));
    }

    #[test]
    fn test_translate_false_uses_transcriptions_endpoint() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            translate: false,
            remote_endpoint: Some("http://localhost:8080".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();

        // Verify translate flag is stored correctly
        assert!(!transcriber.translate);

        assert_eq!(
            transcriber.request_url(),
            "http://localhost:8080/v1/audio/transcriptions"
        );
    }

    #[test]
    fn test_translate_true_uses_translations_endpoint() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            translate: true,
            remote_endpoint: Some("http://localhost:8080".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();

        // Verify translate flag is stored correctly
        assert!(transcriber.translate);
        assert_eq!(transcriber.request_path(), "/v1/audio/translations");
        assert_eq!(
            transcriber.request_url(),
            "http://localhost:8080/v1/audio/translations"
        );
    }

    #[test]
    fn test_remote_path_overrides_openai_paths() {
        for translate in [false, true] {
            let config = WhisperConfig {
                mode: Some(crate::config::WhisperMode::Remote),
                translate,
                remote_endpoint: Some("http://localhost:8080".to_string()),
                remote_path: Some("/inference".to_string()),
                ..Default::default()
            };

            let transcriber = RemoteTranscriber::new(&config).unwrap();
            assert_eq!(transcriber.request_path(), "/inference");
            assert_eq!(transcriber.request_url(), "http://localhost:8080/inference");
        }
    }

    #[test]
    fn test_remote_path_gets_leading_slash() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            remote_path: Some("inference".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(transcriber.request_path(), "/inference");
    }

    #[test]
    fn test_remote_path_is_appended_without_v1_reuse() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("https://example.com/v1/".to_string()),
            remote_path: Some("/audio/transcriptions".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(
            transcriber.request_url(),
            "https://example.com/v1/audio/transcriptions"
        );
    }

    #[test]
    fn test_api_key_from_config() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            remote_api_key: Some("sk-test-key-123".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(transcriber.api_key, Some("sk-test-key-123".to_string()));
    }

    #[test]
    fn test_custom_timeout() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            remote_timeout_secs: Some(60),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(transcriber.timeout, Duration::from_secs(60));
    }

    #[test]
    fn test_default_timeout() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            ..Default::default()
        };

        let transcriber = RemoteTranscriber::new(&config).unwrap();
        assert_eq!(transcriber.timeout, Duration::from_secs(30));
    }

    /// No variables, and a home directory with no key files in it, so the
    /// tests never see a key on the machine that runs them.
    fn no_env(name: &str) -> Option<String> {
        (name == "HOME").then(|| "/nonexistent/voxtype-test-home".to_string())
    }

    fn preset_config(provider: &str) -> WhisperConfig {
        WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_provider: Some(provider.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn a_preset_fills_endpoint_model_and_key_variable() {
        let env = |name: &str| (name == "GROQ_API_KEY").then(|| "gsk-test".to_string());
        let t = RemoteTranscriber::with_env(&preset_config("groq"), env).unwrap();
        assert_eq!(
            t.request_url(),
            "https://api.groq.com/openai/v1/audio/transcriptions"
        );
        assert_eq!(t.model, "whisper-large-v3-turbo");
        assert_eq!(t.api_key.as_deref(), Some("gsk-test"));
    }

    #[test]
    fn explicit_remote_settings_win_over_the_preset() {
        let config = WhisperConfig {
            remote_endpoint: Some("https://proxy.example/v1".to_string()),
            remote_model: Some("whisper-large-v3".to_string()),
            remote_api_key: Some("from-config".to_string()),
            ..preset_config("groq")
        };
        let env = |_: &str| Some("from-env".to_string());
        let t = RemoteTranscriber::with_env(&config, env).unwrap();
        assert_eq!(
            t.request_url(),
            "https://proxy.example/v1/audio/transcriptions"
        );
        assert_eq!(t.model, "whisper-large-v3");
        assert_eq!(t.api_key.as_deref(), Some("from-config"));
    }

    #[test]
    fn voxtype_key_variable_beats_the_provider_variable() {
        let env = |name: &str| match name {
            "VOXTYPE_WHISPER_API_KEY" => Some("voxtype".to_string()),
            "OPENAI_API_KEY" => Some("openai".to_string()),
            _ => None,
        };
        let t = RemoteTranscriber::with_env(&preset_config("openai"), env).unwrap();
        assert_eq!(t.api_key.as_deref(), Some("voxtype"));
    }

    #[test]
    fn a_key_file_is_read_and_trimmed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("key");
        std::fs::write(&file, "  sk-file\n").unwrap();
        let config = WhisperConfig {
            remote_api_key_file: Some(file.display().to_string()),
            ..preset_config("openai")
        };
        let t = RemoteTranscriber::with_env(&config, no_env).unwrap();
        assert_eq!(t.api_key.as_deref(), Some("sk-file"));
    }

    #[test]
    fn a_missing_key_file_names_the_path() {
        let config = WhisperConfig {
            remote_api_key_file: Some("/nonexistent/voxtype-key".to_string()),
            ..preset_config("openai")
        };
        let err = RemoteTranscriber::with_env(&config, no_env).unwrap_err();
        assert!(
            err.to_string().contains("/nonexistent/voxtype-key"),
            "{err}"
        );
    }

    #[test]
    fn a_preset_without_a_key_fails_early_and_names_the_variable() {
        let err = RemoteTranscriber::with_env(&preset_config("together"), no_env).unwrap_err();
        assert!(err.to_string().contains("TOGETHER_API_KEY"), "{err}");
    }

    #[test]
    fn an_unknown_preset_lists_the_choices() {
        let err = RemoteTranscriber::with_env(&preset_config("acme"), no_env).unwrap_err();
        let message = err.to_string();
        assert!(
            message.contains("acme") && message.contains("groq"),
            "{message}"
        );
    }

    #[test]
    fn no_preset_keeps_the_old_behavior() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            ..Default::default()
        };
        let t = RemoteTranscriber::with_env(&config, no_env).unwrap();
        assert_eq!(t.model, "whisper-1");
        assert_eq!(t.api_key, None);
        let err = RemoteTranscriber::with_env(
            &WhisperConfig {
                mode: Some(crate::config::WhisperMode::Remote),
                ..Default::default()
            },
            no_env,
        )
        .unwrap_err();
        assert!(err.to_string().contains("remote_endpoint is required"));
    }

    #[test]
    fn translation_uses_the_preset_translation_model() {
        let config = WhisperConfig {
            translate: true,
            ..preset_config("groq")
        };
        let env = |_: &str| Some("k".to_string());
        let t = RemoteTranscriber::with_env(&config, env).unwrap();
        assert_eq!(t.model, "whisper-large-v3");
        assert!(t.request_url().ends_with("/audio/translations"));
    }

    #[test]
    fn translation_on_a_provider_without_it_is_a_config_error() {
        for id in ["mistral", "openai", "aiapi_network"] {
            let config = WhisperConfig {
                translate: true,
                ..preset_config(id)
            };
            let env = |_: &str| Some("k".to_string());
            let err = RemoteTranscriber::with_env(&config, env).unwrap_err();
            assert!(err.to_string().contains("translat"), "{id}: {err}");
        }
    }

    /// Every preset produces a request the loopback fixture would accept:
    /// an https URL on the OpenAI path and a non-empty model.
    #[test]
    fn every_preset_builds_an_openai_style_request() {
        let env = |_: &str| Some("k".to_string());
        for p in crate::config::REMOTE_PROVIDERS {
            let t = RemoteTranscriber::with_env(&preset_config(p.id), env).unwrap();
            let url = t.request_url();
            assert!(url.starts_with("https://"), "{}: {url}", p.id);
            assert!(url.ends_with("/v1/audio/transcriptions"), "{}: {url}", p.id);
            assert!(!url.contains("/v1/v1"), "{}: {url}", p.id);
        }
    }

    /// Answer one request on a loopback port with `status` and `body`, and
    /// hand back what the client sent.
    fn serve_once(
        status: &'static str,
        body: &'static str,
    ) -> (std::net::SocketAddr, std::thread::JoinHandle<String>) {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("fixture accept");
            let request = read_request(&mut stream, 1 << 20).expect("fixture request");
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            String::from_utf8_lossy(&request).into_owned()
        });
        (address, server)
    }

    /// A preset's model and key variable reach the wire. The endpoint is
    /// pointed at a loopback fixture: no provider is ever called.
    #[test]
    fn a_preset_request_carries_its_model_and_key() {
        let (address, server) = serve_once("200 OK", r#"{"text":"hello"}"#);
        let config = WhisperConfig {
            remote_endpoint: Some(format!("http://{address}")),
            remote_timeout_secs: Some(FIXTURE_TIMEOUT.as_secs()),
            ..preset_config("groq")
        };
        let env =
            |name: &str| (name == "VOXTYPE_WHISPER_API_KEY").then(|| "gsk-fixture".to_string());
        let t = RemoteTranscriber::with_env(&config, env).unwrap();
        assert_eq!(t.transcribe(&[0.0; 160]).unwrap(), "hello");
        let request = server.join().unwrap();
        assert!(
            request.starts_with("POST /v1/audio/transcriptions "),
            "{request}"
        );
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("authorization: bearer gsk-fixture\r\n"));
        assert!(request.contains("name=\"model\"\r\n\r\nwhisper-large-v3-turbo\r\n"));
    }

    fn body_for(config: &WhisperConfig) -> String {
        let env = |_: &str| Some("k".to_string());
        let t = RemoteTranscriber::with_env(config, env).unwrap();
        t.set_vocabulary(&["Voxtype".into()]);
        let (_, body) = t.build_multipart_body(&[0u8; 8]);
        String::from_utf8_lossy(&body).into_owned()
    }

    #[test]
    fn model_comes_before_file_in_the_body() {
        let body = body_for(&preset_config("together"));
        let model = body.find("name=\"model\"").unwrap();
        let file = body.find("name=\"file\"").unwrap();
        assert!(model < file, "{body}");
    }

    #[test]
    fn together_sends_auto_language_explicitly() {
        let config = WhisperConfig {
            language: LanguageConfig::Single("auto".into()),
            ..preset_config("together")
        };
        assert!(body_for(&config).contains("name=\"language\"\r\n\r\nauto\r\n"));
    }

    #[test]
    fn mistral_never_sends_auto_prompt_or_response_format() {
        let config = WhisperConfig {
            language: LanguageConfig::Single("auto".into()),
            remote_send_auto_language: true,
            initial_prompt: Some("Context.".into()),
            ..preset_config("mistral")
        };
        let body = body_for(&config);
        for absent in [
            "name=\"language\"",
            "name=\"prompt\"",
            "name=\"response_format\"",
        ] {
            assert!(!body.contains(absent), "{absent} in {body}");
        }
        let config = WhisperConfig {
            language: LanguageConfig::Single("de".into()),
            ..preset_config("mistral")
        };
        assert!(body_for(&config).contains("name=\"language\"\r\n\r\nde\r\n"));
    }

    #[test]
    fn aiapi_network_never_sends_auto_but_keeps_prompt_and_format() {
        let config = WhisperConfig {
            language: LanguageConfig::Single("auto".into()),
            remote_send_auto_language: true,
            initial_prompt: Some("Context.".into()),
            ..preset_config("aiapi_network")
        };
        let body = body_for(&config);
        assert!(!body.contains("name=\"language\""), "{body}");
        assert!(body.contains("name=\"model\"\r\n\r\nwhisper-large-v3\r\n"));
        assert!(body.contains("name=\"prompt\"\r\n\r\nContext."));
        assert!(body.contains("name=\"response_format\"\r\n\r\njson\r\n"));
        let config = WhisperConfig {
            language: LanguageConfig::Single("de".into()),
            ..preset_config("aiapi_network")
        };
        assert!(body_for(&config).contains("name=\"language\"\r\n\r\nde\r\n"));
    }

    #[test]
    fn gpt_transcribe_sends_a_language_list_and_never_language() {
        let config = WhisperConfig {
            language: LanguageConfig::Multiple(vec!["en".into(), "fr".into()]),
            ..preset_config("openai")
        };
        let body = body_for(&config);
        assert!(
            body.contains("name=\"languages[]\"\r\n\r\nen\r\n"),
            "{body}"
        );
        assert!(
            body.contains("name=\"languages[]\"\r\n\r\nfr\r\n"),
            "{body}"
        );
        assert!(!body.contains("name=\"language\""), "{body}");

        let config = WhisperConfig {
            language: LanguageConfig::Single("auto".into()),
            remote_send_auto_language: true,
            ..preset_config("openai")
        };
        let body = body_for(&config);
        assert!(!body.contains("languages[]") && !body.contains("name=\"language\""));
    }

    #[test]
    fn a_model_override_under_the_openai_preset_gets_the_singular_field() {
        let config = WhisperConfig {
            remote_model: Some("whisper-1".into()),
            language: LanguageConfig::Single("en".into()),
            remote_keywords: vec!["Voxtype".into(), "PipeWire".into()],
            ..preset_config("openai")
        };
        let body = body_for(&config);
        assert!(body.contains("name=\"language\"\r\n\r\nen\r\n"), "{body}");
        assert!(!body.contains("languages[]"), "{body}");
        assert!(!body.contains("keywords[]"), "{body}");
    }

    #[test]
    fn gpt_transcribe_sends_repeated_keywords_and_language_hints() {
        for model in [
            None,
            Some("gpt-transcribe".to_string()),
            Some("gpt-transcribe-mini".to_string()),
            Some("gpt-live-transcribe".to_string()),
        ] {
            let config = WhisperConfig {
                remote_model: model.clone(),
                language: LanguageConfig::Multiple(vec!["en".into(), "pl".into()]),
                remote_keywords: vec![
                    " Voxtype ".into(),
                    "".into(),
                    "   ".into(),
                    "PipeWire".into(),
                    "Hyprland".into(),
                ],
                ..preset_config("openai")
            };
            let body = body_for(&config);
            assert!(
                body.contains("name=\"languages[]\"\r\n\r\nen\r\n"),
                "{model:?}: {body}"
            );
            assert!(
                body.contains("name=\"languages[]\"\r\n\r\npl\r\n"),
                "{model:?}: {body}"
            );
            assert!(!body.contains("name=\"language\""), "{model:?}: {body}");
            assert!(
                body.contains("name=\"keywords[]\"\r\n\r\nVoxtype\r\n"),
                "{model:?}: {body}"
            );
            assert!(
                body.contains("name=\"keywords[]\"\r\n\r\nPipeWire\r\n"),
                "{model:?}: {body}"
            );
            assert!(
                body.contains("name=\"keywords[]\"\r\n\r\nHyprland\r\n"),
                "{model:?}: {body}"
            );
            assert_eq!(
                body.matches("name=\"keywords[]\"").count(),
                3,
                "blank keywords must be dropped ({model:?}): {body}"
            );
        }

        // Single language on gpt-transcribe still uses languages[] and sends keywords[].
        let single_lang = WhisperConfig {
            remote_endpoint: Some("http://localhost:8080".into()),
            remote_model: Some("gpt-transcribe".into()),
            language: LanguageConfig::Single("de".into()),
            remote_keywords: vec!["Voxtype".into()],
            ..Default::default()
        };
        let body = body_for(&single_lang);
        assert!(
            body.contains("name=\"languages[]\"\r\n\r\nde\r\n"),
            "{body}"
        );
        assert!(!body.contains("name=\"language\""), "{body}");
        assert!(
            body.contains("name=\"keywords[]\"\r\n\r\nVoxtype\r\n"),
            "{body}"
        );

        // Empty keywords omits keywords[] completely.
        let no_keywords = WhisperConfig {
            language: LanguageConfig::Single("en".into()),
            ..preset_config("openai")
        };
        let body = body_for(&no_keywords);
        assert!(!body.contains("keywords[]"), "{body}");
    }

    #[test]
    fn non_gpt_transcribe_models_and_third_party_endpoints_never_send_keywords_or_languages_list() {
        let cases = [
            // Legacy OpenAI models must stay on singular `language` without `keywords[]`.
            WhisperConfig {
                remote_model: Some("whisper-1".into()),
                language: LanguageConfig::Multiple(vec!["en".into(), "fr".into()]),
                remote_keywords: vec!["Voxtype".into()],
                ..preset_config("openai")
            },
            WhisperConfig {
                remote_model: Some("gpt-4o-transcribe".into()),
                language: LanguageConfig::Multiple(vec!["en".into(), "fr".into()]),
                remote_keywords: vec!["Voxtype".into()],
                ..preset_config("openai")
            },
            // Third-party presets and custom whisper.cpp endpoints stay unchanged.
            WhisperConfig {
                language: LanguageConfig::Multiple(vec!["en".into(), "fr".into()]),
                remote_keywords: vec!["Voxtype".into()],
                ..preset_config("groq")
            },
            WhisperConfig {
                language: LanguageConfig::Multiple(vec!["en".into(), "fr".into()]),
                remote_keywords: vec!["Voxtype".into()],
                ..preset_config("together")
            },
            WhisperConfig {
                language: LanguageConfig::Multiple(vec!["en".into(), "fr".into()]),
                remote_keywords: vec!["Voxtype".into()],
                ..preset_config("mistral")
            },
            WhisperConfig {
                remote_endpoint: Some("http://localhost:8080".into()),
                remote_model: Some("whisper-1".into()),
                language: LanguageConfig::Multiple(vec!["en".into(), "fr".into()]),
                remote_keywords: vec!["Voxtype".into()],
                ..Default::default()
            },
        ];

        for config in cases {
            let body = body_for(&config);
            assert!(
                body.contains("name=\"language\"\r\n\r\nen\r\n"),
                "expected singular primary language for {:?}: {body}",
                config.remote_model
            );
            assert!(
                !body.contains("languages[]"),
                "unexpected languages[] for {:?}: {body}",
                config.remote_model
            );
            assert!(
                !body.contains("keywords[]"),
                "unexpected keywords[] for {:?}: {body}",
                config.remote_model
            );
        }
    }

    #[test]
    fn gpt_transcribe_wire_request_carries_keywords_and_languages_arrays() {
        let (address, server) = serve_once("200 OK", r#"{"text":"Voxtype on PipeWire"}"#);
        let config = WhisperConfig {
            remote_endpoint: Some(format!("http://{address}")),
            remote_model: Some("gpt-transcribe".into()),
            remote_timeout_secs: Some(FIXTURE_TIMEOUT.as_secs()),
            language: LanguageConfig::Multiple(vec!["en".into(), "de".into()]),
            remote_keywords: vec!["Voxtype".into(), "PipeWire".into()],
            ..Default::default()
        };
        let transcriber = RemoteTranscriber::with_env(&config, no_env).unwrap();
        assert_eq!(
            transcriber.transcribe(&[0.0; 160]).unwrap(),
            "Voxtype on PipeWire"
        );
        let request = server.join().unwrap();
        assert!(request.contains("name=\"model\"\r\n\r\ngpt-transcribe\r\n"));
        assert!(request.contains("name=\"languages[]\"\r\n\r\nen\r\n"));
        assert!(request.contains("name=\"languages[]\"\r\n\r\nde\r\n"));
        assert!(!request.contains("name=\"language\""));
        assert!(request.contains("name=\"keywords[]\"\r\n\r\nVoxtype\r\n"));
        assert!(request.contains("name=\"keywords[]\"\r\n\r\nPipeWire\r\n"));
    }

    #[test]
    fn providers_without_segments_skip_the_verbose_json_probe() {
        let env = |_: &str| Some("k".to_string());
        for (id, known) in [
            ("groq", None),
            ("together", None),
            ("openai", Some(false)),
            ("mistral", Some(false)),
            ("aiapi_network", Some(false)),
        ] {
            let t = RemoteTranscriber::with_env(&preset_config(id), env).unwrap();
            assert_eq!(t.verbose_supported(), known, "{id}");
        }
    }

    #[test]
    fn the_voxtype_provider_variable_beats_the_provider_variable_and_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("key");
        std::fs::write(&file, "from-file").unwrap();
        let config = WhisperConfig {
            remote_api_key_file: Some(file.display().to_string()),
            ..preset_config("groq")
        };
        let both = |name: &str| match name {
            "VOXTYPE_GROQ_API_KEY" => Some("voxtype-groq".to_string()),
            "GROQ_API_KEY" => Some("groq".to_string()),
            _ => None,
        };
        let t = RemoteTranscriber::with_env(&config, both).unwrap();
        assert_eq!(t.api_key.as_deref(), Some("voxtype-groq"));
        let provider_only = |name: &str| (name == "GROQ_API_KEY").then(|| "groq".to_string());
        let t = RemoteTranscriber::with_env(&config, provider_only).unwrap();
        assert_eq!(t.api_key.as_deref(), Some("groq"));
    }

    #[test]
    fn systemd_credentials_and_the_default_key_file_are_found_in_that_order() {
        let creds = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let keys = home.path().join("voxtype").join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        std::fs::write(keys.join("mistral"), "from-default\n").unwrap();
        let creds_dir = creds.path().display().to_string();
        let config_home = home.path().display().to_string();
        let env = move |name: &str| match name {
            "CREDENTIALS_DIRECTORY" => Some(creds_dir.clone()),
            "XDG_CONFIG_HOME" => Some(config_home.clone()),
            _ => None,
        };
        let t = RemoteTranscriber::with_env(&preset_config("mistral"), &env).unwrap();
        assert_eq!(t.api_key.as_deref(), Some("from-default"));
        std::fs::write(creds.path().join("voxtype-mistral-api-key"), "from-creds").unwrap();
        let t = RemoteTranscriber::with_env(&preset_config("mistral"), &env).unwrap();
        assert_eq!(t.api_key.as_deref(), Some("from-creds"));
    }

    #[test]
    fn a_custom_endpoint_ignores_provider_variables() {
        let config = WhisperConfig {
            mode: Some(crate::config::WhisperMode::Remote),
            remote_endpoint: Some("http://localhost:8080".to_string()),
            ..Default::default()
        };
        let env = |name: &str| (name == "OPENAI_API_KEY").then(|| "leak".to_string());
        let t = RemoteTranscriber::with_env(&config, env).unwrap();
        assert_eq!(t.api_key, None);
    }

    #[test]
    fn an_empty_default_key_file_is_an_error_not_a_skip() {
        let home = tempfile::tempdir().unwrap();
        let keys = home.path().join("voxtype").join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        std::fs::write(keys.join("groq"), "  \n").unwrap();
        let config_home = home.path().display().to_string();
        let env = move |name: &str| (name == "XDG_CONFIG_HOME").then(|| config_home.clone());
        let err = RemoteTranscriber::with_env(&preset_config("groq"), env).unwrap_err();
        assert!(err.to_string().contains("empty"), "{err}");
    }

    #[test]
    fn preset_key_status_names_the_source_and_never_the_key() {
        let home = tempfile::tempdir().unwrap();
        let keys = home.path().join("voxtype").join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        std::fs::write(keys.join("mistral"), "sk-secret-mistral\n").unwrap();
        let config_home = home.path().display().to_string();
        let env = move |name: &str| match name {
            "XDG_CONFIG_HOME" => Some(config_home.clone()),
            "GROQ_API_KEY" => Some("sk-secret-groq".to_string()),
            _ => None,
        };
        let whisper = WhisperConfig::default();
        let groq = remote_provider("groq").unwrap();
        let mistral = remote_provider("mistral").unwrap();
        let openai = remote_provider("openai").unwrap();

        let source = preset_key_status_with(&whisper, groq, &env).unwrap();
        assert_eq!(source, "environment variable GROQ_API_KEY");
        let source = preset_key_status_with(&whisper, mistral, &env).unwrap();
        assert_eq!(
            source,
            format!("default key file {}", keys.join("mistral").display())
        );
        let why = preset_key_status_with(&whisper, openai, &env).unwrap_err();
        assert!(why.contains("OPENAI_API_KEY"), "{why}");
        for text in [source, why] {
            assert!(!text.contains("sk-secret"), "{text}");
        }
    }

    /// Unscoped `remote_api_key` is refused on a built-in preset origin so
    /// switching presets cannot leak an old server's key, while a deliberate
    /// custom proxy endpoint may use it.
    #[test]
    fn preset_key_status_refuses_unscoped_generic_key_on_preset_origin() {
        let whisper = WhisperConfig {
            remote_api_key: Some("sk-secret".to_string()),
            ..Default::default()
        };
        let p = remote_provider("together").unwrap();
        let err = preset_key_status_with(&whisper, p, &no_env).unwrap_err();
        assert!(err.contains("Refusing to send unscoped"), "{err}");
        assert!(!err.contains("sk-secret"), "{err}");

        // With a deliberate custom proxy endpoint, the explicit key is accepted
        // and JSON status matches the daemon.
        let mut proxy = whisper.clone();
        proxy.remote_endpoint = Some("https://proxy.example.com/v1".to_string());
        assert_eq!(
            preset_key_status_with(&proxy, p, &no_env).unwrap(),
            "[whisper] remote_api_key"
        );

        // With a custom endpoint and only a provider env key, JSON status also
        // rejects it (matching the daemon).
        let custom_only = WhisperConfig {
            remote_endpoint: Some("https://proxy.example.com/v1".to_string()),
            ..Default::default()
        };
        let env = |name: &str| (name == "TOGETHER_API_KEY").then(|| "tg-key".to_string());
        let err = preset_key_status_with(&custom_only, p, &env).unwrap_err();
        assert!(
            err.contains("automatic API key lookup is disabled"),
            "{err}"
        );
    }

    #[test]
    fn a_key_with_a_line_break_is_refused() {
        let env = |name: &str| (name == "GROQ_API_KEY").then(|| "gsk\rInjected: 1".to_string());
        let err = RemoteTranscriber::with_env(&preset_config("groq"), env).unwrap_err();
        assert!(err.to_string().contains("HTTP header"), "{err}");

        // Explicit proxy keys must also be validated at startup.
        let mut explicit = preset_config("groq");
        explicit.remote_endpoint = Some("https://proxy.example.com/v1".to_string());
        explicit.remote_api_key = Some("gsk\nbad".to_string());
        let err = RemoteTranscriber::with_env(&explicit, no_env).unwrap_err();
        assert!(err.to_string().contains("HTTP header"), "{err}");

        let env_generic =
            |name: &str| (name == "VOXTYPE_WHISPER_API_KEY").then(|| "gsk\r\nbad".to_string());
        let mut proxy_env = preset_config("groq");
        proxy_env.remote_endpoint = Some("https://proxy.example.com/v1".to_string());
        let err = RemoteTranscriber::with_env(&proxy_env, env_generic).unwrap_err();
        assert!(err.to_string().contains("HTTP header"), "{err}");
    }

    #[test]
    fn custom_endpoint_blocks_automatic_provider_key_but_allows_explicit_proxy_key() {
        let env = |name: &str| (name == "GROQ_API_KEY").then(|| "gsk-real-key".to_string());
        let mut config = preset_config("groq");
        config.remote_endpoint = Some("http://192.168.1.100:8080".to_string());
        let err = RemoteTranscriber::with_env(&config, env).unwrap_err();
        assert!(
            err.to_string()
                .contains("automatic API key lookup is disabled"),
            "{err}"
        );

        // A deliberate proxy with an explicit key still works.
        config.remote_endpoint = Some("https://proxy.example.com/v1".to_string());
        config.remote_api_key = Some("proxy-token".to_string());
        let t = RemoteTranscriber::with_env(&config, env).unwrap();
        assert_eq!(t.api_key.as_deref(), Some("proxy-token"));
    }

    #[test]
    fn provider_translation_omits_source_language_hint() {
        for (provider, env_var) in [("groq", "GROQ_API_KEY"), ("together", "TOGETHER_API_KEY")] {
            let env = |name: &str| (name == env_var).then(|| "test-key".to_string());
            for lang in ["auto", "fr"] {
                let mut config = preset_config(provider);
                config.translate = true;
                config.language = crate::config::LanguageConfig::Single(lang.to_string());
                let t = RemoteTranscriber::with_env(&config, env).unwrap();
                assert!(
                    t.language_fields().is_empty(),
                    "{provider} translate with language={lang} sent {:?}",
                    t.language_fields()
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn preset_key_file_rejects_fifo_and_oversized_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("key.fifo");
        let c_fifo = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);

        let mut config = preset_config("groq");
        config.remote_api_key_file = Some(fifo.to_str().unwrap().to_string());
        let err = RemoteTranscriber::with_env(&config, no_env).unwrap_err();
        assert!(err.to_string().contains("regular"), "{err}");

        let big = dir.path().join("big.key");
        std::fs::write(&big, "a".repeat(20 * 1024)).unwrap();
        config.remote_api_key_file = Some(big.to_str().unwrap().to_string());
        let err = RemoteTranscriber::with_env(&config, no_env).unwrap_err();
        assert!(err.to_string().contains("exceeds"), "{err}");
    }

    /// Debug never prints the API key, from the transcriber or its config.
    #[test]
    fn debug_output_never_contains_the_key() {
        let config = WhisperConfig {
            remote_endpoint: Some("http://127.0.0.1:9".into()),
            remote_api_key: Some("remote-debug-secret".into()),
            ..WhisperConfig::default()
        };
        for debug in [
            format!("{:?}", RemoteTranscriber::new(&config).unwrap()),
            format!("{config:?}"),
        ] {
            assert!(!debug.contains("remote-debug-secret"), "{debug}");
            assert!(debug.contains("<redacted>"), "{debug}");
        }
    }

    /// `voxtype keys set custom` saves to `$XDG_CONFIG_HOME/voxtype/keys/custom`.
    /// Dictation against a custom endpoint (no `remote_provider`) must read it
    /// when no explicit key, env var, or `remote_api_key_file` is set (#1288).
    #[test]
    fn custom_endpoint_reads_default_saved_custom_key_file() {
        let dir = tempfile::tempdir().unwrap();
        let keys_dir = dir.path().join("voxtype").join("keys");
        std::fs::create_dir_all(&keys_dir).unwrap();
        let key_path = keys_dir.join("custom");
        std::fs::write(&key_path, "saved-custom-key\n").unwrap();

        let config = WhisperConfig {
            remote_endpoint: Some("http://127.0.0.1:18973".into()),
            remote_model: Some("whisper-1".into()),
            ..WhisperConfig::default()
        };
        let xdg = dir.path().to_string_lossy().to_string();
        let resolved =
            resolve_api_key_with_source(&config, None, Some("http://127.0.0.1:18973"), &|name| {
                (name == "XDG_CONFIG_HOME").then(|| xdg.clone())
            })
            .unwrap();
        let (key, source) = resolved.expect("saved custom key should be resolved");
        assert_eq!(key, "saved-custom-key");
        assert!(source.contains("default key file"), "{source}");

        // Without the file, custom endpoints still work unauthenticated.
        std::fs::remove_file(&key_path).unwrap();
        let resolved =
            resolve_api_key_with_source(&config, None, Some("http://127.0.0.1:18973"), &|name| {
                (name == "XDG_CONFIG_HOME").then(|| xdg.clone())
            })
            .unwrap();
        assert!(resolved.is_none());
    }
}
