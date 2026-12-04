//! API keys for cloud transcription engines.
//!
//! A cloud engine never reads its key from config.toml. The key comes from
//! the first of these that is set:
//!
//! 1. `VOXTYPE_<ENGINE>_API_KEY`, then the provider's usual variable;
//! 2. the file named by `<engine>.api_key_file`;
//! 3. `$CREDENTIALS_DIRECTORY/voxtype-<engine>-api-key`, a systemd
//!    credential (`LoadCredential=` in the user service), or the name in
//!    [`KeySpec::credential`];
//! 4. `$XDG_CONFIG_HOME/voxtype/keys/<engine>` (or
//!    `~/.config/voxtype/keys/<engine>`), the default key file.
//!
//! The environment wins, following voxtype's layering (environment over
//! config file), so a key exported for one session overrides the rest. An
//! explicit key file that is missing is an error; the systemd credential
//! and the default file are only read when they exist.
//!
//! The transcriber, `voxtype doctor` and `voxtype info engines` all resolve
//! the key here, so they agree about whether one is set and where it came
//! from. Nothing here ever logs or formats the key itself.

use std::env::VarError;
use std::fmt;
use std::path::{Path, PathBuf};

/// How one cloud engine finds its API key.
#[derive(Debug, Clone, Copy)]
pub struct KeySpec {
    /// Provider name for messages, such as "Deepgram".
    pub provider: &'static str,
    /// The engine's config table, such as "deepgram". It also names the
    /// default key file (`keys/<section>`) and, unless `credential` says
    /// otherwise, the systemd credential (`voxtype-<section>-api-key`).
    pub section: &'static str,
    /// Environment variables holding the key itself, in the order they are
    /// read. The voxtype-prefixed name comes first so it can override a
    /// provider variable that other tools also read.
    pub env_vars: &'static [&'static str],
    /// The systemd credential's name when the derived
    /// `voxtype-<section>-api-key` does not fit. Engines leave it `None`;
    /// the local API sets `voxtype-local-api-key` for section `local-api`.
    pub credential: Option<&'static str>,
}

/// Where a key came from. Names the source, never holds the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    /// An environment variable.
    Env(&'static str),
    /// The file named by `<engine>.api_key_file`.
    File(PathBuf),
    /// A systemd credential in `$CREDENTIALS_DIRECTORY`.
    Credential(PathBuf),
    /// The default key file under the config directory.
    Default(PathBuf),
}

impl KeySource {
    /// The file the key was read from, for the doctor's permission check.
    /// Systemd credentials are excluded: systemd owns their permissions.
    pub fn user_file(&self) -> Option<&Path> {
        match self {
            KeySource::File(path) | KeySource::Default(path) => Some(path),
            KeySource::Env(_) | KeySource::Credential(_) => None,
        }
    }
}

impl fmt::Display for KeySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeySource::Env(var) => write!(f, "environment variable {var}"),
            KeySource::File(path) => write!(f, "key file {}", path.display()),
            KeySource::Credential(path) => write!(f, "systemd credential {}", path.display()),
            KeySource::Default(path) => write!(f, "default key file {}", path.display()),
        }
    }
}

/// A resolved key. `Debug` leaves the key out so it cannot reach a log by
/// accident.
#[derive(Clone)]
pub struct ApiKey {
    key: String,
    pub source: KeySource,
}

impl ApiKey {
    /// The key, for the request header and nothing else.
    pub fn expose(&self) -> &str {
        &self.key
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiKey")
            .field("key", &"<redacted>")
            .field("source", &self.source)
            .finish()
    }
}

/// What [`KeyError::Missing`] says. Voxtype Cloud's key is a license key the
/// free tier hands out, read from `license_key_file`, so it names the command
/// that gets one instead of asking for an API key.
fn missing_message(
    provider: &str,
    section: &str,
    env: &str,
    default_file: &std::path::Path,
) -> String {
    if section == super::VOXTYPE_CLOUD_KEY.section {
        return format!(
            "No {provider} license key: start the free tier with `voxtype cloud trial`, \
             or set {env} or [{section}] license_key_file"
        );
    }
    format!(
        "{provider} API key required: set {env}, put the key in {}, or point [{section}] \
         api_key_file at a file that holds it",
        default_file.display()
    )
}

/// Why no usable key was found. Messages name sources, never key contents.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("{}", missing_message(provider, section, env, default_file))]
    Missing {
        provider: &'static str,
        section: &'static str,
        env: &'static str,
        default_file: PathBuf,
    },
    #[error("{provider} API key file {} cannot be read: {reason}", path.display())]
    File {
        provider: &'static str,
        path: PathBuf,
        reason: String,
    },
    #[error(
        "{provider} API key from {from} contains characters that cannot be sent in an HTTP \
         header. Check it for stray quotes, or spaces or line breaks inside the key."
    )]
    Unsendable {
        provider: &'static str,
        from: KeySource,
    },
}

impl KeySpec {
    /// Find the key in the order the module documents. `key_file` is the
    /// engine's `api_key_file` setting.
    pub fn resolve(&self, key_file: Option<&str>) -> Result<ApiKey, KeyError> {
        self.resolve_with_env(key_file, process_env_result)
    }

    /// [`Self::resolve`] with the environment supplied by the caller, so
    /// tests do not have to mutate the process environment. `env` also
    /// answers `CREDENTIALS_DIRECTORY`, `XDG_CONFIG_HOME` and `HOME`.
    pub fn resolve_with(
        &self,
        key_file: Option<&str>,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<ApiKey, KeyError> {
        self.resolve_with_env(key_file, |var| env(var).ok_or(VarError::NotPresent))
    }

    /// Like [`Self::resolve_with`], preserving [`VarError::NotUnicode`] so a
    /// malformed higher-priority environment variable fails with an error
    /// naming only the variable rather than falling through to a lower-priority
    /// source.
    pub fn resolve_with_env(
        &self,
        key_file: Option<&str>,
        env: impl Fn(&str) -> Result<String, VarError>,
    ) -> Result<ApiKey, KeyError> {
        let key = self.find(key_file, &env)?;
        // Every provider sends the key in a header, and a key is visible
        // ASCII. Refuse anything else here, at startup, rather than on the
        // first request.
        if !key.key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(KeyError::Unsendable {
                provider: self.provider,
                from: key.source,
            });
        }
        Ok(key)
    }

    fn find(
        &self,
        key_file: Option<&str>,
        env: &impl Fn(&str) -> Result<String, VarError>,
    ) -> Result<ApiKey, KeyError> {
        for var in self.env_vars {
            match env(var) {
                Ok(value) => {
                    let key = value.trim();
                    if !key.is_empty() {
                        return Ok(ApiKey {
                            key: key.to_string(),
                            source: KeySource::Env(var),
                        });
                    }
                }
                Err(VarError::NotPresent) => {}
                Err(VarError::NotUnicode(_)) => {
                    return Err(KeyError::Unsendable {
                        provider: self.provider,
                        from: KeySource::Env(var),
                    });
                }
            }
        }
        let env_opt = |var: &str| env(var).ok();
        if let Some(path) = configured_path_with(key_file, &env_opt) {
            return self.read_file(path.clone(), KeySource::File(path));
        }
        if let Some(path) = self.credential_path(&env_opt) {
            if let Some(key) =
                self.try_read_optional_file(path.clone(), KeySource::Credential(path))?
            {
                return Ok(key);
            }
        }
        let default_file = self.default_path(&env_opt);
        if let Some(path) = default_file.clone() {
            if let Some(key) =
                self.try_read_optional_file(path.clone(), KeySource::Default(path))?
            {
                return Ok(key);
            }
        }
        Err(KeyError::Missing {
            provider: self.provider,
            section: self.section,
            env: self.env_vars.last().copied().unwrap_or_default(),
            default_file: default_file.unwrap_or_else(|| {
                PathBuf::from(format!("~/.config/voxtype/keys/{}", self.section))
            }),
        })
    }

    /// The systemd credential's name: `credential` when set, otherwise
    /// `voxtype-<section>-api-key`.
    pub fn credential_name(&self) -> String {
        match self.credential {
            Some(name) => name.to_string(),
            None => format!("voxtype-{}-api-key", self.section),
        }
    }

    /// `$CREDENTIALS_DIRECTORY/<credential name>`, when systemd set the
    /// directory.
    pub fn credential_path(&self, env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        let dir = env("CREDENTIALS_DIRECTORY").filter(|dir| !dir.trim().is_empty())?;
        Some(PathBuf::from(dir).join(self.credential_name()))
    }

    /// `$XDG_CONFIG_HOME/voxtype/keys/<section>`, or under `~/.config` when
    /// `XDG_CONFIG_HOME` is unset or not absolute (as the XDG spec says).
    pub fn default_path(&self, env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        let config_home = env("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home(env).map(|home| home.join(".config")))?;
        Some(config_home.join("voxtype").join("keys").join(self.section))
    }

    fn try_read_optional_file(
        &self,
        path: PathBuf,
        source: KeySource,
    ) -> Result<Option<ApiKey>, KeyError> {
        match open_key_file(&path) {
            Ok(file) => self.read_opened_file(file, path, source).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(KeyError::File {
                provider: self.provider,
                path,
                reason: e.kind().to_string(),
            }),
        }
    }

    fn read_file(&self, path: PathBuf, source: KeySource) -> Result<ApiKey, KeyError> {
        let file = open_key_file(&path).map_err(|e| KeyError::File {
            provider: self.provider,
            path: path.clone(),
            reason: e.kind().to_string(),
        })?;
        self.read_opened_file(file, path, source)
    }

    fn read_opened_file(
        &self,
        file: std::fs::File,
        path: PathBuf,
        source: KeySource,
    ) -> Result<ApiKey, KeyError> {
        use std::io::Read;

        const MAX_KEY_FILE_BYTES: u64 = 16 * 1024;
        let meta = file.metadata().map_err(|e| KeyError::File {
            provider: self.provider,
            path: path.clone(),
            reason: e.kind().to_string(),
        })?;
        if !meta.is_file() {
            return Err(KeyError::File {
                provider: self.provider,
                path,
                reason: "not a regular file".into(),
            });
        }
        let mut bytes = Vec::new();
        file.take(MAX_KEY_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| KeyError::File {
                provider: self.provider,
                path: path.clone(),
                reason: e.kind().to_string(),
            })?;
        if bytes.len() as u64 > MAX_KEY_FILE_BYTES {
            return Err(KeyError::File {
                provider: self.provider,
                path,
                reason: format!("file exceeds {MAX_KEY_FILE_BYTES} bytes"),
            });
        }
        let text = String::from_utf8(bytes).map_err(|_| KeyError::File {
            provider: self.provider,
            path: path.clone(),
            reason: "file is not valid UTF-8".into(),
        })?;
        let key = text.trim();
        if key.is_empty() {
            return Err(KeyError::File {
                provider: self.provider,
                path,
                reason: "the file is empty".into(),
            });
        }
        Ok(ApiKey {
            key: key.to_string(),
            source,
        })
    }

    /// Whether any of this engine's key variables is set to something
    /// non-blank, for status displays that should not read files.
    pub fn env_key_set(&self) -> bool {
        self.env_vars
            .iter()
            .filter_map(|var| std::env::var(var).ok())
            .any(|value| !value.trim().is_empty())
    }
}

/// Why `keys set` saved nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SaveError {
    /// The key itself: empty or malformed. The caller can fix the input.
    #[error("{0}")]
    Key(String),
    /// The file could not be written.
    #[error("{0}")]
    Io(String),
}

/// What `voxtype keys status` reports for one engine. Names sources, never
/// the key.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct KeyStatus {
    /// The engine (config section), as `keys set` takes it.
    pub id: &'static str,
    pub provider: &'static str,
    /// A usable key was found.
    pub ready: bool,
    /// Where the winning key comes from: `env`, `key_file` (the engine's
    /// `api_key_file`), `credential` (systemd) or `default` (the file
    /// `keys set` writes). `null` without one.
    pub source: Option<&'static str>,
    /// The variable or file it came from.
    pub from: Option<String>,
    /// The file `keys set` writes.
    pub default_file: Option<PathBuf>,
    /// Something earlier in the order that wins over that file while it is
    /// set: a variable, the engine's `api_key_file`, or a systemd
    /// credential.
    pub overrides_default_file: Option<String>,
    /// Why there is no usable key; `null` when ready.
    pub problem: Option<String>,
}

impl KeySpec {
    /// Report where this engine's key comes from. `key_file` is the
    /// engine's `api_key_file`.
    pub fn status_with(
        &self,
        key_file: Option<&str>,
        env: impl Fn(&str) -> Option<String>,
    ) -> KeyStatus {
        let default_file = self.default_path(&env);
        let resolved = self.resolve_with(key_file, &env);
        let (ready, source, from, problem) = match &resolved {
            Ok(key) => {
                let (kind, from) = match &key.source {
                    KeySource::Env(var) => ("env", var.to_string()),
                    KeySource::File(path) => ("key_file", path.display().to_string()),
                    KeySource::Credential(path) => ("credential", path.display().to_string()),
                    KeySource::Default(path) => ("default", path.display().to_string()),
                };
                (true, Some(kind), Some(from), None)
            }
            Err(e) => (false, None, None, Some(e.to_string())),
        };
        let overrides_default_file = match &resolved {
            Ok(ApiKey {
                source: KeySource::Default(_),
                ..
            }) => None,
            Ok(key) => Some(key.source.to_string()),
            Err(_) => None,
        };
        KeyStatus {
            id: self.section,
            provider: self.provider,
            ready,
            source,
            from,
            default_file,
            overrides_default_file,
            problem,
        }
    }

    /// Save `key` as this engine's default key file (`keys/<section>`):
    /// trimmed, checked to be sendable, written atomically with mode 0600
    /// in a 0700 directory. Returns the file.
    pub fn save_default_with(
        &self,
        key: &str,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<PathBuf, SaveError> {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let key = key.trim();
        if key.is_empty() {
            return Err(SaveError::Key(
                "No key was given on standard input".to_string(),
            ));
        }
        if !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(SaveError::Key(format!(
                "That {} key holds spaces, line breaks or other characters a key never has",
                self.provider
            )));
        }
        let io = |path: &Path, e: std::io::Error| SaveError::Io(format!("{}: {e}", path.display()));
        let path = self.default_path(&env).ok_or_else(|| {
            SaveError::Io("Cannot find the config directory: set XDG_CONFIG_HOME or HOME".into())
        })?;
        let dir = path.parent().expect("keys/<section> has a parent");
        std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| io(dir, e))?;
        let tmp = dir.join(format!(".{}.tmp", self.section));
        let _ = std::fs::remove_file(&tmp);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| io(&tmp, e))?;
        file.write_all(format!("{key}\n").as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| io(&tmp, e))?;
        std::fs::rename(&tmp, &path).map_err(|e| io(&path, e))?;
        Ok(path)
    }

    /// Remove the default key file. `Ok(false)` when there was none.
    pub fn remove_default_with(
        &self,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<bool, String> {
        let Some(path) = self.default_path(&env) else {
            return Ok(false);
        };
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }
}

/// Open a key file without blocking on FIFOs or other special files.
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

/// The configured key file with `~/` expanded, or `None` when unset or blank.
pub fn configured_path(key_file: Option<&str>) -> Option<PathBuf> {
    configured_path_with(key_file, &process_env)
}

fn configured_path_with(
    key_file: Option<&str>,
    env: &impl Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    let path = key_file.map(str::trim).filter(|path| !path.is_empty())?;
    Some(match path.strip_prefix("~/") {
        Some(rest) => home(env).map_or_else(|| PathBuf::from(path), |home| home.join(rest)),
        None => PathBuf::from(path),
    })
}

/// A variable from the process environment, for [`KeySpec::resolve`].
///
/// In unit tests, the variables that point at key files on disk (`HOME`,
/// `XDG_CONFIG_HOME`, `CREDENTIALS_DIRECTORY`) are only honored when they
/// point inside the temporary directory, where a test put them on purpose.
/// Otherwise `HOME` and `XDG_CONFIG_HOME` name an empty scratch directory
/// and there is no credentials directory, so no test can read the real
/// keys of the person running it.
fn process_env(var: &str) -> Option<String> {
    process_env_result(var).ok()
}

fn process_env_result(var: &str) -> Result<String, VarError> {
    let value = std::env::var(var);
    #[cfg(test)]
    if matches!(var, "HOME" | "XDG_CONFIG_HOME" | "CREDENTIALS_DIRECTORY") {
        let inside_temp = value
            .as_deref()
            .is_ok_and(|path| PathBuf::from(path).starts_with(std::env::temp_dir()));
        if !inside_temp {
            return if var == "CREDENTIALS_DIRECTORY" {
                Err(VarError::NotPresent)
            } else {
                Ok(test_sandbox().display().to_string())
            };
        }
    }
    value
}

/// The account's home directory, or the test sandbox in unit tests.
fn account_home() -> Option<PathBuf> {
    #[cfg(test)]
    return Some(test_sandbox().to_path_buf());
    #[cfg(not(test))]
    dirs::home_dir()
}

/// An empty directory that stands in for the home and config directories
/// in unit tests, shared by the whole test process.
#[cfg(test)]
fn test_sandbox() -> &'static Path {
    static SANDBOX: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    SANDBOX
        .get_or_init(|| tempfile::tempdir().expect("test key sandbox"))
        .path()
}

/// `HOME` from `env`, or the account's home directory.
fn home(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(account_home)
}

/// The file's permission bits when group or others can read or write it,
/// so `voxtype doctor` can suggest `chmod 600`. `None` when the file is
/// private or cannot be inspected.
pub fn loose_permissions(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).ok()?.permissions().mode() & 0o777;
    (mode & 0o077 != 0).then_some(mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: KeySpec = KeySpec {
        provider: "Example",
        section: "example",
        env_vars: &["VOXTYPE_EXAMPLE_API_KEY", "EXAMPLE_API_KEY"],
        credential: None,
    };

    #[test]
    fn a_saved_key_is_private_and_found_last() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let config_home = dir.path().join("config");
        let env = |vars: &'static [(&'static str, &'static str)]| {
            let config_home = config_home.clone();
            move |var: &str| {
                if var == "XDG_CONFIG_HOME" {
                    return Some(config_home.display().to_string());
                }
                vars.iter()
                    .find(|(k, _)| *k == var)
                    .map(|(_, v)| v.to_string())
            }
        };

        assert!(SPEC.save_default_with("  \n", env(&[])).is_err());
        assert!(SPEC.save_default_with("two words", env(&[])).is_err());
        let path = SPEC.save_default_with(" sk-test-123 \n", env(&[])).unwrap();
        assert_eq!(path, config_home.join("voxtype/keys/example"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "sk-test-123\n");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);

        let status = SPEC.status_with(None, env(&[]));
        assert!(status.ready);
        assert_eq!(status.source, Some("default"));
        assert_eq!(status.overrides_default_file, None);
        assert!(!format!("{status:?}").contains("sk-test-123"));

        // A variable wins over the file, and status says so.
        let status = SPEC.status_with(None, env(&[("EXAMPLE_API_KEY", "from-env")]));
        assert_eq!(status.source, Some("env"));
        assert_eq!(
            status.overrides_default_file.as_deref(),
            Some("environment variable EXAMPLE_API_KEY")
        );

        assert!(SPEC.remove_default_with(env(&[])).unwrap());
        assert!(!SPEC.remove_default_with(env(&[])).unwrap());
        let status = SPEC.status_with(None, env(&[]));
        assert!(!status.ready && status.source.is_none());
        assert!(status.problem.unwrap().contains("API key required"));
    }

    /// A scratch home with a config directory, credentials directory and
    /// key file location, plus extra variables.
    struct Scratch {
        dir: tempfile::TempDir,
    }

    impl Scratch {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().unwrap(),
            }
        }
        fn path(&self, rel: &str) -> PathBuf {
            self.dir.path().join(rel)
        }
        fn write(&self, rel: &str, contents: &str) -> String {
            let path = self.path(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, contents).unwrap();
            path.display().to_string()
        }
        /// The environment: HOME and XDG_CONFIG_HOME in the scratch dir,
        /// CREDENTIALS_DIRECTORY too, then `extra`.
        fn env<'a>(
            &'a self,
            extra: &'a [(&'a str, &'a str)],
        ) -> impl Fn(&str) -> Option<String> + 'a {
            move |var| {
                if let Some((_, value)) = extra.iter().find(|(name, _)| *name == var) {
                    return Some(value.to_string());
                }
                match var {
                    "HOME" => Some(self.path("home").display().to_string()),
                    "XDG_CONFIG_HOME" => Some(self.path("config").display().to_string()),
                    "CREDENTIALS_DIRECTORY" => Some(self.path("creds").display().to_string()),
                    _ => None,
                }
            }
        }
    }

    const CREDENTIAL: &str = "creds/voxtype-example-api-key";
    const DEFAULT: &str = "config/voxtype/keys/example";

    #[test]
    fn every_source_in_order() {
        let s = Scratch::new();
        let file = s.write("explicit.key", "file-key\n");
        s.write(CREDENTIAL, "credential-key");
        s.write(DEFAULT, "default-key");
        let both = [
            ("EXAMPLE_API_KEY", "provider-key"),
            ("VOXTYPE_EXAMPLE_API_KEY", "voxtype-key"),
        ];

        let key = SPEC.resolve_with(Some(&file), s.env(&both)).unwrap();
        assert_eq!(key.expose(), "voxtype-key");
        assert_eq!(key.source, KeySource::Env("VOXTYPE_EXAMPLE_API_KEY"));

        let key = SPEC
            .resolve_with(Some(&file), s.env(&[("EXAMPLE_API_KEY", "provider-key")]))
            .unwrap();
        assert_eq!(key.source, KeySource::Env("EXAMPLE_API_KEY"));

        let key = SPEC.resolve_with(Some(&file), s.env(&[])).unwrap();
        assert_eq!(key.expose(), "file-key");
        assert_eq!(key.source, KeySource::File(file.clone().into()));

        let key = SPEC.resolve_with(None, s.env(&[])).unwrap();
        assert_eq!(key.expose(), "credential-key");
        assert_eq!(key.source, KeySource::Credential(s.path(CREDENTIAL)));

        std::fs::remove_file(s.path(CREDENTIAL)).unwrap();
        let key = SPEC.resolve_with(None, s.env(&[])).unwrap();
        assert_eq!(key.expose(), "default-key");
        assert_eq!(key.source, KeySource::Default(s.path(DEFAULT)));
    }

    #[test]
    fn a_credential_name_override_replaces_the_derived_one() {
        let local = KeySpec {
            provider: "local",
            section: "local-api",
            env_vars: &["VOXTYPE_LOCAL_API_KEY"],
            credential: Some("voxtype-local-api-key"),
        };
        assert_eq!(SPEC.credential_name(), "voxtype-example-api-key");
        assert_eq!(local.credential_name(), "voxtype-local-api-key");

        let s = Scratch::new();
        s.write("creds/voxtype-local-api-api-key", "derived-key");
        s.write("creds/voxtype-local-api-key", "override-key");
        let key = local.resolve_with(None, s.env(&[])).unwrap();
        assert_eq!(key.expose(), "override-key");
        assert_eq!(
            key.source,
            KeySource::Credential(s.path("creds/voxtype-local-api-key"))
        );
        // The default key file still follows the section.
        std::fs::remove_file(s.path("creds/voxtype-local-api-key")).unwrap();
        s.write("config/voxtype/keys/local-api", "default-key");
        let key = local.resolve_with(None, s.env(&[])).unwrap();
        assert_eq!(key.expose(), "default-key");
    }

    #[test]
    fn a_blank_variable_does_not_hide_the_next_source() {
        let s = Scratch::new();
        let file = s.write("explicit.key", "  file-key\r\n");
        let key = SPEC
            .resolve_with(Some(&file), s.env(&[("VOXTYPE_EXAMPLE_API_KEY", "  ")]))
            .unwrap();
        assert_eq!(key.expose(), "file-key");
    }

    #[test]
    fn the_default_file_falls_back_to_dot_config_under_home() {
        let s = Scratch::new();
        s.write("home/.config/voxtype/keys/example", "home-key");
        let key = SPEC
            .resolve_with(None, s.env(&[("XDG_CONFIG_HOME", "relative/ignored")]))
            .unwrap();
        assert_eq!(key.expose(), "home-key");
        assert!(matches!(key.source, KeySource::Default(_)));
    }

    #[test]
    fn a_tilde_key_file_is_under_home() {
        let s = Scratch::new();
        s.write("home/keys/example.key", "tilde-key");
        let key = SPEC
            .resolve_with(Some("~/keys/example.key"), s.env(&[]))
            .unwrap();
        assert_eq!(key.expose(), "tilde-key");
    }

    #[test]
    fn no_source_names_the_ways_to_set_a_key() {
        let s = Scratch::new();
        let message = SPEC.resolve_with(None, s.env(&[])).unwrap_err().to_string();
        assert!(message.contains("EXAMPLE_API_KEY"), "{message}");
        assert!(message.contains("[example] api_key_file"), "{message}");
        assert!(message.contains("voxtype/keys/example"), "{message}");
        assert!(SPEC.resolve_with(Some("  "), s.env(&[])).is_err());
    }

    #[test]
    fn an_explicit_key_file_must_exist_and_hold_a_key() {
        let s = Scratch::new();
        // The default file would answer, but a broken explicit file is
        // reported rather than skipped.
        s.write(DEFAULT, "default-key");
        let missing = s.path("nope").display().to_string();
        assert!(matches!(
            SPEC.resolve_with(Some(&missing), s.env(&[])),
            Err(KeyError::File { .. })
        ));
        let empty = s.write("empty.key", "\n");
        let error = SPEC.resolve_with(Some(&empty), s.env(&[])).unwrap_err();
        assert!(error.to_string().contains("empty"), "{error}");
    }

    #[test]
    fn an_empty_implicit_file_is_an_error() {
        let s = Scratch::new();
        s.write(CREDENTIAL, "");
        assert!(matches!(
            SPEC.resolve_with(None, s.env(&[])),
            Err(KeyError::File { .. })
        ));
    }

    #[test]
    fn unsendable_keys_are_refused_without_echoing_them() {
        let s = Scratch::new();
        let error = SPEC
            .resolve_with(
                None,
                s.env(&[("EXAMPLE_API_KEY", "\u{201c}secret\u{201d}")]),
            )
            .unwrap_err();
        assert!(matches!(error, KeyError::Unsendable { .. }));
        assert!(!error.to_string().contains("secret"), "{error}");
        assert!(SPEC
            .resolve_with(None, s.env(&[("EXAMPLE_API_KEY", "two words")]))
            .is_err());
    }

    /// Outside the temporary directory, the process's home, config home and
    /// credentials directory are replaced in unit tests, so `resolve` can
    /// never find the real key of whoever runs them.
    #[test]
    fn unit_tests_never_read_real_key_files() {
        for var in ["HOME", "XDG_CONFIG_HOME"] {
            let value = PathBuf::from(process_env(var).unwrap());
            assert!(value.starts_with(std::env::temp_dir()), "{var}: {value:?}");
        }
        let default = SPEC.default_path(&process_env).unwrap();
        assert!(default.starts_with(std::env::temp_dir()), "{default:?}");
        if let Some(dir) = process_env("CREDENTIALS_DIRECTORY") {
            assert!(PathBuf::from(dir).starts_with(std::env::temp_dir()));
        }
        assert!(account_home().unwrap().starts_with(std::env::temp_dir()));
    }

    #[test]
    fn debug_output_never_contains_the_key() {
        let s = Scratch::new();
        let key = SPEC
            .resolve_with(None, s.env(&[("EXAMPLE_API_KEY", "hunter2-secret")]))
            .unwrap();
        assert!(!format!("{key:?}").contains("hunter2"));
    }

    #[test]
    fn only_user_key_files_get_a_permission_check() {
        assert_eq!(KeySource::Env("X").user_file(), None);
        assert_eq!(KeySource::Credential("/c".into()).user_file(), None);
        assert!(KeySource::File("/f".into()).user_file().is_some());
        assert!(KeySource::Default("/d".into()).user_file().is_some());
    }

    #[test]
    fn loose_permissions_flags_group_and_world_access() {
        use std::os::unix::fs::PermissionsExt;
        let s = Scratch::new();
        let path = PathBuf::from(s.write("k", "k"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(loose_permissions(&path), None);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(loose_permissions(&path), Some(0o644));
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_higher_priority_credential_does_not_fall_back_to_default() {
        use std::os::unix::fs::PermissionsExt;
        // Root bypasses mode 000 checks.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let s = Scratch::new();
        let cred_dir = s.dir.path().join("creds");
        std::fs::create_dir_all(&cred_dir).unwrap();
        std::fs::write(cred_dir.join("voxtype-example-api-key"), "cred-key").unwrap();
        std::fs::set_permissions(&cred_dir, std::fs::Permissions::from_mode(0o000)).unwrap();

        let default_path = s.dir.path().join("xdg/voxtype/keys/example");
        std::fs::create_dir_all(default_path.parent().unwrap()).unwrap();
        std::fs::write(&default_path, "default-key").unwrap();

        let err = SPEC
            .resolve_with(
                None,
                s.env(&[
                    ("CREDENTIALS_DIRECTORY", cred_dir.to_str().unwrap()),
                    (
                        "XDG_CONFIG_HOME",
                        s.dir.path().join("xdg").to_str().unwrap(),
                    ),
                ]),
            )
            .unwrap_err();
        // Restore permissions before tempdir cleanup.
        let _ = std::fs::set_permissions(&cred_dir, std::fs::Permissions::from_mode(0o700));
        assert!(matches!(err, KeyError::File { .. }), "got {err:?}");
    }

    #[cfg(unix)]
    #[test]
    fn non_regular_and_oversized_key_files_are_rejected_without_blocking() {
        let s = Scratch::new();
        let fifo = s.dir.path().join("key.fifo");
        let c_fifo = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);

        let err = SPEC
            .resolve_with(Some(fifo.to_str().unwrap()), s.env(&[]))
            .unwrap_err();
        assert!(
            matches!(err, KeyError::File { ref reason, .. } if reason.contains("regular")),
            "got {err:?}"
        );

        let big = s.write("big-key", &"a".repeat(20 * 1024));
        let err = SPEC.resolve_with(Some(&big), s.env(&[])).unwrap_err();
        assert!(
            matches!(err, KeyError::File { ref reason, .. } if reason.contains("exceeds")),
            "got {err:?}"
        );
    }

    #[test]
    fn non_unicode_env_var_fails_instead_of_falling_back() {
        let s = Scratch::new();
        let default_path = s.dir.path().join("xdg/voxtype/keys/example");
        std::fs::create_dir_all(default_path.parent().unwrap()).unwrap();
        std::fs::write(&default_path, "default-key").unwrap();
        let xdg = s.dir.path().join("xdg").to_str().unwrap().to_string();

        // With a lower-priority key present, NotUnicode still fails naming only the var.
        let err = SPEC
            .resolve_with_env(None, |var| match var {
                "VOXTYPE_EXAMPLE_API_KEY" => Err(VarError::NotUnicode("bad".into())),
                "EXAMPLE_API_KEY" => Ok("lower-priority-key".into()),
                "XDG_CONFIG_HOME" => Ok(xdg.clone()),
                _ => Err(VarError::NotPresent),
            })
            .unwrap_err();
        assert_eq!(
            err,
            KeyError::Unsendable {
                provider: SPEC.provider,
                from: KeySource::Env("VOXTYPE_EXAMPLE_API_KEY"),
            }
        );

        // Without any lower-priority key, NotUnicode still reports the variable.
        let err = SPEC
            .resolve_with_env(None, |var| match var {
                "EXAMPLE_API_KEY" => Err(VarError::NotUnicode("bad".into())),
                _ => Err(VarError::NotPresent),
            })
            .unwrap_err();
        assert_eq!(
            err,
            KeyError::Unsendable {
                provider: SPEC.provider,
                from: KeySource::Env("EXAMPLE_API_KEY"),
            }
        );
    }
}
