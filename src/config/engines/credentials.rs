//! API keys for cloud transcription engines.
//!
//! A cloud engine never reads its key from config.toml. The key comes from
//! an environment variable or from the file named by `<engine>.api_key_file`.
//! An environment variable wins over the file, following voxtype's layering
//! (environment over config file), so a key exported for one session
//! overrides the configured one without editing anything.
//!
//! The transcriber, `voxtype doctor` and `voxtype info engines` all resolve
//! the key here, so they agree about whether one is set and where it came
//! from. Nothing here ever logs or formats the key itself.

use std::fmt;
use std::path::{Path, PathBuf};

/// How one cloud engine finds its API key.
#[derive(Debug, Clone, Copy)]
pub struct KeySpec {
    /// Provider name for messages, such as "Deepgram".
    pub provider: &'static str,
    /// The engine's config table, such as "deepgram".
    pub section: &'static str,
    /// Environment variables holding the key itself, in the order they are
    /// read. The voxtype-prefixed name comes first so it can override a
    /// provider variable that other tools also read.
    pub env_vars: &'static [&'static str],
}

/// Where a key came from. Names the source, never holds the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySource {
    Env(&'static str),
    File(PathBuf),
}

impl fmt::Display for KeySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeySource::Env(var) => write!(f, "environment variable {var}"),
            KeySource::File(path) => write!(f, "key file {}", path.display()),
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

/// Why no usable key was found. Messages name sources, never key contents.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error(
        "{provider} API key required: set {env}, or point [{section}] api_key_file at a file \
         that holds the key"
    )]
    Missing {
        provider: &'static str,
        section: &'static str,
        env: &'static str,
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
    /// Find the key: the first non-blank environment variable, then the key
    /// file. A configured key file that is missing, unreadable or empty is
    /// an error rather than "no key", so a typo in the path is reported as
    /// such.
    pub fn resolve(&self, key_file: Option<&str>) -> Result<ApiKey, KeyError> {
        self.resolve_with(key_file, |var| std::env::var(var).ok())
    }

    /// [`Self::resolve`] with the environment supplied by the caller, so
    /// tests do not have to mutate the process environment.
    pub fn resolve_with(
        &self,
        key_file: Option<&str>,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<ApiKey, KeyError> {
        let from_env = self.env_vars.iter().find_map(|var| {
            let value = env(var)?;
            let key = value.trim();
            (!key.is_empty()).then(|| ApiKey {
                key: key.to_string(),
                source: KeySource::Env(var),
            })
        });
        let key = match from_env {
            Some(key) => key,
            None => match configured_path(key_file) {
                Some(path) => self.read_file(path)?,
                None => {
                    return Err(KeyError::Missing {
                        provider: self.provider,
                        section: self.section,
                        env: self.env_vars.last().copied().unwrap_or_default(),
                    })
                }
            },
        };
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

    fn read_file(&self, path: PathBuf) -> Result<ApiKey, KeyError> {
        let text = std::fs::read_to_string(&path).map_err(|e| KeyError::File {
            provider: self.provider,
            path: path.clone(),
            reason: e.kind().to_string(),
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
            source: KeySource::File(path),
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

/// The configured key file with `~/` expanded, or `None` when unset or blank.
pub fn configured_path(key_file: Option<&str>) -> Option<PathBuf> {
    key_file
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(crate::llm::expand_home)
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
    };

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |var| {
            pairs
                .iter()
                .find(|(name, _)| *name == var)
                .map(|(_, value)| value.to_string())
        }
    }

    fn key_file(dir: &tempfile::TempDir, contents: &str) -> String {
        let path = dir.path().join("key");
        std::fs::write(&path, contents).unwrap();
        path.display().to_string()
    }

    #[test]
    fn environment_wins_over_the_key_file_in_declared_order() {
        let dir = tempfile::tempdir().unwrap();
        let file = key_file(&dir, "file-key\n");

        let key = SPEC
            .resolve_with(Some(&file), env(&[("EXAMPLE_API_KEY", "provider-key")]))
            .unwrap();
        assert_eq!(key.expose(), "provider-key");
        assert_eq!(key.source, KeySource::Env("EXAMPLE_API_KEY"));

        let key = SPEC
            .resolve_with(
                Some(&file),
                env(&[
                    ("EXAMPLE_API_KEY", "provider-key"),
                    ("VOXTYPE_EXAMPLE_API_KEY", "voxtype-key"),
                ]),
            )
            .unwrap();
        assert_eq!(key.expose(), "voxtype-key");
    }

    #[test]
    fn a_blank_variable_does_not_hide_the_next_source() {
        let dir = tempfile::tempdir().unwrap();
        let file = key_file(&dir, "  file-key\r\n");
        let key = SPEC
            .resolve_with(Some(&file), env(&[("VOXTYPE_EXAMPLE_API_KEY", "  ")]))
            .unwrap();
        assert_eq!(key.expose(), "file-key");
        assert_eq!(key.source, KeySource::File(file.into()));
    }

    #[test]
    fn no_source_names_both_ways_to_set_a_key() {
        let error = SPEC.resolve_with(None, env(&[])).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("EXAMPLE_API_KEY"), "{message}");
        assert!(message.contains("[example] api_key_file"), "{message}");
        assert!(SPEC.resolve_with(Some("  "), env(&[])).is_err());
    }

    #[test]
    fn a_broken_key_file_is_an_error_not_a_missing_key() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope").display().to_string();
        assert!(matches!(
            SPEC.resolve_with(Some(&missing), env(&[])),
            Err(KeyError::File { .. })
        ));
        let empty = key_file(&dir, "\n");
        let error = SPEC.resolve_with(Some(&empty), env(&[])).unwrap_err();
        assert!(error.to_string().contains("empty"), "{error}");
    }

    #[test]
    fn unsendable_keys_are_refused_without_echoing_them() {
        let error = SPEC
            .resolve_with(None, env(&[("EXAMPLE_API_KEY", "\u{201c}secret\u{201d}")]))
            .unwrap_err();
        assert!(matches!(error, KeyError::Unsendable { .. }));
        assert!(!error.to_string().contains("secret"), "{error}");
        assert!(SPEC
            .resolve_with(None, env(&[("EXAMPLE_API_KEY", "two words")]))
            .is_err());
    }

    #[test]
    fn debug_output_never_contains_the_key() {
        let key = SPEC
            .resolve_with(None, env(&[("EXAMPLE_API_KEY", "hunter2-secret")]))
            .unwrap();
        assert!(!format!("{key:?}").contains("hunter2"));
    }

    #[test]
    fn loose_permissions_flags_group_and_world_access() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = std::path::PathBuf::from(key_file(&dir, "k"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(loose_permissions(&path), None);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(loose_permissions(&path), Some(0o644));
    }
}
