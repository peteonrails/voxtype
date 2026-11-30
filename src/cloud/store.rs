//! Private files: the license key and the cached inference token.
//!
//! Both are written 0600, atomically, and read back only when they are
//! still owned by this user and closed to group and others. The license key
//! lives where the shared key resolver looks for it
//! (`~/.config/voxtype/keys/voxtype-cloud` unless `license_key_file` says
//! otherwise). The token is short-lived and lives in the runtime directory,
//! so it never reaches a disk that outlives the session. Without one it goes
//! to a 0700 directory in the user's cache directory, never the shared /tmp.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::config::{credentials, VoxtypeCloudConfig, VOXTYPE_CLOUD_KEY};

/// The token cache's file name.
pub const TOKEN_FILE: &str = "voxtype-cloud-token.json";

/// Where the token is cached, or `None` to keep it in memory only.
///
/// `$XDG_RUNTIME_DIR/voxtype/cloud/` when the session has a runtime
/// directory: private to the user and gone at logout. Without one (sudo,
/// cron, some ssh sessions) voxtype's other files fall back to
/// /tmp/voxtype, which any user can create first, so the token goes to
/// `~/.cache/voxtype/cloud/` (or under `$XDG_CACHE_HOME`) instead. Either
/// way the `cloud` directory is voxtype's own, created 0700, so the umask
/// of whatever made `voxtype/` does not matter.
pub fn token_cache_path() -> Option<PathBuf> {
    token_cache_path_from(&|var| std::env::var(var).ok())
}

fn token_cache_path_from(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let absolute = |var: &str| {
        env(var)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if let Some(runtime) = absolute("XDG_RUNTIME_DIR") {
        return Some(runtime.join("voxtype").join("cloud").join(TOKEN_FILE));
    }
    let cache =
        absolute("XDG_CACHE_HOME").or_else(|| absolute("HOME").map(|h| h.join(".cache")))?;
    Some(cache.join("voxtype").join("cloud").join(TOKEN_FILE))
}

/// Why `dir` cannot hold the token: it must be a directory, not a symlink,
/// owned by this user, that no other user can write to. Another user's
/// directory could swap or delete the cache under us.
pub fn check_private_dir(dir: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("{} cannot be read: {e}", dir.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    if meta.uid() != me {
        return Err(format!("{} belongs to another user", dir.display()));
    }
    let mode = meta.permissions().mode();
    if mode & 0o022 != 0 {
        return Err(format!(
            "{} can be written by other users (mode {:o})",
            dir.display(),
            mode & 0o777
        ));
    }
    Ok(())
}

/// The token file's directory, when it exists and is private (see
/// [`check_private_dir`]); `Ok(false)` when it does not exist yet.
fn cache_dir_usable(path: &Path) -> Result<bool, String> {
    let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(true);
    };
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => check_private_dir(dir).map(|()| true),
    }
}

/// Where a newly issued license key is written: the configured
/// `license_key_file`, else the resolver's default key file.
pub fn license_key_destination(config: &VoxtypeCloudConfig) -> Option<PathBuf> {
    credentials::configured_path(config.license_key_file.as_deref())
        .or_else(|| VOXTYPE_CLOUD_KEY.default_path(&|var| std::env::var(var).ok()))
}

/// Why a private file was refused. Never names its contents.
pub fn check_private(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
    if meta.file_type().is_symlink() {
        // Follow it, but judge the file it names.
        let target = std::fs::metadata(path)
            .map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
        return judge(path, target.uid(), target.permissions().mode());
    }
    judge(path, meta.uid(), meta.permissions().mode())
}

fn judge(path: &Path, uid: u32, mode: u32) -> Result<(), String> {
    // SAFETY: geteuid has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    if uid != me {
        return Err(format!(
            "{} belongs to another user; voxtype reads Voxtype Cloud credentials only from files you own",
            path.display()
        ));
    }
    if mode & 0o077 != 0 {
        return Err(format!(
            "{} can be read by other users (mode {:o}). Run: chmod 600 {}",
            path.display(),
            mode & 0o777,
            path.display()
        ));
    }
    Ok(())
}

/// Write `contents` to `path` as a private file: parent directories are
/// created 0700, the data goes to a 0600 temporary file beside it, which is
/// then renamed over `path`.
pub fn write_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        if !parent.exists() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// A short tag of a license key, so a cached token issued for another key is
/// never reused. Eight bytes of a SHA-256 of a 256-bit random key say
/// nothing about it.
pub fn key_tag(license_key: &str) -> String {
    super::device::hex(&Sha256::digest(license_key.as_bytes())[..8])
}

/// An inference token and what it was issued for.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachedToken {
    pub token: String,
    /// Unix seconds.
    pub expires_at: u64,
    pub endpoint: String,
    pub device_id: String,
    pub key_tag: String,
}

impl std::fmt::Debug for CachedToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachedToken")
            .field("token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

/// Seconds before expiry at which a token is renewed rather than used, so a
/// request never starts on a token about to lapse.
pub const RENEW_MARGIN_SECS: u64 = 60;

impl CachedToken {
    /// Whether the token can carry a request starting at `now`.
    pub fn usable_at(&self, now: u64) -> bool {
        self.expires_at > now.saturating_add(RENEW_MARGIN_SECS)
    }

    /// Whether this token was issued for this endpoint, device and key.
    pub fn matches(&self, endpoint: &str, device_id: &str, key_tag: &str) -> bool {
        self.endpoint == endpoint && self.device_id == device_id && self.key_tag == key_tag
    }
}

/// The cached token, if the file is private, parses, and was issued for this
/// endpoint, device and key. Anything else is ignored: a fresh exchange
/// replaces it.
pub fn load_token(
    path: &Path,
    endpoint: &str,
    device_id: &str,
    key_tag: &str,
) -> Option<CachedToken> {
    match cache_dir_usable(path) {
        Ok(true) => {}
        Ok(false) => return None,
        Err(why) => {
            tracing::warn!("Ignoring the cached Voxtype Cloud token: {why}");
            return None;
        }
    }
    if !path.exists() {
        return None;
    }
    if let Err(why) = check_private(path) {
        tracing::warn!("Ignoring the cached Voxtype Cloud token: {why}");
        return None;
    }
    let token: CachedToken = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    token.matches(endpoint, device_id, key_tag).then_some(token)
}

/// Cache `token`. A failure only costs an exchange next time, so it is
/// logged, not returned.
pub fn save_token(path: &Path, token: &CachedToken) {
    if let Err(why) = cache_dir_usable(path) {
        tracing::warn!("Not caching the Voxtype Cloud token: {why}");
        return;
    }
    match serde_json::to_vec(token) {
        Ok(bytes) => {
            if let Err(e) = write_private(path, &bytes) {
                tracing::warn!(
                    "Could not cache the Voxtype Cloud token at {}: {e}",
                    path.display()
                );
            }
        }
        Err(e) => tracing::warn!("Could not encode the Voxtype Cloud token: {e}"),
    }
}

/// Forget the cached token.
pub fn clear_token(path: &Path) {
    if cache_dir_usable(path) != Ok(true) {
        return;
    }
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(expires_at: u64) -> CachedToken {
        CachedToken {
            token: "vxt1.secret".into(),
            expires_at,
            endpoint: "http://127.0.0.1:1".into(),
            device_id: "d".repeat(64),
            key_tag: "tag".into(),
        }
    }

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            vars.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn the_token_cache_never_falls_back_to_tmp() {
        assert_eq!(
            token_cache_path_from(&env(&[
                ("XDG_RUNTIME_DIR", "/run/user/1000"),
                ("HOME", "/home/me"),
            ])),
            Some(PathBuf::from("/run/user/1000/voxtype/cloud").join(TOKEN_FILE))
        );
        // No runtime directory (sudo, cron, ssh): the user's cache dir.
        for vars in [
            &[("HOME", "/home/me")][..],
            &[("XDG_RUNTIME_DIR", ""), ("HOME", "/home/me")][..],
            &[("XDG_RUNTIME_DIR", "relative"), ("HOME", "/home/me")][..],
        ] {
            assert_eq!(
                token_cache_path_from(&env(vars)),
                Some(PathBuf::from("/home/me/.cache/voxtype/cloud").join(TOKEN_FILE)),
                "{vars:?}"
            );
        }
        assert_eq!(
            token_cache_path_from(&env(&[
                ("XDG_CACHE_HOME", "/home/me/.c"),
                ("HOME", "/home/me")
            ])),
            Some(PathBuf::from("/home/me/.c/voxtype/cloud").join(TOKEN_FILE))
        );
        // Nowhere private: memory only.
        assert_eq!(token_cache_path_from(&env(&[])), None);
    }

    #[test]
    fn a_token_is_cached_only_in_a_private_directory() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache").join("voxtype").join("cloud");
        let path = cache.join(TOKEN_FILE);
        let t = token(u64::MAX);
        save_token(&path, &t);
        assert_eq!(
            std::fs::metadata(&cache).unwrap().permissions().mode() & 0o777,
            0o700,
            "created 0700"
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            load_token(&path, &t.endpoint, &t.device_id, &t.key_tag),
            Some(t.clone())
        );

        // A directory others can write to is neither read nor written.
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(
            load_token(&path, &t.endpoint, &t.device_id, &t.key_tag),
            None
        );
        std::fs::remove_file(&path).unwrap();
        save_token(&path, &t);
        assert!(!path.exists(), "not written into a shared directory");
        clear_token(&path);

        // A symlinked directory is refused too.
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o700)).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&cache, &link).unwrap();
        assert!(check_private_dir(&link).is_err());
        assert!(check_private_dir(&cache).is_ok());
    }

    #[test]
    fn private_files_are_0600_in_a_0700_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys").join("voxtype-cloud");
        write_private(&path, b"vxtrial1_key\n").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"vxtrial1_key\n");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert!(check_private(&path).is_ok());
        // Overwrite in place, no temporary left behind.
        write_private(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn readable_files_are_refused_with_the_fix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        std::fs::write(&path, "k").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let why = check_private(&path).unwrap_err();
        assert!(why.contains("chmod 600"), "{why}");
        assert!(!why.contains('k') || why.contains(&path.display().to_string()));
    }

    #[test]
    fn the_token_cache_round_trips_and_only_matches_its_own_issue() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TOKEN_FILE);
        let t = token(2_000_000_000);
        save_token(&path, &t);
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            load_token(&path, &t.endpoint, &t.device_id, "tag"),
            Some(t.clone())
        );
        assert_eq!(
            load_token(&path, "https://other", &t.device_id, "tag"),
            None
        );
        assert_eq!(load_token(&path, &t.endpoint, &"e".repeat(64), "tag"), None);
        assert_eq!(
            load_token(&path, &t.endpoint, &t.device_id, "other-key"),
            None
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            load_token(&path, &t.endpoint, &t.device_id, "tag"),
            None,
            "a readable cache is ignored"
        );
        clear_token(&path);
        assert!(!path.exists());
    }

    #[test]
    fn tokens_are_renewed_before_they_lapse() {
        let t = token(1_000);
        assert!(t.usable_at(1_000 - RENEW_MARGIN_SECS - 1));
        assert!(!t.usable_at(1_000 - RENEW_MARGIN_SECS));
        assert!(!t.usable_at(2_000));
    }

    #[test]
    fn debug_never_shows_the_token() {
        assert!(!format!("{:?}", token(1)).contains("secret"));
    }

    #[test]
    fn key_tags_differ_per_key_and_hide_it() {
        let a = key_tag("vxtrial1_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert_eq!(a.len(), 16);
        assert_ne!(
            a,
            key_tag("vxtrial1_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
        assert!(!a.contains("aaaa"));
    }
}
