//! Parakeet/ONNX backend management.
//!
//! User-facing wrapper around [`super::binary`] for the legacy
//! `voxtype setup onnx`/`voxtype setup parakeet` CLI.

use super::binary::{self, EngineFamily, Variant};

/// Parakeet backend variants exposed to existing callers (status formatting,
/// CLI dispatch). Each maps to one [`Variant`] in the `Onnx` family.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParakeetBackend {
    Avx2,
    Avx512,
    /// CUDA 12.x (NVIDIA, ort built against libcudart.so.12)
    Cuda12,
    /// CUDA 13.x (NVIDIA, ort built against libcudart.so.13, requires driver 580+)
    Cuda13,
    /// Unversioned CUDA binary (source-built or pre-0.7.0).
    Cuda,
    Migraphx,
    /// Custom binary (source-compiled without specific suffix)
    Custom,
}

impl ParakeetBackend {
    fn variant(self) -> Variant {
        match self {
            ParakeetBackend::Avx2 => Variant::OnnxAvx2,
            ParakeetBackend::Avx512 => Variant::OnnxAvx512,
            ParakeetBackend::Cuda12 => Variant::OnnxCuda12,
            ParakeetBackend::Cuda13 => Variant::OnnxCuda13,
            ParakeetBackend::Cuda => Variant::OnnxCuda,
            ParakeetBackend::Migraphx => Variant::OnnxMigraphx,
            ParakeetBackend::Custom => Variant::OnnxNative,
        }
    }

    fn from_variant(v: Variant) -> Option<Self> {
        match v {
            Variant::OnnxAvx2 => Some(ParakeetBackend::Avx2),
            Variant::OnnxAvx512 => Some(ParakeetBackend::Avx512),
            Variant::OnnxCuda12 => Some(ParakeetBackend::Cuda12),
            Variant::OnnxCuda13 => Some(ParakeetBackend::Cuda13),
            Variant::OnnxCuda => Some(ParakeetBackend::Cuda),
            Variant::OnnxMigraphx => Some(ParakeetBackend::Migraphx),
            Variant::OnnxNative => Some(ParakeetBackend::Custom),
            _ => None,
        }
    }

    pub fn display_name(&self) -> &'static str {
        self.variant().display()
    }

    #[cfg(test)]
    fn whisper_equivalent(&self) -> Variant {
        match self {
            ParakeetBackend::Avx2 => Variant::WhisperAvx2,
            ParakeetBackend::Avx512 => Variant::WhisperAvx512,
            // GPU users get Vulkan as the closest Whisper equivalent.
            ParakeetBackend::Cuda12
            | ParakeetBackend::Cuda13
            | ParakeetBackend::Cuda
            | ParakeetBackend::Migraphx => Variant::WhisperVulkan,
            ParakeetBackend::Custom => Variant::WhisperNative,
        }
    }
}

/// True if the active variant is in the ONNX family.
pub fn is_parakeet_active() -> bool {
    binary::active_variant()
        .map(|v| v.family() == EngineFamily::Onnx)
        .unwrap_or(false)
}

pub fn detect_current_parakeet_backend() -> Option<ParakeetBackend> {
    ParakeetBackend::from_variant(binary::active_variant()?)
}

pub fn detect_available_backends() -> Vec<ParakeetBackend> {
    binary::enumerate_installed()
        .into_iter()
        .filter_map(ParakeetBackend::from_variant)
        .collect()
}

#[cfg(test)]
fn pick_best_backend(
    statuses: &[binary::VariantStatus],
    host_cuda: Option<i32>,
) -> Option<ParakeetBackend> {
    let installed_onnx: Vec<&binary::VariantStatus> = statuses
        .iter()
        .filter(|s| s.installed && s.variant.family() == EngineFamily::Onnx)
        .collect();

    if installed_onnx.is_empty() {
        return None;
    }

    // Prefer CUDA on NVIDIA hosts. cu12 vs cu13 binaries differ only in which
    // ONNX Runtime prebuilt they bundle (libcudart.so.12 vs .13); pick the one
    // matching the host's runtime so the EP doesn't fail to register and
    // silently fall back to CPU.
    let cuda_pref: &[Variant] = match host_cuda {
        Some(13) => &[Variant::OnnxCuda13, Variant::OnnxCuda, Variant::OnnxCuda12],
        Some(12) => &[Variant::OnnxCuda12, Variant::OnnxCuda, Variant::OnnxCuda13],
        // Host CUDA detection failed; prefer cu13 since CUDA 13 is the
        // rolling-distro default. Users on cu12 can override manually.
        _ => &[Variant::OnnxCuda13, Variant::OnnxCuda12, Variant::OnnxCuda],
    };
    for v in cuda_pref {
        if let Some(status) = installed_onnx.iter().find(|s| &s.variant == v) {
            if status.runs_on_this_cpu && status.gpu_available {
                return ParakeetBackend::from_variant(*v);
            }
        }
    }

    // Then MIGraphX, then CPU-only backends.
    let preference = [
        Variant::OnnxMigraphx,
        Variant::OnnxAvx512,
        Variant::OnnxAvx2,
        Variant::OnnxNative,
    ];
    for v in preference {
        if let Some(status) = installed_onnx.iter().find(|s| s.variant == v) {
            if status.runs_on_this_cpu && status.gpu_available {
                return ParakeetBackend::from_variant(v);
            }
        }
    }
    // Fall back to whatever's installed even if the heuristic warns against it.
    installed_onnx
        .first()
        .and_then(|s| ParakeetBackend::from_variant(s.variant))
}

/// Detect the host's CUDA runtime major version by dlopen'ing libcudart.
/// Returns Some(12), Some(13), or None if CUDA isn't installed or the probe
/// fails. Used by detect_best_parakeet_backend to pick between voxtype-onnx-cuda-12
/// and voxtype-onnx-cuda-13 based on what the host can actually run.
pub fn detect_cuda_runtime_major() -> Option<i32> {
    use std::ffi::CString;
    let candidates = ["libcudart.so", "libcudart.so.13", "libcudart.so.12"];
    let handle = candidates.iter().find_map(|name| {
        let cstr = CString::new(*name).ok()?;
        let h = unsafe { libc::dlopen(cstr.as_ptr(), libc::RTLD_LAZY) };
        if h.is_null() {
            None
        } else {
            Some(h)
        }
    })?;

    let sym_name = CString::new("cudaRuntimeGetVersion").ok()?;
    let sym = unsafe { libc::dlsym(handle, sym_name.as_ptr()) };
    if sym.is_null() {
        unsafe { libc::dlclose(handle) };
        return None;
    }

    type CudaRuntimeGetVersion = unsafe extern "C" fn(*mut i32) -> i32;
    let get_version: CudaRuntimeGetVersion = unsafe { std::mem::transmute(sym) };
    let mut version: i32 = 0;
    let result = unsafe { get_version(&mut version) };
    unsafe { libc::dlclose(handle) };

    if result != 0 {
        return None;
    }
    Some(version / 1000)
}

/// How to install cuDNN, which ONNX Runtime's CUDA execution provider links
/// against (`libcudnn.so.9`) but the CUDA toolkit does not include.
pub const CUDNN_INSTALL_HINT: &str = "Install cuDNN 9:\n  \
     Arch: sudo pacman -S cudnn\n  \
     Debian/Ubuntu/Fedora: install libcudnn9-cuda-12 or libcudnn9-cuda-13 \
     (matching your voxtype-onnx-cuda variant) from NVIDIA's CUDA repository";

/// Whether `libcudnn.so.9` can be loaded the way ONNX Runtime's CUDA provider
/// will load it: through the normal library search path, or from the
/// directory of the running binary, where the provider libraries live.
pub fn cudnn_available() -> bool {
    use std::ffi::CString;
    let beside_binary = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok())
        .and_then(|exe| exe.parent().map(|dir| dir.join("libcudnn.so.9")))
        .is_some_and(|lib| lib.exists());
    if beside_binary {
        return true;
    }
    ["libcudnn.so.9", "libcudnn.so"].iter().any(|name| {
        let Ok(cstr) = CString::new(*name) else {
            return false;
        };
        let handle = unsafe { libc::dlopen(cstr.as_ptr(), libc::RTLD_LAZY) };
        if handle.is_null() {
            return false;
        }
        unsafe { libc::dlclose(handle) };
        true
    })
}

/// Check for cuDNN before registering the CUDA execution provider. Without
/// it ONNX Runtime prints a raw "libcudnn.so.9: cannot open shared object
/// file" and silently runs on CPU; this says so plainly, once per process,
/// with the fix. Returns whether the CUDA provider can load.
pub fn cudnn_present_or_warn() -> bool {
    static WARNED: std::sync::Once = std::sync::Once::new();
    let present = cudnn_available();
    if !present {
        WARNED.call_once(|| {
            tracing::error!(
                "CUDA is installed but cuDNN (libcudnn.so.9) is missing, so the CUDA \
                 execution provider cannot load: falling back to CPU. {}",
                CUDNN_INSTALL_HINT
            );
        });
    }
    present
}

pub fn show_status() {
    println!("=== Voxtype 2.0 Single-Binary Backend Status ===\n");
    println!("Voxtype 2.0 runs as a single unified binary using native GGUF and Whisper models.");
    println!("ONNX Runtime engines and multi-binary variant switching were removed in 2.0.");
    println!();

    let legacy = super::legacy_cleanup::inspect(&super::legacy_cleanup::SystemPaths::live());
    if legacy.is_empty() {
        println!("No leftover 1.x ONNX/multi-binary artifacts found.");
    } else {
        println!(
            "Leftover 1.x multi-binary/shim artifacts detected ({}):",
            legacy.artifacts.len()
        );
        for item in &legacy.artifacts {
            println!("  - {}", item.detail);
        }
        println!("\nClean up with: voxtype setup migrate --cleanup-binaries");
    }

    println!("\nTo switch to native Parakeet GGUF or migrate 1.x ONNX configs:");
    println!("  voxtype setup migrate");
    println!("  voxtype config set engine parakeet");
}

pub fn enable() -> anyhow::Result<()> {
    anyhow::bail!(
        "`voxtype setup onnx --enable` is retired in voxtype 2.0.\n\
         ONNX Runtime was removed in favor of native GGUF inference built into the single voxtype binary.\n\
         Run `voxtype setup migrate` to upgrade an ONNX config to 2.0 GGUF, or `voxtype config set engine parakeet`."
    )
}

pub fn disable() -> anyhow::Result<()> {
    println!(
        "`voxtype setup onnx --disable` is retired in voxtype 2.0 (there is no ONNX binary to switch off)."
    );
    println!("To switch your configured engine to Whisper:");
    println!("  voxtype config set engine whisper");
    let legacy = super::legacy_cleanup::inspect(&super::legacy_cleanup::SystemPaths::live());
    if !legacy.is_empty() {
        println!(
            "\nFound {} leftover 1.x artifact(s); clean them up with: voxtype setup migrate --cleanup-binaries",
            legacy.artifacts.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parakeet_backend_round_trip() {
        for b in [
            ParakeetBackend::Avx2,
            ParakeetBackend::Avx512,
            ParakeetBackend::Cuda12,
            ParakeetBackend::Cuda13,
            ParakeetBackend::Cuda,
            ParakeetBackend::Migraphx,
            ParakeetBackend::Custom,
        ] {
            assert_eq!(ParakeetBackend::from_variant(b.variant()), Some(b));
        }
    }

    #[test]
    fn parakeet_backend_binary_names() {
        assert_eq!(
            ParakeetBackend::Cuda12.variant().binary_name(),
            "voxtype-onnx-cuda-12"
        );
        assert_eq!(
            ParakeetBackend::Cuda13.variant().binary_name(),
            "voxtype-onnx-cuda-13"
        );
        assert_eq!(
            ParakeetBackend::Migraphx.variant().binary_name(),
            "voxtype-onnx-migraphx"
        );
    }

    #[test]
    fn whisper_variants_dont_resolve_to_parakeet() {
        for v in [
            Variant::WhisperAvx2,
            Variant::WhisperAvx512,
            Variant::WhisperVulkan,
            Variant::WhisperNative,
        ] {
            assert_eq!(ParakeetBackend::from_variant(v), None);
        }
    }

    #[test]
    fn whisper_equivalents_are_whisper() {
        for b in [
            ParakeetBackend::Avx2,
            ParakeetBackend::Avx512,
            ParakeetBackend::Cuda12,
            ParakeetBackend::Cuda13,
            ParakeetBackend::Cuda,
            ParakeetBackend::Migraphx,
            ParakeetBackend::Custom,
        ] {
            assert_eq!(b.whisper_equivalent().family(), EngineFamily::Whisper);
        }
    }

    /// A package layout in a tempdir with the given variant binaries present.
    fn lib_dir_with(variants: &[Variant]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for v in variants {
            std::fs::write(dir.path().join(v.binary_name()), b"").unwrap();
        }
        dir
    }

    fn statuses(
        dir: &tempfile::TempDir,
        avx512: bool,
        amd: bool,
        nvidia: bool,
    ) -> Vec<binary::VariantStatus> {
        binary::variant_statuses(
            dir.path(),
            &binary::Cpu { avx2: true, avx512 },
            &binary::Gpus {
                nvidia,
                amd,
                intel: false,
            },
            Some(Variant::WhisperAvx512),
        )
    }

    #[test]
    fn best_backend_found_from_package_layout_alone() {
        // `setup onnx --enable` run through a /usr/local wrapper: the running
        // binary is outside the package, but the package layout still holds
        // the variants the switch can target.
        let dir = lib_dir_with(&[
            Variant::WhisperAvx512,
            Variant::OnnxAvx2,
            Variant::OnnxAvx512,
            Variant::OnnxMigraphx,
        ]);
        assert_eq!(
            pick_best_backend(&statuses(&dir, true, true, false), None),
            Some(ParakeetBackend::Migraphx)
        );
    }

    #[test]
    fn best_backend_skips_gpu_variant_without_its_gpu() {
        let dir = lib_dir_with(&[
            Variant::OnnxAvx2,
            Variant::OnnxAvx512,
            Variant::OnnxMigraphx,
        ]);
        assert_eq!(
            pick_best_backend(&statuses(&dir, true, false, false), None),
            Some(ParakeetBackend::Avx512)
        );
        assert_eq!(
            pick_best_backend(&statuses(&dir, false, false, false), None),
            Some(ParakeetBackend::Avx2)
        );
    }

    #[test]
    fn best_backend_matches_host_cuda_major() {
        let dir = lib_dir_with(&[Variant::OnnxAvx2, Variant::OnnxCuda12, Variant::OnnxCuda13]);
        let s = statuses(&dir, true, false, true);
        assert_eq!(
            pick_best_backend(&s, Some(12)),
            Some(ParakeetBackend::Cuda12)
        );
        assert_eq!(
            pick_best_backend(&s, Some(13)),
            Some(ParakeetBackend::Cuda13)
        );
    }

    #[test]
    fn best_backend_none_without_onnx_binaries() {
        let dir = lib_dir_with(&[Variant::WhisperAvx2, Variant::WhisperVulkan]);
        assert_eq!(
            pick_best_backend(&statuses(&dir, true, true, true), None),
            None
        );
    }

    #[test]
    fn is_parakeet_active_does_not_panic() {
        let _ = is_parakeet_active();
    }

    #[test]
    fn detect_available_backends_does_not_panic() {
        // Smoke test only — the function walks /usr/lib/voxtype/ on
        // package installs and inspects /proc/self/exe on source builds,
        // and the count of returned backends is bounded by whatever the
        // host actually has installed (0 on a minimal CI runner, up to
        // every ParakeetBackend variant on a fully-provisioned dev box).
        // An earlier `len() <= 5` upper bound dated from before the v0.7.0
        // CUDA 12/13 split and MIGraphX rename and started failing on
        // dev boxes with the full variant set installed.
        let _ = detect_available_backends();
    }

    #[test]
    fn test_backend_enum_equality() {
        assert_eq!(ParakeetBackend::Avx2, ParakeetBackend::Avx2);
        assert_ne!(ParakeetBackend::Avx2, ParakeetBackend::Avx512);
        assert_ne!(ParakeetBackend::Avx512, ParakeetBackend::Cuda12);
        assert_ne!(ParakeetBackend::Cuda12, ParakeetBackend::Cuda13);
    }

    #[test]
    fn test_backend_clone() {
        let backend = ParakeetBackend::Cuda12;
        let cloned = backend;
        assert_eq!(backend, cloned);
    }
}
