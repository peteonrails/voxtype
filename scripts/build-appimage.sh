#!/bin/bash
# Build Voxtype 2.0 single-binary AppImage packages
# Uses pre-built release binaries from releases/{version}/
#
# Produces:
#   releases/{version}/voxtype-{version}-{arch}.AppImage
#   releases/{version}/voxtype-{version}-{arch}.AppImage.zsync
#
# Usage:
#   ./scripts/build-appimage.sh [options] VERSION
#   ./scripts/build-appimage.sh 2.0.0
#   ./scripts/build-appimage.sh --arch aarch64 2.0.0
#
# Options:
#   --arch ARCH    Target architecture: x86_64 or aarch64 (default: host arch)
#   --skip-build   Accepted for compatibility (binaries must already exist)
#   -h, --help     Show this help message

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

# Pinned AppImage tooling (SHA-256 verified on auto-download)
APPIMAGETOOL_VERSION="1.9.1"
APPIMAGETOOL_SHA256_X86_64="ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0"
APPIMAGETOOL_SHA256_AARCH64="f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158"

TYPE2_RUNTIME_TAG="20251108"
TYPE2_RUNTIME_SHA256_X86_64="2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d"
TYPE2_RUNTIME_SHA256_AARCH64="00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444"

normalize_arch() {
    case "$1" in
        x86_64|amd64) echo "x86_64" ;;
        aarch64|arm64) echo "aarch64" ;;
        *)
            echo "Error: Unsupported architecture: $1" >&2
            echo "Supported: x86_64, aarch64" >&2
            exit 1
            ;;
    esac
}

usage() {
    cat << 'EOF'
Usage: ./scripts/build-appimage.sh [options] VERSION

Build a Voxtype 2.0 single-binary AppImage and .zsync update file from
pre-built release assets in releases/{VERSION}/.

Options:
  --arch ARCH    Target architecture: x86_64 or aarch64 (default: host arch)
  --skip-build   Accepted for compatibility (binaries must already exist)
  -h, --help     Show this help message

Environment overrides:
  APPIMAGETOOL           Path to appimagetool executable
  APPIMAGE_RUNTIME_FILE  Path to static-FUSE3 type2-runtime binary
  TARGET_ARCH            Default target architecture if --arch is omitted
EOF
}

TARGET_ARCH="${TARGET_ARCH:-$(uname -m)}"
VERSION=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --arch)
            if [[ $# -lt 2 ]]; then
                echo "Error: --arch requires an argument" >&2
                exit 1
            fi
            TARGET_ARCH="$2"
            shift 2
            ;;
        --skip-build)
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        --*)
            echo "Error: Unknown option: $1" >&2
            usage >&2
            exit 1
            ;;
        *)
            if [[ -n "$VERSION" ]]; then
                echo "Error: Unexpected argument: $1" >&2
                usage >&2
                exit 1
            fi
            VERSION="$1"
            shift
            ;;
    esac
done

if [[ -z "$VERSION" ]]; then
    echo "Error: VERSION is required" >&2
    usage >&2
    exit 1
fi

TARGET_ARCH="$(normalize_arch "$TARGET_ARCH")"
HOST_ARCH="$(normalize_arch "$(uname -m)")"

RELEASE_DIR="$PROJECT_DIR/releases/$VERSION"
APPIMAGE_DIR="$PROJECT_DIR/packaging/appimage"
MAIN_BIN="$RELEASE_DIR/voxtype-${VERSION}-linux-${TARGET_ARCH}"

if [[ ! -d "$RELEASE_DIR" ]]; then
    echo "Error: Release directory not found: $RELEASE_DIR" >&2
    echo "Build binaries first or check the version number." >&2
    exit 1
fi

if [[ ! -f "$MAIN_BIN" ]]; then
    echo "Error: Unified 2.0 binary not found: $MAIN_BIN" >&2
    exit 1
fi

for req in cargo readelf zsyncmake; do
    if ! command -v "$req" >/dev/null 2>&1; then
        echo "Error: Required tool '$req' is not installed or not on PATH." >&2
        exit 1
    fi
done

verify_sha256() {
    local file="$1"
    local expected="$2"
    local actual
    actual=$(sha256sum "$file" | awk '{print $1}')
    if [[ "$actual" != "$expected" ]]; then
        echo "Error: SHA-256 mismatch for $file" >&2
        echo "  expected: $expected" >&2
        echo "  actual:   $actual" >&2
        return 1
    fi
}

download_verified() {
    local url="$1"
    local expected_sha256="$2"
    local dest="$3"
    local tmp

    mkdir -p "$(dirname "$dest")"
    tmp=$(mktemp "${dest}.XXXXXX")
    trap 'rm -f "$tmp"' RETURN

    echo "  Downloading $(basename "$dest") from $url..." >&2
    curl -fsSL -o "$tmp" "$url"
    verify_sha256 "$tmp" "$expected_sha256"
    chmod 755 "$tmp"
    mv -f "$tmp" "$dest"
    trap - RETURN
}

# Resolve appimagetool for the host architecture
find_appimagetool() {
    if [[ -n "${APPIMAGETOOL:-}" ]]; then
        if [[ ! -x "$APPIMAGETOOL" ]]; then
            echo "Error: APPIMAGETOOL is not executable: $APPIMAGETOOL" >&2
            exit 1
        fi
        echo "$APPIMAGETOOL"
        return
    fi

    if command -v appimagetool >/dev/null 2>&1; then
        command -v appimagetool
        return
    fi

    local cached="$HOME/.local/bin/appimagetool"
    if [[ -x "$cached" ]]; then
        echo "$cached"
        return
    fi

    local sha
    case "$HOST_ARCH" in
        x86_64) sha="$APPIMAGETOOL_SHA256_X86_64" ;;
        aarch64) sha="$APPIMAGETOOL_SHA256_AARCH64" ;;
    esac

    local url="https://github.com/AppImage/appimagetool/releases/download/${APPIMAGETOOL_VERSION}/appimagetool-${HOST_ARCH}.AppImage"
    download_verified "$url" "$sha" "$cached"
    echo "$cached"
}

# Resolve pinned static-FUSE3 type2-runtime for the target architecture
find_type2_runtime() {
    if [[ -n "${APPIMAGE_RUNTIME_FILE:-}" ]]; then
        if [[ ! -f "$APPIMAGE_RUNTIME_FILE" ]]; then
            echo "Error: APPIMAGE_RUNTIME_FILE not found: $APPIMAGE_RUNTIME_FILE" >&2
            exit 1
        fi
        echo "$APPIMAGE_RUNTIME_FILE"
        return
    fi

    local sha
    case "$TARGET_ARCH" in
        x86_64) sha="$TYPE2_RUNTIME_SHA256_X86_64" ;;
        aarch64) sha="$TYPE2_RUNTIME_SHA256_AARCH64" ;;
    esac

    local cached="$HOME/.local/share/voxtype/appimage-runtime-${TARGET_ARCH}"
    if [[ -f "$cached" ]] && verify_sha256 "$cached" "$sha" >/dev/null 2>&1; then
        chmod 755 "$cached"
        echo "$cached"
        return
    fi

    local url="https://github.com/AppImage/type2-runtime/releases/download/${TYPE2_RUNTIME_TAG}/runtime-${TARGET_ARCH}"
    download_verified "$url" "$sha" "$cached"
    echo "$cached"
}

APPIMAGETOOL_BIN="$(find_appimagetool)"
APPIMAGETOOL_ARGS=()

# Fall back to extract-and-run when /dev/fuse or fusermount is absent (Docker/CI)
if [[ ! -e /dev/fuse ]] || ! "$APPIMAGETOOL_BIN" --version >/dev/null 2>&1; then
    export APPIMAGE_EXTRACT_AND_RUN=1
    if ! "$APPIMAGETOOL_BIN" --version >/dev/null 2>&1; then
        if "$APPIMAGETOOL_BIN" --appimage-extract-and-run --version >/dev/null 2>&1; then
            APPIMAGETOOL_ARGS+=(--appimage-extract-and-run)
        else
            echo "Error: Failed to execute appimagetool even with extract-and-run: $APPIMAGETOOL_BIN" >&2
            exit 1
        fi
    fi
fi

RUNTIME_FILE="$(find_type2_runtime)"
if readelf -d "$RUNTIME_FILE" 2>/dev/null | grep -q 'libfuse\.so\.2'; then
    echo "Error: type2-runtime unexpectedly links libfuse.so.2: $RUNTIME_FILE" >&2
    exit 1
fi

echo "Building Voxtype ${VERSION} AppImage (${TARGET_ARCH})"
echo "  appimagetool: $APPIMAGETOOL_BIN"
echo "  runtime:      $RUNTIME_FILE"

copy_tree() {
    local src="$1"
    local dst="$2"
    mkdir -p "$dst"
    tar -cf - \
        --exclude='.git' \
        --exclude='.gitignore' \
        --exclude='.*.swp' \
        --exclude='*~' \
        --exclude='.DS_Store' \
        -C "$src" . | tar -xf - -C "$dst"
    find "$dst" -type f -exec chmod 644 {} \;
    find "$dst" -type d -exec chmod 755 {} \;
}

stage_optional_companion() {
    local asset="$1"
    local dest="$2"
    local src="${RELEASE_DIR}/voxtype-${VERSION}-linux-${TARGET_ARCH}-${asset}"
    if [[ ! -f "$src" ]]; then
        echo "  warning: ${src##*/} not found, skipping" >&2
        return 1
    fi
    install -Dm755 "$src" "$dest"
    return 0
}

APPDIR="$(mktemp -d "${TMPDIR:-/tmp}/voxtype-appdir.XXXXXX")"
trap 'rm -rf "$APPDIR"' EXIT

mkdir -p \
    "$APPDIR/usr/bin" \
    "$APPDIR/usr/lib/voxtype/libs" \
    "$APPDIR/etc/voxtype" \
    "$APPDIR/usr/share/doc/voxtype" \
    "$APPDIR/usr/share/bash-completion/completions" \
    "$APPDIR/usr/share/zsh/site-functions" \
    "$APPDIR/usr/share/fish/vendor_completions.d" \
    "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps" \
    "$APPDIR/usr/share/icons/hicolor/128x128/apps" \
    "$APPDIR/usr/share/man/man1"

# AppImage root metadata and AppRun
install -Dm755 "$APPIMAGE_DIR/AppRun" "$APPDIR/AppRun"
install -Dm644 "$APPIMAGE_DIR/voxtype.desktop" "$APPDIR/voxtype.desktop"
install -Dm644 "$APPIMAGE_DIR/voxtype.svg" "$APPDIR/voxtype.svg"
ln -sf "voxtype.svg" "$APPDIR/.DirIcon"

if grep -qE 'LD_LIBRARY_PATH|VOXTYPE_LIB' "$APPDIR/AppRun"; then
    echo "Error: AppRun must not export LD_LIBRARY_PATH or VOXTYPE_LIB" >&2
    exit 1
fi

# Unified 2.0 single binary + launcher script
install -Dm755 "$MAIN_BIN" "$APPDIR/usr/bin/voxtype"
install -Dm755 "$PROJECT_DIR/packaging/scripts/voxtype-configure-launcher" \
    "$APPDIR/usr/bin/voxtype-configure-launcher"
install -Dm755 "$PROJECT_DIR/packaging/scripts/meeting-speaker-host" \
    "$APPDIR/usr/lib/voxtype/meeting-speaker-host"

# Companion binaries
if stage_optional_companion osd "$APPDIR/usr/lib/voxtype/voxtype-osd"; then
    ln -sf "../lib/voxtype/voxtype-osd" "$APPDIR/usr/bin/voxtype-osd"
fi

if stage_optional_companion osd-gtk4 "$APPDIR/usr/lib/voxtype/voxtype-osd-gtk4"; then
    GTK4_LAYER_SHELL_SRC="${RELEASE_DIR}/voxtype-${VERSION}-linux-${TARGET_ARCH}-libgtk4-layer-shell.so.0"
    if [[ ! -f "$GTK4_LAYER_SHELL_SRC" ]]; then
        echo "Error: voxtype-osd-gtk4 is staged, but ${GTK4_LAYER_SHELL_SRC##*/} is missing." >&2
        echo "       Export libgtk4-layer-shell.so.0 from Dockerfile.companions to avoid shipping a broken GTK4 OSD." >&2
        exit 1
    fi
    if ! command -v patchelf >/dev/null 2>&1; then
        echo "Error: patchelf is required to set RPATH=\$ORIGIN/libs on voxtype-osd-gtk4." >&2
        exit 1
    fi
    install -Dm755 "$GTK4_LAYER_SHELL_SRC" "$APPDIR/usr/lib/voxtype/libs/libgtk4-layer-shell.so.0"
    patchelf --set-rpath '$ORIGIN/libs' "$APPDIR/usr/lib/voxtype/voxtype-osd-gtk4"
fi

stage_optional_companion osd-quickshell "$APPDIR/usr/lib/voxtype/voxtype-osd-quickshell" || true
stage_optional_companion meetings-gtk4 "$APPDIR/usr/lib/voxtype/voxtype-meetings-gtk4" || true

if stage_optional_companion audio-bridge "$APPDIR/usr/bin/voxtype-audio-bridge"; then
    ln -sf "../../bin/voxtype-audio-bridge" "$APPDIR/usr/lib/voxtype/voxtype-audio-bridge"
fi

# Config, docs, completions, desktop entries, icons
install -Dm644 "$PROJECT_DIR/config/default.toml" "$APPDIR/etc/voxtype/config.toml"
install -Dm644 "$PROJECT_DIR/README.md" "$APPDIR/usr/share/doc/voxtype/README.md"
install -Dm644 "$PROJECT_DIR/LICENSE" "$APPDIR/usr/share/doc/voxtype/LICENSE"
install -Dm644 "$PROJECT_DIR/THIRD_PARTY.md" "$APPDIR/usr/share/doc/voxtype/THIRD_PARTY.md"

install -Dm644 "$PROJECT_DIR/packaging/completions/voxtype.bash" \
    "$APPDIR/usr/share/bash-completion/completions/voxtype"
install -Dm644 "$PROJECT_DIR/packaging/completions/voxtype.zsh" \
    "$APPDIR/usr/share/zsh/site-functions/_voxtype"
install -Dm644 "$PROJECT_DIR/packaging/completions/voxtype.fish" \
    "$APPDIR/usr/share/fish/vendor_completions.d/voxtype.fish"

install -Dm644 "$PROJECT_DIR/packaging/io.voxtype.Settings.desktop" \
    "$APPDIR/usr/share/applications/io.voxtype.Settings.desktop"
install -Dm644 "$PROJECT_DIR/packaging/io.voxtype.Meetings.desktop" \
    "$APPDIR/usr/share/applications/io.voxtype.Meetings.desktop"
install -Dm644 "$PROJECT_DIR/packaging/io.voxtype.History.desktop" \
    "$APPDIR/usr/share/applications/io.voxtype.History.desktop"

install -Dm644 "$PROJECT_DIR/assets/icon.svg" \
    "$APPDIR/usr/share/icons/hicolor/scalable/apps/voxtype.svg"
install -Dm644 "$PROJECT_DIR/assets/icon.png" \
    "$APPDIR/usr/share/icons/hicolor/128x128/apps/voxtype.png"

# Bundled runtime asset trees
[[ -d "$PROJECT_DIR/quickshell" ]] && \
    copy_tree "$PROJECT_DIR/quickshell" "$APPDIR/usr/share/voxtype/quickshell"
[[ -d "$PROJECT_DIR/examples/osd-packages" ]] && \
    copy_tree "$PROJECT_DIR/examples/osd-packages" "$APPDIR/usr/share/voxtype/osd"
[[ -d "$PROJECT_DIR/examples/osd-recipes" ]] && \
    copy_tree "$PROJECT_DIR/examples/osd-recipes" "$APPDIR/usr/share/voxtype/osd-recipes"
[[ -d "$PROJECT_DIR/browser-extension/extension" ]] && \
    copy_tree "$PROJECT_DIR/browser-extension/extension" "$APPDIR/usr/share/voxtype/browser-extension"

"$SCRIPT_DIR/stage-omarchy-plugin.sh" "$PROJECT_DIR/omarchy-plugin" "$APPDIR/usr/share/voxtype/omarchy-plugin"

# Man pages via cargo xtask man
(
    cd "$PROJECT_DIR"
    cargo xtask man "$APPDIR/usr/share/man/man1"
)
if [[ ! -s "$APPDIR/usr/share/man/man1/voxtype.1" ]]; then
    echo "Error: man page voxtype.1 was not rendered or is empty." >&2
    exit 1
fi
chmod 644 "$APPDIR/usr/share/man/man1/"*.1

# ELF / RPATH checks prior to packing
MAIN_DYN=$(readelf -d "$APPDIR/usr/bin/voxtype" 2>/dev/null || true)
MAIN_NEEDED=$(printf '%s\n' "$MAIN_DYN" | awk '/\(NEEDED\)/{print $5}')
if printf '%s\n' "$MAIN_NEEDED" | grep -qE 'libonnxruntime|libstdc\+\+|libggml|libvulkan'; then
    echo "Error: Unexpected DT_NEEDED dependency in usr/bin/voxtype:" >&2
    printf '%s\n' "$MAIN_NEEDED" >&2
    exit 1
fi
if printf '%s\n' "$MAIN_DYN" | grep -E '\((RPATH|RUNPATH)\)' | grep -q '\$ORIGIN/libs'; then
    echo "Error: usr/bin/voxtype must not have \$ORIGIN/libs RPATH/RUNPATH." >&2
    exit 1
fi

if [[ -f "$APPDIR/usr/lib/voxtype/voxtype-osd-gtk4" ]]; then
    GTK4_RPATH=$(readelf -d "$APPDIR/usr/lib/voxtype/voxtype-osd-gtk4" 2>/dev/null | grep -E '\((RPATH|RUNPATH)\)' || true)
    if ! printf '%s\n' "$GTK4_RPATH" | grep -q '\$ORIGIN/libs'; then
        echo "Error: voxtype-osd-gtk4 missing \$ORIGIN/libs RPATH/RUNPATH" >&2
        exit 1
    fi
fi

# Pack AppImage + .zsync update metadata
OUTPUT_NAME="voxtype-${VERSION}-${TARGET_ARCH}.AppImage"
OUTPUT_PATH="${RELEASE_DIR}/${OUTPUT_NAME}"
ZSYNC_PATH="${OUTPUT_PATH}.zsync"
UPDATE_INFO="gh-releases-zsync|peteonrails|voxtype|latest|voxtype-*-${TARGET_ARCH}.AppImage.zsync"

rm -f "$OUTPUT_PATH" "$ZSYNC_PATH"

(
    cd "$RELEASE_DIR"
    ARCH="$TARGET_ARCH" "$APPIMAGETOOL_BIN" \
        "${APPIMAGETOOL_ARGS[@]}" \
        --runtime-file "$RUNTIME_FILE" \
        -u "$UPDATE_INFO" \
        "$APPDIR" \
        "$OUTPUT_NAME"
)

if [[ ! -s "$ZSYNC_PATH" ]]; then
    zsyncmake -u "$OUTPUT_NAME" -o "$ZSYNC_PATH" "$OUTPUT_PATH"
fi

if [[ ! -s "$OUTPUT_PATH" || ! -s "$ZSYNC_PATH" ]]; then
    echo "Error: Expected outputs missing: $OUTPUT_PATH / $ZSYNC_PATH" >&2
    exit 1
fi

chmod 755 "$OUTPUT_PATH"
chmod 644 "$ZSYNC_PATH"

if readelf -d "$OUTPUT_PATH" 2>/dev/null | grep -q 'libfuse\.so\.2'; then
    echo "Error: Produced AppImage unexpectedly links libfuse.so.2: $OUTPUT_PATH" >&2
    exit 1
fi

echo ""
echo "AppImage build complete:"
ls -lh "$OUTPUT_PATH" "$ZSYNC_PATH"
