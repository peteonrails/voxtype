#!/bin/bash
# Package voxtype 2.0 for distribution
# Creates .deb, .rpm and .pkg.tar.zst packages from the unified single binary
#
# ============================================================================
# BUILD STRATEGY (2.0 single-binary architecture)
# ============================================================================
# Voxtype 2.0 ships one unified binary per architecture:
#
#   - x86_64:  releases/${VERSION}/voxtype-${VERSION}-linux-x86_64
#   - aarch64: releases/${VERSION}/voxtype-${VERSION}-linux-aarch64
#
# Each binary is backed unconditionally by voxasr with runtime CPU SIMD
# dispatch (x86-64-v2/AVX2/AVX-512 on x86_64; NEON/dotprod/i8mm on aarch64)
# and dlopen Vulkan GPU acceleration. The binary is installed directly to
# /usr/bin/voxtype with no wrapper script or post-install symlink switching.
#
# Requirements:
#   - nfpm: https://nfpm.goreleaser.com/docs/install/ (metadata in nfpm.yaml)
#   - ar, tar, zstd, rpm (for package validation)
#   - cargo (renders the man pages via `cargo xtask man`; no voxtype build)
#
# Usage:
#   ./scripts/package.sh [options] [version]
#   ./scripts/package.sh 2.0.0-rc.1
#   ./scripts/package.sh --deb-only 2.0.0-rc.1
#   ./scripts/package.sh --skip-build 2.0.0-rc.1
#   ./scripts/package.sh --arch aarch64 --skip-build 2.0.0-rc.1
#   ./scripts/package.sh --formats "deb rpm archlinux" --skip-build 2.0.0-rc.1
#
# Options:
#   --formats F   Space-separated list of deb, rpm, archlinux
#                 (default: "deb rpm")
#   --deb-only    Build only the Debian package
#   --rpm-only    Build only the RPM package
#   --skip-build  Skip building the binary (use existing release asset)
#   --no-validate Skip binary, version, and package validation
#   --release N   Set package release number (default: 1)
#   --arch ARCH   Target architecture: x86_64 (default) or aarch64

set -e

# Parse options
FORMATS="deb rpm"
SKIP_BUILD=false
VALIDATE=true
RELEASE="1"
TARGET_ARCH="${TARGET_ARCH:-x86_64}"  # Default to x86_64, allow env override

while [[ "${1:-}" == --* ]]; do
    case "$1" in
        --formats)
            FORMATS="$2"
            shift 2
            ;;
        --deb-only)
            FORMATS="deb"
            shift
            ;;
        --rpm-only)
            FORMATS="rpm"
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

for format in $FORMATS; do
    case "$format" in
        deb|rpm|archlinux) ;;
        *)
            echo "Error: Unknown package format: $format"
            echo "Supported: deb, rpm, archlinux"
            exit 1
            ;;
    esac
done

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(dirname "$SCRIPT_DIR")"

cd "$PROJECT_DIR"

VERSION="${1:-$(grep '^version' Cargo.toml | head -1 | cut -d'"' -f2)}"
RELEASE_DIR="releases/${VERSION}"
BINARY_PATH="${RELEASE_DIR}/voxtype-${VERSION}-linux-${TARGET_ARCH}"

# Validate a .deb package
# Checks for duplicate control fields, architecture match, and /usr/bin/voxtype
validate_deb() {
    local deb_file="$1"
    local tmpdir
    tmpdir=$(mktemp -d)

    # Convert to absolute path if relative
    if [[ ! "$deb_file" = /* ]]; then
        deb_file="$PROJECT_DIR/$deb_file"
    fi

    echo "  Validating $deb_file..."

    # Extract archive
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

    # Verify architecture matches target
    local actual_arch
    actual_arch=$(sed -n 's/^Architecture:[[:space:]]*//p' control | head -1)
    if [[ "$actual_arch" != "$DEB_ARCH" ]]; then
        echo "  ERROR: Package Architecture is '${actual_arch}', expected '${DEB_ARCH}'"
        rm -rf "$tmpdir"
        cd "$PROJECT_DIR"
        return 1
    fi

    # Verify /usr/bin/voxtype is packaged
    if ! tar -tf data.tar.* 2>/dev/null | grep -Eq '^(\./)?usr/bin/voxtype$'; then
        echo "  ERROR: Package does not contain /usr/bin/voxtype"
        rm -rf "$tmpdir"
        cd "$PROJECT_DIR"
        return 1
    fi

    rm -rf "$tmpdir"
    cd "$PROJECT_DIR"
    echo "  Validation passed"
    return 0
}

# Validate an .rpm package
# Checks architecture match and /usr/bin/voxtype payload when rpm is installed
validate_rpm() {
    local rpm_file="$1"

    if [[ ! "$rpm_file" = /* ]]; then
        rpm_file="$PROJECT_DIR/$rpm_file"
    fi

    if ! command -v rpm &> /dev/null; then
        echo "  Warning: rpm not found, skipping RPM validation"
        return 0
    fi

    echo "  Validating $rpm_file..."

    local actual_arch
    actual_arch=$(rpm -qp --qf '%{ARCH}' "$rpm_file" 2>/dev/null) || {
        echo "  ERROR: Failed to query RPM metadata"
        return 1
    }
    if [[ "$actual_arch" != "$TARGET_ARCH" ]]; then
        echo "  ERROR: RPM Architecture is '${actual_arch}', expected '${TARGET_ARCH}'"
        return 1
    fi

    if ! rpm -qpl "$rpm_file" 2>/dev/null | grep -qx '/usr/bin/voxtype'; then
        echo "  ERROR: RPM does not contain /usr/bin/voxtype"
        return 1
    fi

    # Cross-distro RPM guard (#1301): hard Requires must use library sonames
    # rather than Fedora-specific package names so openSUSE, AlmaLinux/RHEL,
    # and ALT can install the package without --nodeps.
    local requires recommends
    requires=$(rpm -qpR "$rpm_file" 2>/dev/null) || {
        echo "  ERROR: Failed to query RPM Requires"
        return 1
    }
    if ! echo "$requires" | grep -qFx 'libasound.so.2()(64bit)'; then
        echo "  ERROR: RPM missing soname requirement libasound.so.2()(64bit)"
        return 1
    fi
    local bad_req
    bad_req=$(echo "$requires" | grep -E '^(alsa-lib|vulkan-loader|pipewire-alsa|gtk4|gtk4-layer-shell)([[:space:]]|$)' || true)
    if [[ -n "$bad_req" ]]; then
        echo "  ERROR: RPM has Fedora-specific hard Requires (#1301):"
        echo "$bad_req" | sed 's/^/    - /'
        return 1
    fi

    recommends=$(rpm -qp --recommends "$rpm_file" 2>/dev/null || true)
    for rec in 'pipewire-alsa' 'libvulkan.so.1()(64bit)' 'libgtk-4.so.1()(64bit)' 'libgtk4-layer-shell.so.0()(64bit)'; do
        if ! echo "$recommends" | grep -qFx "$rec"; then
            echo "  ERROR: RPM missing Recommends entry: $rec"
            return 1
        fi
    done

    echo "  Validation passed"
    return 0
}

# Validate a pacman package: architecture, and /usr/bin/voxtype left to the
# install script (see packaging/scripts/postinstall.sh)
validate_archlinux() {
    local file="$1" list
    echo "  Validating $file..."
    if ! tar --zstd -xOf "$file" .PKGINFO | grep -qx "arch = ${TARGET_ARCH}"; then
        echo "  ERROR: Package architecture is not ${TARGET_ARCH}"
        return 1
    fi
    list=$(tar --zstd -tf "$file")
    if ! grep -qx 'usr/lib/voxtype/voxtype' <<< "$list" || grep -qx 'usr/bin/voxtype' <<< "$list"; then
        echo "  ERROR: Binary must be packaged as /usr/lib/voxtype/voxtype only"
        return 1
    fi
    echo "  Validation passed"
}

# Validate the unified 2.0 binary before staging
validate_binary() {
    local binary="$1"
    echo ""
    echo "Verifying unified 2.0 binary (${TARGET_ARCH})..."

    if [[ ! -x "$binary" ]]; then
        chmod 755 "$binary"
    fi

    # Check dynamic dependencies: unified 2.0 binary must not hard-link
    # removed 1.x libraries or libvulkan (dlopened at runtime).
    if command -v readelf &> /dev/null; then
        local needed
        needed=$(readelf -d "$binary" 2>/dev/null | awk '/\(NEEDED\)/{print $5}')
        if echo "$needed" | grep -qE 'libonnxruntime|libstdc\+\+|libggml|libvulkan'; then
            echo "  ERROR: Unexpected DT_NEEDED dependency in unified 2.0 binary:"
            echo "$needed" | sed 's/^/    /'
            return 1
        fi
        echo "  ✓ DT_NEEDED clean (no libonnxruntime, libstdc++, libggml, or libvulkan)"
    fi

    # On x86_64, gate GFNI instructions (voxasr-x86 uses runtime CPUID
    # dispatch for AVX2/AVX-512 and never emits GFNI, which crashes Zen 3).
    if [[ "$TARGET_ARCH" == "x86_64" ]] && command -v objdump &> /dev/null; then
        local gfni_count
        gfni_count=$(objdump -d "$binary" 2>/dev/null | grep -cE 'vgf2p8|gf2p8') || gfni_count=0
        if [[ "$gfni_count" -gt 0 ]]; then
            echo "  ERROR: ${binary##*/} has ${gfni_count} GFNI instructions!"
            echo "         This binary will crash on CPUs without GFNI (e.g., Zen 3)."
            return 1
        fi
        echo "  ✓ ${binary##*/}: no GFNI instructions"
    fi

    # When running on matching host architecture, verify --version output.
    if [[ "$(uname -m)" == "$TARGET_ARCH" ]]; then
        local reported
        reported=$("$binary" --version 2>/dev/null) || {
            echo "  ERROR: Failed to execute ${binary##*/} --version"
            return 1
        }
        if [[ "$reported" != "voxtype ${VERSION}" ]]; then
            echo "  ERROR: Binary reports '${reported}', expected 'voxtype ${VERSION}'"
            return 1
        fi
        echo "  ✓ ${binary##*/}: reports '${reported}'"
    fi

    echo ""
    return 0
}

echo "=== Packaging voxtype v${VERSION} (${TARGET_ARCH}) ==="
echo ""

# Check for nfpm
if ! command -v nfpm &> /dev/null; then
    echo "Error: nfpm is required but not installed."
    echo "Install with: go install github.com/goreleaser/nfpm/v2/cmd/nfpm@latest"
    echo "or see https://nfpm.goreleaser.com/docs/install/"
    exit 1
fi

# Ensure release directory exists
mkdir -p "$RELEASE_DIR"

# Build unified binary (unless --skip-build was specified)
if [[ "$SKIP_BUILD" == "false" ]]; then
    if [[ ! -f "$BINARY_PATH" ]]; then
        echo "Building unified ${TARGET_ARCH} release binary..."
        if command -v docker &> /dev/null && [[ -f "Dockerfile.${TARGET_ARCH}" ]]; then
            docker build \
                -f "Dockerfile.${TARGET_ARCH}" \
                -t "voxtype-${TARGET_ARCH}" \
                --build-arg "VERSION=${VERSION}" \
                .
            docker run --rm \
                -e "VERSION=${VERSION}" \
                -v "${PROJECT_DIR}/${RELEASE_DIR}:/output" \
                "voxtype-${TARGET_ARCH}"
        else
            HOST_ARCH="$(uname -m)"
            if [[ "$HOST_ARCH" == "$TARGET_ARCH" ]]; then
                cargo build --release --locked
                cp target/release/voxtype "$BINARY_PATH"
            else
                cargo build --release --locked --target "${TARGET_ARCH}-unknown-linux-gnu"
                cp "target/${TARGET_ARCH}-unknown-linux-gnu/release/voxtype" "$BINARY_PATH"
            fi
        fi
    fi
else
    echo "Skipping binary build (--skip-build)"
fi

if [[ ! -f "$BINARY_PATH" ]]; then
    echo "Error: Binary not found: $BINARY_PATH"
    exit 1
fi

if [[ "$VALIDATE" == "true" ]]; then
    if ! validate_binary "$BINARY_PATH"; then
        echo ""
        echo "Binary verification FAILED!"
        exit 1
    fi
fi

# Create staging directory using mktemp for portability
STAGING="$(mktemp -d "${TMPDIR:-/tmp}/voxtype-package.XXXXXX")"
trap 'rm -rf "$STAGING"' EXIT
mkdir -p "$STAGING"/{usr/bin,usr/lib/voxtype,etc/voxtype,usr/lib/systemd/user,usr/share/doc/voxtype}
mkdir -p "$STAGING"/usr/share/{bash-completion/completions,zsh/site-functions,fish/vendor_completions.d}

# Install the unified 2.0 binary directly to /usr/bin/voxtype
install -Dm755 "$BINARY_PATH" "$STAGING/usr/bin/voxtype"

# Optional companion binaries (OSD frontends, GTK4 meetings window, audio-bridge).
# Installed when present in releases/${VERSION}/; skipped with a warning otherwise.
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
    tar -cf - \
        --exclude='.git' \
        --exclude='.gitignore' \
        --exclude='.*.swp' \
        --exclude='*~' \
        --exclude='.DS_Store' \
        -C quickshell . | tar -xf - -C "$STAGING/usr/share/voxtype/quickshell"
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
# from-source builds use. Their versions cannot carry the -rcN suffix, so
# compare the release part when validation is enabled.
if [[ "$VALIDATE" == "true" ]]; then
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
# finds a terminal emulator to host the TUI.
install -Dm755 packaging/scripts/voxtype-configure-launcher \
    "$STAGING/usr/bin/voxtype-configure-launcher"
install -Dm644 packaging/io.voxtype.Settings.desktop \
    "$STAGING/usr/share/applications/io.voxtype.Settings.desktop"
# Daemon desktop entry: gives the XDG portal an app-id ("voxtype") to name,
# so consent dialogs show "Voxtype" instead of "some application".
install -Dm644 packaging/voxtype.desktop \
    "$STAGING/usr/share/applications/voxtype.desktop"

# Voxtype Meetings launcher entry (`voxtype meeting view`), the History entry,
# and voxtype's own icon: named by the desktop entries' Icon=voxtype and passed
# to notify-send as --icon=voxtype, so neither depends on an icon theme.
install -Dm644 packaging/io.voxtype.Meetings.desktop \
    "$STAGING/usr/share/applications/io.voxtype.Meetings.desktop"
install -Dm644 packaging/io.voxtype.History.desktop \
    "$STAGING/usr/share/applications/io.voxtype.History.desktop"
install -Dm644 assets/icon.svg \
    "$STAGING/usr/share/icons/hicolor/scalable/apps/voxtype.svg"
install -Dm644 assets/icon.png \
    "$STAGING/usr/share/icons/hicolor/128x128/apps/voxtype.png"

# Man pages. Rendered from src/cli by `cargo xtask man`, which compiles
# only clap and clap_mangen, not voxtype.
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

export VERSION RELEASE STAGING
export NFPM_ARCH="$DEB_ARCH"

package_file() {
    case "$1" in
        deb)       echo "${RELEASE_DIR}/voxtype_${VERSION}-${RELEASE}_${DEB_ARCH}.deb" ;;
        rpm)       echo "${RELEASE_DIR}/voxtype-${VERSION}-${RELEASE}.${TARGET_ARCH}.rpm" ;;
        archlinux) echo "${RELEASE_DIR}/voxtype-${VERSION}-${RELEASE}-${TARGET_ARCH}.pkg.tar.zst" ;;
    esac
}

build_package() {
    local format="$1" file
    file="$(package_file "$format")"
    echo ""
    echo "Building ${format} package (${TARGET_ARCH})..."
    rm -f "$file"
    if [[ "$format" == "archlinux" ]]; then
        mv "$STAGING/usr/bin/voxtype" "$STAGING/usr/lib/voxtype/voxtype"
    fi
    nfpm package --config nfpm.yaml --packager "$format" --target "$file"
    if [[ "$format" == "archlinux" ]]; then
        mv "$STAGING/usr/lib/voxtype/voxtype" "$STAGING/usr/bin/voxtype"
    fi

    if [[ "$VALIDATE" == "true" ]] && ! "validate_${format}" "$file"; then
        echo ""
        echo "ERROR: ${format} package validation failed!"
        rm -f "$file"
        exit 1
    fi
}

for format in $FORMATS; do
    build_package "$format"
done

# Cleanup handled by trap

echo ""
echo "=== Packaging complete ==="
echo ""

for format in $FORMATS; do
    ls -lh "$(package_file "$format")"
done
