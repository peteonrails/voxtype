#!/bin/bash
# Package voxtype for distribution
# Creates deb and rpm packages from pre-built binaries
#
# ============================================================================
# BUILD STRATEGY
# ============================================================================
# This script automatically builds three binary variants:
#
#   - AVX2:   Built in Docker (Ubuntu 22.04) for clean toolchain
#             Compatible with most CPUs from 2013+ (Haswell, Zen 1+)
#
#   - AVX512: Built locally with native optimizations
#             For modern CPUs (Zen 4+, Intel Ice Lake+)
#
#   - Vulkan: Built locally with GPU acceleration
#             May contain some AVX-512 from local toolchain (acceptable)
#             GPU users typically have modern CPUs anyway
#
# WHY DOCKER FOR AVX2?
# Building on modern CPUs (Zen 4, etc.) can leak AVX-512/GFNI instructions
# into binaries via system libstdc++, even with RUSTFLAGS set correctly.
# This causes SIGILL crashes on older CPUs. Docker with Ubuntu 22.04
# provides a clean, older toolchain without AVX-512 optimizations.
#
# MANUAL WORKFLOW (if automation fails):
#   ./scripts/build-docker.sh              # AVX2 in Docker
#   cargo build --release                  # AVX-512 locally
#   ./scripts/package.sh --skip-build      # Package existing binaries
# ============================================================================
#
# This script builds tiered CPU binaries to support different CPUs:
#   x86_64:
#     - voxtype-baseline: x86-64-v2, no AVX2 (pre-Haswell CPUs, #612)
#     - voxtype-avx2:   AVX2 (most CPUs from 2013+)
#     - voxtype-avx512: AVX-512 optimized (Zen 4+, some Intel)
#   aarch64:
#     - voxtype:        Single binary (no CPU feature tiers needed)
#
# The packages include a post-install script that detects CPU capabilities
# and creates a symlink to the appropriate binary.
#
# Requirements:
#   - fpm: gem install fpm
#   - rpmbuild (for rpm): sudo dnf install rpm-build
#   - ar, tar (for deb validation)
#   - cargo (renders the man pages via `cargo xtask man`; no voxtype build)
#
# Usage:
#   ./scripts/package.sh [options] [version]
#   ./scripts/package.sh 0.3.0
#   ./scripts/package.sh --deb-only 0.3.0
#   ./scripts/package.sh --skip-build 0.3.0
#   ./scripts/package.sh --arch aarch64 0.3.0
#
# Options:
#   --deb-only    Build only the Debian package
#   --rpm-only    Build only the RPM package
#   --skip-build  Skip building binaries (use existing)
#   --no-validate Skip package validation
#   --release N   Set package release number (default: 1)
#   --arch ARCH   Target architecture: x86_64 (default) or aarch64

set -e

# Parse options
BUILD_DEB=true
BUILD_RPM=true
SKIP_BUILD=false
VALIDATE=true
RELEASE="1"
TARGET_ARCH="${TARGET_ARCH:-x86_64}"  # Default to x86_64, allow env override

while [[ "$1" == --* ]]; do
    case "$1" in
        --deb-only)
            BUILD_RPM=false
            shift
            ;;
        --rpm-only)
            BUILD_DEB=false
            shift
            ;;
        --skip-build)
            SKIP_BUILD=true
            shift
            ;;
        --no-validate)
            VALIDATE=false
            shift
            ;;
        --release)
            RELEASE="$2"
            shift 2
            ;;
        --arch)
            TARGET_ARCH="$2"
            shift 2
            ;;
        *)
            echo "Unknown option: $1"
            exit 1
            ;;
    esac
done

# Validate architecture
case "$TARGET_ARCH" in
    x86_64|amd64)
        TARGET_ARCH="x86_64"
        DEB_ARCH="amd64"
        ;;
    aarch64|arm64)
        TARGET_ARCH="aarch64"
        DEB_ARCH="arm64"
        ;;
    *)
        echo "Error: Unsupported architecture: $TARGET_ARCH"
        echo "Supported: x86_64, aarch64"
        exit 1
        ;;
esac

VERSION="${1:-$(grep '^version' Cargo.toml | head -1 | cut -d'"' -f2)}"
RELEASE_DIR="releases/${VERSION}"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(dirname "$SCRIPT_DIR")"

cd "$PROJECT_DIR"

# Validate a .deb package
# Checks for duplicate control fields and basic structure
validate_deb() {
    local deb_file="$1"
    local tmpdir
    tmpdir=$(mktemp -d)

    # Convert to absolute path if relative
    if [[ ! "$deb_file" = /* ]]; then
        deb_file="$PROJECT_DIR/$deb_file"
    fi

    echo "  Validating $deb_file..."

    # Extract control file
    cd "$tmpdir"
    if ! ar x "$deb_file" 2>/dev/null; then
        echo "  ERROR: Failed to extract deb archive"
        rm -rf "$tmpdir"
        cd "$PROJECT_DIR"
        return 1
    fi

    if ! tar -xf control.tar.* 2>/dev/null; then
        echo "  ERROR: Failed to extract control archive"
        rm -rf "$tmpdir"
        cd "$PROJECT_DIR"
        return 1
    fi

    # Check for duplicate fields
    local duplicates
    duplicates=$(grep -E "^[A-Z][a-zA-Z-]+:" control | cut -d: -f1 | sort | uniq -d)

    if [[ -n "$duplicates" ]]; then
        echo "  ERROR: Duplicate control fields found:"
        echo "$duplicates" | sed 's/^/    - /'
        echo ""
        echo "  Control file contents:"
        cat control | sed 's/^/    /'
        rm -rf "$tmpdir"
        cd "$PROJECT_DIR"
        return 1
    fi

    # Verify required fields exist
    local required_fields=("Package" "Version" "Architecture" "Maintainer" "Description")
    for field in "${required_fields[@]}"; do
        if ! grep -q "^${field}:" control; then
            echo "  ERROR: Missing required field: $field"
            rm -rf "$tmpdir"
            cd "$PROJECT_DIR"
            return 1
        fi
    done

    rm -rf "$tmpdir"
    cd "$PROJECT_DIR"
    echo "  Validation passed"
    return 0
}

echo "=== Packaging voxtype v${VERSION} (${TARGET_ARCH}) ==="
echo ""

# Check for fpm
if ! command -v fpm &> /dev/null; then
    echo "Error: fpm is required but not installed."
    echo "Install with: gem install fpm"
    exit 1
fi

# Ensure release directory exists
mkdir -p "$RELEASE_DIR"

# Build binaries (unless --skip-build was specified)
if [[ "$SKIP_BUILD" == "false" ]]; then
    if [[ "$TARGET_ARCH" == "x86_64" ]]; then
        # =======================================================================
        # BUILD STRATEGY:
        # - AVX2:   Built in Docker (Ubuntu 22.04) to avoid toolchain contamination
        # - AVX512: Built locally with native optimizations
        # - Vulkan: Built in Docker (TrueNAS i9-9900KF) for clean binary
        #
        # All binaries for end-users are built on systems without AVX-512/GFNI
        # to ensure compatibility with Zen 3 and older CPUs.
        # =======================================================================

        # Build AVX2 baseline binary via Docker (clean toolchain, no contamination)
        if [[ ! -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx2" ]]; then
            echo "Building AVX2 baseline release via Docker..."
            echo "  Using Ubuntu 22.04 to avoid toolchain contamination"
            ./scripts/build-docker.sh
        fi

        # Build AVX-512 optimized binary locally (for Zen 4+, some Intel)
        if [[ ! -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx512" ]]; then
            echo "Building AVX-512 optimized release locally..."
            cargo clean
            cargo build --release
            cp target/release/voxtype "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx512"
            TRANSCRIBE_CMAKE_ARGS="-DTRANSCRIBE_USE_SYSTEM_BLAS=OFF -DTRANSCRIBE_X86_CONSERVATIVE=ON -DGGML_AVX=ON -DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_F16C=ON -DGGML_BMI2=ON -DGGML_AVX512=ON -DGGML_AVX512_VBMI=ON -DGGML_AVX512_VNNI=ON" \
                cargo build --release -p voxtype-gguf-worker
            cp target/release/voxtype-gguf-worker \
                "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx512.gguf-worker"
        fi

        # Build Vulkan GPU release via Docker (clean toolchain, no AVX-512/GFNI)
        # This ensures the Vulkan binary works on all CPUs including Zen 3
        if [[ ! -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-vulkan" ]]; then
            echo "Building Vulkan GPU release via Docker (TrueNAS context)..."
            echo "  This ensures no AVX-512/GFNI instructions leak into the binary."
            echo "  NOTE: This can take 30+ minutes due to shader compilation."
            ./scripts/build-docker-vulkan.sh
        fi
    else
        # aarch64: Single binary, no CPU feature tiers needed
        if [[ ! -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64" ]]; then
            echo "Building aarch64 release..."
            cargo build --release --target aarch64-unknown-linux-gnu
            cp target/aarch64-unknown-linux-gnu/release/voxtype "${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64"
            cargo build --release --target aarch64-unknown-linux-gnu -p voxtype-gguf-worker
            cp target/aarch64-unknown-linux-gnu/release/voxtype-gguf-worker \
                "${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64.gguf-worker"
        fi
    fi
else
    echo "Skipping binary build (--skip-build)"
    if [[ "$TARGET_ARCH" == "x86_64" ]]; then
        if [[ ! -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-baseline" ]]; then
            echo "Error: Binary not found: ${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-baseline"
            echo "  The baseline (pre-AVX2, #612) binary is required from 1.1.0 on."
            exit 1
        fi
        for variant in baseline avx2 avx512 vulkan onnx-avx2 onnx-avx512 onnx-cuda-12 onnx-cuda-13 onnx-migraphx; do
            worker="${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-${variant}.gguf-worker"
            if [[ ! -f "$worker" ]]; then
                echo "Error: GGUF worker not found: $worker"
                exit 1
            fi
        done
        if [[ ! -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx2" ]]; then
            echo "Error: Binary not found: ${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx2"
            exit 1
        fi
        if [[ ! -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx512" ]]; then
            echo "Error: Binary not found: ${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx512"
            exit 1
        fi
    else
        # Accept the published -cpu asset pair (Dockerfile.aarch64-cpu) as well
        # as the legacy suffixless pair written by local builds (#1204).
        if [[ -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64-cpu" ]]; then
            AARCH64_BIN="${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64-cpu"
            AARCH64_WORKER="${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64-cpu.gguf-worker"
        else
            AARCH64_BIN="${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64"
            AARCH64_WORKER="${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64.gguf-worker"
        fi
        if [[ ! -f "$AARCH64_BIN" ]]; then
            echo "Error: Binary not found: $AARCH64_BIN"
            exit 1
        fi
        if [[ ! -f "$AARCH64_WORKER" ]]; then
            echo "Error: GGUF worker not found: $AARCH64_WORKER"
            exit 1
        fi
    fi
fi

# Verify binaries don't have incorrect CPU instructions (x86_64 only)
# This catches build cache issues where AVX-512 instructions leak into AVX2/Vulkan binaries
if [[ "$TARGET_ARCH" == "x86_64" ]]; then
    echo ""
    echo "Verifying binary CPU instructions..."

    verify_no_forbidden_instructions() {
        local binary="$1"
        local name="$2"
        local mode="${3:-full}"
        if ! command -v objdump &> /dev/null; then
            echo "  Warning: objdump not found, skipping instruction verification"
            return 0
        fi
        local zmm_count avx512_count gfni_count
        # Check for GFNI instructions
        gfni_count=$(objdump -d "$binary" 2>/dev/null | grep -cE 'vgf2p8|gf2p8') || gfni_count=0
        if [[ "$mode" == "gfni-only" ]]; then
            # Main binaries carry runtime-CPUID-dispatched voxasr_x86 AVX-512/VNNI
            # kernels and were already symbol-filtered unstripped inside their
            # Dockerfiles; after strip, gate GFNI (which voxasr_x86 never emits).
            if [[ "$gfni_count" -gt 0 ]]; then
                echo "  ERROR: $name has $gfni_count GFNI instructions!"
                echo "         This binary will crash on CPUs without GFNI (e.g., Zen 3)."
                return 1
            fi
            echo "  ✓ $name: no GFNI instructions (AVX-512 verified unstripped in Docker)"
            return 0
        fi
        # Check for 512-bit zmm registers
        zmm_count=$(objdump -d "$binary" 2>/dev/null | grep -c zmm) || zmm_count=0
        # Check for AVX-512 specific instructions (can use xmm/ymm with EVEX encoding)
        # Includes: vpternlog, vpermt2, vpblendm, vpmov, vptestm, vpcompres, vpexpand,
        # vrangep, vreduce, vrndscale, vscalef, vfixup, vgetexp, vgetmant, vfpclass,
        # vpcmp (AVX-512 form), vpmull, vpmadd52, vpdp, vpopcnt, vpshld, vpshrd
        # Also check for EVEX broadcast syntax {1to4}, {1to8}, {1to16}, {z}, {k
        avx512_count=$(objdump -d "$binary" 2>/dev/null | grep -cE 'vpternlog|vpermt2|vpblendm|vptestm|vpcompres|vpexpand|vrangep|vreduce|vrndscale|vscalef|vfixup|vgetexp|vgetmant|vfpclass|vpmadd52|vpdp|vpopcnt|vpshld|vpshrd|\{1to[0-9]+\}|\{z\}|\{k[0-7]\}') || avx512_count=0
        local failed=false
        if [[ "$zmm_count" -gt 0 ]]; then
            echo "  ERROR: $name has $zmm_count AVX-512 (zmm) instructions!"
            echo "         This binary will crash on CPUs without AVX-512."
            failed=true
        fi
        if [[ "$avx512_count" -gt 0 ]]; then
            echo "  ERROR: $name has $avx512_count AVX-512 EVEX instructions!"
            echo "         This binary will crash on CPUs without AVX-512."
            failed=true
        fi
        if [[ "$gfni_count" -gt 0 ]]; then
            echo "  ERROR: $name has $gfni_count GFNI instructions!"
            echo "         This binary will crash on CPUs without GFNI (e.g., Zen 3)."
            failed=true
        fi
        if [[ "$failed" == "true" ]]; then
            echo "         The build cache was likely polluted. Try: cargo clean && re-run"
            return 1
        fi
        echo "  ✓ $name: no AVX-512 or GFNI instructions"
        return 0
    }

    verify_has_avx512() {
        local binary="$1"
        local name="$2"
        if ! command -v objdump &> /dev/null; then
            echo "  Warning: objdump not found, skipping instruction verification"
            return 0
        fi
        local zmm_count
        zmm_count=$(objdump -d "$binary" 2>/dev/null | grep -c zmm) || zmm_count=0
        if [[ "$zmm_count" -eq 0 ]]; then
            echo "  ERROR: $name has no AVX-512 (zmm) instructions!"
            echo "         This binary should be optimized for AVX-512 CPUs."
            return 1
        fi
        echo "  ✓ $name: $zmm_count AVX-512 instructions (expected)"
        return 0
    }

    VERIFY_FAILED=false

    # AVX2 binary MUST NOT have AVX-512 or GFNI instructions (strict)
    # Baseline gets the same static gate as avx2: AVX-512 must be zero. Per
    # the Dockerfile.baseline notes, ymm/FMA counts cannot be gated statically
    # (runtime-dispatched kernels); only execution on a pre-AVX2 CPU proves it.
    if ! verify_no_forbidden_instructions "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-baseline" "voxtype-baseline" "gfni-only"; then
        VERIFY_FAILED=true
    fi
    if ! verify_no_forbidden_instructions "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-baseline.gguf-worker" "voxtype-baseline GGUF worker"; then
        VERIFY_FAILED=true
    fi
    if ! verify_no_forbidden_instructions "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx2" "voxtype-avx2" "gfni-only"; then
        VERIFY_FAILED=true
    fi
    if ! verify_no_forbidden_instructions "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx2.gguf-worker" "voxtype-avx2 GGUF worker"; then
        VERIFY_FAILED=true
    fi

    # Vulkan binary MUST NOT have AVX-512 or GFNI instructions (strict)
    # Since we now build Vulkan in Docker on TrueNAS (i9-9900KF), it should be clean
    echo ""
    if ! verify_no_forbidden_instructions "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-vulkan" "voxtype-vulkan" "gfni-only"; then
        VERIFY_FAILED=true
    fi
    if ! verify_no_forbidden_instructions "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-vulkan.gguf-worker" "voxtype-vulkan GGUF worker"; then
        VERIFY_FAILED=true
    fi

    for variant in onnx-avx2 onnx-cuda-12 onnx-cuda-13 onnx-migraphx; do
        if ! verify_no_forbidden_instructions \
            "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-${variant}.gguf-worker" \
            "voxtype-${variant} GGUF worker"; then
            VERIFY_FAILED=true
        fi
    done

    # AVX512 binary SHOULD have AVX-512 instructions
    if ! verify_has_avx512 "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx512" "voxtype-avx512"; then
        VERIFY_FAILED=true
    fi
    if ! verify_has_avx512 "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx512.gguf-worker" "voxtype-avx512 GGUF worker"; then
        VERIFY_FAILED=true
    fi
    if ! verify_has_avx512 "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-onnx-avx512.gguf-worker" "voxtype-onnx-avx512 GGUF worker"; then
        VERIFY_FAILED=true
    fi

    # Vulkan linkage must match what each package location promises: CPU
    # workers for the Whisper CPU tiers, Vulkan-capable ones for the rest.
    echo ""
    for variant in baseline avx2 avx512 vulkan onnx-avx2 onnx-avx512 onnx-cuda-12 onnx-cuda-13 onnx-migraphx; do
        case "$variant" in
            baseline|avx2|avx512) linkage=--cpu-only ;;
            *) linkage=--vulkan ;;
        esac
        if ! "${SCRIPT_DIR}/verify-gguf-companion.sh" "$linkage" \
            "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-${variant}" \
            "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-${variant}.gguf-worker"; then
            VERIFY_FAILED=true
        fi
    done

    if [[ "$VERIFY_FAILED" == "true" ]]; then
        echo ""
        echo "Binary verification FAILED!"
        echo "Remove releases/${VERSION}/ and rebuild from scratch."
        exit 1
    fi
    echo ""
fi

# Run comprehensive validation (includes hash uniqueness for all binaries)
if [[ "$VALIDATE" == "true" && -x "${SCRIPT_DIR}/validate-release.sh" ]]; then
    echo "Running release validation..."
    if ! "${SCRIPT_DIR}/validate-release.sh" "$VERSION"; then
        echo ""
        echo "Release validation FAILED!"
        echo "Fix the issues above before packaging."
        exit 1
    fi
    echo ""
fi

# Create staging directory using mktemp for portability
STAGING="$(mktemp -d "${TMPDIR:-/tmp}/voxtype-package.XXXXXX")"
trap 'rm -rf "$STAGING"' EXIT
mkdir -p "$STAGING"/{usr/bin,usr/lib/voxtype,etc/voxtype,usr/lib/systemd/user,usr/share/doc/voxtype}
mkdir -p "$STAGING"/usr/share/{bash-completion/completions,zsh/site-functions,fish/vendor_completions.d}

# Copy binaries to /usr/lib/voxtype/
if [[ "$TARGET_ARCH" == "x86_64" ]]; then
    # x86_64: Tiered CPU binaries + Vulkan GPU binary (Whisper)
    cp "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-baseline" "$STAGING/usr/lib/voxtype/voxtype-baseline"
    cp "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx2" "$STAGING/usr/lib/voxtype/voxtype-avx2"
    cp "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-avx512" "$STAGING/usr/lib/voxtype/voxtype-avx512"
    cp "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-vulkan" "$STAGING/usr/lib/voxtype/voxtype-vulkan"
    chmod 755 "$STAGING/usr/lib/voxtype/voxtype-baseline"
    chmod 755 "$STAGING/usr/lib/voxtype/voxtype-avx2"
    chmod 755 "$STAGING/usr/lib/voxtype/voxtype-avx512"
    chmod 755 "$STAGING/usr/lib/voxtype/voxtype-vulkan"

    # GGUF worker companions. The application looks beside its resolved
    # executable (/proc/self/exe) for voxtype-gguf-worker-<variant>, where
    # <variant> is the executable name minus "voxtype-", then for the generic
    # voxtype-gguf-worker. Install the v2-floor CPU worker under the generic
    # name so every packaged x86_64 system can start it, and each variant's own
    # worker under its variant name: the CPU-tier workers for avx2/avx512, and
    # Vulkan-capable workers for vulkan and every ONNX variant. setup gpu
    # --enable's symlinks resolve to the real binary, so they select the same
    # worker. The baseline binary uses the generic worker (it is the same file).
    install_gguf_worker() {
        local variant="$1"      # release-asset variant, e.g. onnx-avx2
        local dest="$2"         # directory under $STAGING/usr/lib/voxtype
        install -Dm755 \
            "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-${variant}.gguf-worker" \
            "${dest}/voxtype-gguf-worker-${variant}"
    }
    install -Dm755 \
        "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-baseline.gguf-worker" \
        "$STAGING/usr/lib/voxtype/voxtype-gguf-worker"
    install_gguf_worker avx2 "$STAGING/usr/lib/voxtype"
    install_gguf_worker avx512 "$STAGING/usr/lib/voxtype"
    install_gguf_worker vulkan "$STAGING/usr/lib/voxtype"

    # x86_64: ONNX binaries (Parakeet + Moonshine engines via ONNX Runtime)
    if [[ -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-onnx-avx2" ]]; then
        cp "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-onnx-avx2" "$STAGING/usr/lib/voxtype/voxtype-onnx-avx2"
        chmod 755 "$STAGING/usr/lib/voxtype/voxtype-onnx-avx2"
        install_gguf_worker onnx-avx2 "$STAGING/usr/lib/voxtype"
    fi
    if [[ -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-onnx-avx512" ]]; then
        cp "${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-onnx-avx512" "$STAGING/usr/lib/voxtype/voxtype-onnx-avx512"
        chmod 755 "$STAGING/usr/lib/voxtype/voxtype-onnx-avx512"
        install_gguf_worker onnx-avx512 "$STAGING/usr/lib/voxtype"
    fi
    # GPU-accelerated ONNX binaries each live in their own subdirectory
    # alongside the companion shared libs they dlopen at runtime.
    # ort 2.0.0-rc.12's CUDA/MIGraphX EPs dlopen libonnxruntime_providers_*.so
    # and libonnxruntime_providers_shared.so based on the binary's own
    # /proc/self/exe location; if they aren't co-located, EP registration
    # fails and ort silently falls back to CPU.
    #
    # User-facing names at /usr/lib/voxtype/voxtype-onnx-* are symlinks into
    # these subdirs. /proc/self/exe resolves the real path, so the .so files
    # are found correctly even when invoked through a symlink.
    install_onnx_gpu_variant() {
        local variant="$1"      # cuda-12, cuda-13, migraphx
        local ep_lib="$2"       # cuda or migraphx
        # When set, $3 is the libonnxruntime.so.X.Y.Z basename the variant
        # bundles alongside the binary. The cuda-13 build links ORT
        # dynamically (load-dynamic) because Microsoft's prebuilt is the
        # only ORT 1.24.4 build that ships Blackwell sm_120 kernels, and
        # Microsoft only distributes .so (no .a). cuda-12 and migraphx
        # keep their static-linked layouts; pass empty for those.
        local libort_versioned="${3:-}"
        local src="${RELEASE_DIR}/voxtype-${VERSION}-linux-x86_64-onnx-${variant}"
        if [[ ! -f "$src" ]]; then
            return 0
        fi
        local subdir="$STAGING/usr/lib/voxtype/${variant}"
        mkdir -p "$subdir"
        cp "$src" "$subdir/voxtype-onnx-${variant}"
        chmod 755 "$subdir/voxtype-onnx-${variant}"
        # current_exe() resolves into this provider directory, so the
        # variant's Vulkan-capable worker sits beside the binary. Keep the
        # generic CPU worker reachable there too, without duplicating it.
        install_gguf_worker "onnx-${variant}" "$subdir"
        ln -sf ../voxtype-gguf-worker "$subdir/voxtype-gguf-worker"
        cp "${src}.libonnxruntime_providers_${ep_lib}.so" \
            "$subdir/libonnxruntime_providers_${ep_lib}.so"
        cp "${src}.libonnxruntime_providers_shared.so" \
            "$subdir/libonnxruntime_providers_shared.so"
        if [[ -n "$libort_versioned" ]]; then
            # Real file + symlink. ort/load-dynamic dlopens the unversioned
            # name (`libonnxruntime.so`) relative to /proc/self/exe (see
            # ort src/lib.rs:96-109); the SONAME symlink lets that resolve
            # without env vars or RPATH plumbing.
            cp "${src}.${libort_versioned}" "$subdir/${libort_versioned}"
            ln -sf "${libort_versioned}" "$subdir/libonnxruntime.so"
        fi
        # Convenience symlink at the top level so existing tooling (the
        # voxtype-wrapper.sh, voxtype setup gpu, ParakeetBackend detection)
        # finds the binary by its short name.
        ln -sf "${variant}/voxtype-onnx-${variant}" \
            "$STAGING/usr/lib/voxtype/voxtype-onnx-${variant}"
    }
    install_onnx_gpu_variant cuda-12 cuda
    install_onnx_gpu_variant cuda-13 cuda libonnxruntime.so.1.24.4
    install_onnx_gpu_variant migraphx migraphx
    # Legacy compat symlink for users with scripts referencing the old
    # voxtype-onnx-rocm name. The AMD GPU EP changed from ROCm to MIGraphX
    # in v0.7.0; ship one release with both names. Drop in v0.8.0.
    if [[ -L "$STAGING/usr/lib/voxtype/voxtype-onnx-migraphx" ]]; then
        ln -sf migraphx/voxtype-onnx-migraphx "$STAGING/usr/lib/voxtype/voxtype-onnx-rocm"
    fi

    # Install wrapper script as /usr/bin/voxtype
    cp "${SCRIPT_DIR}/voxtype-wrapper.sh" "$STAGING/usr/bin/voxtype"
    chmod 755 "$STAGING/usr/bin/voxtype"
else
    # aarch64: Single binary (prefer published -cpu pair if present, #1204)
    AARCH64_BIN="${AARCH64_BIN:-${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64}"
    AARCH64_WORKER="${AARCH64_WORKER:-${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64.gguf-worker}"
    if [[ ! -f "$AARCH64_BIN" && -f "${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64-cpu" ]]; then
        AARCH64_BIN="${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64-cpu"
        AARCH64_WORKER="${RELEASE_DIR}/voxtype-${VERSION}-linux-aarch64-cpu.gguf-worker"
    fi
    cp "$AARCH64_BIN" "$STAGING/usr/lib/voxtype/voxtype"
    chmod 755 "$STAGING/usr/lib/voxtype/voxtype"

    install -Dm755 \
        "$AARCH64_WORKER" \
        "$STAGING/usr/lib/voxtype/voxtype-gguf-worker"

    # Install wrapper script as /usr/bin/voxtype
    cp "${SCRIPT_DIR}/voxtype-wrapper.sh" "$STAGING/usr/bin/voxtype"
    chmod 755 "$STAGING/usr/bin/voxtype"
fi
# OSD frontends and the audio-bridge sidecar. Dockerfile.onnx builds these
# four alongside the onnx-avx2 binary and they ship as their own release
# assets, but until v0.7.6 the deb/rpm never installed them, so
# `voxtype setup quickshell` could not find the bridge and the OSD stayed
# empty for package users (#488). Layout mirrors the voxtype-bin AUR
# package, which had it right.
#
# The voxtype-osd launcher probes its own parent directory, so it finds
# voxtype-osd-gtk4 and voxtype-osd-quickshell in /usr/lib/voxtype without
# them being on PATH. Only the launcher gets a /usr/bin symlink.
install_companion_binary() {
    local asset="$1"        # release-asset suffix, e.g. osd-gtk4
    local dest="$2"         # absolute path under $STAGING
    local src="${RELEASE_DIR}/voxtype-${VERSION}-linux-${TARGET_ARCH}-${asset}"
    if [[ ! -f "$src" ]]; then
        echo "  warning: ${src##*/} not found, skipping" >&2
        return 0
    fi
    install -Dm755 "$src" "$dest"
}
install_companion_binary osd "$STAGING/usr/lib/voxtype/voxtype-osd"
install_companion_binary osd-gtk4 "$STAGING/usr/lib/voxtype/voxtype-osd-gtk4"
# The meeting window for desktops without Quickshell. `voxtype meeting view`
# finds it beside the running binary, like the OSD launcher finds its
# frontends, and only uses it when libgtk-4 loads.
install_companion_binary meetings-gtk4 "$STAGING/usr/lib/voxtype/voxtype-meetings-gtk4"
install_companion_binary osd-quickshell "$STAGING/usr/lib/voxtype/voxtype-osd-quickshell"
if [[ -f "$STAGING/usr/lib/voxtype/voxtype-osd" ]]; then
    ln -sf /usr/lib/voxtype/voxtype-osd "$STAGING/usr/bin/voxtype-osd"
fi
# Native messaging host for the meeting speaker browser extension: a host
# manifest cannot pass arguments, so this wrapper runs `voxtype meeting
# speaker-host`.
install -Dm755 packaging/scripts/meeting-speaker-host \
    "$STAGING/usr/lib/voxtype/meeting-speaker-host"

# voxtype-audio-bridge: NDJSON sidecar that streams audio levels over a
# UNIX socket to the Quickshell OSD. Lives in /usr/bin because the
# quickshell launcher exec's it directly by basename.
install_companion_binary audio-bridge "$STAGING/usr/bin/voxtype-audio-bridge"

cp config/default.toml "$STAGING/etc/voxtype/config.toml"
cp packaging/systemd/voxtype.service "$STAGING/usr/lib/systemd/user/"
cp README.md "$STAGING/usr/share/doc/voxtype/"
cp LICENSE "$STAGING/usr/share/doc/voxtype/"
cp THIRD_PARTY.md "$STAGING/usr/share/doc/voxtype/"

# Quickshell QML tree. The voxtype-osd-quickshell launcher probes this
# location after the user/runtime paths, so users can opt in via
# [osd] frontend = "quickshell" without installing the QML files
# themselves. Only checked-in tree files are copied (no .git, no dotfiles,
# no editor temp files).
if [[ -d quickshell ]]; then
    mkdir -p "$STAGING/usr/share/voxtype/quickshell"
    # Use tar with --exclude to mirror the existing copy style while
    # filtering out repo cruft. Note: -C from the source dir keeps the
    # tar paths relative.
    tar -cf - \
        --exclude='.git' \
        --exclude='.gitignore' \
        --exclude='.*.swp' \
        --exclude='*~' \
        --exclude='.DS_Store' \
        -C quickshell . | tar -xf - -C "$STAGING/usr/share/voxtype/quickshell"
    # Ensure world-readable; QML files don't need execute bits.
    find "$STAGING/usr/share/voxtype/quickshell" -type f -exec chmod 644 {} \;
    find "$STAGING/usr/share/voxtype/quickshell" -type d -exec chmod 755 {} \;
fi

# Omarchy Settings plugin, in the versioned layout that `voxtype setup
# omarchy` links into ~/.config/omarchy/plugins. The AUR PKGBUILD calls the
# same script, so every package ships the same tree. The manifest version
# names the QML directory, so it has to match the release: a stale one would
# ship the new QML under an old path and Omarchy would keep its cached copy.
"$SCRIPT_DIR/stage-omarchy-plugin.sh" "$PROJECT_DIR/omarchy-plugin" "$STAGING/usr/share/voxtype/omarchy-plugin"
PLUGIN_VERSION=$(sed -n 's/^[[:space:]]*"version"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    "$STAGING/usr/share/voxtype/omarchy-plugin/io.voxtype.settings/manifest.json")
if [[ "$PLUGIN_VERSION" != "$VERSION" ]]; then
    echo "Error: omarchy-plugin/manifest.json version is '$PLUGIN_VERSION', expected '$VERSION'."
    echo "Bump it together with Cargo.toml."
    exit 1
fi

# The source RPM spec and Debian source package are what COPR and other
# from-source builds use. Nothing exercised them, so both sat at 0.4.2 for a
# year without the OSD. Their versions cannot carry the -rcN suffix, so
# compare the release part.
SPEC_VERSION=$(sed -n 's/^Version:[[:space:]]*//p' "$PROJECT_DIR/packaging/rpm/voxtype.spec")
if [[ "$SPEC_VERSION" != "${VERSION%%-*}" ]]; then
    echo "Error: packaging/rpm/voxtype.spec Version is '$SPEC_VERSION', expected '${VERSION%%-*}'."
    echo "Bump it together with Cargo.toml, and add a %changelog entry."
    exit 1
fi
DEB_SOURCE_VERSION=$(sed -n '1s/^voxtype (\([^-)]*\).*/\1/p' "$PROJECT_DIR/packaging/debian/changelog")
if [[ "$DEB_SOURCE_VERSION" != "${VERSION%%-*}" ]]; then
    echo "Error: packaging/debian/changelog is at '$DEB_SOURCE_VERSION', expected '${VERSION%%-*}'."
    echo "Add a changelog entry for the release together with the Cargo.toml bump."
    exit 1
fi

# OSD style packages and recipes. The style resolver searches
# /usr/share/voxtype/osd/<name> after the user paths, so shipping the
# examples gives `[osd] style = "<name>"` something to resolve out of the
# box while still letting a user copy shadow it.
if [[ -d examples/osd-packages ]]; then
    mkdir -p "$STAGING/usr/share/voxtype/osd"
    tar -cf - \
        --exclude='.git' \
        --exclude='.gitignore' \
        --exclude='.*.swp' \
        --exclude='*~' \
        --exclude='.DS_Store' \
        -C examples/osd-packages . | tar -xf - -C "$STAGING/usr/share/voxtype/osd"
    find "$STAGING/usr/share/voxtype/osd" -type f -exec chmod 644 {} \;
    find "$STAGING/usr/share/voxtype/osd" -type d -exec chmod 755 {} \;
fi
if [[ -d examples/osd-recipes ]]; then
    mkdir -p "$STAGING/usr/share/voxtype/osd-recipes"
    tar -cf - \
        --exclude='.git' \
        --exclude='.gitignore' \
        --exclude='.*.swp' \
        --exclude='*~' \
        --exclude='.DS_Store' \
        -C examples/osd-recipes . | tar -xf - -C "$STAGING/usr/share/voxtype/osd-recipes"
    find "$STAGING/usr/share/voxtype/osd-recipes" -type f -exec chmod 644 {} \;
    find "$STAGING/usr/share/voxtype/osd-recipes" -type d -exec chmod 755 {} \;
fi
# Meeting speaker browser extension, unpacked. `voxtype setup
# browser-extension` points Chrome's "Load unpacked" here; the manifest's
# key gives this copy the ID the native host manifest allows.
if [[ -d browser-extension/extension ]]; then
    mkdir -p "$STAGING/usr/share/voxtype/browser-extension"
    tar -cf - \
        --exclude='.git' \
        --exclude='.gitignore' \
        --exclude='.*.swp' \
        --exclude='*~' \
        --exclude='.DS_Store' \
        -C browser-extension/extension . | tar -xf - -C "$STAGING/usr/share/voxtype/browser-extension"
    find "$STAGING/usr/share/voxtype/browser-extension" -type f -exec chmod 644 {} \;
    find "$STAGING/usr/share/voxtype/browser-extension" -type d -exec chmod 755 {} \;
fi

# Shell completions (must be world-readable for non-root users)
cp packaging/completions/voxtype.bash "$STAGING/usr/share/bash-completion/completions/voxtype"
cp packaging/completions/voxtype.zsh "$STAGING/usr/share/zsh/site-functions/_voxtype"
cp packaging/completions/voxtype.fish "$STAGING/usr/share/fish/vendor_completions.d/voxtype.fish"
chmod 644 "$STAGING/usr/share/bash-completion/completions/voxtype"
chmod 644 "$STAGING/usr/share/zsh/site-functions/_voxtype"
chmod 644 "$STAGING/usr/share/fish/vendor_completions.d/voxtype.fish"

# Desktop entry for `voxtype configure`, plus the launcher it runs, which
# finds a terminal emulator to host the TUI. The AUR packages and the
# debian/rpm source specs already install both; the fpm packages did not.
install -Dm755 packaging/scripts/voxtype-configure-launcher \
    "$STAGING/usr/bin/voxtype-configure-launcher"
install -Dm644 packaging/voxtype-configure.desktop \
    "$STAGING/usr/share/applications/voxtype-configure.desktop"

# Voxtype Meetings launcher entry (`voxtype meeting view`), and voxtype's own
# icon: named by both desktop entries' Icon=voxtype and passed to notify-send
# as --icon=voxtype, so neither depends on an icon theme.
install -Dm644 packaging/voxtype-meetings.desktop \
    "$STAGING/usr/share/applications/voxtype-meetings.desktop"
install -Dm644 assets/icon.svg \
    "$STAGING/usr/share/icons/hicolor/scalable/apps/voxtype.svg"
install -Dm644 assets/icon.png \
    "$STAGING/usr/share/icons/hicolor/128x128/apps/voxtype.png"

# Man pages. Rendered from src/cli by `cargo xtask man`, which compiles
# only clap and clap_mangen, not voxtype. This used to copy them out of
# target/release/build/*/out/man, which only exists after a local release
# build; the CI packaging job has none, so v1.1.1's deb and rpm shipped
# without man pages after a warning nobody saw. Missing man pages now fail.
if ! command -v cargo &> /dev/null; then
    echo "Error: cargo is required to render the man pages (cargo xtask man)."
    exit 1
fi
if ! cargo xtask man "$STAGING/usr/share/man/man1"; then
    echo "Error: failed to render man pages (cargo xtask man)."
    exit 1
fi
MAN_COUNT=$(find "$STAGING/usr/share/man/man1" -name '*.1' | wc -l)
if [[ ! -s "$STAGING/usr/share/man/man1/voxtype.1" ]]; then
    echo "Error: man page voxtype.1 was not rendered."
    exit 1
fi
chmod 644 "$STAGING/usr/share/man/man1/"*.1
echo "  Included ${MAN_COUNT} man pages"

# Post-install script - provides setup instructions
# Generate architecture-specific post-install script
if [[ "$TARGET_ARCH" == "x86_64" ]]; then
    cat > "$STAGING/postinstall.sh" << 'POSTINST'
#!/bin/sh
# Voxtype post-installation script
#
# Binary variants (x86_64):
#   voxtype-baseline: CPU - x86-64-v2, for CPUs without AVX2 (Ivy Bridge and older)
#   voxtype-avx2:     CPU - Works on most CPUs from 2013+ (Intel Haswell, AMD Zen)
#   voxtype-avx512:   CPU - Optimized for newer CPUs (AMD Zen 4+, some Intel)
#   voxtype-vulkan:   GPU - Vulkan acceleration (NVIDIA, AMD, Intel); needs AVX2
#
# The /usr/bin/voxtype wrapper automatically selects the best binary for your CPU.

# Restore SELinux context if available (for Fedora/RHEL)
if command -v restorecon >/dev/null 2>&1; then
    restorecon /usr/bin/voxtype 2>/dev/null || true
fi

# The CPU variant the wrapper will pick. Keep in step with voxtype-wrapper.sh.
NO_AVX2=""
if grep -qw avx512f /proc/cpuinfo 2>/dev/null; then
    VARIANT="avx512"
elif grep -qw avx2 /proc/cpuinfo 2>/dev/null; then
    VARIANT="avx2"
else
    VARIANT="baseline"
    NO_AVX2=1
fi

# Detect GPU for Vulkan acceleration recommendation
GPU_DETECTED=""
if [ -d /dev/dri ]; then
    # Check for render nodes (indicates GPU with driver)
    if ls /dev/dri/renderD* >/dev/null 2>&1; then
        # Try to identify the GPU
        if command -v lspci >/dev/null 2>&1; then
            GPU_INFO=$(lspci 2>/dev/null | grep -i 'vga\|3d\|display' | head -1 | sed 's/.*: //')
            if [ -n "$GPU_INFO" ]; then
                GPU_DETECTED="$GPU_INFO"
            fi
        fi
        # Fallback if lspci didn't work
        if [ -z "$GPU_DETECTED" ]; then
            GPU_DETECTED="GPU detected (install pciutils for details)"
        fi
    fi
fi

echo ""
echo "=== Voxtype Post-Installation ==="
echo ""
echo "CPU backend: $VARIANT (auto-detected)"

# The Vulkan build needs AVX2, and `setup gpu --enable` refuses it without.
if [ -n "$GPU_DETECTED" ] && [ -z "$NO_AVX2" ]; then
    echo ""
    echo "GPU detected: $GPU_DETECTED"
    echo ""
    echo "  For GPU acceleration (faster inference), run:"
    echo "    voxtype setup gpu --enable"
    echo ""
    echo "  Requires: vulkan-icd-loader and GPU drivers"
fi

echo ""
echo "To complete setup:"
echo ""
echo "  1. Bind push-to-talk in your compositor (no special permissions):"
echo "       voxtype setup compositor hyprland   (or sway, river)"
echo "     or bind 'voxtype record toggle' in your desktop's keyboard shortcuts,"
echo "     then set enabled = false under [hotkey] in ~/.config/voxtype/config.toml"
echo ""
echo "     If you can't bind keys in your desktop, the built-in hotkey can"
echo "     read the keyboard instead if you join the 'input' group, but that"
echo "     lets every program read every keystroke:"
echo "       sudo usermod -aG input \$USER   (then log out and back in)"
echo ""
echo "  2. Download a model (Whisper or Parakeet):"
echo "     voxtype setup model"
echo ""
echo "  3. Start voxtype:"
echo "     systemctl --user enable --now voxtype"
echo ""
echo "  Optional: Switch to Parakeet engine (faster, lower memory):"
echo "     voxtype setup parakeet --enable"
echo ""
echo "Using a coding agent (Claude Code, Codex, Gemini CLI, ...)? Run"
echo "  voxtype setup skill"
echo "to teach it to configure voxtype for this machine."
echo ""
POSTINST
else
    # aarch64: Single binary, no CPU detection needed
    cat > "$STAGING/postinstall.sh" << 'POSTINST'
#!/bin/sh
# Voxtype post-installation script (aarch64)

# Restore SELinux context if available (for Fedora/RHEL)
if command -v restorecon >/dev/null 2>&1; then
    restorecon /usr/bin/voxtype 2>/dev/null || true
fi

echo ""
echo "=== Voxtype Post-Installation ==="
echo ""
echo "To complete setup:"
echo ""
echo "  1. Bind push-to-talk in your compositor (no special permissions):"
echo "       voxtype setup compositor hyprland   (or sway, river)"
echo "     or bind 'voxtype record toggle' in your desktop's keyboard shortcuts,"
echo "     then set enabled = false under [hotkey] in ~/.config/voxtype/config.toml"
echo ""
echo "     If you can't bind keys in your desktop, the built-in hotkey can"
echo "     read the keyboard instead if you join the 'input' group, but that"
echo "     lets every program read every keystroke:"
echo "       sudo usermod -aG input \$USER   (then log out and back in)"
echo ""
echo "  2. Start voxtype:"
echo "     systemctl --user enable --now voxtype"
echo ""
echo "     With no model yet, voxtype offers to download one for this machine or to use the cloud."
echo "     To download the recommended model now: voxtype setup first-run --download"
echo ""
echo "Using a coding agent (Claude Code, Codex, Gemini CLI, ...)? Run"
echo "  voxtype setup skill"
echo "to teach it to configure voxtype for this machine."
echo ""
POSTINST
fi
chmod +x "$STAGING/postinstall.sh"

# Post-uninstall script - no longer needed (no symlink to remove)
# Keep it minimal for package manager compatibility
cat > "$STAGING/postuninstall.sh" << 'POSTRM'
#!/bin/sh
# Voxtype post-uninstall script
# Nothing to do - wrapper script is removed with package
POSTRM
chmod +x "$STAGING/postuninstall.sh"

DESCRIPTION="Push-to-talk voice-to-text for Linux. Optimized for Wayland, works on X11 too."

# Common fpm options
FPM_OPTS=(
    --name voxtype
    --version "$VERSION"
    --iteration "$RELEASE"
    --architecture "$TARGET_ARCH"
    --maintainer "Peter Jackson <pete@peteonrails.com>"
    --url "https://voxtype.io"
    --license "MIT"
    --description "$DESCRIPTION"
    --after-install "$STAGING/postinstall.sh"
    --after-remove "$STAGING/postuninstall.sh"
    --config-files /etc/voxtype/config.toml
    -C "$STAGING"
)

# x86_64 ships Vulkan-capable GGUF workers beside the vulkan binary and every
# ONNX binary. They link the Vulkan loader even when gguf_backend = "auto"
# falls back to the CPU, so the loader is a hard dependency there.
#
# The rpm names libraries by soname, not by package: package names differ
# between Fedora, openSUSE and ALT, sonames do not. "()(64bit)" is the same on
# x86_64 and aarch64.
DEB_VULKAN_DEPENDS=()
RPM_VULKAN_DEPENDS=()
if [[ "$TARGET_ARCH" == "x86_64" ]]; then
    DEB_VULKAN_DEPENDS=(--depends libvulkan1)
    RPM_VULKAN_DEPENDS=(--depends "libvulkan.so.1()(64bit)")
fi

# voxtype-osd-gtk4 links libgtk-4 and libgtk4-layer-shell; without them the
# loader exits 127 and the OSD never starts (#857). Recommends keeps headless
# installs lean, and lets the rpm install where gtk4-layer-shell is not
# packaged (RHEL and its rebuilds). fpm has no rpm flag for it, only --rpm-tag.
# Ubuntu 24.04 does not package libgtk4-layer-shell0 (25.04+ and Debian
# trixie+ do), so apt skips that Recommends there.

# Build deb
DEB_FILE="${RELEASE_DIR}/voxtype_${VERSION}-${RELEASE}_${DEB_ARCH}.deb"
if [[ "$BUILD_DEB" == "true" ]]; then
    echo ""
    echo "Building deb package..."
    rm -f "$DEB_FILE"
    fpm -s dir -t deb \
        "${FPM_OPTS[@]}" \
        --depends "libasound2 | libasound2t64" \
        --depends libc6 \
        --depends curl \
        "${DEB_VULKAN_DEPENDS[@]}" \
        --deb-recommends pipewire-alsa \
        --deb-recommends wtype \
        --deb-recommends wl-clipboard \
        --deb-recommends "libgtk-4-1" \
        --deb-recommends libgtk4-layer-shell0 \
        --deb-suggests ydotool \
        --deb-suggests libnotify-bin \
        --deb-suggests "libcudnn9-cuda-12 | libcudnn9-cuda-13" \
        --package "$DEB_FILE" \
        usr etc

    echo "  Created: $DEB_FILE"

    # Validate the deb package
    if [[ "$VALIDATE" == "true" ]]; then
        if ! validate_deb "$DEB_FILE"; then
            echo ""
            echo "ERROR: Debian package validation failed!"
            rm -f "$DEB_FILE"
            rm -rf "$STAGING"
            exit 1
        fi
    fi
fi

# Build rpm
RPM_FILE="${RELEASE_DIR}/voxtype-${VERSION}-${RELEASE}.${TARGET_ARCH}.rpm"
if [[ "$BUILD_RPM" == "true" ]]; then
    echo ""
    echo "Building rpm package..."
    rm -f "$RPM_FILE"
    fpm -s dir -t rpm \
        "${FPM_OPTS[@]}" \
        --depends "libasound.so.2()(64bit)" \
        --depends "glibc" \
        --depends "curl" \
        "${RPM_VULKAN_DEPENDS[@]}" \
        --rpm-tag "Recommends: pipewire-alsa" \
        --rpm-tag "Recommends: libgtk-4.so.1()(64bit)" \
        --rpm-tag "Recommends: libgtk4-layer-shell.so.0()(64bit)" \
        --rpm-summary "$DESCRIPTION" \
        --package "$RPM_FILE" \
        usr etc

    echo "  Created: $RPM_FILE"
fi

# Cleanup handled by trap

echo ""
echo "=== Packaging complete ==="
echo ""

# Show summary
if [[ "$BUILD_DEB" == "true" && -f "$DEB_FILE" ]]; then
    echo "Debian package: $DEB_FILE"
    echo "  Install: sudo dpkg -i $DEB_FILE"
    echo "  Test:    dpkg-deb --info $DEB_FILE"
fi

if [[ "$BUILD_RPM" == "true" && -f "$RPM_FILE" ]]; then
    echo ""
    echo "RPM package: $RPM_FILE"
    echo "  Install: sudo rpm -i $RPM_FILE"
fi

echo ""
ls -lh "$RELEASE_DIR"/*.{deb,rpm} 2>/dev/null || true
