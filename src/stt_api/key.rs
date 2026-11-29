//! The optional bearer key for the local API.
//!
//! Off unless a key is found. The key comes from the first of these that is
//! set, the order voxtype uses for every API key:
//!
//! 1. `VOXTYPE_LOCAL_API_KEY`;
//! 2. the file named by `[api] api_key_file` (`--api-key-file`,
//!    `VOXTYPE_API_KEY_FILE`);
//! 3. `$CREDENTIALS_DIRECTORY/voxtype-local-api-key`, a systemd credential
//!    (`LoadCredential=` in the user service);
//! 4. `$XDG_CONFIG_HOME/voxtype/keys/local-api` (or
//!    `~/.config/voxtype/keys/local-api`), the default key file.
//!
//! An explicit key file that cannot be read is an error, and the API does
//! not start, rather than starting without the key the user asked for. The
//! credential and the default file are only read when they exist. Nothing
//! here logs or formats the key itself.
//!
//! This mirrors the shared resolver for cloud engine keys and moves onto it
//! once that lands.

use std::fmt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The variable holding the key itself.
pub const KEY_ENV: &str = "VOXTYPE_LOCAL_API_KEY";
/// The systemd credential name.
pub const CREDENTIAL_NAME: &str = "voxtype-local-api-key";
/// The default key file, under `$XDG_CONFIG_HOME/voxtype/keys/`.
pub const DEFAULT_FILE_NAME: &str = "local-api";

/// Where the key came from. Names the source, never holds the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    Env(&'static str),
    File(PathBuf),
    Credential(PathBuf),
    Default(PathBuf),
}

impl KeySource {
    /// The user-managed file the key was read from, for the doctor's
    /// permission check. systemd owns its credentials' permissions.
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

/// A resolved key. `Debug` leaves the key out.
#[derive(Clone)]
pub struct ApiKey {
    key: String,
    pub source: KeySource,
}

impl ApiKey {
    pub fn new(key: impl Into<String>, source: KeySource) -> Self {
        Self {
            key: key.into(),
            source,
        }
    }

    /// Whether `presented` is this key. Both sides are hashed first and the
    /// digests compared without an early exit, so the time taken says
    /// nothing about the key, its length included.
    pub fn matches(&self, presented: &str) -> bool {
        let expected = Sha256::digest(self.key.as_bytes());
        let given = Sha256::digest(presented.as_bytes());
        expected
            .iter()
            .zip(given.iter())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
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

/// Why a configured key cannot be used. Never contains the key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("local API key file {} cannot be read: {reason}", path.display())]
    File { path: PathBuf, reason: String },
    #[error(
        "local API key from {from} contains characters that cannot be sent in an HTTP header. \
         Check it for stray quotes, or spaces or line breaks inside the key."
    )]
    Unsendable { from: KeySource },
}

/// The key, `None` when none is configured (auth off).
pub fn resolve(key_file: Option<&str>) -> Result<Option<ApiKey>, KeyError> {
    resolve_with(key_file, |var| std::env::var(var).ok())
}

/// [`resolve`] with the environment supplied, so tests need not touch the
/// process environment. `env` also answers `CREDENTIALS_DIRECTORY`,
/// `XDG_CONFIG_HOME` and `HOME`.
pub fn resolve_with(
    key_file: Option<&str>,
    env: impl Fn(&str) -> Option<String>,
) -> Result<Option<ApiKey>, KeyError> {
    let Some(key) = find(key_file, &env)? else {
        return Ok(None);
    };
    if !key.key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(KeyError::Unsendable { from: key.source });
    }
    Ok(Some(key))
}

fn find(
    key_file: Option<&str>,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<Option<ApiKey>, KeyError> {
    if let Some(value) = env(KEY_ENV) {
        let key = value.trim();
        if !key.is_empty() {
            return Ok(Some(ApiKey::new(key, KeySource::Env(KEY_ENV))));
        }
    }
    if let Some(path) = configured_path(key_file, env) {
        return read_file(path.clone(), KeySource::File(path)).map(Some);
    }
    if let Some(path) = credential_path(env).filter(|path| path.exists()) {
        return read_file(path.clone(), KeySource::Credential(path)).map(Some);
    }
    if let Some(path) = default_path(env).filter(|path| path.exists()) {
        return read_file(path.clone(), KeySource::Default(path)).map(Some);
    }
    Ok(None)
}

fn read_file(path: PathBuf, source: KeySource) -> Result<ApiKey, KeyError> {
    let text = std::fs::read_to_string(&path).map_err(|e| KeyError::File {
        path: path.clone(),
        reason: e.kind().to_string(),
    })?;
    let key = text.trim();
    if key.is_empty() {
        return Err(KeyError::File {
            path,
            reason: "the file is empty".into(),
        });
    }
    Ok(ApiKey::new(key, source))
}

fn configured_path(
    key_file: Option<&str>,
    env: &impl Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    let path = key_file.map(str::trim).filter(|path| !path.is_empty())?;
    Some(match path.strip_prefix("~/") {
        Some(rest) => home(env).map_or_else(|| PathBuf::from(path), |home| home.join(rest)),
        None => PathBuf::from(path),
    })
}

/// `$CREDENTIALS_DIRECTORY/voxtype-local-api-key`, when systemd set the
/// directory.
pub fn credential_path(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let dir = env("CREDENTIALS_DIRECTORY").filter(|dir| !dir.trim().is_empty())?;
    Some(PathBuf::from(dir).join(CREDENTIAL_NAME))
}

/// `$XDG_CONFIG_HOME/voxtype/keys/local-api`, or under `~/.config` when
/// `XDG_CONFIG_HOME` is unset or not absolute.
pub fn default_path(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let config_home = env("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| home(env).map(|home| home.join(".config")))?;
    Some(
        config_home
            .join("voxtype")
            .join("keys")
            .join(DEFAULT_FILE_NAME),
    )
}

fn home(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
}

/// The file's permission bits when group or others can read or write it.
#[cfg(unix)]
pub fn loose_permissions(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path).ok()?.permissions().mode() & 0o777;
    (mode & 0o077 != 0).then_some(mode)
}

#[cfg(not(unix))]
pub fn loose_permissions(_path: &Path) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, String)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        move |var| map.get(var).cloned()
    }

    #[test]
    fn no_key_anywhere_means_auth_off() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_of(&[("XDG_CONFIG_HOME", dir.path().display().to_string())]);
        assert!(resolve_with(None, env).unwrap().is_none());
    }

    #[test]
    fn sources_are_read_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        let keys = config.join("voxtype/keys");
        std::fs::create_dir_all(&keys).unwrap();
        std::fs::write(keys.join("local-api"), "default-key\n").unwrap();
        let creds = dir.path().join("creds");
        std::fs::create_dir_all(&creds).unwrap();
        std::fs::write(creds.join("voxtype-local-api-key"), "credential-key").unwrap();
        let explicit = dir.path().join("explicit");
        std::fs::write(&explicit, "  file-key  \n").unwrap();

        let base = vec![("XDG_CONFIG_HOME", config.display().to_string())];
        let key = resolve_with(None, env_of(&base)).unwrap().unwrap();
        assert!(key.matches("default-key"));
        assert_eq!(key.source, KeySource::Default(keys.join("local-api")));

        let mut with_creds = base.clone();
        with_creds.push(("CREDENTIALS_DIRECTORY", creds.display().to_string()));
        let key = resolve_with(None, env_of(&with_creds)).unwrap().unwrap();
        assert!(key.matches("credential-key"));

        let key = resolve_with(explicit.to_str(), env_of(&with_creds))
            .unwrap()
            .unwrap();
        assert!(key.matches("file-key"));
        assert_eq!(key.source, KeySource::File(explicit.clone()));

        let mut with_env = with_creds.clone();
        with_env.push((KEY_ENV, "env-key".into()));
        let key = resolve_with(explicit.to_str(), env_of(&with_env))
            .unwrap()
            .unwrap();
        assert!(key.matches("env-key"));
        assert_eq!(key.source, KeySource::Env(KEY_ENV));
    }

    #[test]
    fn a_broken_explicit_file_is_an_error_not_auth_off() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_of(&[("XDG_CONFIG_HOME", dir.path().display().to_string())]);
        let missing = dir.path().join("nope");
        assert!(matches!(
            resolve_with(missing.to_str(), &env),
            Err(KeyError::File { .. })
        ));
        let empty = dir.path().join("empty");
        std::fs::write(&empty, "\n").unwrap();
        assert!(matches!(
            resolve_with(empty.to_str(), &env),
            Err(KeyError::File { .. })
        ));
        let spaced = dir.path().join("spaced");
        std::fs::write(&spaced, "two words").unwrap();
        assert!(matches!(
            resolve_with(spaced.to_str(), &env),
            Err(KeyError::Unsendable { .. })
        ));
    }

    #[test]
    fn matching_is_exact_and_debug_hides_the_key() {
        let key = ApiKey::new("s3cret", KeySource::Env(KEY_ENV));
        assert!(key.matches("s3cret"));
        assert!(!key.matches("s3cre"));
        assert!(!key.matches("s3cret "));
        assert!(!key.matches(""));
        assert!(!format!("{key:?}").contains("s3cret"));
    }

    #[test]
    fn home_relative_key_file() {
        let env = env_of(&[("HOME", "/home/someone".into())]);
        assert_eq!(
            configured_path(Some("~/keys/api"), &env),
            Some(PathBuf::from("/home/someone/keys/api"))
        );
        assert_eq!(configured_path(Some("  "), &env), None);
    }
}
