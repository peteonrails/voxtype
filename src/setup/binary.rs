//! Engine-agnostic voxtype binary inventory and switching.
//!
//! Voxtype ships seven prebuilt variants in `/usr/lib/voxtype/` (Whisper:
//! avx2/avx512/vulkan; ONNX: avx2/avx512/cuda/migraphx). `/usr/bin/voxtype` is a
//! symlink into that directory, and switching engines means updating that
//! symlink.
//!
//! Source builds typically live at `/usr/local/bin/voxtype` or `~/.cargo/bin/`
//! and are a single binary with whatever features were enabled at compile
//! time. They are reported as `InstallKind::Source` and switching is not
//! applicable.

use serde::Serialize;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const LIB_DIR: &str = "/usr/lib/voxtype";
pub const SYSTEM_BIN: &str = "/usr/bin/voxtype";

/// Install `/usr/bin/voxtype` so it dispatches to `binary_path`. CPU-only
/// variants get a plain symlink; GPU/ONNX variants whose binary lives in
/// a /usr/lib/voxtype/<variant>/ subdirectory next to companion ONNX
/// Runtime provider .so files get a thin shell wrapper that `exec`s the
/// canonical real binary path.
///
/// Why the wrapper: ORT's CUDA/MIGraphX EPs resolve their provider .so
/// files from `argv[0]`'s dirname (not /proc/self/exe). A plain symlink
/// at /usr/bin/voxtype leaves argv[0] = "/usr/bin/voxtype", so ORT
/// searches /usr/bin/ for libonnxruntime_providers_*.so, doesn't find
/// them, and silently falls back to CPU. `exec`ing the real binary path
/// replaces argv[0] with that path, so ORT searches the right subdir.
///
/// `binary_path` may be the top-level convenience symlink (e.g.
/// /usr/lib/voxtype/voxtype-onnx-migraphx) or the canonical real path;
/// this function canonicalizes before deciding wrapper vs symlink.
/// Variant basenames that need a wrapper script. The ORT EPs they ship
/// with (`libonnxruntime_providers_{cuda,migraphx}.so`) resolve their
/// loader path from argv[0], so /usr/bin/voxtype has to be a script
/// that execs the real binary by absolute path. Plain symlinks fail
/// the load and silently fall back to CPU. See issue #443.
const VARIANTS_NEEDING_WRAPPER: &[&str] = &[
    "voxtype-onnx-cuda-12",
    "voxtype-onnx-cuda-13",
    "voxtype-onnx-migraphx",
];

/// Return the subdirectory under /usr/lib/voxtype/ where a wrapper-needing
/// variant's real binary lives. Used to reconstruct the canonical exec
/// path when fs::canonicalize fails (broken symlink, transient FS error,
/// etc.) so the wrapper can still be written with the correct target.
fn variant_subdir(basename: &str) -> Option<&'static str> {
    match basename {
        "voxtype-onnx-cuda-12" => Some("cuda-12"),
        "voxtype-onnx-cuda-13" => Some("cuda-13"),
        "voxtype-onnx-migraphx" => Some("migraphx"),
        _ => None,
    }
}

/// `retry_hint` is the subcommand fragment to suggest in error messages when
/// the write fails (typically because the user forgot `sudo`). Callers pass
/// the command they were invoked under so the user can retry exactly what
/// they ran — e.g. `setup gpu --enable` for a Vulkan switch, or `setup onnx
/// --enable` for a Parakeet switch. The function emits the full retry as
/// `Try: sudo voxtype <retry_hint>`.
/// Highest `GLIBC_x.y` version named in a dynamic-linker failure, if any.
///
/// The loader prints one line per unmet symbol version, so the largest is the
/// one the user actually needs.
fn required_glibc_from_stderr(stderr: &str) -> Option<String> {
    let mut best: Option<(u32, u32, String)> = None;
    for token in stderr.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')) {
        let Some(rest) = token.strip_prefix("GLIBC_") else {
            continue;
        };
        let mut parts = rest.split('.');
        let (Some(major), Some(minor)) = (parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(major), Ok(minor)) = (major.parse::<u32>(), minor.parse::<u32>()) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(bm, bn, _)| (major, minor) > (*bm, *bn))
        {
            best = Some((major, minor, rest.to_string()));
        }
    }
    best.map(|(_, _, v)| v)
}

/// Verify a variant can actually execute here before pointing the active
/// binary at it.
///
/// A packaged variant can be present and still unrunnable: the ONNX variants
/// are built against glibc 2.39 while the Whisper ones need 2.34, so on
/// Debian 12 (2.36) switching to an ONNX variant used to report success and
/// leave the CLI bricked with a raw linker error. That includes
/// `setup variant --to` itself, so the user could not switch back with the
/// tool that broke it. See #633.
fn verify_binary_runs(binary_path: &Path) -> anyhow::Result<()> {
    let output = match std::process::Command::new(binary_path)
        .arg("--version")
        .output()
    {
        Ok(o) => o,
        Err(e) => anyhow::bail!(
            "Cannot run {}: {}\n\
             Leaving the current binary active.",
            binary_path.display(),
            e
        ),
    };

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    if let Some(needed) = required_glibc_from_stderr(&stderr) {
        anyhow::bail!(
            "{} needs glibc {} but this system is older, so it cannot run here.\n\
             Leaving the current binary active.\n\
             \n\
             The ONNX variants are built on a newer base image than the Whisper\n\
             ones. Use a Whisper variant, or upgrade the distribution.",
            binary_path.display(),
            needed
        );
    }

    let detail = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("no error output");
    anyhow::bail!(
        "{} exited {} when asked for its version, so it cannot run here.\n\
         Leaving the current binary active.\n\
         \n\
         {}",
        binary_path.display(),
        output.status.code().unwrap_or(-1),
        detail
    );
}

pub fn install_active_binary(
    active_bin: &str,
    binary_path: &Path,
    retry_hint: &str,
) -> anyhow::Result<()> {
    // Refuse to activate a binary that cannot run here. Checked before any
    // write so a failure leaves the previous target in place (#633).
    verify_binary_runs(binary_path)?;

    // Decide whether this variant needs a wrapper script (vs a plain symlink)
    // from the BASENAME, not from the canonicalized parent dir. The previous
    // implementation looked at `fs::canonicalize(binary_path).parent()`,
    // which fails open: when canonicalize errored, it fell back to the raw
    // input path — whose parent is `/usr/lib/voxtype/` rather than the
    // variant subdir like `migraphx/`. Result: a symlink got written at
    // /usr/bin/voxtype instead of the wrapper, and ORT's argv[0]-based
    // provider .so lookup failed at runtime with silent CPU fallback (#443).
    //
    // Closed-set basename match is the most reliable signal and doesn't
    // depend on any filesystem state.
    let basename = binary_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let needs_wrapper = VARIANTS_NEEDING_WRAPPER.contains(&basename);

    // Resolve the canonical exec target. If canonicalize succeeds, trust
    // it (follows the full symlink chain to the real binary). If it
    // fails, reconstruct from the package-install convention
    // (/usr/lib/voxtype/<subdir>/<basename>) so the wrapper still points
    // at the .so-adjacent real binary.
    let canonical = fs::canonicalize(binary_path).unwrap_or_else(|_| {
        match (variant_subdir(basename), binary_path.parent()) {
            (Some(sub), Some(parent)) => parent.join(sub).join(basename),
            _ => binary_path.to_path_buf(),
        }
    });

    if fs::symlink_metadata(active_bin).is_ok() {
        fs::remove_file(active_bin).map_err(|e| {
            anyhow::anyhow!(
                "Failed to remove existing {} (need sudo?): {}\n\
                 Try: sudo voxtype {}",
                active_bin,
                e,
                retry_hint
            )
        })?;
    }

    if needs_wrapper {
        // MIGraphX needs a writeable model-cache directory or its runtime
        // fails to save compiled graphs and inference errors out (silent
        // CPU fallback isn't available — the EP fails the call). Default
        // to $XDG_CACHE_HOME/voxtype/migraphx, honoring any user override.
        let is_migraphx = basename == "voxtype-onnx-migraphx";
        let migraphx_env = if is_migraphx {
            "\
             : \"${ORT_MIGRAPHX_MODEL_CACHE_PATH:=${XDG_CACHE_HOME:-$HOME/.cache}/voxtype/migraphx}\"\n\
             mkdir -p \"$ORT_MIGRAPHX_MODEL_CACHE_PATH\"\n\
             export ORT_MIGRAPHX_MODEL_CACHE_PATH\n"
        } else {
            ""
        };
        let wrapper = format!(
            "#!/bin/sh\n\
             # voxtype dispatch wrapper.\n\
             # Execs the GPU/ONNX binary by canonical path so ORT's argv[0]\n\
             # based provider .so lookup resolves to the right subdirectory.\n\
             # Managed by `voxtype setup onnx --enable` and the AUR package's\n\
             # post_install / post_upgrade hooks; do not edit by hand.\n\
             {}\
             exec {} \"$@\"\n",
            migraphx_env,
            canonical.display()
        );
        let mut f = fs::File::create(active_bin).map_err(|e| {
            anyhow::anyhow!(
                "Failed to create {} (need sudo?): {}\n\
                 Try: sudo voxtype {}",
                active_bin,
                e,
                retry_hint
            )
        })?;
        f.write_all(wrapper.as_bytes())?;
        f.sync_all()?;
        let mut perms = fs::metadata(active_bin)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(active_bin, perms)?;
    } else {
        symlink(binary_path, active_bin).map_err(|e| {
            anyhow::anyhow!(
                "Failed to create symlink (need sudo?): {}\n\
                 Try: sudo voxtype {}",
                e,
                retry_hint
            )
        })?;
    }

    let _ = Command::new("restorecon").arg(active_bin).status();
    Ok(())
}

/// Read /usr/bin/voxtype and return the canonical real binary it dispatches
/// to, regardless of whether it's a symlink or a wrapper script. Used by
/// the AUR pre-upgrade flow (and equivalent) to preserve the user's chosen
/// backend across package upgrades.
pub fn resolve_active_binary(active_bin: &str) -> Option<PathBuf> {
    let meta = fs::symlink_metadata(active_bin).ok()?;
    if meta.file_type().is_symlink() {
        fs::canonicalize(active_bin).ok()
    } else if meta.file_type().is_file() {
        let content = fs::read_to_string(active_bin).ok()?;
        for line in content.lines() {
            if let Some(rest) = line.trim().strip_prefix("exec ") {
                return rest.split_whitespace().next().map(PathBuf::from);
            }
        }
        None
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineFamily {
    Whisper,
    Onnx,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Acceleration {
    /// Runs on any x86-64-v2 CPU. The floor variant, for machines without
    /// AVX2 where every other x86_64 binary SIGILLs (#612).
    Baseline,
    Avx2,
    Avx512,
    Vulkan,
    Cuda,
    /// AMD GPU acceleration via the MIGraphX execution provider in ONNX
    /// Runtime. Replaced ROCm in 0.7.0; old `voxtype-onnx-rocm` binary names
    /// still resolve to this variant via [`Variant::from_binary_name`] for
    /// the symlink-compat window.
    Migraphx,
    /// Source-built generic binary (no specific tier).
    Native,
}

/// Every binary name voxtype recognizes in `/usr/lib/voxtype/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Variant {
    /// Whisper built for x86-64-v2, no AVX2. See Dockerfile.baseline.
    WhisperBaseline,
    WhisperAvx2,
    WhisperAvx512,
    WhisperVulkan,
    WhisperNative,
    OnnxAvx2,
    OnnxAvx512,
    /// CUDA 12.x (NVIDIA, ort built against libcudart.so.12).
    OnnxCuda12,
    /// CUDA 13.x (NVIDIA, ort built against libcudart.so.13, requires driver 580+).
    OnnxCuda13,
    /// Unversioned CUDA binary, present in source-built or pre-0.7.0 installs.
    OnnxCuda,
    OnnxMigraphx,
    OnnxNative,
}

impl Variant {
    pub const ALL: &'static [Variant] = &[
        Variant::WhisperAvx2,
        Variant::WhisperAvx512,
        Variant::WhisperVulkan,
        Variant::WhisperNative,
        Variant::OnnxAvx2,
        Variant::OnnxAvx512,
        // OnnxCuda first so the TUI's (Onnx, Cuda) matrix cell maps to the
        // generic CUDA variant; cu12 and cu13 are specific binaries that
        // live in the inventory list rather than a unique matrix cell.
        Variant::OnnxCuda,
        Variant::OnnxCuda12,
        Variant::OnnxCuda13,
        Variant::OnnxMigraphx,
        Variant::OnnxNative,
        Variant::WhisperBaseline,
    ];

    pub const fn binary_name(self) -> &'static str {
        match self {
            Variant::WhisperBaseline => "voxtype-baseline",
            Variant::WhisperAvx2 => "voxtype-avx2",
            Variant::WhisperAvx512 => "voxtype-avx512",
            Variant::WhisperVulkan => "voxtype-vulkan",
            Variant::WhisperNative => "voxtype-native",
            Variant::OnnxAvx2 => "voxtype-onnx-avx2",
            Variant::OnnxAvx512 => "voxtype-onnx-avx512",
            Variant::OnnxCuda12 => "voxtype-onnx-cuda-12",
            Variant::OnnxCuda13 => "voxtype-onnx-cuda-13",
            Variant::OnnxCuda => "voxtype-onnx-cuda",
            Variant::OnnxMigraphx => "voxtype-onnx-migraphx",
            Variant::OnnxNative => "voxtype-onnx",
        }
    }

    pub const fn family(self) -> EngineFamily {
        match self {
            Variant::WhisperBaseline
            | Variant::WhisperAvx2
            | Variant::WhisperAvx512
            | Variant::WhisperVulkan
            | Variant::WhisperNative => EngineFamily::Whisper,
            Variant::OnnxAvx2
            | Variant::OnnxAvx512
            | Variant::OnnxCuda12
            | Variant::OnnxCuda13
            | Variant::OnnxCuda
            | Variant::OnnxMigraphx
            | Variant::OnnxNative => EngineFamily::Onnx,
        }
    }

    pub const fn acceleration(self) -> Acceleration {
        match self {
            Variant::WhisperBaseline => Acceleration::Baseline,
            Variant::WhisperAvx2 | Variant::OnnxAvx2 => Acceleration::Avx2,
            Variant::WhisperAvx512 | Variant::OnnxAvx512 => Acceleration::Avx512,
            Variant::WhisperVulkan => Acceleration::Vulkan,
            Variant::OnnxCuda12 | Variant::OnnxCuda13 | Variant::OnnxCuda => Acceleration::Cuda,
            Variant::OnnxMigraphx => Acceleration::Migraphx,
            Variant::WhisperNative | Variant::OnnxNative => Acceleration::Native,
        }
    }

    pub const fn display(self) -> &'static str {
        match self {
            Variant::WhisperBaseline => "Whisper (baseline x86-64-v2)",
            Variant::WhisperAvx2 => "Whisper (AVX2)",
            Variant::WhisperAvx512 => "Whisper (AVX-512)",
            Variant::WhisperVulkan => "Whisper (Vulkan)",
            Variant::WhisperNative => "Whisper (native)",
            Variant::OnnxAvx2 => "ONNX (AVX2)",
            Variant::OnnxAvx512 => "ONNX (AVX-512)",
            Variant::OnnxCuda12 => "ONNX (CUDA 12)",
            Variant::OnnxCuda13 => "ONNX (CUDA 13)",
            Variant::OnnxCuda => "ONNX (CUDA)",
            Variant::OnnxMigraphx => "ONNX (MIGraphX)",
            Variant::OnnxNative => "ONNX (native)",
        }
    }

    /// True if this variant's binary was compiled with the feature for the
    /// given engine. Whisper variants only support `whisper`; ONNX variants
    /// support every ONNX-based engine the project ships (parakeet,
    /// moonshine, sensevoice, paraformer, dolphin, omnilingual, cohere,
    /// OpenVINO).
    pub const fn supports_engine(self, engine: &str) -> bool {
        // Whistle is driven as an external process (Cactus Compute's `needle`
        // runner), so it links against neither whisper.cpp nor an ONNX
        // runtime: every variant can run it.
        if matches_str(engine, "whistle") {
            return true;
        }
        match self.family() {
            EngineFamily::Whisper => matches_str(engine, "whisper"),
            EngineFamily::Onnx => {
                matches_str(engine, "parakeet")
                    || matches_str(engine, "moonshine")
                    || matches_str(engine, "sensevoice")
                    || matches_str(engine, "paraformer")
                    || matches_str(engine, "dolphin")
                    || matches_str(engine, "omnilingual")
                    || matches_str(engine, "cohere")
                    || matches_str(engine, "openvino")
            }
        }
    }

    /// Reverse lookup. Accepts current names plus legacy `voxtype-parakeet*`
    /// names from before the ONNX rename.
    pub fn from_binary_name(name: &str) -> Option<Self> {
        match name {
            "voxtype-baseline" => Some(Variant::WhisperBaseline),
            "voxtype-avx2" => Some(Variant::WhisperAvx2),
            "voxtype-avx512" => Some(Variant::WhisperAvx512),
            "voxtype-vulkan" => Some(Variant::WhisperVulkan),
            "voxtype-native" => Some(Variant::WhisperNative),
            "voxtype-onnx-avx2" | "voxtype-parakeet-avx2" => Some(Variant::OnnxAvx2),
            "voxtype-onnx-avx512" | "voxtype-parakeet-avx512" => Some(Variant::OnnxAvx512),
            "voxtype-onnx-cuda-12" => Some(Variant::OnnxCuda12),
            "voxtype-onnx-cuda-13" => Some(Variant::OnnxCuda13),
            "voxtype-onnx-cuda" | "voxtype-parakeet-cuda" => Some(Variant::OnnxCuda),
            // Canonical name for the MIGraphX-based ONNX binary (0.7.0+).
            "voxtype-onnx-migraphx" => Some(Variant::OnnxMigraphx),
            // Legacy ROCm names continue to resolve during the symlink-compat
            // window so `voxtype-bin` users with the old AUR symlink still see
            // the variant correctly identified.
            "voxtype-onnx-rocm" | "voxtype-parakeet-rocm" => Some(Variant::OnnxMigraphx),
            "voxtype-onnx" | "voxtype-parakeet" => Some(Variant::OnnxNative),
            _ => None,
        }
    }
}

/// `const fn` doesn't allow `&str == &str` directly, but byte comparison works.
const fn matches_str(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// Engines that at least one installed variant in the inventory can run.
/// Used by the TUI to filter the engine cycle list so users can't pick an
/// engine the active binary won't be able to load.
pub fn installed_engines(inv: &Inventory) -> std::collections::HashSet<&'static str> {
    const ALL_ENGINES: &[&str] = &[
        "whisper",
        "parakeet",
        "moonshine",
        "sensevoice",
        "paraformer",
        "dolphin",
        "omnilingual",
        "cohere",
        "whistle",
    ];
    let mut out = std::collections::HashSet::new();
    for status in &inv.variants {
        if !status.installed {
            continue;
        }
        for &engine in ALL_ENGINES {
            if status.variant.supports_engine(engine) {
                out.insert(engine);
            }
        }
    }
    out
}

/// Pick the best installed variant capable of running `engine`. Preference
/// order:
///   1. The currently active variant if it already supports the engine
///      (avoids unnecessary symlink swaps).
///   2. A GPU variant matching detected hardware (CUDA on NVIDIA, MIGraphX
///      on AMD, Vulkan as cross-vendor fallback for Whisper).
///   3. AVX-512 if the host supports it.
///   4. AVX2 (universal x86_64 fallback).
///
/// Returns None when no installed variant supports the engine.
pub fn best_variant_for_engine(inv: &Inventory, engine: &str) -> Option<Variant> {
    let candidates: Vec<&VariantStatus> = inv
        .variants
        .iter()
        .filter(|s| s.installed && s.variant.supports_engine(engine))
        .collect();

    if let Some(active) = inv.active_variant {
        if candidates.iter().any(|s| s.variant == active) {
            return Some(active);
        }
    }

    let gpu_priority = |a: Acceleration| -> Option<u8> {
        match a {
            Acceleration::Cuda if inv.gpus.nvidia => Some(0),
            Acceleration::Migraphx if inv.gpus.amd => Some(1),
            Acceleration::Vulkan => Some(2),
            Acceleration::Avx512 if inv.cpu.avx512 => Some(3),
            Acceleration::Avx2 if inv.cpu.avx2 => Some(4),
            _ => None,
        }
    };

    candidates
        .into_iter()
        .filter_map(|s| gpu_priority(s.variant.acceleration()).map(|p| (p, s.variant)))
        .min_by_key(|(p, _)| *p)
        .map(|(_, v)| v)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallKind {
    /// `/usr/bin/voxtype` resolves into `/usr/lib/voxtype/`. Switching is
    /// supported by rewriting that symlink.
    Package,
    /// The running binary lives outside `/usr/lib/voxtype/`. Single binary,
    /// switching not applicable.
    Source,
}

#[derive(Debug, Clone, Serialize)]
pub struct Cpu {
    pub avx2: bool,
    pub avx512: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Gpus {
    pub nvidia: bool,
    pub amd: bool,
    pub intel: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct VariantStatus {
    pub variant: Variant,
    pub binary_name: String,
    pub installed: bool,
    pub runs_on_this_cpu: bool,
    /// True if the variant has no GPU requirement, or its required GPU vendor
    /// is detected.
    pub gpu_available: bool,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inventory {
    pub install_kind: InstallKind,
    pub binary_path: PathBuf,
    pub package_lib_dir: Option<PathBuf>,
    /// What `/usr/bin/voxtype` would launch next. Not necessarily what is
    /// running: see `running_variant`.
    pub active_variant: Option<Variant>,
    /// What the live daemon is actually executing, when one is running and
    /// `/proc` is readable. Differs from `active_variant` after a variant
    /// switch that has not been followed by a restart, or when something other
    /// than `/usr/bin/voxtype` launched the daemon.
    pub running_variant: Option<Variant>,
    /// PID of the live daemon `running_variant` was read from.
    pub daemon_pid: Option<i32>,
    /// Empty for `InstallKind::Source`.
    pub variants: Vec<VariantStatus>,
    pub cpu: Cpu,
    pub gpus: Gpus,
    pub compiled_features: Vec<&'static str>,
    pub recommendation: Recommendation,
}

/// Hardware-driven recommendations: best variant per engine family for the
/// detected CPU/GPU.
#[derive(Debug, Clone, Serialize)]
pub struct Recommendation {
    pub whisper: Variant,
    pub whisper_reason: &'static str,
    /// `None` when no ONNX build runs on this CPU (no AVX2). The baseline
    /// build still serves Parakeet and Cohere through GGUF there.
    pub onnx: Option<Variant>,
    pub onnx_reason: &'static str,
    /// Single overall pick when the user has no engine preference. Defaults to
    /// the Whisper recommendation since voxtype's default engine is Whisper.
    pub primary: Variant,
}

/// `baseline_installed` only changes the wording: a CPU without AVX2 is
/// pointed at the baseline build either way, since nothing else runs there.
pub fn recommend(cpu: &Cpu, gpus: &Gpus, baseline_installed: bool) -> Recommendation {
    let whisper = recommend_whisper(cpu, gpus, baseline_installed);
    let onnx = recommend_onnx(cpu, gpus);
    Recommendation {
        whisper: whisper.0,
        whisper_reason: whisper.1,
        onnx: onnx.0,
        onnx_reason: onnx.1,
        primary: whisper.0,
    }
}

/// Packaged x86_64 builds other than the baseline are compiled for Haswell,
/// so a CPU without AVX2 can run none of them.
fn lacks_avx2(cpu: &Cpu) -> bool {
    cfg!(target_arch = "x86_64") && !cpu.avx2
}

/// Asks the same questions `setup gpu` does: [`super::vulkan_check::blocker`]
/// for whether Vulkan would start, and [`super::gpu::pick_cpu_backend`] for
/// the CPU build, so the recommendation never names a build those commands
/// refuse or would not pick.
fn recommend_whisper(cpu: &Cpu, gpus: &Gpus, baseline_installed: bool) -> (Variant, &'static str) {
    use super::gpu::{pick_cpu_backend, Backend};
    use super::vulkan_check::{blocker, Storage16, VulkanFacts};

    let has_gpu = gpus.nvidia || gpus.amd || gpus.intel;
    // 16-bit storage needs vulkaninfo, which `info variants` does not run;
    // Unknown never blocks, so only the AVX2 floor can rule Vulkan out here.
    let vulkan_runs = blocker(&VulkanFacts {
        binary_needs_avx2: cfg!(target_arch = "x86_64"),
        cpu_has_avx2: cpu.avx2,
        storage16: Storage16::Unknown,
    })
    .is_none();
    if has_gpu && vulkan_runs {
        // Vulkan covers all GPU vendors and is the most reliable Whisper GPU path.
        return (
            Variant::WhisperVulkan,
            "GPU detected; Vulkan covers NVIDIA, AMD, and Intel in one binary.",
        );
    }
    // Every build counts as installed here: a machine without AVX2 is sent to
    // the baseline even when it is missing, with the reason saying so.
    match pick_cpu_backend(cpu.avx2, cpu.avx512, |_| true) {
        Backend::Baseline => (
            Variant::WhisperBaseline,
            match (has_gpu, baseline_installed) {
                (false, true) => {
                    "No AVX2 on this CPU; the baseline build is the only one that runs here."
                }
                (true, true) => {
                    "No AVX2 on this CPU; the baseline build is the only one that runs here. \
                     The Vulkan build needs AVX2 too, so the GPU cannot be used."
                }
                (false, false) => {
                    "No AVX2 on this CPU; only the baseline build runs here, and it is not \
                     installed."
                }
                (true, false) => {
                    "No AVX2 on this CPU; only the baseline build runs here, and it is not \
                     installed. The Vulkan build needs AVX2 too, so the GPU cannot be used."
                }
            },
        ),
        Backend::Avx512 => (
            Variant::WhisperAvx512,
            "AVX-512 CPU, no GPU; this is the fastest CPU-only Whisper build.",
        ),
        _ => (
            Variant::WhisperAvx2,
            "AVX2-only CPU, no GPU; the safe default for Whisper.",
        ),
    }
}

fn recommend_onnx(cpu: &Cpu, gpus: &Gpus) -> (Option<Variant>, &'static str) {
    if lacks_avx2(cpu) {
        return (
            None,
            "No ONNX build runs without AVX2. The baseline build runs Parakeet and Cohere \
             GGUF models; the other ONNX engines need a CPU with AVX2.",
        );
    }
    // CUDA/MIGraphX bundles ship with AVX-512 ONNX Runtime, so the CPU has to
    // support it before we can recommend a GPU variant.
    if gpus.nvidia && cpu.avx512 {
        return (
            Some(Variant::OnnxCuda),
            "NVIDIA GPU + AVX-512 CPU; CUDA execution provider is the fastest Parakeet path.",
        );
    }
    if gpus.amd && cpu.avx512 {
        return (
            Some(Variant::OnnxAvx512),
            "AMD GPU detected. The MIGraphX execution provider is new and may not register on \
             every driver version; ONNX (AVX-512) on CPU is the safe default. Try ONNX (MIGraphX) \
             once you've verified it works on your card.",
        );
    }
    if cpu.avx512 {
        return (
            Some(Variant::OnnxAvx512),
            "AVX-512 CPU, no compatible GPU; this is the fastest CPU-only ONNX build.",
        );
    }
    (
        Some(Variant::OnnxAvx2),
        "AVX2-only CPU; ONNX (AVX2) keeps Parakeet/Moonshine/etc. available without GPU.",
    )
}

/// CPU features from CPUID. `is_x86_feature_detected!` was used here and
/// folds to `true` for any feature the binary was compiled with, so the
/// AVX2 and AVX-512 builds reported their own floor instead of the CPU's.
pub fn detect_cpu() -> Cpu {
    Cpu {
        avx2: crate::cpu::cpu_has_avx2(),
        avx512: crate::cpu::cpu_has_avx512f(),
    }
}

pub fn detect_gpus() -> Gpus {
    Gpus {
        nvidia: detect_nvidia_gpu(),
        amd: detect_amd_gpu(),
        intel: detect_intel_gpu(),
    }
}

fn detect_nvidia_gpu() -> bool {
    if let Ok(output) = Command::new("nvidia-smi")
        .arg("--query-gpu=name")
        .arg("--format=csv,noheader")
        .output()
    {
        if output.status.success() && !output.stdout.is_empty() {
            return true;
        }
    }
    Path::new("/dev/nvidia0").exists()
}

fn detect_amd_gpu() -> bool {
    if let Ok(output) = Command::new("lspci").output() {
        if output.status.success() {
            let s = String::from_utf8_lossy(&output.stdout).to_lowercase();
            if s.contains("amd") || s.contains("radeon") {
                return true;
            }
        }
    }
    if let Ok(entries) = fs::read_dir("/dev/dri") {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if let Some(num) = name.strip_prefix("renderD") {
                    let card_num = num.parse::<i32>().unwrap_or(128) - 128;
                    let vendor_path = format!("/sys/class/drm/card{}/device/vendor", card_num);
                    if let Ok(vendor) = fs::read_to_string(&vendor_path) {
                        if vendor.trim() == "0x1002" {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

fn detect_intel_gpu() -> bool {
    if let Ok(output) = Command::new("lspci").output() {
        if output.status.success() {
            let s = String::from_utf8_lossy(&output.stdout).to_lowercase();
            for line in s.lines() {
                if (line.contains("vga") || line.contains("display") || line.contains("3d"))
                    && line.contains("intel")
                {
                    return true;
                }
            }
        }
    }
    if let Ok(entries) = fs::read_dir("/dev/dri") {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if let Some(num) = name.strip_prefix("renderD") {
                    let card_num = num.parse::<i32>().unwrap_or(128) - 128;
                    let vendor_path = format!("/sys/class/drm/card{}/device/vendor", card_num);
                    if let Ok(vendor) = fs::read_to_string(&vendor_path) {
                        if vendor.trim() == "0x8086" {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

/// Path of the currently running binary, with all symlinks resolved.
pub fn current_binary_path() -> PathBuf {
    fs::read_link("/proc/self/exe").unwrap_or_else(|_| PathBuf::from(SYSTEM_BIN))
}

pub fn detect_install_kind(binary_path: &Path) -> InstallKind {
    let canonical = fs::canonicalize(binary_path).unwrap_or_else(|_| binary_path.to_path_buf());
    if canonical.starts_with(LIB_DIR) {
        InstallKind::Package
    } else {
        InstallKind::Source
    }
}

/// Read the `/usr/bin/voxtype` symlink to learn which packaged variant is
/// active. Returns `None` for source installs, missing symlinks, or unknown
/// targets.
/// Path of the binary a live process is actually executing.
///
/// `None` when `/proc/<pid>/exe` cannot be read: another user's process, or a
/// platform without `/proc`.
pub fn running_binary_path(pid: i32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{}/exe", pid)).ok()
}

/// The packaged variant a live process is actually executing.
///
/// This is the honest answer to "which backend is in use". `active_variant`
/// resolves `/usr/bin/voxtype`, which describes the *next* process to start:
/// a daemon launched before a variant switch keeps running the old binary, and
/// a systemd drop-in or a `/usr/local/bin` shadow can point somewhere else
/// entirely. Reporting the symlink as "active" in either case states the
/// opposite of what is running.
///
/// `None` when `/proc` is unreadable, or when the running binary is not a
/// packaged variant (a source build, for instance).
pub fn running_variant(pid: i32) -> Option<Variant> {
    let path = running_binary_path(pid)?;
    let name = path.file_name()?.to_str()?;
    Variant::from_binary_name(name)
}

pub fn active_variant() -> Option<Variant> {
    // Handle both shapes /usr/bin/voxtype can take: a symlink (CPU
    // variants) or a wrapper script (GPU/ONNX variants whose binary
    // lives in a /usr/lib/voxtype/<variant>/ subdir alongside companion
    // .so files). resolve_active_binary returns the canonical real
    // binary path in both cases; we look up the variant from its
    // filename. Falls back to the legacy fs::read_link path for
    // robustness on edge cases.
    let target = resolve_active_binary(SYSTEM_BIN).or_else(|| fs::read_link(SYSTEM_BIN).ok())?;
    let name = target.file_name()?.to_str()?;
    Variant::from_binary_name(name)
}

pub fn enumerate_installed() -> Vec<Variant> {
    Variant::ALL
        .iter()
        .filter(|v| Path::new(LIB_DIR).join(v.binary_name()).exists())
        .copied()
        .collect()
}

/// Status of every packaged variant under `lib_dir`.
///
/// Independent of which binary is running. `setup onnx --enable` and friends
/// rewrite the package's `/usr/bin/voxtype`, so what they can switch to is
/// decided by the package layout, not by whether they were launched from it.
/// Run through a `/usr/local/bin` wrapper around a manual install, the
/// running binary sits outside `lib_dir`, `inventory()` reports a source
/// install with no variants, and a switch that would work finds nothing.
pub fn variant_statuses(
    lib_dir: &Path,
    cpu: &Cpu,
    gpus: &Gpus,
    active: Option<Variant>,
) -> Vec<VariantStatus> {
    Variant::ALL
        .iter()
        .map(|&v| VariantStatus {
            variant: v,
            binary_name: v.binary_name().to_string(),
            installed: lib_dir.join(v.binary_name()).exists(),
            runs_on_this_cpu: variant_runs_on_cpu(v, cpu),
            gpu_available: variant_gpu_available(v, gpus),
            active: active == Some(v),
        })
        .collect()
}

fn variant_runs_on_cpu(v: Variant, cpu: &Cpu) -> bool {
    match v.acceleration() {
        // The floor variant: it exists precisely so there is something to run
        // when nothing else will, so it never disqualifies itself.
        Acceleration::Baseline => true,
        Acceleration::Avx512 => cpu.avx512,
        // ONNX GPU binaries bundle an ONNX Runtime built with AVX-512.
        // Runtime CPU dispatch in ORT mostly handles fallback, but the
        // binary itself can still trip SIGILL on init. Treat AVX-512 as
        // a hard requirement for CUDA/MIGraphX variants.
        Acceleration::Cuda | Acceleration::Migraphx => cpu.avx512,
        Acceleration::Avx2 | Acceleration::Vulkan | Acceleration::Native => cpu.avx2,
    }
}

/// Why a packaged variant cannot start on this CPU, for refusing a switch.
///
/// Narrower than [`variant_runs_on_cpu`]: it refuses only what is certain to
/// SIGILL. Every packaged x86_64 build except the baseline is compiled for
/// Haswell, and the AVX-512 builds for AVX-512. A source-built native binary
/// was compiled for this machine, and the ONNX GPU builds' AVX-512 need is
/// ORT's, which dispatches at runtime, so neither is refused here.
fn cpu_floor_blocker(v: Variant, cpu: &Cpu) -> Option<&'static str> {
    if !cfg!(target_arch = "x86_64") {
        return None;
    }
    match v.acceleration() {
        Acceleration::Baseline | Acceleration::Native => None,
        Acceleration::Avx512 if !cpu.avx512 => Some("needs AVX-512, which this CPU lacks"),
        _ if !cpu.avx2 => Some("needs AVX2, which this CPU lacks"),
        _ => None,
    }
}

fn variant_gpu_available(v: Variant, g: &Gpus) -> bool {
    match v.acceleration() {
        Acceleration::Cuda => g.nvidia,
        Acceleration::Migraphx => g.amd,
        _ => true,
    }
}

/// Enumerate Cargo features compiled into the running binary.
///
/// Drives the "Features:" line in `voxtype info variants`, the same field
/// in the TUI's General and Engine inventory panes, and the source-build
/// engine-validation warning at `src/tui/engine.rs::refresh_binary_match`.
///
/// **When adding a new engine or capability feature, add it here too.**
/// The previous version of this function only enumerated `parakeet` and
/// the four GPU backends; the six ONNX engines and `ml-diarization`
/// silently disappeared from every display, and the source-build engine
/// validator emitted a spurious "rebuild voxtype with the corresponding
/// Cargo feature for this engine" warning when a user picked an engine
/// that was actually compiled in (#383).
pub fn compiled_features() -> Vec<&'static str> {
    let mut f = Vec::new();
    // ASR engines. Whisper is unconditional and not a Cargo feature, so
    // it never appears here; only optional engines are listed.
    if cfg!(any(feature = "parakeet", feature = "parakeet-gguf")) {
        f.push("parakeet");
    }
    if cfg!(feature = "moonshine") {
        f.push("moonshine");
    }
    if cfg!(feature = "sensevoice") {
        f.push("sensevoice");
    }
    if cfg!(feature = "paraformer") {
        f.push("paraformer");
    }
    if cfg!(feature = "dolphin") {
        f.push("dolphin");
    }
    if cfg!(feature = "omnilingual") {
        f.push("omnilingual");
    }
    if cfg!(any(feature = "cohere", feature = "cohere-gguf")) {
        f.push("cohere");
    }
    if cfg!(feature = "gguf") {
        f.push("gguf");
    }
    if cfg!(feature = "native-engine") {
        f.push("native-engine");
    }
    if cfg!(feature = "openvino-whisper") {
        f.push("openvino");
    }
    // Meeting-mode capability: ML-based speaker diarization (ECAPA-TDNN).
    // When absent, meeting mode falls back to source-based attribution.
    if cfg!(feature = "ml-diarization") {
        f.push("ml-diarization");
    }
    // GPU acceleration backends
    if cfg!(feature = "gpu-vulkan") {
        f.push("gpu-vulkan");
    }
    if cfg!(feature = "gpu-cuda") {
        f.push("gpu-cuda");
    }
    if cfg!(feature = "gpu-hipblas") {
        f.push("gpu-hipblas");
    }
    if cfg!(feature = "gpu-metal") {
        f.push("gpu-metal");
    }
    // OSD frontends. Affects whether `voxtype-osd-gtk4` and
    // `voxtype-osd-native` are present in the build. (The Quickshell
    // launcher binary is unconditional and has no Cargo feature.)
    if cfg!(feature = "osd-native") {
        f.push("osd-native");
    }
    if cfg!(feature = "osd-gtk4") {
        f.push("osd-gtk4");
    }
    f
}

/// Lightweight binary/daemon snapshot for `voxtype status --extended`.
///
/// Unlike [`inventory`], this never calls `detect_gpus()` (`nvidia-smi` /
/// `lspci`), so periodic status polling on hybrid laptops does not wake a
/// runtime-suspended discrete GPU (#748).
#[derive(Debug, Clone)]
pub struct StatusBinaryInfo {
    pub binary_path: PathBuf,
    pub active_variant: Option<Variant>,
    pub daemon_pid: Option<i32>,
    pub running_variant: Option<Variant>,
}

pub fn status_binary_info() -> StatusBinaryInfo {
    let binary_path = current_binary_path();
    let active_variant = active_variant();
    let daemon_pid = crate::daemon_status::read_pid_if_alive();
    let running_variant = daemon_pid.and_then(running_variant);
    StatusBinaryInfo {
        binary_path,
        active_variant,
        daemon_pid,
        running_variant,
    }
}

pub fn inventory() -> Inventory {
    let cpu = detect_cpu();
    let gpus = detect_gpus();
    let binary_path = current_binary_path();
    let install_kind = detect_install_kind(&binary_path);
    let active = active_variant();
    let daemon_pid = crate::daemon_status::read_pid_if_alive();
    let running = daemon_pid.and_then(running_variant);

    let variants = if install_kind == InstallKind::Package {
        variant_statuses(Path::new(LIB_DIR), &cpu, &gpus, active)
    } else {
        Vec::new()
    };

    let package_lib_dir = if Path::new(LIB_DIR).is_dir() {
        Some(PathBuf::from(LIB_DIR))
    } else {
        None
    };

    let recommendation = recommend(
        &cpu,
        &gpus,
        Path::new(LIB_DIR)
            .join(Variant::WhisperBaseline.binary_name())
            .exists(),
    );

    Inventory {
        install_kind,
        binary_path,
        package_lib_dir,
        active_variant: active,
        running_variant: running,
        daemon_pid,
        variants,
        cpu,
        gpus,
        compiled_features: compiled_features(),
        recommendation,
    }
}

/// Rewrite `/usr/bin/voxtype` to point at the requested variant's binary.
/// Requires write access to `/usr/bin/`; callers should run with sudo.
pub fn switch_to(variant: Variant) -> anyhow::Result<()> {
    if super::install_hint::running_from_nix() {
        anyhow::bail!(
            "{}",
            super::install_hint::nix_switch_refusal(
                &format!("setup variant --to {}", variant.binary_name()),
                variant,
                super::install_hint::running_nix_package()
            )
        );
    }

    let binary_path = Path::new(LIB_DIR).join(variant.binary_name());

    if !binary_path.exists() {
        anyhow::bail!(
            "Binary not found: {}\n\
             To fix this, {}.",
            binary_path.display(),
            super::install_hint::hint(super::install_hint::Need::Variant(variant))
        );
    }

    if let Some(why) = cpu_floor_blocker(variant, &detect_cpu()) {
        anyhow::bail!(
            "{} {}, so it would crash with an illegal instruction on start.\n\
             Nothing was changed. See `voxtype setup gpu --status` for the builds \
             this CPU can run.",
            variant.binary_name(),
            why
        );
    }
    if variant == Variant::WhisperVulkan {
        let facts = super::vulkan_check::detect(cfg!(target_arch = "x86_64"));
        if let Some(blocker) = super::vulkan_check::blocker(&facts) {
            anyhow::bail!(
                "{}",
                blocker.refusal("Nothing was changed. Keep using a CPU build.")
            );
        }
    }

    // Whisper variants live behind `setup gpu`; ONNX variants behind
    // `setup onnx`. Pick the retry hint matching the user's destination
    // so a permission failure points them at the same subcommand they'd
    // normally use to install this variant directly.
    let retry_hint = match variant.family() {
        EngineFamily::Whisper => "setup gpu --enable",
        EngineFamily::Onnx => "setup onnx --enable",
    };

    install_active_binary(SYSTEM_BIN, &binary_path, retry_hint)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_names_are_unique() {
        let mut names: Vec<&str> = Variant::ALL.iter().map(|v| v.binary_name()).collect();
        names.sort();
        let original_len = names.len();
        names.dedup();
        assert_eq!(names.len(), original_len, "duplicate binary names");
    }

    #[test]
    fn round_trip_binary_names() {
        for v in Variant::ALL {
            assert_eq!(Variant::from_binary_name(v.binary_name()), Some(*v));
        }
    }

    #[test]
    fn legacy_parakeet_names_resolve() {
        assert_eq!(
            Variant::from_binary_name("voxtype-parakeet-avx2"),
            Some(Variant::OnnxAvx2)
        );
        assert_eq!(
            Variant::from_binary_name("voxtype-parakeet-cuda"),
            Some(Variant::OnnxCuda)
        );
        assert_eq!(
            Variant::from_binary_name("voxtype-parakeet"),
            Some(Variant::OnnxNative)
        );
    }

    #[test]
    fn unknown_binary_name_is_none() {
        assert_eq!(Variant::from_binary_name("voxtype-totally-fake"), None);
        assert_eq!(Variant::from_binary_name(""), None);
    }

    #[test]
    fn family_partition() {
        let whisper = Variant::ALL
            .iter()
            .filter(|v| v.family() == EngineFamily::Whisper)
            .count();
        let onnx = Variant::ALL
            .iter()
            .filter(|v| v.family() == EngineFamily::Onnx)
            .count();
        assert_eq!(whisper, 5);
        assert_eq!(onnx, 7);
        assert_eq!(whisper + onnx, Variant::ALL.len());
    }

    #[test]
    fn cpu_gating() {
        let no_avx512 = Cpu {
            avx2: true,
            avx512: false,
        };
        assert!(variant_runs_on_cpu(Variant::WhisperAvx2, &no_avx512));
        // The floor variant exists to run when nothing else will, so it must
        // never gate itself out (#612).
        let pre_haswell = Cpu {
            avx2: false,
            avx512: false,
        };
        assert!(variant_runs_on_cpu(Variant::WhisperBaseline, &pre_haswell));
        assert!(!variant_runs_on_cpu(Variant::WhisperAvx2, &pre_haswell));
        assert!(!variant_runs_on_cpu(Variant::WhisperAvx512, &no_avx512));
        assert!(!variant_runs_on_cpu(Variant::OnnxCuda, &no_avx512));
        assert!(variant_runs_on_cpu(Variant::WhisperVulkan, &no_avx512));

        let full = Cpu {
            avx2: true,
            avx512: true,
        };
        assert!(variant_runs_on_cpu(Variant::WhisperAvx512, &full));
        assert!(variant_runs_on_cpu(Variant::OnnxCuda, &full));

        let nothing = Cpu {
            avx2: false,
            avx512: false,
        };
        assert!(!variant_runs_on_cpu(Variant::WhisperAvx2, &nothing));
        assert!(!variant_runs_on_cpu(Variant::WhisperNative, &nothing));
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn switching_refuses_only_builds_certain_to_sigill() {
        let pre_haswell = Cpu {
            avx2: false,
            avx512: false,
        };
        assert_eq!(
            cpu_floor_blocker(Variant::WhisperBaseline, &pre_haswell),
            None
        );
        assert_eq!(
            cpu_floor_blocker(Variant::WhisperNative, &pre_haswell),
            None
        );
        for v in [
            Variant::WhisperAvx2,
            Variant::WhisperVulkan,
            Variant::OnnxAvx2,
            Variant::OnnxCuda13,
        ] {
            assert!(
                cpu_floor_blocker(v, &pre_haswell).is_some_and(|w| w.contains("AVX2")),
                "{v:?}"
            );
        }
        let haswell = Cpu {
            avx2: true,
            avx512: false,
        };
        assert_eq!(cpu_floor_blocker(Variant::WhisperVulkan, &haswell), None);
        assert!(cpu_floor_blocker(Variant::WhisperAvx512, &haswell)
            .is_some_and(|w| w.contains("AVX-512")));
        // ORT dispatches at runtime; the GPU EP builds are not refused here.
        assert_eq!(cpu_floor_blocker(Variant::OnnxMigraphx, &haswell), None);
    }

    #[test]
    fn gpu_gating() {
        let nvidia_only = Gpus {
            nvidia: true,
            ..Default::default()
        };
        assert!(variant_gpu_available(Variant::OnnxCuda, &nvidia_only));
        assert!(!variant_gpu_available(Variant::OnnxMigraphx, &nvidia_only));
        assert!(variant_gpu_available(Variant::WhisperVulkan, &nvidia_only));

        let none = Gpus::default();
        assert!(!variant_gpu_available(Variant::OnnxCuda, &none));
        assert!(!variant_gpu_available(Variant::OnnxMigraphx, &none));
        assert!(variant_gpu_available(Variant::WhisperAvx2, &none));
    }

    #[test]
    fn detect_install_kind_classifies_package_vs_source() {
        assert_eq!(
            detect_install_kind(Path::new("/usr/lib/voxtype/voxtype-avx2")),
            InstallKind::Package
        );
        assert_eq!(
            detect_install_kind(Path::new("/usr/local/bin/voxtype")),
            InstallKind::Source
        );
        assert_eq!(
            detect_install_kind(Path::new("/home/user/.cargo/bin/voxtype")),
            InstallKind::Source
        );
    }

    #[test]
    fn recommendations_match_hardware() {
        // No GPU, AVX2 only → Whisper AVX2 + ONNX AVX2.
        let r = recommend(
            &Cpu {
                avx2: true,
                avx512: false,
            },
            &Gpus::default(),
            true,
        );
        assert_eq!(r.whisper, Variant::WhisperAvx2);
        assert_eq!(r.onnx, Some(Variant::OnnxAvx2));
        assert_eq!(r.primary, Variant::WhisperAvx2);

        // No GPU, AVX-512 → Whisper AVX-512 + ONNX AVX-512.
        let r = recommend(
            &Cpu {
                avx2: true,
                avx512: true,
            },
            &Gpus::default(),
            true,
        );
        assert_eq!(r.whisper, Variant::WhisperAvx512);
        assert_eq!(r.onnx, Some(Variant::OnnxAvx512));

        // NVIDIA + AVX-512 → Whisper Vulkan + ONNX CUDA.
        let r = recommend(
            &Cpu {
                avx2: true,
                avx512: true,
            },
            &Gpus {
                nvidia: true,
                ..Default::default()
            },
            true,
        );
        assert_eq!(r.whisper, Variant::WhisperVulkan);
        assert_eq!(r.onnx, Some(Variant::OnnxCuda));

        // NVIDIA but no AVX-512 → CUDA bundle won't load, fall back to ONNX AVX2.
        let r = recommend(
            &Cpu {
                avx2: true,
                avx512: false,
            },
            &Gpus {
                nvidia: true,
                ..Default::default()
            },
            true,
        );
        assert_eq!(r.whisper, Variant::WhisperVulkan);
        assert_eq!(r.onnx, Some(Variant::OnnxAvx2));

        // AMD + AVX-512 → Vulkan for Whisper, AVX-512 (not MIGraphX) for ONNX.
        let r = recommend(
            &Cpu {
                avx2: true,
                avx512: true,
            },
            &Gpus {
                amd: true,
                ..Default::default()
            },
            true,
        );
        assert_eq!(r.whisper, Variant::WhisperVulkan);
        assert_eq!(r.onnx, Some(Variant::OnnxAvx512));

        // Intel GPU + AVX2 → Vulkan for Whisper (#744).
        let r = recommend(
            &Cpu {
                avx2: true,
                avx512: false,
            },
            &Gpus {
                intel: true,
                ..Default::default()
            },
            true,
        );
        assert_eq!(r.whisper, Variant::WhisperVulkan);
        assert_eq!(r.onnx, Some(Variant::OnnxAvx2));
    }

    #[cfg(target_arch = "x86_64")]
    fn no_avx2() -> Cpu {
        Cpu {
            avx2: false,
            avx512: false,
        }
    }

    /// Ivy Bridge and older: `info variants` used to recommend the AVX2,
    /// ONNX (AVX2) and, with a GPU, Vulkan builds, all of which SIGILL there.
    #[test]
    #[cfg(target_arch = "x86_64")]
    fn no_avx2_recommends_baseline_without_a_gpu() {
        let none = Gpus::default();
        let r = recommend(&no_avx2(), &none, true);
        assert_eq!(r.whisper, Variant::WhisperBaseline);
        assert_eq!(r.primary, Variant::WhisperBaseline);
        assert_eq!(r.onnx, None);
        assert!(!r.whisper_reason.contains("not installed"));
        assert!(r.onnx_reason.contains("AVX2"), "{}", r.onnx_reason);

        // Not installed: still the baseline, and the reason says so.
        let r = recommend(&no_avx2(), &none, false);
        assert_eq!(r.whisper, Variant::WhisperBaseline);
        assert_eq!(r.onnx, None);
        assert!(
            r.whisper_reason.contains("not installed"),
            "{}",
            r.whisper_reason
        );
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn no_avx2_never_recommends_vulkan_or_onnx_with_a_gpu() {
        for gpus in [
            Gpus {
                nvidia: true,
                ..Default::default()
            },
            Gpus {
                amd: true,
                ..Default::default()
            },
            Gpus {
                intel: true,
                ..Default::default()
            },
        ] {
            for baseline_installed in [true, false] {
                let r = recommend(&no_avx2(), &gpus, baseline_installed);
                assert_eq!(r.whisper, Variant::WhisperBaseline, "{gpus:?}");
                assert_eq!(r.onnx, None, "{gpus:?}");
                assert!(
                    r.whisper_reason.contains("Vulkan build needs AVX2"),
                    "{}",
                    r.whisper_reason
                );
                assert_eq!(
                    r.whisper_reason.contains("not installed"),
                    !baseline_installed,
                    "{}",
                    r.whisper_reason
                );
                // Whatever is recommended must be a build that runs here.
                assert!(variant_runs_on_cpu(r.whisper, &no_avx2()));
                assert_eq!(cpu_floor_blocker(r.whisper, &no_avx2()), None);
            }
        }
    }

    /// The answers for AVX2 machines do not depend on the baseline being
    /// installed.
    #[test]
    fn avx2_answers_ignore_baseline_presence() {
        for avx512 in [false, true] {
            for nvidia in [false, true] {
                let cpu = Cpu { avx2: true, avx512 };
                let gpus = Gpus {
                    nvidia,
                    ..Default::default()
                };
                let a = recommend(&cpu, &gpus, true);
                let b = recommend(&cpu, &gpus, false);
                assert_eq!(a.whisper, b.whisper);
                assert_eq!(a.onnx, b.onnx);
                assert_ne!(a.whisper, Variant::WhisperBaseline);
                assert!(a.onnx.is_some());
            }
        }
    }

    #[test]
    fn inventory_runs_without_panicking() {
        let inv = inventory();
        assert!(matches!(
            inv.install_kind,
            InstallKind::Package | InstallKind::Source
        ));
        let _ = inv.recommendation;
    }

    #[test]
    fn packaged_onnx_variants_include_openvino_engine() {
        assert!(Variant::OnnxAvx2.supports_engine("openvino"));
        assert!(Variant::OnnxAvx512.supports_engine("openvino"));
        assert!(!Variant::WhisperAvx2.supports_engine("openvino"));
    }

    /// Regression test for #383: `compiled_features()` previously omitted
    /// the six ONNX engines and `ml-diarization`. The bug was visible to
    /// users in `voxtype info variants` and the TUI inventory panes, and
    /// caused the source-build engine validator to spuriously warn about
    /// engines that were actually compiled in.
    ///
    /// This test asserts the contract: every Cargo feature checked below
    /// must appear in the returned vec when its `cfg!` is true at test
    /// compile time. CI runs the test under several feature sets so a
    /// future omission shows up immediately.
    #[test]
    fn compiled_features_enumerates_all_optional_features() {
        let f = compiled_features();
        macro_rules! require_feature_listed {
            ($name:literal) => {
                if cfg!(feature = $name) {
                    assert!(
                        f.contains(&$name),
                        "compiled_features() omitted `{}` (regression of #383); \
                         add the corresponding `if cfg!(feature = \"{}\")` arm",
                        $name,
                        $name
                    );
                }
            };
        }
        require_feature_listed!("parakeet");
        require_feature_listed!("moonshine");
        require_feature_listed!("sensevoice");
        require_feature_listed!("paraformer");
        require_feature_listed!("dolphin");
        require_feature_listed!("omnilingual");
        require_feature_listed!("cohere");
        if cfg!(feature = "openvino-whisper") {
            assert!(f.contains(&"openvino"));
        }
        require_feature_listed!("ml-diarization");
        require_feature_listed!("gpu-vulkan");
        require_feature_listed!("gpu-cuda");
        require_feature_listed!("gpu-hipblas");
        require_feature_listed!("gpu-metal");
        require_feature_listed!("osd-native");
        require_feature_listed!("osd-gtk4");
    }

    /// #633: the loader names every unmet symbol version; the highest is the
    /// one the user actually needs, and that is what the error should quote.
    #[test]
    fn required_glibc_picks_the_highest_version() {
        let stderr = "voxtype: /lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.38' not found (required by voxtype)\n\
                      voxtype: /lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.39' not found (required by voxtype)\n";
        assert_eq!(required_glibc_from_stderr(stderr).as_deref(), Some("2.39"));
    }

    #[test]
    fn required_glibc_compares_numerically_not_lexically() {
        // 2.9 must not beat 2.34 the way string ordering would.
        let stderr = "version `GLIBC_2.9' not found\nversion `GLIBC_2.34' not found\n";
        assert_eq!(required_glibc_from_stderr(stderr).as_deref(), Some("2.34"));
    }

    #[test]
    fn required_glibc_absent_for_unrelated_failures() {
        assert_eq!(required_glibc_from_stderr("Segmentation fault"), None);
        assert_eq!(required_glibc_from_stderr(""), None);
    }

    /// A binary that cannot execute must be refused, and the refusal must say
    /// the current binary is untouched — the old behaviour reported success
    /// and left the CLI unusable.
    #[test]
    fn verify_binary_runs_rejects_a_non_executable() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("voxtype-broken");
        std::fs::write(&path, b"not a binary").unwrap();
        let err = verify_binary_runs(&path).unwrap_err().to_string();
        assert!(
            err.contains("Leaving the current binary active"),
            "refusal must state the active binary is unchanged, got: {err}"
        );
    }

    /// The happy path must stay cheap and quiet: anything that runs and exits
    /// zero is accepted.
    ///
    /// The probe target is written here rather than borrowed from the system
    /// (`/bin/true` and friends): the Nix build sandbox has almost no
    /// filesystem, and a test that assumes one fails there for reasons that
    /// have nothing to do with the code under test. The script ignores its
    /// arguments, so it works under any `/bin/sh`, dash included.
    #[test]
    fn verify_binary_runs_accepts_a_working_binary() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("voxtype-fake");
        crate::test_support::write_script(&path, "#!/bin/sh\nexit 0\n");

        assert!(
            verify_binary_runs(&path).is_ok(),
            "a binary that exits zero must be accepted"
        );
    }

    /// Regression test for #443: when `install_active_binary` is called
    /// with the top-level alias path (`/usr/lib/voxtype/voxtype-onnx-migraphx`,
    /// itself a symlink into `migraphx/`), `needs_wrapper` must come out
    /// true regardless of whether `fs::canonicalize` succeeded — the
    /// basename alone is enough signal because the variant set is closed.
    /// Earlier implementation derived `needs_wrapper` from the canonical
    /// parent dir; on canonicalize failure that fell back to the raw
    /// `/usr/lib/voxtype/` parent and emitted a symlink instead of the
    /// wrapper, silently breaking ORT EP loading.
    #[test]
    fn wrapper_decision_uses_basename_not_canonical_parent() {
        // Constructed paths that don't exist on disk in the test runner,
        // so `fs::canonicalize` will fail — exactly the bug scenario.
        for variant in [
            "voxtype-onnx-cuda-12",
            "voxtype-onnx-cuda-13",
            "voxtype-onnx-migraphx",
        ] {
            let path = std::path::Path::new("/nonexistent/usr/lib/voxtype").join(variant);
            let basename = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            assert!(
                VARIANTS_NEEDING_WRAPPER.contains(&basename),
                "variant {} should be in the wrapper list",
                variant
            );
            assert!(
                variant_subdir(basename).is_some(),
                "variant {} should have a subdir mapping",
                variant
            );
        }
    }

    /// Variants without ORT EP `.so` companions (Whisper avx2/avx512/vulkan,
    /// ONNX CPU variants) should NOT get a wrapper — plain symlink works
    /// because there's no argv[0]-relative library lookup involved.
    #[test]
    fn wrapper_skipped_for_non_ep_variants() {
        for variant in [
            "voxtype-avx2",
            "voxtype-avx512",
            "voxtype-vulkan",
            "voxtype-onnx-avx2",
            "voxtype-onnx-avx512",
        ] {
            assert!(
                !VARIANTS_NEEDING_WRAPPER.contains(&variant),
                "variant {} should NOT need a wrapper",
                variant
            );
            assert!(
                variant_subdir(variant).is_none(),
                "variant {} should have no subdir mapping",
                variant
            );
        }
    }

    /// The canonical-path fallback (used when fs::canonicalize fails)
    /// should reconstruct `/usr/lib/voxtype/<subdir>/<basename>` for
    /// wrapper variants. This guarantees the wrapper writes the correct
    /// `exec` target even when the top-level alias symlink is broken or
    /// otherwise unresolvable.
    #[test]
    fn variant_subdir_reconstructs_expected_path() {
        let cases = [
            ("voxtype-onnx-cuda-12", "cuda-12"),
            ("voxtype-onnx-cuda-13", "cuda-13"),
            ("voxtype-onnx-migraphx", "migraphx"),
        ];
        for (basename, expected_sub) in cases {
            assert_eq!(
                variant_subdir(basename),
                Some(expected_sub),
                "basename {} should map to subdir {}",
                basename,
                expected_sub
            );
        }
        assert_eq!(variant_subdir("voxtype-avx2"), None);
        assert_eq!(variant_subdir("voxtype-vulkan"), None);
        assert_eq!(variant_subdir(""), None);
    }

    #[test]
    // running_binary_path reads /proc, which only exists on Linux.
    #[cfg(target_os = "linux")]
    fn running_variant_reads_the_live_process_not_the_symlink() {
        // Our own pid: /proc/self/exe is the test harness, which is not a
        // packaged variant, so this must be None rather than falling back to
        // whatever /usr/bin/voxtype happens to point at.
        let me = std::process::id() as i32;
        assert!(
            running_binary_path(me).is_some(),
            "/proc should be readable"
        );
        assert_eq!(running_variant(me), None);
    }

    #[test]
    fn running_variant_is_none_for_a_dead_pid() {
        // Reserved-but-unused pid space: no /proc entry, so no answer. The
        // point is that it declines rather than guessing from the symlink.
        assert_eq!(running_binary_path(-1), None);
        assert_eq!(running_variant(-1), None);
    }

    #[test]
    fn variant_names_round_trip_through_from_binary_name() {
        // running_variant maps a /proc basename back to a Variant, so every
        // variant's own binary name has to resolve.
        for v in Variant::ALL {
            assert_eq!(
                Variant::from_binary_name(v.binary_name()),
                Some(*v),
                "{} did not round-trip",
                v.binary_name()
            );
        }
    }
}
