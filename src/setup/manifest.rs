//! R2 model manifest schema and `ModelArtifact` trait.
//!
//! Every ONNX-engine model voxtype downloads is mirrored to Cloudflare R2 at
//! `https://models.voxtype.io/{engine_prefix}/{model_name}/`. Alongside the
//! model files sits a `manifest.json` describing the file list and per-file
//! sha256 hashes. The runtime downloader fetches the manifest first, then
//! validates each file as it lands on disk.
//!
//! The manifest is the source of truth for integrity. The struct-level
//! `expected_files()` list in `ModelArtifact` is a sanity check used by both
//! the mirror script (so it knows what to publish) and the runtime (so a
//! download that succeeds but doesn't match the publisher's expectation is
//! surfaced before transcription tries to load a broken model directory).
//!
//! See `roadmap` in `AGENTS.md` ("voxtype-models CDN") and the matching
//! mirror script at `scripts/mirror-models-to-r2.sh`.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

/// Base URL for the Cloudflare R2 model mirror. Every model artifact lives at
/// `{MODELS_BASE_URL}/{engine_prefix}/{name}/{file}` and ships a sibling
/// `manifest.json` describing the files and their sha256 hashes.
pub const MODELS_BASE_URL: &str = "https://models.voxtype.io";

/// Schema version currently produced by the mirror script and consumed by the
/// runtime downloader. Bump this only with a coordinated runtime + mirror
/// rollout.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Defensive limits for the network-supplied manifest. Current model bundles
/// contain fewer than twenty files and are well below this total size.
pub const MAX_MANIFEST_FILES: usize = 64;
pub const MAX_MODEL_FILE_BYTES: u64 = 16 * 1024 * 1024 * 1024;
pub const MAX_MODEL_TOTAL_BYTES: u64 = 32 * 1024 * 1024 * 1024;

/// One file's entry in `manifest.json`. `path` is relative to the model
/// directory on R2 (and to the local target directory on disk). `sha256` is
/// lowercase hex, matching the output of `sha256sum`.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct ManifestFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// `manifest.json` content shipped alongside every model on R2.
///
/// `model` and `engine` are checked against the requesting `ModelArtifact` so
/// a misrouted upload (e.g. parakeet manifest under moonshine prefix) fails
/// fast instead of silently corrupting a model directory.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Manifest {
    pub version: u32,
    pub model: String,
    pub engine: String,
    pub files: Vec<ManifestFile>,
}

/// A file the local installer expects to see in the model directory once
/// download finishes. The runtime compares the manifest's `files` against the
/// artifact's `expected_files()` so a publisher who forgets to list a file
/// (and therefore wouldn't sha256-verify it) doesn't silently leave a hole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedFile {
    pub path: String,
    pub size: u64,
}

/// Common interface across every ONNX engine's model definition struct.
/// Implemented by `ParakeetModelInfo`, `MoonshineModelInfo`, etc. in
/// `super::model`. The unified `download_artifact()` consumes this trait so
/// the per-engine `download_*_model_by_info` duplicates can be deleted.
///
/// `engine_prefix` is the R2 sub-namespace and matches the manifest's
/// `engine` field. `upstream_repo` is only consumed by the mirror script
/// (`scripts/mirror-models-to-r2.sh`); the runtime never touches it.
pub trait ModelArtifact {
    /// Stable model identifier. Used as the URL segment under `engine_prefix`
    /// and as the on-disk directory name under `models_dir`.
    fn name(&self) -> &str;

    /// Engine sub-namespace under `MODELS_BASE_URL`. Static because every
    /// implementor knows its engine at compile time.
    fn engine_prefix(&self) -> &'static str;

    /// HuggingFace `owner/repo` of the upstream the model was mirrored from.
    /// The mirror script reads this; the runtime does not.
    fn upstream_repo(&self) -> &str;

    /// Files the publisher expects this model to ship, with their expected
    /// sizes. The manifest is authoritative for sha256s; this list catches
    /// "publisher forgot to enumerate a file in the manifest" cases.
    fn expected_files(&self) -> Vec<ExpectedFile>;
}

/// Validate that a manifest matches the artifact requesting it. Returns an
/// error if the version/model/engine don't line up, or if any file the
/// artifact expects is missing from the manifest.
///
/// Pulled out into a free function so unit tests can exercise it without
/// going near the network.
pub fn validate_manifest<T: ModelArtifact + ?Sized>(
    manifest: &Manifest,
    artifact: &T,
) -> anyhow::Result<()> {
    if manifest.version != MANIFEST_SCHEMA_VERSION {
        anyhow::bail!(
            "unsupported manifest version {} (expected {}) for model '{}'",
            manifest.version,
            MANIFEST_SCHEMA_VERSION,
            artifact.name()
        );
    }
    if manifest.model != artifact.name() {
        anyhow::bail!(
            "manifest model name mismatch: manifest says '{}', artifact says '{}'",
            manifest.model,
            artifact.name()
        );
    }
    if manifest.engine != artifact.engine_prefix() {
        anyhow::bail!(
            "manifest engine mismatch for '{}': manifest says '{}', artifact says '{}'",
            artifact.name(),
            manifest.engine,
            artifact.engine_prefix()
        );
    }
    if manifest.files.is_empty() || manifest.files.len() > MAX_MANIFEST_FILES {
        anyhow::bail!(
            "manifest for '{}' lists {} files (allowed: 1 to {})",
            artifact.name(),
            manifest.files.len(),
            MAX_MANIFEST_FILES
        );
    }

    let mut manifest_paths = HashSet::with_capacity(manifest.files.len());
    let mut manifest_by_path = HashMap::with_capacity(manifest.files.len());
    let mut total_size = 0_u64;
    for file in &manifest.files {
        validate_relative_path(&file.path)?;
        if !manifest_paths.insert(file.path.as_str()) {
            anyhow::bail!(
                "manifest for '{}' lists duplicate path '{}'",
                artifact.name(),
                file.path
            );
        }
        if file.sha256.len() != 64 || !file.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            anyhow::bail!(
                "manifest for '{}' has an invalid sha256 for '{}'",
                artifact.name(),
                file.path
            );
        }
        if file.size > MAX_MODEL_FILE_BYTES {
            anyhow::bail!(
                "manifest file '{}' is too large ({} bytes; maximum {})",
                file.path,
                file.size,
                MAX_MODEL_FILE_BYTES
            );
        }
        total_size = total_size.checked_add(file.size).ok_or_else(|| {
            anyhow::anyhow!(
                "manifest for '{}' has an overflowing total size",
                artifact.name()
            )
        })?;
        if total_size > MAX_MODEL_TOTAL_BYTES {
            anyhow::bail!(
                "manifest for '{}' is too large in total ({} bytes; maximum {})",
                artifact.name(),
                total_size,
                MAX_MODEL_TOTAL_BYTES
            );
        }
        manifest_by_path.insert(file.path.as_str(), file);
    }

    let mut missing = Vec::new();
    for expected in artifact.expected_files() {
        validate_relative_path(&expected.path)?;
        match manifest_by_path.get(expected.path.as_str()) {
            None => missing.push(expected.path),
            Some(entry) if expected.size != 0 && entry.size != expected.size => {
                anyhow::bail!(
                    "manifest size mismatch for '{}': registry expects {}, manifest says {}",
                    expected.path,
                    expected.size,
                    entry.size
                );
            }
            Some(_) => {}
        }
    }
    if !missing.is_empty() {
        anyhow::bail!(
            "manifest for '{}' is missing expected files: {}",
            artifact.name(),
            missing.join(", ")
        );
    }
    Ok(())
}

/// A manifest path is both a URL suffix and a path below the model directory.
/// Only ordinary relative components are valid in either interpretation.
fn validate_relative_path(path: &str) -> anyhow::Result<()> {
    let parsed = Path::new(path);
    if path.is_empty()
        || parsed.is_absolute()
        || parsed
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        anyhow::bail!("manifest contains unsafe relative path '{}'", path);
    }
    Ok(())
}

/// Compute the R2 URL for a model's manifest.
pub fn manifest_url<T: ModelArtifact + ?Sized>(artifact: &T) -> String {
    format!(
        "{}/{}/{}/manifest.json",
        MODELS_BASE_URL,
        artifact.engine_prefix(),
        artifact.name()
    )
}

/// Compute the R2 URL for one file within a model.
pub fn file_url<T: ModelArtifact + ?Sized>(artifact: &T, relative_path: &str) -> String {
    format!(
        "{}/{}/{}/{}",
        MODELS_BASE_URL,
        artifact.engine_prefix(),
        artifact.name(),
        relative_path
    )
}

/// One file of a mirrored model that voxtype installs as a single flat file
/// in the models directory, rather than as a `{models_dir}/{name}/` tree.
///
/// Whisper models, the Silero VAD model and the two meeting-mode helper
/// models (ECAPA-TDNN, GTCRN) all predate the R2 mirror and live directly in
/// the models directory under names the loaders already look for. Their
/// mirror directories hold the model file plus `LICENSE` and
/// `ATTRIBUTION.txt`; only `file` is installed, and its local name can differ
/// from the mirrored one (VAD installs as `ggml-silero-vad.bin`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirroredFile {
    /// Engine sub-namespace on the mirror, e.g. `whisper` or `vad`.
    pub engine: &'static str,
    /// Model directory under `engine`, and the manifest's `model` field.
    pub model: String,
    /// The file to install, as named on the mirror and in the manifest.
    pub file: String,
    /// Where the bytes were mirrored from. Provenance only; never fetched.
    pub upstream_repo: &'static str,
}

impl MirroredFile {
    /// Mirror URL of the model file itself.
    pub fn url(&self) -> String {
        file_url(self, &self.file)
    }
}

impl ModelArtifact for MirroredFile {
    fn name(&self) -> &str {
        &self.model
    }
    fn engine_prefix(&self) -> &'static str {
        self.engine
    }
    fn upstream_repo(&self) -> &str {
        self.upstream_repo
    }
    fn expected_files(&self) -> Vec<ExpectedFile> {
        // The size is the manifest's to state; only the name is pinned here.
        vec![ExpectedFile {
            path: self.file.clone(),
            size: 0,
        }]
    }
}

/// The manifest's entry for `path`. Call after [`validate_manifest`], which
/// already guarantees every expected file is listed; this is what hands the
/// downloader the size and hash to check against.
pub fn manifest_entry<'a>(manifest: &'a Manifest, path: &str) -> anyhow::Result<&'a ManifestFile> {
    manifest
        .files
        .iter()
        .find(|f| f.path == path)
        .ok_or_else(|| anyhow::anyhow!("manifest for '{}' does not list {}", manifest.model, path))
}

/// The validated manifest entries the runtime is allowed to install.
/// Additional provenance files may be published beside a model, but remote
/// metadata cannot expand the compiled artifact's write set.
pub fn install_entries<T: ModelArtifact + ?Sized>(
    manifest: &Manifest,
    artifact: &T,
) -> anyhow::Result<Vec<ManifestFile>> {
    artifact
        .expected_files()
        .into_iter()
        .map(|expected| manifest_entry(manifest, &expected.path).cloned())
        .collect()
}

/// Check a file on disk against its manifest entry: the size first, because
/// it costs a `stat` and catches a truncated transfer, then the sha256.
pub fn verify_file(path: &Path, entry: &ManifestFile) -> anyhow::Result<()> {
    let len = std::fs::metadata(path)
        .map_err(|e| anyhow::anyhow!("could not stat {}: {}", path.display(), e))?
        .len();
    if len != entry.size {
        anyhow::bail!(
            "size mismatch for {}: expected {} bytes, got {}",
            entry.path,
            entry.size,
            len
        );
    }
    let observed = super::model::sha256_file(path)?;
    let expected = entry.sha256.to_lowercase();
    if observed != expected {
        anyhow::bail!(
            "sha256 mismatch for {}: expected {}, got {}",
            entry.path,
            expected,
            observed
        );
    }
    Ok(())
}

/// Local on-disk path for one file within a model directory under
/// `models_dir`. Centralised so the downloader and the mirror script agree
/// on layout.
pub fn local_file_path(models_dir: &std::path::Path, name: &str, relative_path: &str) -> PathBuf {
    models_dir.join(name).join(relative_path)
}

/// Name of the manifest copy the downloader leaves inside a model directory.
///
/// Keeping it on disk is what lets later commands check a model without going
/// back to the network: `voxtype info models` compares file sizes against it
/// on every listing, and `voxtype info models --verify` re-hashes against it.
/// Dot-prefixed so it can't be mistaken for one of the model's own files.
pub const CACHED_MANIFEST_FILENAME: &str = ".voxtype-manifest.json";

/// Where the cached manifest lives for a model directory.
pub fn cached_manifest_path(model_dir: &Path) -> PathBuf {
    model_dir.join(CACHED_MANIFEST_FILENAME)
}

/// Record the manifest a model was validated against, inside its directory.
///
/// Best effort by design: a model whose files all passed their sha256 checks
/// is installed and usable whether or not this write lands. A failure just
/// means later integrity checks fall back to weaker evidence.
pub fn write_cached_manifest(model_dir: &Path, manifest: &Manifest) {
    let path = cached_manifest_path(model_dir);
    match serde_json::to_string_pretty(manifest) {
        Ok(json) => {
            if let Err(e) = std::fs::write(&path, json) {
                tracing::debug!("could not cache manifest at {}: {}", path.display(), e);
            }
        }
        Err(e) => tracing::debug!("could not serialize manifest for caching: {}", e),
    }
}

/// Read back the manifest recorded at download time, if there is one.
///
/// `None` covers both "no manifest recorded" (a model installed before
/// voxtype started caching them) and "the cached copy is unreadable". Callers
/// treat both the same way: fall back to weaker evidence rather than calling
/// the model corrupt.
pub fn read_cached_manifest(model_dir: &Path) -> Option<Manifest> {
    let raw = std::fs::read_to_string(cached_manifest_path(model_dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeArtifact {
        name: &'static str,
        engine: &'static str,
        files: Vec<ExpectedFile>,
    }

    impl ModelArtifact for FakeArtifact {
        fn name(&self) -> &str {
            self.name
        }
        fn engine_prefix(&self) -> &'static str {
            self.engine
        }
        fn upstream_repo(&self) -> &str {
            "fake/repo"
        }
        fn expected_files(&self) -> Vec<ExpectedFile> {
            self.files.clone()
        }
    }

    fn good_manifest() -> Manifest {
        Manifest {
            version: 1,
            model: "fake".to_string(),
            engine: "parakeet".to_string(),
            files: vec![
                ManifestFile {
                    path: "encoder.onnx".to_string(),
                    size: 100,
                    sha256: "a".repeat(64),
                },
                ManifestFile {
                    path: "vocab.txt".to_string(),
                    size: 10,
                    sha256: "b".repeat(64),
                },
            ],
        }
    }

    fn good_artifact() -> FakeArtifact {
        FakeArtifact {
            name: "fake",
            engine: "parakeet",
            files: vec![ExpectedFile {
                path: "encoder.onnx".to_string(),
                size: 100,
            }],
        }
    }

    #[test]
    fn manifest_round_trip_json() {
        let m = good_manifest();
        let s = serde_json::to_string(&m).unwrap();
        let back: Manifest = serde_json::from_str(&s).unwrap();
        assert_eq!(m, back);
    }

    #[test]
    fn deserializes_sample_json() {
        let json = r#"{
            "version": 1,
            "model": "parakeet-unified-en-0.6b",
            "engine": "parakeet",
            "files": [
                {"path": "encoder.onnx", "size": 43878400, "sha256": "abcd"},
                {"path": "tokenizer.model", "size": 257024, "sha256": "ef01"}
            ]
        }"#;
        let m: Manifest = serde_json::from_str(json).unwrap();
        assert_eq!(m.version, 1);
        assert_eq!(m.model, "parakeet-unified-en-0.6b");
        assert_eq!(m.engine, "parakeet");
        assert_eq!(m.files.len(), 2);
        assert_eq!(m.files[0].path, "encoder.onnx");
        assert_eq!(m.files[0].size, 43_878_400);
    }

    #[test]
    fn validate_manifest_happy_path() {
        validate_manifest(&good_manifest(), &good_artifact()).unwrap();
    }

    #[test]
    fn validate_manifest_rejects_wrong_version() {
        let mut m = good_manifest();
        m.version = 2;
        let err = validate_manifest(&m, &good_artifact()).unwrap_err();
        assert!(err.to_string().contains("unsupported manifest version"));
    }

    #[test]
    fn validate_manifest_rejects_model_mismatch() {
        let mut m = good_manifest();
        m.model = "different".to_string();
        let err = validate_manifest(&m, &good_artifact()).unwrap_err();
        let s = err.to_string();
        assert!(s.contains("manifest model name mismatch"), "got: {}", s);
        assert!(s.contains("different"));
        assert!(s.contains("fake"));
    }

    #[test]
    fn validate_manifest_rejects_engine_mismatch() {
        let mut m = good_manifest();
        m.engine = "moonshine".to_string();
        let err = validate_manifest(&m, &good_artifact()).unwrap_err();
        assert!(err.to_string().contains("manifest engine mismatch"));
    }

    #[test]
    fn validate_manifest_flags_missing_expected_file() {
        let artifact = FakeArtifact {
            name: "fake",
            engine: "parakeet",
            files: vec![
                ExpectedFile {
                    path: "encoder.onnx".to_string(),
                    size: 100,
                },
                ExpectedFile {
                    path: "missing.bin".to_string(),
                    size: 50,
                },
            ],
        };
        let err = validate_manifest(&good_manifest(), &artifact).unwrap_err();
        let s = err.to_string();
        assert!(s.contains("missing expected files"), "got: {}", s);
        assert!(s.contains("missing.bin"), "got: {}", s);
    }

    #[test]
    fn validate_manifest_rejects_unsafe_and_duplicate_paths() {
        for path in [
            "../outside",
            "/tmp/outside",
            "nested/../outside",
            "./model.bin",
        ] {
            let mut manifest = good_manifest();
            manifest.files[0].path = path.to_string();
            let error = validate_manifest(&manifest, &good_artifact()).unwrap_err();
            assert!(
                error.to_string().contains("unsafe relative path"),
                "{error}"
            );
        }

        let mut manifest = good_manifest();
        manifest.files[1].path = manifest.files[0].path.clone();
        let error = validate_manifest(&manifest, &good_artifact()).unwrap_err();
        assert!(error.to_string().contains("duplicate path"), "{error}");
    }

    #[test]
    fn validate_manifest_rejects_bad_hashes_and_sizes() {
        let mut manifest = good_manifest();
        manifest.files[0].sha256 = "not-a-sha256".to_string();
        let error = validate_manifest(&manifest, &good_artifact()).unwrap_err();
        assert!(error.to_string().contains("invalid sha256"), "{error}");

        let mut manifest = good_manifest();
        manifest.files[0].size = 99;
        let error = validate_manifest(&manifest, &good_artifact()).unwrap_err();
        assert!(error.to_string().contains("size mismatch"), "{error}");

        let mut manifest = good_manifest();
        manifest.files[0].size = MAX_MODEL_FILE_BYTES + 1;
        let error = validate_manifest(&manifest, &good_artifact()).unwrap_err();
        assert!(error.to_string().contains("too large"), "{error}");
    }

    #[test]
    fn install_entries_ignore_remote_files_outside_the_allowlist() {
        let manifest = good_manifest();
        let files = install_entries(&manifest, &good_artifact()).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "encoder.onnx");
    }

    fn mirrored_tiny_en() -> MirroredFile {
        MirroredFile {
            engine: "whisper",
            model: "tiny.en".to_string(),
            file: "ggml-tiny.en.bin".to_string(),
            upstream_repo: "ggerganov/whisper.cpp",
        }
    }

    fn tiny_en_manifest() -> Manifest {
        Manifest {
            version: 1,
            model: "tiny.en".to_string(),
            engine: "whisper".to_string(),
            files: vec![
                ManifestFile {
                    path: "ggml-tiny.en.bin".to_string(),
                    size: 77_704_715,
                    sha256: "921e4cf8686fdd993dcd081a5da5b6c365bfde1162e72b08d75ac75289920b1f"
                        .to_string(),
                },
                ManifestFile {
                    path: "LICENSE".to_string(),
                    size: 2305,
                    sha256: "a".repeat(64),
                },
            ],
        }
    }

    #[test]
    fn mirrored_file_urls_point_at_the_mirror() {
        let a = mirrored_tiny_en();
        assert_eq!(
            manifest_url(&a),
            "https://models.voxtype.io/whisper/tiny.en/manifest.json"
        );
        assert_eq!(
            a.url(),
            "https://models.voxtype.io/whisper/tiny.en/ggml-tiny.en.bin"
        );
    }

    #[test]
    fn mirrored_file_validates_against_its_manifest() {
        let a = mirrored_tiny_en();
        let m = tiny_en_manifest();
        validate_manifest(&m, &a).unwrap();
        assert_eq!(manifest_entry(&m, &a.file).unwrap().size, 77_704_715);
    }

    /// The published manifests carry `origin`, `license` and `object_prefix`
    /// alongside the schema fields; the runtime must accept and ignore them.
    #[test]
    fn deserializes_published_manifest_with_provenance_extras() {
        let json = r#"{
            "version": 1,
            "model": "silero-v6.2.0",
            "engine": "vad",
            "files": [
                {"path": "ggml-silero-v6.2.0.bin", "size": 885098,
                 "sha256": "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987"}
            ],
            "origin": {"repo": "ggml-org/whisper-vad", "revision": "9ffd", "upstream_sha256": null},
            "license": {"license": "MIT"},
            "object_prefix": "vad/silero-v6.2.0"
        }"#;
        let m: Manifest = serde_json::from_str(json).unwrap();
        let a = MirroredFile {
            engine: "vad",
            model: "silero-v6.2.0".to_string(),
            file: "ggml-silero-v6.2.0.bin".to_string(),
            upstream_repo: "ggml-org/whisper-vad",
        };
        validate_manifest(&m, &a).unwrap();
    }

    #[test]
    fn mirrored_file_rejects_manifest_for_another_model() {
        let mut m = tiny_en_manifest();
        m.model = "base.en".to_string();
        let err = validate_manifest(&m, &mirrored_tiny_en()).unwrap_err();
        assert!(err.to_string().contains("model name mismatch"), "{err}");

        let mut m = tiny_en_manifest();
        m.files.retain(|f| f.path != "ggml-tiny.en.bin");
        let err = validate_manifest(&m, &mirrored_tiny_en()).unwrap_err();
        assert!(err.to_string().contains("ggml-tiny.en.bin"), "{err}");
        assert!(manifest_entry(&m, "ggml-tiny.en.bin").is_err());
    }

    fn entry_for(bytes: &[u8]) -> ManifestFile {
        use sha2::{Digest, Sha256};
        ManifestFile {
            path: "model.bin".to_string(),
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
        }
    }

    #[test]
    fn verify_file_accepts_matching_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.bin");
        std::fs::write(&path, b"lmggweights").unwrap();
        let mut entry = entry_for(b"lmggweights");
        verify_file(&path, &entry).unwrap();
        // Publisher hashes are compared case-insensitively.
        entry.sha256 = entry.sha256.to_uppercase();
        verify_file(&path, &entry).unwrap();
    }

    #[test]
    fn verify_file_rejects_truncated_and_altered_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.bin");
        let entry = entry_for(b"lmggweights");

        std::fs::write(&path, b"lmggweigh").unwrap();
        let err = verify_file(&path, &entry).unwrap_err().to_string();
        assert!(err.contains("size mismatch"), "{err}");

        std::fs::write(&path, b"lmggweighTs").unwrap();
        let err = verify_file(&path, &entry).unwrap_err().to_string();
        assert!(err.contains("sha256 mismatch"), "{err}");

        let err = verify_file(&dir.path().join("absent.bin"), &entry).unwrap_err();
        assert!(err.to_string().contains("could not stat"), "{err}");
    }

    #[test]
    fn url_helpers_match_spec() {
        let a = good_artifact();
        assert_eq!(
            manifest_url(&a),
            "https://models.voxtype.io/parakeet/fake/manifest.json"
        );
        assert_eq!(
            file_url(&a, "encoder.onnx"),
            "https://models.voxtype.io/parakeet/fake/encoder.onnx"
        );
    }
}
