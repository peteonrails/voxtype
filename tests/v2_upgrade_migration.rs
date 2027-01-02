//! Synthetic 1.x-to-2.0 upgrade, migration, and UX verification suite.
//!
//! Covers Milestone 5 requirements:
//! - R2: Multi-binary / shim / systemd override detection, companion binary
//!   exclusion, Nix/stow safety, and guided user-only cleanup.
//! - R3: Non-GGUF & deprecated Whisper quantization detection across root
//!   config, `[dictation] local_engine`, `[profiles.*]`, `models_dir`, and
//!   utility ONNX files; deterministic mapping; local mock HTTP download &
//!   SHA-256 verification; atomic rollback; zero auto-deletion; and explicit
//!   `--cleanup --yes` (including orphan cleanup and symlink safety).
//! - R1: Schema round-trips (`output.driver_order`, `cohere.transcript_mode`,
//!   `vocabulary.terms`), exit-code-2 validation, `voxtype advise --json`,
//!   `voxtype info recommend --language <lang> --json`,
//!   `voxtype setup first-run --language <lang> --json`,
//!   `voxtype info variants --json`, and `voxtype setup calibrate --dry-run`.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use voxtype::advisor::{
    self, AdvisorInput, AdvisorState, DetectedEnvironment, VerifiedAcceleration,
};
use voxtype::config::{Config, DictationSource, TranscriptionEngine};
use voxtype::first_run::Hardware;
use voxtype::model_catalog::override_config;
use voxtype::model_upgrade::migrate::{self, MigrateEnv, MigratePaths};
use voxtype::model_upgrade::{
    deterministic_migration_target, migration_target_language, status_for_config_in, UpgradeState,
    OFFER_FORMAT, OFFER_ULTRA,
};
use voxtype::setup::legacy_cleanup::{
    self, ArtifactKind, SystemPaths, COMPANION_BINARIES, PRESERVED_SHARE_DIRS,
};
use voxtype::tui::ConfigEditor;

fn voxtype_bin() -> &'static str {
    env!("CARGO_BIN_EXE_voxtype")
}

struct CliSandbox {
    dir: tempfile::TempDir,
    home: PathBuf,
    config_home: PathBuf,
    data_home: PathBuf,
    state_home: PathBuf,
    runtime_dir: PathBuf,
    config_file: PathBuf,
    models_dir: PathBuf,
}

impl CliSandbox {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let config_home = dir.path().join("config");
        let data_home = dir.path().join("data");
        let state_home = dir.path().join("state");
        let runtime_dir = dir.path().join("runtime");
        let config_file = config_home.join("voxtype/config.toml");
        let models_dir = data_home.join("voxtype/models");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(config_file.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&models_dir).unwrap();
        std::fs::create_dir_all(&state_home).unwrap();
        std::fs::create_dir_all(&runtime_dir).unwrap();
        Self {
            dir,
            home,
            config_home,
            data_home,
            state_home,
            runtime_dir,
            config_file,
            models_dir,
        }
    }

    fn write_config(&self, text: &str) {
        std::fs::write(&self.config_file, text).unwrap();
    }

    fn read_config(&self) -> String {
        std::fs::read_to_string(&self.config_file).unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with_env(args, &[])
    }

    fn run_with_env(&self, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(voxtype_bin());
        cmd.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("VOXTYPE_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.config_home)
            .env("XDG_DATA_HOME", &self.data_home)
            .env("XDG_STATE_HOME", &self.state_home)
            .env("XDG_RUNTIME_DIR", &self.runtime_dir)
            .env(
                "VOXTYPE_TEST_SYSTEM_CONFIG",
                self.dir.path().join("etc/voxtype/config.toml"),
            )
            .arg("--config")
            .arg(&self.config_file)
            .args(args);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().unwrap()
    }

    fn run_ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "voxtype {:?} failed (code {:?}):\nstdout: {}\nstderr: {}",
            args,
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

fn write_valid_ggml_header(path: &Path, ftype: i32) {
    let mut bytes = Vec::with_capacity(64);
    bytes.extend_from_slice(b"lmgg");
    for _ in 0..10 {
        bytes.extend_from_slice(&1i32.to_le_bytes());
    }
    bytes.extend_from_slice(&ftype.to_le_bytes());
    bytes.extend_from_slice(&[0u8; 16]);
    std::fs::write(path, bytes).unwrap();
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

// ===========================================================================
// R2: Multi-Binary / Shim Detection & Guided Cleanup
// ===========================================================================

#[test]
fn r2_sysroot_detects_1x_artifacts_excludes_companions_and_protects_nix_and_root() {
    let root = tempfile::tempdir().unwrap();
    let paths = SystemPaths::under_sysroot(root.path(), Path::new("home/tester"));

    let usr_lib = root.path().join("usr/lib/voxtype");
    let usr_bin = root.path().join("usr/bin");
    let usr_local_bin = root.path().join("usr/local/bin");
    let home = root.path().join("home/tester");
    let local_bin = home.join(".local/bin");
    let user_systemd = home.join(".config/systemd/user");
    let dropin_dir = user_systemd.join("voxtype.service.d");

    std::fs::create_dir_all(usr_lib.join("cuda-13")).unwrap();
    std::fs::create_dir_all(&usr_bin).unwrap();
    std::fs::create_dir_all(&usr_local_bin).unwrap();
    std::fs::create_dir_all(&local_bin).unwrap();
    std::fs::create_dir_all(&dropin_dir).unwrap();

    // 1. Stale 1.x variant/worker/ONNX artifacts under /usr/lib/voxtype
    let stale_lib_files = [
        "voxtype-avx2",
        "voxtype-vulkan",
        "voxtype-gguf-worker",
        "voxtype-onnx-avx2",
        "cuda-13/voxtype-onnx-cuda-13",
        "package-variants",
    ];
    for rel in stale_lib_files {
        std::fs::write(usr_lib.join(rel), b"1.x binary").unwrap();
    }

    // 2. Shell wrapper script at /usr/bin/voxtype + legacy symlink at /usr/local/bin/voxtype
    std::fs::write(
        usr_bin.join("voxtype"),
        "#!/bin/sh\nexec /usr/lib/voxtype/voxtype-vulkan \"$@\"\n",
    )
    .unwrap();
    symlink(usr_lib.join("voxtype-avx2"), usr_local_bin.join("voxtype")).unwrap();

    // 3. Valid 2.0 single binary + valid 2.0 symlink at ~/.local/bin/voxtype (MUST NOT be flagged)
    let valid_2_0 = usr_local_bin.join("voxtype-2.0-bin");
    std::fs::write(&valid_2_0, b"\x7fELF\x02\x01\x01\x00").unwrap();
    symlink(&valid_2_0, local_bin.join("voxtype")).unwrap();

    // 4. Nix /nix/store symlink at ~/.local/bin/voxtype-vulkan (MUST NOT fail with EROFS or mutate target)
    symlink(
        "/nix/store/00000000000000000000000000000000-voxtype-1.3.0/bin/voxtype-vulkan",
        local_bin.join("voxtype-vulkan"),
    )
    .unwrap();

    // 5. Held companion binaries and preserved /usr/share/voxtype dirs (MUST NEVER be flagged)
    for name in COMPANION_BINARIES {
        std::fs::write(usr_lib.join(name), b"companion").unwrap();
        std::fs::write(usr_bin.join(name), b"companion").unwrap();
    }
    for share_sub in PRESERVED_SHARE_DIRS {
        let dir = root.path().join("usr/share/voxtype").join(share_sub);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("marker.txt"), b"keep").unwrap();
    }

    // 6. Stale user systemd unit + drop-in pointing to 1.x binary + VOXTYPE_GGUF_WORKER
    std::fs::write(
        user_systemd.join("voxtype.service"),
        "[Unit]\nDescription=Voxtype\n[Service]\nExecStart=/usr/lib/voxtype/voxtype-vulkan daemon\n",
    )
    .unwrap();
    std::fs::write(
        dropin_dir.join("override.conf"),
        "[Service]\nEnvironment=\"VOXTYPE_GGUF_WORKER=/usr/lib/voxtype/voxtype-gguf-worker\"\n",
    )
    .unwrap();

    let report = legacy_cleanup::inspect(&paths);
    assert!(report.has_active_unit_or_shim());

    // Every expected stale system artifact is detected as root-owned (unowned
    // files/markers are elevated-fixable while root directories stay manual,
    // and non-elevated `cleanup()` NEVER touches any of them).
    for name in [
        "voxtype-avx2",
        "voxtype-vulkan",
        "voxtype-gguf-worker",
        "voxtype-onnx-avx2",
        "cuda-13",
        "package-variants",
    ] {
        let found = report
            .artifacts
            .iter()
            .find(|a| a.path == usr_lib.join(name))
            .unwrap_or_else(|| panic!("missing legacy artifact {name}: {:?}", report.artifacts));
        assert!(!found.writable_by_user, "{found:?}");
        assert_eq!(found.owned_by_package, None, "{found:?}");
        if found.kind == ArtifactKind::LegacyDirectory {
            assert!(!found.safe_auto_fix, "{found:?}");
        } else {
            assert!(found.safe_auto_fix, "{found:?}");
        }
    }
    assert!(report
        .artifacts
        .iter()
        .any(|a| a.path == usr_bin.join("voxtype") && a.kind == ArtifactKind::WrapperShim));
    assert!(report
        .artifacts
        .iter()
        .any(|a| a.path == usr_local_bin.join("voxtype") && a.kind == ArtifactKind::LegacySymlink));

    // Nix symlink is reported with manual Nix remediation, never auto-fixable.
    let nix = report
        .artifacts
        .iter()
        .find(|a| a.path == local_bin.join("voxtype-vulkan"))
        .expect("nix symlink must be reported");
    assert!(!nix.safe_auto_fix);
    assert!(
        nix.remediation_command.contains("Nix") || nix.remediation_command.contains("Home Manager"),
        "{nix:?}"
    );

    // Valid 2.0 symlink at ~/.local/bin/voxtype MUST NOT be flagged.
    assert!(
        !report
            .artifacts
            .iter()
            .any(|a| a.path == local_bin.join("voxtype")),
        "valid 2.0 symlink falsely flagged: {:?}",
        report.artifacts
    );

    // Companion binaries MUST be 100% excluded.
    for companion in COMPANION_BINARIES {
        assert!(
            !report
                .artifacts
                .iter()
                .any(|a| a.path.file_name().and_then(|s| s.to_str()) == Some(*companion)),
            "companion binary {companion} was falsely flagged!"
        );
    }

    // Cleanup fixes ONLY user-writable systemd unit & drop-in; leaves root, Nix, and companions intact.
    let outcome = legacy_cleanup::cleanup(&paths, false);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert!(outcome.systemd_reload_needed);
    assert!(!dropin_dir.join("override.conf").exists());
    let cleaned_unit = std::fs::read_to_string(user_systemd.join("voxtype.service")).unwrap();
    assert!(!cleaned_unit.contains("voxtype-vulkan"));
    assert!(cleaned_unit.contains("ExecStart="));

    // Root-owned paths, Nix symlink, valid 2.0 symlink, and ALL companions survived untouched.
    for rel in stale_lib_files {
        assert!(usr_lib.join(rel).exists(), "root path modified: {rel}");
    }
    assert!(usr_bin.join("voxtype").exists());
    assert!(local_bin.join("voxtype").exists());
    assert!(std::fs::symlink_metadata(local_bin.join("voxtype-vulkan")).is_ok());
    for companion in COMPANION_BINARIES {
        assert!(usr_lib.join(companion).exists());
        assert!(usr_bin.join(companion).exists());
    }
    for share_sub in PRESERVED_SHARE_DIRS {
        assert!(root
            .path()
            .join("usr/share/voxtype")
            .join(share_sub)
            .join("marker.txt")
            .exists());
    }
}

#[test]
#[cfg(target_os = "linux")]
fn r2_cli_doctor_and_setup_migrate_detect_and_clean_user_1x_artifacts() {
    let sb = CliSandbox::new();
    sb.write_config("engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n");
    write_valid_ggml_header(&sb.models_dir.join("ggml-base.en.bin"), 1);

    let local_bin = sb.home.join(".local/bin");
    let local_lib = sb.home.join(".local/lib/voxtype");
    let user_systemd = sb.config_home.join("systemd/user");
    let dropin_dir = user_systemd.join("voxtype.service.d");
    std::fs::create_dir_all(&local_bin).unwrap();
    std::fs::create_dir_all(&local_lib).unwrap();
    std::fs::create_dir_all(&dropin_dir).unwrap();

    // User-owned stale 1.x binaries, valid 2.0 symlink, and held companion binaries
    std::fs::write(local_bin.join("voxtype-avx2"), b"stale").unwrap();
    std::fs::write(local_lib.join("voxtype-gguf-worker"), b"stale").unwrap();
    symlink(voxtype_bin(), local_bin.join("voxtype")).unwrap();
    std::fs::write(local_bin.join("voxtype-osd"), b"companion").unwrap();
    std::fs::write(local_bin.join("voxtype-audio-bridge"), b"companion").unwrap();

    std::fs::write(
        user_systemd.join("voxtype.service"),
        "[Unit]\nDescription=Voxtype\n[Service]\nExecStart=/usr/lib/voxtype/voxtype-vulkan daemon\n",
    )
    .unwrap();
    std::fs::write(
        dropin_dir.join("override.conf"),
        "[Service]\nEnvironment=\"VOXTYPE_GGUF_WORKER=/usr/lib/voxtype/voxtype-gguf-worker\"\n",
    )
    .unwrap();

    // 1. `voxtype doctor --json` reports legacy_artifacts & binary.legacy_artifacts
    let doc_out = sb.run(&["doctor", "--json"]);
    let doc_json: serde_json::Value =
        serde_json::from_slice(&doc_out.stdout).expect("doctor --json output");
    let doc_artifacts = doc_json["legacy_artifacts"].as_array().unwrap();
    let doc_paths: Vec<&str> = doc_artifacts
        .iter()
        .filter_map(|a| a["path"].as_str())
        .collect();
    assert!(
        doc_paths
            .iter()
            .any(|p| p.ends_with(".local/bin/voxtype-avx2")),
        "{doc_paths:?}"
    );
    assert!(
        doc_paths
            .iter()
            .any(|p| p.ends_with(".local/lib/voxtype/voxtype-gguf-worker")),
        "{doc_paths:?}"
    );
    assert!(
        doc_paths.iter().any(|p| p.ends_with("voxtype.service")),
        "{doc_paths:?}"
    );
    assert!(
        doc_paths.iter().any(|p| p.ends_with("override.conf")),
        "{doc_paths:?}"
    );
    assert!(
        !doc_paths.iter().any(|p| p.ends_with(".local/bin/voxtype")),
        "valid 2.0 symlink flagged by doctor: {doc_paths:?}"
    );
    assert!(
        !doc_paths
            .iter()
            .any(|p| p.contains("voxtype-osd") || p.contains("voxtype-audio-bridge")),
        "companion binary flagged by doctor: {doc_paths:?}"
    );
    let legacy_check = doc_json["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "binary.legacy_artifacts")
        .expect("doctor missing binary.legacy_artifacts check");
    assert_eq!(legacy_check["severity"], "error");

    // 2. `voxtype setup migrate --json` includes legacy_artifacts
    let mig_json: serde_json::Value =
        serde_json::from_str(&sb.run_ok(&["setup", "migrate", "--json"])).unwrap();
    assert!(
        !mig_json["legacy_artifacts"].as_array().unwrap().is_empty(),
        "{mig_json}"
    );

    // 3. `voxtype setup migrate --cleanup-binaries --yes --json` removes user-writable
    //    artifacts & repairs systemd unit/drop-in without touching companions or valid symlink.
    let clean_json: serde_json::Value = serde_json::from_str(&sb.run_ok(&[
        "setup",
        "migrate",
        "--cleanup-binaries",
        "--yes",
        "--json",
    ]))
    .unwrap();
    assert!(clean_json["errors"].as_array().unwrap().is_empty());
    assert!(!local_bin.join("voxtype-avx2").exists());
    assert!(!local_lib.join("voxtype-gguf-worker").exists());
    assert!(!dropin_dir.join("override.conf").exists());
    assert!(local_bin.join("voxtype").exists());
    assert!(local_bin.join("voxtype-osd").exists());
    assert!(local_bin.join("voxtype-audio-bridge").exists());
    let repaired_unit = std::fs::read_to_string(user_systemd.join("voxtype.service")).unwrap();
    assert!(!repaired_unit.contains("voxtype-vulkan"));
}

#[test]
fn r2_elevate_flag_requires_cleanup_binaries_and_dedupes_lib64_in_sysroot() {
    let sb = CliSandbox::new();
    sb.write_config("engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n");

    // `--elevate` without `--cleanup-binaries` must be rejected by clap (exit 2).
    let bad = sb.run(&["setup", "migrate", "--elevate"]);
    assert_eq!(bad.status.code(), Some(2));

    // `--help` documents `--elevate`.
    let help = sb.run_ok(&["setup", "migrate", "--help"]);
    assert!(help.contains("--elevate"), "{help}");

    // End-to-end sysroot check: /usr/lib64 -> /usr/lib symlink deduplication +
    // package-owned protection + single batched elevated removal.
    let root = tempfile::tempdir().unwrap();
    let paths = SystemPaths::under_sysroot(root.path(), Path::new("home/tester"));
    let usr_lib = root.path().join("usr/lib/voxtype");
    let usr_bin = root.path().join("usr/bin");
    let local_bin = root.path().join("home/tester/.local/bin");
    std::fs::create_dir_all(&usr_lib).unwrap();
    std::fs::create_dir_all(&usr_bin).unwrap();
    std::fs::create_dir_all(&local_bin).unwrap();
    symlink("lib", root.path().join("usr/lib64")).unwrap();

    std::fs::write(usr_lib.join("voxtype-avx512"), b"pkg").unwrap();
    std::fs::write(usr_lib.join("voxtype-vulkan"), b"unowned").unwrap();
    std::fs::write(usr_lib.join("voxtype-osd"), b"companion").unwrap();
    std::fs::write(local_bin.join("voxtype"), b"\x7fELF").unwrap();
    symlink(usr_lib.join("voxtype-avx512"), usr_bin.join("voxtype")).unwrap();

    struct OnePkgProbe;
    impl legacy_cleanup::PackageOwnerProbe for OnePkgProbe {
        fn owner_of(&self, path: &Path) -> Option<legacy_cleanup::PackageOwner> {
            if path == Path::new("/usr/lib/voxtype/voxtype-avx512") {
                Some(legacy_cleanup::PackageOwner {
                    display: "voxtype-bin-rc 1.4.2.rc3-1".into(),
                    package_name: "voxtype-bin-rc".into(),
                    manager: legacy_cleanup::PackageManager::Pacman,
                })
            } else {
                None
            }
        }
    }

    struct MockRemover(std::cell::RefCell<Vec<Vec<PathBuf>>>);
    impl legacy_cleanup::ElevatedRemover for MockRemover {
        fn remove_paths(
            &self,
            verified_paths: &[PathBuf],
        ) -> legacy_cleanup::ElevatedRemovalResult {
            self.0.borrow_mut().push(verified_paths.to_vec());
            for p in verified_paths {
                let _ = std::fs::remove_file(p);
            }
            legacy_cleanup::ElevatedRemovalResult::Removed
        }
    }

    let report = legacy_cleanup::inspect_with_probe(&paths, &OnePkgProbe);
    // 3 unique artifacts (NOT duplicated by /usr/lib64 -> /usr/lib), companion excluded.
    assert_eq!(report.artifacts.len(), 3, "{:?}", report.artifacts);
    assert_eq!(report.elevated_fixable_count(), 2);

    let remover = MockRemover(std::cell::RefCell::new(Vec::new()));
    let outcome =
        legacy_cleanup::cleanup_with_providers(&paths, false, true, &OnePkgProbe, &remover);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(remover.0.borrow().len(), 1);
    assert!(!usr_lib.join("voxtype-vulkan").exists());
    assert!(!usr_bin.join("voxtype").exists());
    assert!(usr_lib.join("voxtype-avx512").exists());
    assert!(usr_lib.join("voxtype-osd").exists());
    assert_eq!(outcome.skipped_manual.len(), 1);
    assert_eq!(
        outcome.skipped_manual[0].owned_by_package.as_deref(),
        Some("voxtype-bin-rc 1.4.2.rc3-1")
    );
}

// ===========================================================================
// R3: Non-GGUF & Deprecated Quantization Migration
// ===========================================================================

#[test]
fn r3_deterministic_mapping_covers_all_1x_families_and_utilities() {
    let cases = [
        (
            "parakeet",
            "parakeet-tdt-0.6b-v3",
            "parakeet",
            "parakeet-ultra-Q8_0.gguf",
        ),
        (
            "parakeet",
            "parakeet-tdt-0.6b-v3-int8",
            "parakeet",
            "parakeet-ultra-Q8_0.gguf",
        ),
        (
            "parakeet",
            "parakeet-tdt-0.6b-v2",
            "parakeet",
            "parakeet-ultra-Q8_0.gguf",
        ),
        (
            "parakeet",
            "parakeet-tdt-0.6b-v2-int8",
            "parakeet",
            "parakeet-ultra-Q8_0.gguf",
        ),
        (
            "parakeet",
            "parakeet-unified-en-0.6b",
            "parakeet",
            "parakeet-ultra-Q8_0.gguf",
        ),
        (
            "parakeet",
            "parakeet-ctc-0.6b",
            "parakeet",
            "parakeet-ultra-Q8_0.gguf",
        ),
        (
            "cohere",
            "cohere-transcribe-q4f16",
            "cohere",
            "cohere-transcribe-03-2026-Q4_K_M.gguf",
        ),
        (
            "cohere",
            "cohere-transcribe-q4",
            "cohere",
            "cohere-transcribe-03-2026-Q4_K_M.gguf",
        ),
        (
            "cohere",
            "cohere-transcribe-int8",
            "cohere",
            "cohere-transcribe-03-2026-Q4_K_M.gguf",
        ),
        (
            "cohere",
            "cohere-transcribe-fp16",
            "cohere",
            "cohere-transcribe-03-2026-Q8_0.gguf",
        ),
        ("moonshine", "tiny", "gguf", "moonshine-tiny-Q8_0.gguf"),
        ("moonshine", "base", "gguf", "moonshine-base-Q8_0.gguf"),
        (
            "moonshine",
            "base-ja",
            "gguf",
            "moonshine-base-ja-Q8_0.gguf",
        ),
        ("moonshine", "base-zh", "gguf", "qwen3-asr-0.6b-Q4_K_M.gguf"),
        ("moonshine", "tiny-ko", "gguf", "SenseVoiceSmall-Q8_0.gguf"),
        ("moonshine", "tiny-ar", "gguf", "qwen3-asr-0.6b-Q4_K_M.gguf"),
        ("sensevoice", "small", "gguf", "SenseVoiceSmall-Q8_0.gguf"),
        (
            "sensevoice",
            "small-fp32",
            "gguf",
            "SenseVoiceSmall-Q8_0.gguf",
        ),
        (
            "sensevoice",
            "sensevoice-small",
            "gguf",
            "SenseVoiceSmall-Q8_0.gguf",
        ),
        (
            "sensevoice",
            "sensevoice-small-fp32",
            "gguf",
            "SenseVoiceSmall-Q8_0.gguf",
        ),
        ("paraformer", "en", "gguf", "paraformer-en-Q8_0.gguf"),
        (
            "paraformer",
            "paraformer-en",
            "gguf",
            "paraformer-en-Q8_0.gguf",
        ),
        ("paraformer", "zh", "gguf", "paraformer-zh-Q8_0.gguf"),
        (
            "paraformer",
            "paraformer-zh",
            "gguf",
            "paraformer-zh-Q8_0.gguf",
        ),
        ("dolphin", "base", "gguf", "dolphin-base-Q8_0.gguf"),
        ("dolphin", "dolphin-base", "gguf", "dolphin-base-Q8_0.gguf"),
        ("omnilingual", "300m", "gguf", "omnilingual-300m-Q8_0.gguf"),
        (
            "omnilingual",
            "omnilingual-300m",
            "gguf",
            "omnilingual-300m-Q8_0.gguf",
        ),
        (
            "omnilingual",
            "omnilingual-large",
            "gguf",
            "omnilingual-300m-Q8_0.gguf",
        ),
        ("openvino", "base.en-int8", "whisper", "base.en"),
    ];

    for (src_engine, src_model, dst_engine, dst_model) in cases {
        assert_eq!(
            deterministic_migration_target(src_engine, src_model),
            Some((dst_engine, dst_model)),
            "mismatch for {src_engine}/{src_model}"
        );
    }

    // Verify gguf.architecture and language mapping for moonshine..omnilingual
    let cfg = Config::default();
    assert_eq!(
        migration_target_language(
            "moonshine",
            "base-ja",
            "gguf",
            "moonshine-base-ja-Q8_0.gguf",
            &cfg
        )
        .as_deref(),
        Some("ja")
    );
    assert_eq!(
        migration_target_language(
            "moonshine",
            "base-zh",
            "gguf",
            "qwen3-asr-0.6b-Q4_K_M.gguf",
            &cfg
        )
        .as_deref(),
        Some("zh")
    );
    assert_eq!(
        migration_target_language("paraformer", "en", "gguf", "paraformer-en-Q8_0.gguf", &cfg)
            .as_deref(),
        Some("en")
    );
    for (gguf_name, expected_arch) in [
        ("moonshine-base-ja-Q8_0.gguf", "moonshine"),
        ("qwen3-asr-0.6b-Q4_K_M.gguf", "qwen3_asr"),
        ("SenseVoiceSmall-Q8_0.gguf", "sensevoice"),
        ("paraformer-en-Q8_0.gguf", "paraformer"),
        ("dolphin-base-Q8_0.gguf", "dolphin"),
        ("omnilingual-300m-Q8_0.gguf", "omnilingual"),
    ] {
        let overridden = override_config(&cfg, TranscriptionEngine::Gguf, gguf_name);
        assert_eq!(
            overridden.gguf.as_ref().unwrap().architecture,
            expected_arch,
            "{gguf_name}"
        );
    }

    // Verify custom Whisper .bin with unsupported GGML header ftype = 6 (legacy Q4_2) and utility ONNX files
    let dir = tempfile::tempdir().unwrap();
    let custom_whisper = dir.path().join("ggml-custom.bin");
    write_valid_ggml_header(&custom_whisper, 6);
    std::fs::write(dir.path().join("gtcrn_simple.onnx"), b"util").unwrap();
    std::fs::create_dir_all(dir.path().join("xlm-roberta_punctuation_fullstop_truecase")).unwrap();
    std::fs::write(
        dir.path()
            .join("xlm-roberta_punctuation_fullstop_truecase/model.onnx"),
        b"onnx",
    )
    .unwrap();
    std::fs::write(dir.path().join("ecapa.onnx"), b"spk").unwrap();

    let cfg_raw = format!(
        "engine = \"whisper\"\n[whisper]\nmodel = {:?}\n",
        custom_whisper.display().to_string()
    );
    let custom_cfg: Config = toml::from_str(&cfg_raw).unwrap();
    let status = status_for_config_in(&custom_cfg, dir.path(), &UpgradeState::default(), || {
        "hold".into()
    });
    assert_eq!(status.current.format, "ggml-deprecated");
    assert_eq!(status.offers[0].model, "parakeet-ultra-Q8_0.gguf");
    assert_eq!(status.offers[1].engine, "whisper");
    assert_eq!(status.offers[1].model, "base");

    let utility_targets: HashMap<String, String> = status
        .models_dir_artifacts
        .iter()
        .map(|a| (a.name.clone(), a.target_model.clone()))
        .collect();
    assert_eq!(
        utility_targets.get("gtcrn_simple.onnx").map(String::as_str),
        Some("gtcrn_simple.gguf")
    );
    assert_eq!(
        utility_targets
            .get("xlm-roberta_punctuation_fullstop_truecase")
            .map(String::as_str),
        Some("xlm-roberta-punctuation-fullstop-truecase-Q8_0.gguf")
    );
    assert_eq!(
        utility_targets.get("ecapa.onnx").map(String::as_str),
        Some("ecapa-tdnn-f16.gguf")
    );
}

struct MockMirror {
    addr: std::net::SocketAddr,
    stop: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockMirror {
    fn start(fixtures: HashMap<String, Vec<u8>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let handle = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // On macOS/BSD, accepted sockets inherit O_NONBLOCK from the listener.
                        let _ = stream.set_nonblocking(false);
                        let mut buf = [0u8; 2048];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        if let Some(body) = fixtures.get(path) {
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            let _ = stream.write_all(body);
                        } else {
                            let _ = stream.write_all(
                                b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\nfail",
                            );
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            addr,
            stop,
            handle: Some(handle),
        }
    }

    fn url_for(&self, model: &str) -> String {
        format!("http://{}/{}", self.addr, model)
    }
}

impl Drop for MockMirror {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn http_get_bytes(url: &str) -> anyhow::Result<Vec<u8>> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| anyhow::anyhow!("expected http:// url"))?;
    let (host, path) = rest
        .split_once('/')
        .ok_or_else(|| anyhow::anyhow!("missing path"))?;
    let mut stream = std::net::TcpStream::connect(host)?;
    let req = format!("GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| anyhow::anyhow!("malformed HTTP response"))?;
    let head = String::from_utf8_lossy(&raw[..split]);
    if !head.starts_with("HTTP/1.1 200") {
        anyhow::bail!("HTTP error: {}", head.lines().next().unwrap_or("unknown"));
    }
    Ok(raw[split + 4..].to_vec())
}

struct LocalHttpMigrateEnv<'a> {
    mirror: &'a MockMirror,
    expected_sha256: &'a HashMap<String, String>,
    models_dir: PathBuf,
    source_config: Config,
}

impl MigrateEnv for LocalHttpMigrateEnv<'_> {
    fn download(&mut self, model: &str) -> anyhow::Result<()> {
        let bytes = http_get_bytes(&self.mirror.url_for(model))?;
        let expected = self
            .expected_sha256
            .get(model)
            .ok_or_else(|| anyhow::anyhow!("no fixture hash for {model}"))?;
        let observed = sha256_hex(&bytes);
        if &observed != expected {
            anyhow::bail!("sha256 mismatch for {model}: expected {expected}, got {observed}");
        }
        std::fs::write(self.models_dir.join(model), bytes)?;
        Ok(())
    }

    fn verify(&mut self, model: &str) -> anyhow::Result<()> {
        let bytes = std::fs::read(self.models_dir.join(model))?;
        let expected = self
            .expected_sha256
            .get(model)
            .ok_or_else(|| anyhow::anyhow!("no fixture hash for {model}"))?;
        if &sha256_hex(&bytes) != expected {
            anyhow::bail!("sha256 mismatch");
        }
        Ok(())
    }

    fn daemon_running(&mut self) -> bool {
        false
    }

    fn ensure_idle(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn activate(&mut self, config: &Path, engine: &str, model: &str) -> Result<(), String> {
        let mut editor =
            ConfigEditor::load_from_path(config.to_path_buf()).map_err(|e| e.to_string())?;
        if self.source_config.dictation_source() == DictationSource::Cloud {
            editor.set_string("dictation", "local_engine", engine);
        } else {
            editor.set_string("", "engine", engine);
        }
        editor.set_string(engine, "model", model);
        if engine == "gguf" {
            if let Some(meta) = voxtype::setup::model::handy_pending_gguf_models()
                .iter()
                .find(|m| m.name == model)
            {
                editor.set_string("gguf", "architecture", meta.arch);
            }
        }
        editor.save().map_err(|e| e.to_string())
    }

    fn finalize_migration_config(
        &mut self,
        config: &Path,
        previous_engine: &str,
        previous_model: &str,
        target_engine: &str,
        target_model: &str,
    ) -> Result<(), String> {
        let mut editor =
            ConfigEditor::load_from_path(config.to_path_buf()).map_err(|e| e.to_string())?;
        let mut changed = false;
        if target_engine == "parakeet" && editor.remove_key("parakeet", "model_type") {
            changed = true;
        }
        if let Some(lang) = migration_target_language(
            previous_engine,
            previous_model,
            target_engine,
            target_model,
            &self.source_config,
        ) {
            editor.set_string("gguf", "language", &lang);
            changed = true;
        }
        if changed {
            editor.save().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn validate_saved(&mut self, config: &Path) -> Result<(), String> {
        let raw = std::fs::read_to_string(config).map_err(|e| e.to_string())?;
        let _: Config = toml::from_str(&raw).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn restart(&mut self) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn r3_local_http_mirror_migrates_cloud_local_profiles_and_rolls_back_on_error() {
    let dir = tempfile::tempdir().unwrap();
    let models_dir = dir.path().join("models");
    std::fs::create_dir_all(&models_dir).unwrap();
    let paths = MigratePaths {
        config: dir.path().join("config.toml"),
        models_dir: models_dir.clone(),
        state: dir.path().join("state/model_upgrade.json"),
    };

    // Original ONNX artifacts on disk (MUST NEVER be auto-deleted during migration)
    let parakeet_onnx = models_dir.join("parakeet-tdt-0.6b-v3");
    let sensevoice_onnx = models_dir.join("sensevoice-small");
    std::fs::create_dir_all(&parakeet_onnx).unwrap();
    std::fs::create_dir_all(&sensevoice_onnx).unwrap();
    std::fs::write(parakeet_onnx.join("encoder-model.onnx"), b"onnx-parakeet").unwrap();
    std::fs::write(sensevoice_onnx.join("model.int8.onnx"), b"onnx-sensevoice").unwrap();

    let raw = r#"
engine = "whisper"

[dictation]
source = "cloud"
local_engine = "parakeet"
cloud_engine = "soniox"

[parakeet]
model = "parakeet-tdt-0.6b-v3"
model_type = "tdt"

[profiles.work]
engine = "sensevoice"
model = "small"
language = "ja"
vocabulary = { terms = ["Kubernetes", "Voxtype"] }
post_process_command = "cat"
"#;
    std::fs::write(&paths.config, raw).unwrap();
    let cfg: Config = toml::from_str(raw).unwrap();
    let status = status_for_config_in(&cfg, &models_dir, &UpgradeState::default(), || {
        "hold".into()
    });
    assert_eq!(status.current.engine, "parakeet");
    assert_eq!(status.profile_offers.len(), 1);
    assert_eq!(status.profile_offers[0].profile, "work");

    // Synthetic GGUF payloads served by local TcpListener mirror
    let ultra_bytes = b"GGUF\x03\x00\x00\x00synthetic-parakeet-ultra".to_vec();
    let sv_bytes = b"GGUF\x03\x00\x00\x00synthetic-sensevoice".to_vec();
    let mut expected_sha256 = HashMap::new();
    expected_sha256.insert(
        "parakeet-ultra-Q8_0.gguf".to_string(),
        sha256_hex(&ultra_bytes),
    );
    expected_sha256.insert(
        "SenseVoiceSmall-Q8_0.gguf".to_string(),
        sha256_hex(&sv_bytes),
    );

    // 1. Download failure (missing route -> HTTP 500) rolls back cleanly with config byte-identical
    let failing_mirror = MockMirror::start(HashMap::new());
    let mut failing_env = LocalHttpMigrateEnv {
        mirror: &failing_mirror,
        expected_sha256: &expected_sha256,
        models_dir: models_dir.clone(),
        source_config: cfg.clone(),
    };
    let err = migrate::accept(&mut failing_env, &paths, &status, OFFER_ULTRA).unwrap_err();
    assert_eq!(err.code, 1);
    assert_eq!(std::fs::read_to_string(&paths.config).unwrap(), raw);

    // 2. Successful HTTP mirror download + SHA-256 verification migrates local_engine
    //    (preserving dictation.source = "cloud" and dropping parakeet.model_type) AND profile.
    let mut fixtures = HashMap::new();
    fixtures.insert("/parakeet-ultra-Q8_0.gguf".to_string(), ultra_bytes);
    fixtures.insert("/SenseVoiceSmall-Q8_0.gguf".to_string(), sv_bytes);
    let mirror = MockMirror::start(fixtures);

    let mut env = LocalHttpMigrateEnv {
        mirror: &mirror,
        expected_sha256: &expected_sha256,
        models_dir: models_dir.clone(),
        source_config: cfg,
    };
    let root_outcome = migrate::accept(&mut env, &paths, &status, OFFER_ULTRA).unwrap();
    assert_eq!(root_outcome.engine, "parakeet");
    assert_eq!(root_outcome.model, "parakeet-ultra-Q8_0.gguf");
    assert!(root_outcome.downloaded);

    let prof_outcome =
        migrate::accept_for_profile(&mut env, &paths, &status, OFFER_FORMAT, Some("work")).unwrap();
    assert_eq!(prof_outcome.engine, "gguf");
    assert_eq!(prof_outcome.model, "SenseVoiceSmall-Q8_0.gguf");

    let saved: Config = toml::from_str(&std::fs::read_to_string(&paths.config).unwrap()).unwrap();
    assert_eq!(saved.dictation_source(), DictationSource::Cloud);
    assert_eq!(saved.dictation.local_engine.as_deref(), Some("parakeet"));
    assert_eq!(
        saved.parakeet.as_ref().unwrap().model,
        "parakeet-ultra-Q8_0.gguf"
    );
    assert!(saved.parakeet.as_ref().unwrap().model_type.is_none());

    let work = &saved.profiles["work"];
    assert_eq!(work.engine.as_deref(), Some("gguf"));
    assert_eq!(work.model.as_deref(), Some("SenseVoiceSmall-Q8_0.gguf"));
    assert_eq!(work.language.as_deref(), Some("ja"));
    assert_eq!(
        work.vocabulary.terms,
        vec!["Kubernetes".to_string(), "Voxtype".to_string()]
    );
    assert_eq!(work.post_process_command.as_deref(), Some("cat"));

    // Original ONNX files MUST still exist untouched on disk!
    assert!(parakeet_onnx.join("encoder-model.onnx").exists());
    assert!(sensevoice_onnx.join("model.int8.onnx").exists());
}

#[test]
fn r3_cli_migrate_preserves_old_models_rolls_back_and_enforces_safe_explicit_cleanup() {
    let sb = CliSandbox::new();

    // Populate synthetic 1.x models_dir artifacts + external symlink guard
    let parakeet_onnx = sb.models_dir.join("parakeet-tdt-0.6b-v3");
    let sensevoice_onnx = sb.models_dir.join("sensevoice-small");
    std::fs::create_dir_all(&parakeet_onnx).unwrap();
    std::fs::create_dir_all(&sensevoice_onnx).unwrap();
    std::fs::write(parakeet_onnx.join("encoder-model.onnx"), b"parakeet-onnx").unwrap();
    std::fs::write(sensevoice_onnx.join("model.int8.onnx"), b"sensevoice-onnx").unwrap();

    let deprecated_bin = sb.models_dir.join("ggml-base.en-q5_0.bin");
    write_valid_ggml_header(&deprecated_bin, 6);
    std::fs::write(sb.models_dir.join("gtcrn_simple.onnx"), b"gtcrn").unwrap();
    let punct_dir = sb
        .models_dir
        .join("xlm-roberta_punctuation_fullstop_truecase");
    std::fs::create_dir_all(&punct_dir).unwrap();
    std::fs::write(punct_dir.join("model.onnx"), b"xlmr").unwrap();
    std::fs::write(sb.models_dir.join("ecapa.onnx"), b"ecapa").unwrap();

    // Symlink pointing outside models_dir (MUST NEVER be followed or deleted)
    let precious_dir = sb.dir.path().join("precious");
    std::fs::create_dir_all(&precious_dir).unwrap();
    std::fs::write(precious_dir.join("keep.txt"), b"must survive").unwrap();
    symlink(&precious_dir, sb.models_dir.join("omnilingual-300m")).unwrap();

    // Pre-stage valid 2.0 Whisper base.en checkpoint (valid lmgg ftype=1)
    let valid_whisper = sb.models_dir.join("ggml-base.en.bin");
    write_valid_ggml_header(&valid_whisper, 1);

    let initial_cfg = r#"# keep comment
engine = "whisper"

[whisper]
model = "base.en-q5_0"

[dictation]
source = "cloud"
local_engine = "whisper"
cloud_engine = "soniox"

[profiles.work]
engine = "sensevoice"
model = "small"
language = "ja"
vocabulary = { terms = ["Voxtype"] }
"#;
    sb.write_config(initial_cfg);

    // 1. `voxtype doctor --json` detects legacy local model, profile, and disk artifacts
    let doc_out = sb.run(&["doctor", "--json"]);
    let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    let check_ids: Vec<&str> = doc["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .collect();
    assert!(
        check_ids.contains(&"transcription.legacy_model"),
        "{check_ids:?}"
    );
    assert!(
        check_ids.contains(&"transcription.legacy_profile"),
        "{check_ids:?}"
    );
    assert!(
        check_ids.contains(&"transcription.legacy_disk_models"),
        "{check_ids:?}"
    );

    // 2. `voxtype setup migrate --json` reports ggml-deprecated, profile_offers, and disk artifacts
    let mig: serde_json::Value =
        serde_json::from_str(&sb.run_ok(&["setup", "migrate", "--json"])).unwrap();
    assert_eq!(mig["current"]["format"], "ggml-deprecated");
    assert_eq!(mig["profile_offers"][0]["profile"], "work");
    assert!(!mig["models_dir_artifacts"].as_array().unwrap().is_empty());

    // 3. Failed profile download (target SenseVoiceSmall-Q8_0.gguf not staged, offline curl shim)
    //    leaves config identical
    let offline_bin = sb.dir.path().join("offline-bin");
    std::fs::create_dir_all(&offline_bin).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        let fake_curl = offline_bin.join("curl");
        std::fs::write(&fake_curl, "#!/bin/sh\nexit 22\n").unwrap();
        std::fs::set_permissions(&fake_curl, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let offline_path = format!(
        "{}:{}",
        offline_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let fail_prof = sb.run_with_env(
        &[
            "setup",
            "migrate",
            "--profile",
            "work",
            "--accept",
            "format-gguf",
            "--yes",
        ],
        &[("PATH", &offline_path)],
    );
    assert!(!fail_prof.status.success());
    assert_eq!(sb.read_config(), initial_cfg);

    // 4. One-step CLI accept for Whisper deprecated quant using staged ggml-base.en.bin:
    //    preserves dictation.source = "cloud" and leaves ALL old models on disk!
    sb.run_ok(&["setup", "migrate", "--accept", "format-gguf", "--yes"]);
    let after_accept: Config = toml::from_str(&sb.read_config()).unwrap();
    assert_eq!(after_accept.dictation_source(), DictationSource::Cloud);
    assert_eq!(after_accept.whisper.model, "base.en");
    assert!(parakeet_onnx.join("encoder-model.onnx").exists());
    assert!(sensevoice_onnx.join("model.int8.onnx").exists());
    assert!(deprecated_bin.exists());
    assert!(sb.models_dir.join("gtcrn_simple.onnx").exists());
    assert!(punct_dir.join("model.onnx").exists());
    assert!(sb.models_dir.join("ecapa.onnx").exists());

    // 5. `--cleanup --yes` refuses before `first_success` is recorded
    let early_cleanup = sb.run(&["setup", "migrate", "--cleanup", "--yes"]);
    assert!(!early_cleanup.status.success());
    assert!(deprecated_bin.exists());

    // 6. Orphan `models_dir` cleanup (no accepted record, valid 2.0 Whisper configured):
    //    removes legacy ONNX dirs, deprecated .bin, and utility .onnx files, while
    //    keeping valid 2.0 ggml-base.en.bin and NEVER following/deleting symlink outside models_dir.
    std::fs::remove_file(sb.state_home.join("voxtype/model_upgrade.json")).unwrap();
    sb.write_config("engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n");

    let orphan_status: serde_json::Value =
        serde_json::from_str(&sb.run_ok(&["setup", "migrate", "--json"])).unwrap();
    assert!(orphan_status["cleanup"].is_object(), "{orphan_status}");

    sb.run_ok(&["setup", "migrate", "--cleanup", "--yes"]);
    assert!(valid_whisper.exists(), "2.0 model must remain");
    assert!(!parakeet_onnx.exists(), "orphan ONNX dir must be cleaned");
    assert!(!sensevoice_onnx.exists(), "orphan ONNX dir must be cleaned");
    assert!(!deprecated_bin.exists(), "deprecated .bin must be cleaned");
    assert!(!sb.models_dir.join("gtcrn_simple.onnx").exists());
    assert!(!punct_dir.exists());
    assert!(!sb.models_dir.join("ecapa.onnx").exists());
    assert!(
        precious_dir.join("keep.txt").exists(),
        "external symlink target must NEVER be deleted"
    );
}

// ===========================================================================
// R1: Schema, Advisor, Recommendations, Variants & Calibration Integration
// ===========================================================================

#[test]
fn r1_cli_schema_round_trips_and_invalid_driver_exit_code_2() {
    let sb = CliSandbox::new();
    let cohere_model = sb.models_dir.join("cohere-transcribe-03-2026-Q4_K_M.gguf");
    {
        let mut f = std::fs::File::create(&cohere_model).unwrap();
        f.set_len(1_558_162_944).unwrap();
        f.write_all(b"GGUF").unwrap();
    }
    let initial = "# R1 schema round-trip\nengine = \"cohere\"\n";
    sb.write_config(initial);

    // 1. output.driver_order valid round-trip including kwin-type
    sb.run_ok(&[
        "config",
        "set",
        "output.driver_order",
        "kwin-type, wtype, clipboard",
    ]);
    assert_eq!(
        sb.run_ok(&["config", "get", "output.driver_order"]).trim(),
        "[\"kwin-type\",\"wtype\",\"clipboard\"]"
    );

    // Invalid driver must exit with code 2 and leave config.toml unchanged
    let before_invalid = sb.read_config();
    let bad = sb.run(&[
        "config",
        "set",
        "output.driver_order",
        "wtype, not-a-driver",
    ]);
    assert_eq!(bad.status.code(), Some(2), "{:?}", bad);
    assert_eq!(sb.read_config(), before_invalid);

    // 2. cohere.transcript_mode round-trip
    sb.run_ok(&["config", "set", "cohere.transcript_mode", "clean"]);
    assert_eq!(
        sb.run_ok(&["config", "get", "cohere.transcript_mode"])
            .trim(),
        "clean"
    );

    // 3. [vocabulary].terms round-trip
    sb.run_ok(&[
        "config",
        "set",
        "vocabulary.terms",
        "Voxtype, PipeWire, Hyprland",
    ]);
    assert_eq!(
        sb.run_ok(&["config", "get", "vocabulary.terms"]).trim(),
        "[\"Voxtype\",\"PipeWire\",\"Hyprland\"]"
    );

    // Verify all three appear in `voxtype config schema --json`
    let schema: serde_json::Value =
        serde_json::from_str(&sb.run_ok(&["config", "schema", "--json"])).unwrap();
    let keys = schema["keys"].as_array().unwrap();
    let driver_key = keys
        .iter()
        .find(|k| k["key"] == "output.driver_order")
        .unwrap();
    assert_eq!(
        driver_key["value"],
        serde_json::json!(["kwin-type", "wtype", "clipboard"])
    );
    let mode_key = keys
        .iter()
        .find(|k| k["key"] == "cohere.transcript_mode")
        .unwrap();
    assert_eq!(mode_key["value"], "clean");
    let vocab_key = keys
        .iter()
        .find(|k| k["key"] == "vocabulary.terms")
        .unwrap();
    assert_eq!(
        vocab_key["value"],
        serde_json::json!(["Voxtype", "PipeWire", "Hyprland"])
    );
}

#[test]
fn r1_advisor_recommendations_variants_and_calibrate_dry_run() {
    let sb = CliSandbox::new();
    sb.write_config("engine = \"parakeet\"\n[parakeet]\nmodel = \"parakeet-tdt-0.6b-v3\"\n");

    // 1. `voxtype advise --json`
    let advise: serde_json::Value =
        serde_json::from_str(&sb.run_ok(&["advise", "--json"])).unwrap();
    assert_eq!(advise["schema"], 1);
    assert!(advise["configured"].is_object());
    assert!(advise["detected"].is_object());
    assert!(advise["verified_acceleration"].is_object());
    let suggestion_ids: Vec<&str> = advise["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["id"].as_str())
        .collect();
    assert!(
        suggestion_ids.contains(&"model.onnx-to-gguf"),
        "{suggestion_ids:?}"
    );

    // Also verify advisor::analyze covers binary.legacy-1x-artifacts and output.kde-wayland-driver
    let legacy_sys = legacy_cleanup::LegacyArtifact {
        kind: ArtifactKind::WrapperShim,
        path: PathBuf::from("/usr/bin/voxtype"),
        detail: "Stale 1.x wrapper script at /usr/bin/voxtype".into(),
        writable_by_user: false,
        safe_auto_fix: false,
        remediation_command: "sudo rm -f /usr/bin/voxtype".into(),
        owned_by_package: None,
    };
    let report = advisor::analyze(
        &AdvisorInput {
            config: Config::default(),
            config_path: None,
            effective_settings: Vec::new(),
            hardware: Hardware {
                avx2: true,
                avx512: false,
                parakeet_gguf: true,
                whisper_gpu: true,
            },
            detected: DetectedEnvironment {
                display_server: "wayland".into(),
                desktop: Some("KDE".into()),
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
                available_memory_mb: Some(8_192),
                available_drivers: vec!["kwin-type".into(), "clipboard".into()],
                installed_drivers: vec!["kwin-type".into(), "clipboard".into()],
                probe_failures: Vec::new(),
            },
            verified_acceleration: VerifiedAcceleration::unknown_not_running(),
            configured_model_installed: true,
            recommended_model_installed: true,
            legacy_artifacts: vec![legacy_sys],
            deprecated_whisper_quant: false,
            state: AdvisorState::default(),
            now_epoch_secs: 1_700_000_000,
        },
        false,
    );
    assert!(report
        .find_suggestion("binary.legacy-1x-artifacts")
        .is_some());
    assert!(report
        .find_suggestion("output.kde-wayland-driver")
        .is_some());

    // 2. `voxtype info recommend --language <lang> --json`
    for lang in ["en", "fr", "ja", "ru"] {
        let rec: serde_json::Value =
            serde_json::from_str(&sb.run_ok(&["info", "recommend", "--language", lang, "--json"]))
                .unwrap();
        assert_eq!(rec["recommendation"]["requested_language"], lang);
        assert!(!rec["recommendation"]["primary"]["model"]
            .as_str()
            .unwrap()
            .is_empty());
        assert!(!rec["languages"].as_array().unwrap().is_empty());
    }

    // 3. `voxtype setup first-run --language fr --json`
    let fr: serde_json::Value =
        serde_json::from_str(&sb.run_ok(&["setup", "first-run", "--language", "fr", "--json"]))
            .unwrap();
    assert!(fr["recommended"]["model"].is_string());
    assert!(fr["needs_choice"].is_boolean());
    assert!(fr["local_model_ready"].is_boolean());
    assert!(fr["cloud_configured"].is_boolean());

    // 4. `voxtype info variants --json` backwards-compatible output
    let variants: serde_json::Value =
        serde_json::from_str(&sb.run_ok(&["info", "variants", "--json"])).unwrap();
    assert!(variants["install_kind"].is_string());
    assert!(variants["compiled_features"].is_array());
    assert!(variants["variants"].is_array());
    assert!(variants["recommendation"].is_object());

    // 5. `voxtype setup calibrate --dry-run --json` exits cleanly without mutating config
    let before_cal = sb.read_config();
    let cal: serde_json::Value =
        serde_json::from_str(&sb.run_ok(&["setup", "calibrate", "--dry-run", "--json"])).unwrap();
    assert_eq!(cal["dry_run"], true);
    assert_eq!(cal["applied"], false);
    assert_eq!(sb.read_config(), before_cal);
}

fn install_mock_curl_shim(bin_dir: &Path, addr: std::net::SocketAddr) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin_dir).unwrap();
    let curl_path = bin_dir.join("curl");
    let py_path = bin_dir.join("mock_curl.py");
    let script = format!(
        r#"import sys, urllib.request, urllib.error

args = sys.argv[1:]
out_path = None
head_only = False
url = None
i = 0
while i < len(args):
    a = args[i]
    if a in ("-o", "--output"):
        out_path = args[i + 1]
        i += 2
        continue
    if a in ("--retry", "--max-time", "--speed-limit", "--speed-time", "--max-filesize", "-C"):
        i += 2
        continue
    if a == "-I" or a == "--head" or a == "-sIL":
        head_only = True
    if a.startswith("http://") or a.startswith("https://"):
        url = a
    i += 1

if not url:
    sys.exit(2)

local_url = url.replace("https://models.voxtype.io", "http://{addr}")
req = urllib.request.Request(local_url, method="HEAD" if head_only else "GET")
try:
    with urllib.request.urlopen(req, timeout=10) as resp:
        if head_only:
            cl = resp.headers.get("Content-Length")
            if cl:
                sys.stdout.write(f"HTTP/1.1 200 OK\r\nContent-Length: {{cl}}\r\n\r\n")
        else:
            data = resp.read()
            if out_path:
                with open(out_path, "wb") as f:
                    f.write(data)
            else:
                sys.stdout.buffer.write(data)
except urllib.error.HTTPError:
    sys.exit(22)
"#,
    );
    std::fs::write(&py_path, script).unwrap();
    // Use #!/bin/sh rather than #!/usr/bin/env python3 so the shim executes
    // inside Nix's FHS-less build sandbox (where /usr/bin/env is absent and
    // execvp would otherwise fall through to the real curl on PATH). Prefer
    // /usr/bin/python3 when present to bypass version-manager shims (mise/pyenv)
    // that fail under sandboxed HOME/XDG_CONFIG_HOME.
    let python_cmd = if Path::new("/usr/bin/python3").is_file() {
        "/usr/bin/python3"
    } else {
        "python3"
    };
    let wrapper = format!(
        "#!/bin/sh\nexec {python_cmd} \"{}\" \"$@\"\n",
        py_path.display()
    );
    std::fs::write(&curl_path, wrapper).unwrap();
    std::fs::set_permissions(&curl_path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn r2_cli_bare_exec_start_dropin_and_symlinked_local_lib_safety() {
    let sb = CliSandbox::new();
    sb.write_config("engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n");
    write_valid_ggml_header(&sb.models_dir.join("ggml-base.en.bin"), 1);

    let dropin_dir = sb.config_home.join("systemd/user/voxtype.service.d");
    std::fs::create_dir_all(&dropin_dir).unwrap();
    let keep_env_dropin = dropin_dir.join("override.conf");
    std::fs::write(
        &keep_env_dropin,
        "[Service]\nExecStart=\nExecStart=/usr/lib/voxtype/voxtype-vulkan daemon\nEnvironment=\"VOXTYPE_VULKAN_DEVICE=amd\"\n",
    )
    .unwrap();
    let reset_only_dropin = dropin_dir.join("reset-only.conf");
    std::fs::write(
        &reset_only_dropin,
        "[Service]\nExecStart=\nExecStart=/usr/lib/voxtype/voxtype-vulkan daemon\n",
    )
    .unwrap();

    // Symlinked ~/.local/lib/voxtype -> precious_lib containing voxtype-avx2:
    // cleanup MUST NOT traverse into precious_lib or delete precious_lib/voxtype-avx2.
    let precious_lib = sb.dir.path().join("precious_lib");
    std::fs::create_dir_all(&precious_lib).unwrap();
    std::fs::write(precious_lib.join("voxtype-avx2"), b"precious").unwrap();
    let local_lib_parent = sb.home.join(".local/lib");
    std::fs::create_dir_all(&local_lib_parent).unwrap();
    symlink(&precious_lib, local_lib_parent.join("voxtype")).unwrap();

    let clean_json: serde_json::Value = serde_json::from_str(&sb.run_ok(&[
        "setup",
        "migrate",
        "--cleanup-binaries",
        "--yes",
        "--json",
    ]))
    .unwrap();
    assert!(clean_json["errors"].as_array().unwrap().is_empty());

    let updated = std::fs::read_to_string(&keep_env_dropin).unwrap();
    assert!(
        updated.contains("VOXTYPE_VULKAN_DEVICE=amd"),
        "valid Environment line lost: {updated}"
    );
    assert!(
        !updated.contains("ExecStart="),
        "bare ExecStart= reset survived: {updated}"
    );
    assert!(
        !reset_only_dropin.exists(),
        "reset-only drop-in should be removed when no other keys remain"
    );
    assert!(
        precious_lib.join("voxtype-avx2").exists(),
        "symlinked ~/.local/lib/voxtype target must NEVER be traversed or deleted"
    );
}

#[test]
fn r3_cli_profile_accept_via_mirror_and_deprecated_whisper_ftype_backup_cleanup() {
    // Prepare synthetic valid 2.0 Whisper F16 checkpoint (ftype = 1) served via local HTTP mirror
    let mut fresh_whisper = Vec::with_capacity(64);
    fresh_whisper.extend_from_slice(b"lmgg");
    for _ in 0..10 {
        fresh_whisper.extend_from_slice(&1i32.to_le_bytes());
    }
    fresh_whisper.extend_from_slice(&1i32.to_le_bytes()); // ftype = 1 (F16)
    fresh_whisper.extend_from_slice(&[0u8; 16]);
    let manifest_json = serde_json::json!({
        "version": 1,
        "model": "base.en",
        "engine": "whisper",
        "files": [{
            "path": "ggml-base.en.bin",
            "size": fresh_whisper.len(),
            "sha256": sha256_hex(&fresh_whisper),
        }]
    });
    let mut fixtures = HashMap::new();
    fixtures.insert(
        "/whisper/base.en/manifest.json".to_string(),
        manifest_json.to_string().into_bytes(),
    );
    fixtures.insert(
        "/whisper/base.en/ggml-base.en.bin".to_string(),
        fresh_whisper.clone(),
    );
    let mirror = MockMirror::start(fixtures);

    // Part A: Deprecated Whisper ftype = 8 (Q5_0) inside standard ggml-base.en.bin
    let sb = CliSandbox::new();
    let shim_bin = sb.dir.path().join("shim-bin");
    install_mock_curl_shim(&shim_bin, mirror.addr);
    let path_env = format!(
        "{}:{}",
        shim_bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let standard_bin = sb.models_dir.join("ggml-base.en.bin");
    write_valid_ggml_header(&standard_bin, 6); // ftype = 6 (unsupported legacy Q4_2)
    let original_deprecated_bytes = std::fs::read(&standard_bin).unwrap();
    sb.write_config("engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n");

    let mig_json: serde_json::Value =
        serde_json::from_str(&sb.run_ok(&["setup", "migrate", "--json"])).unwrap();
    assert_eq!(mig_json["current"]["format"], "ggml-deprecated");
    let format_offer = mig_json["offers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == "format-gguf")
        .expect("missing format-gguf offer");
    assert!(
        format_offer["download_bytes"].as_u64().unwrap() > 0,
        "deprecated ftype in ggml-base.en.bin must report non-zero download_bytes: {format_offer}"
    );

    // Accept downloads verified replacement from mock mirror and preserves old file as .1x-deprecated
    let accept_out = sb.run_with_env(
        &["setup", "migrate", "--accept", "format-gguf", "--yes"],
        &[("PATH", &path_env)],
    );
    assert!(
        accept_out.status.success(),
        "accept failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&accept_out.stdout),
        String::from_utf8_lossy(&accept_out.stderr)
    );
    assert_eq!(std::fs::read(&standard_bin).unwrap(), fresh_whisper);
    let backup = sb.models_dir.join("ggml-base.en.bin.1x-deprecated");
    assert!(
        backup.exists(),
        "old deprecated ggml-base.en.bin must be preserved as .1x-deprecated"
    );
    assert_eq!(std::fs::read(&backup).unwrap(), original_deprecated_bytes);

    // Cleanup is blocked before first_success
    let early = sb.run(&["setup", "migrate", "--cleanup", "--yes"]);
    assert!(!early.status.success());
    assert!(backup.exists());

    // After first_success, --cleanup --yes removes only .1x-deprecated and keeps fresh ggml-base.en.bin
    let state_file = sb.state_home.join("voxtype/model_upgrade.json");
    assert!(voxtype::model_upgrade::record_first_success(&state_file, "base.en").unwrap());
    sb.run_ok(&["setup", "migrate", "--cleanup", "--yes"]);
    assert!(!backup.exists(), ".1x-deprecated should be cleaned up");
    assert!(
        standard_bin.exists(),
        "verified 2.0 ggml-base.en.bin must survive"
    );

    // Part B: CLI `--profile work --accept format-gguf --yes` end-to-end against local HTTP mirror,
    // plus moonshine profile offer + LocalHttpMigrateEnv migration to gguf / moonshine-base-Q8_0.gguf.
    let sb_prof = CliSandbox::new();
    let shim_prof = sb_prof.dir.path().join("shim-bin");
    install_mock_curl_shim(&shim_prof, mirror.addr);
    let prof_path_env = format!(
        "{}:{}",
        shim_prof.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    write_valid_ggml_header(&sb_prof.models_dir.join("ggml-base.en.bin"), 1);
    sb_prof.write_config(
        r#"engine = "whisper"

[whisper]
model = "base.en"

[profiles.work]
engine = "openvino"
model = "base.en-int8"
vocabulary = { terms = ["Voxtype"] }
"#,
    );
    let prof_out = sb_prof.run_with_env(
        &[
            "setup",
            "migrate",
            "--profile",
            "work",
            "--accept",
            "format-gguf",
            "--yes",
        ],
        &[("PATH", &prof_path_env)],
    );
    assert!(
        prof_out.status.success(),
        "CLI --profile work --accept failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&prof_out.stdout),
        String::from_utf8_lossy(&prof_out.stderr)
    );
    let prof_saved: Config = toml::from_str(&sb_prof.read_config()).unwrap();
    assert_eq!(
        prof_saved.profiles["work"].engine.as_deref(),
        Some("whisper")
    );
    assert_eq!(
        prof_saved.profiles["work"].model.as_deref(),
        Some("base.en")
    );
    assert_eq!(
        prof_saved.profiles["work"].vocabulary.terms,
        vec!["Voxtype".to_string()]
    );

    // Moonshine `base` profile migration check (CLI --json + LocalHttpMigrateEnv accept_for_profile)
    let sb_moon = CliSandbox::new();
    sb_moon.write_config(
        r#"engine = "whisper"

[whisper]
model = "base.en"

[profiles.work]
engine = "moonshine"
model = "base"
"#,
    );
    let moon_mig: serde_json::Value =
        serde_json::from_str(&sb_moon.run_ok(&["setup", "migrate", "--json"])).unwrap();
    assert_eq!(moon_mig["profile_offers"][0]["profile"], "work");
    assert_eq!(moon_mig["profile_offers"][0]["offers"][0]["engine"], "gguf");
    assert_eq!(
        moon_mig["profile_offers"][0]["offers"][0]["model"],
        "moonshine-base-Q8_0.gguf"
    );

    let moon_bytes = b"GGUF\x03\x00\x00\x00synthetic-moonshine-base".to_vec();
    let mut moon_hashes = HashMap::new();
    moon_hashes.insert(
        "moonshine-base-Q8_0.gguf".to_string(),
        sha256_hex(&moon_bytes),
    );
    let mut moon_fixtures = HashMap::new();
    moon_fixtures.insert("/moonshine-base-Q8_0.gguf".to_string(), moon_bytes);
    let moon_mirror = MockMirror::start(moon_fixtures);
    let moon_cfg: Config = toml::from_str(&sb_moon.read_config()).unwrap();
    let moon_status = status_for_config_in(
        &moon_cfg,
        &sb_moon.models_dir,
        &UpgradeState::default(),
        || "hold".into(),
    );
    let mut moon_env = LocalHttpMigrateEnv {
        mirror: &moon_mirror,
        expected_sha256: &moon_hashes,
        models_dir: sb_moon.models_dir.clone(),
        source_config: moon_cfg,
    };
    let moon_paths = MigratePaths {
        config: sb_moon.config_file.clone(),
        models_dir: sb_moon.models_dir.clone(),
        state: sb_moon.state_home.join("voxtype/model_upgrade.json"),
    };
    let moon_outcome = migrate::accept_for_profile(
        &mut moon_env,
        &moon_paths,
        &moon_status,
        OFFER_FORMAT,
        Some("work"),
    )
    .unwrap();
    assert_eq!(moon_outcome.engine, "gguf");
    assert_eq!(moon_outcome.model, "moonshine-base-Q8_0.gguf");
    let moon_saved: Config = toml::from_str(&sb_moon.read_config()).unwrap();
    assert_eq!(moon_saved.profiles["work"].engine.as_deref(), Some("gguf"));
    assert_eq!(
        moon_saved.profiles["work"].model.as_deref(),
        Some("moonshine-base-Q8_0.gguf")
    );
}

#[test]
fn r3_cli_doctor_flags_truncated_lmgg_header_as_not_ok() {
    for len in [6usize, 47usize] {
        let sb = CliSandbox::new();
        sb.write_config("engine = \"whisper\"\n[whisper]\nmodel = \"base.en\"\n");
        let mut trunc = b"lmgg\x01\x00".to_vec();
        trunc.resize(len, 0);
        std::fs::write(sb.models_dir.join("ggml-base.en.bin"), &trunc).unwrap();

        let doc_out = sb.run(&["doctor", "--json"]);
        let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
        let model_check = doc["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "transcription.model")
            .expect("missing transcription.model check");
        assert_ne!(
            model_check["severity"], "ok",
            "truncated {len}-byte lmgg header must not be reported ok: {model_check}"
        );
    }
}
