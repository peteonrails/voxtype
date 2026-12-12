#!/bin/bash
#
# Create a DMG installer for macOS
#
# This script builds a complete Voxtype.app bundle containing:
#   - voxtype CLI binary
#   - VoxtypeMenubar.app (menu bar status icon)
#   - VoxtypeSetup.app (settings UI)
#   - Engine notification icons
#
# Requires:
#   - voxtype binary already built (arm64 or universal)
#   - Swift apps will be built automatically
#
# Usage:
#   ./scripts/build-macos-dmg.sh VERSION [arm64|universal|arm64-diarization]
#
# Phases. By default this builds the .app and then packages the DMG from it.
# CI needs to sign the .app in between, so each phase can run alone:
#   VOXTYPE_SKIP_DMG=1  build Voxtype.app, stop before the DMG
#   VOXTYPE_SKIP_APP=1  package the DMG from an already-built Voxtype.app

set -euo pipefail

VERSION="${1:-}"
VARIANT="${2:-}"

if [[ -z "$VERSION" ]]; then
    echo "Usage: $0 VERSION [arm64|universal|arm64-diarization]"
    echo "Example: $0 0.6.0-rc1"
    exit 1
fi

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m'

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(dirname "$SCRIPT_DIR")"
RELEASES_DIR="${PROJECT_DIR}/releases/${VERSION}"

# Preserve automatic binary selection for callers that omit the variant.
if [[ -z "$VARIANT" ]]; then
    if [[ -f "${RELEASES_DIR}/voxtype-${VERSION}-macos-arm64" ]]; then
        VARIANT=arm64
    else
        VARIANT=universal
    fi
fi
MINIMUM_MACOS=13.0
case "$VARIANT" in
    arm64|universal) ;;
    arm64-diarization)
        RELEASES_DIR="${RELEASES_DIR}/${VARIANT}"
        # The Microsoft ONNX Runtime prebuilt requires macOS 14.
        MINIMUM_MACOS=14.0
        ;;
    *) echo "Unknown macOS variant: $VARIANT" >&2; exit 1 ;;
esac

APP_DIR="${RELEASES_DIR}/Voxtype.app"
BINARY="${RELEASES_DIR}/voxtype-${VERSION}-macos-${VARIANT}"
DMG_PATH="${BINARY}.dmg"
if [[ ! -f "$BINARY" ]]; then
    echo -e "${RED}Error: Binary not found: $BINARY${NC}"
    exit 1
fi

if [[ "${VOXTYPE_SKIP_APP:-}" == "1" ]]; then
    if [[ ! -d "$APP_DIR" ]]; then
        echo -e "${RED}Error: VOXTYPE_SKIP_APP=1 but $APP_DIR does not exist${NC}"
        exit 1
    fi
    echo -e "${YELLOW}Reusing existing bundle: $APP_DIR${NC}"
fi

if [[ "${VOXTYPE_SKIP_APP:-}" != "1" ]]; then
echo -e "${GREEN}Building Voxtype.app for ${VERSION}...${NC}"
echo "Binary: $BINARY"
echo

# Build Swift apps
echo -e "${YELLOW}Building VoxtypeMenubar...${NC}"
cd "${PROJECT_DIR}/macos/VoxtypeMenubar"
./build-app.sh > /dev/null
MENUBAR_APP="${PROJECT_DIR}/macos/VoxtypeMenubar/.build/VoxtypeMenubar.app"

echo -e "${YELLOW}Building VoxtypeSetup...${NC}"
cd "${PROJECT_DIR}/macos/VoxtypeSetup"
./build-app.sh > /dev/null
SETUP_APP="${PROJECT_DIR}/macos/VoxtypeSetup/.build/VoxtypeSetup.app"

# Verify Swift apps exist
if [[ ! -d "$MENUBAR_APP" ]]; then
    echo -e "${RED}Error: VoxtypeMenubar.app not found${NC}"
    exit 1
fi

if [[ ! -d "$SETUP_APP" ]]; then
    echo -e "${RED}Error: VoxtypeSetup.app not found${NC}"
    exit 1
fi

# Create app bundle structure
echo -e "${YELLOW}Creating Voxtype.app bundle...${NC}"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS"
mkdir -p "$APP_DIR/Contents/Resources"

# Copy the main voxtype binary (named voxtype-bin to match CFBundleExecutable)
cp "$BINARY" "$APP_DIR/Contents/MacOS/voxtype-bin"
chmod +x "$APP_DIR/Contents/MacOS/voxtype-bin"

# If we have an ONNX Runtime dylib alongside the binary, bundle it into
# Contents/Frameworks/ and patch the binary so it can find it at runtime.
# The dylib's install_name is `@rpath/libonnxruntime.<ver>.dylib`, so we
# add `@executable_path/../Frameworks` to the binary's rpath list.
ORT_DYLIB=""
if [[ "$VARIANT" != "universal" ]]; then
    ORT_NAME=$(otool -L "$BINARY" | awk '$1 ~ /^@rpath\/libonnxruntime\..*\.dylib$/ { print $1 }')
    if [[ -n "$ORT_NAME" ]]; then
        ORT_DYLIB="${RELEASES_DIR}/${ORT_NAME##*/}"
        if [[ ! -f "$ORT_DYLIB" ]]; then
            echo "Missing ONNX Runtime library: $ORT_DYLIB" >&2
            exit 1
        fi
    elif [[ "$VARIANT" == "arm64-diarization" ]]; then
        echo "The diarization binary must link to ONNX Runtime." >&2
        exit 1
    fi
fi
if [[ -n "$ORT_DYLIB" ]]; then
    echo -e "${YELLOW}Bundling $(basename "$ORT_DYLIB") into Frameworks/...${NC}"
    mkdir -p "$APP_DIR/Contents/Frameworks"
    cp "$ORT_DYLIB" "$APP_DIR/Contents/Frameworks/"
    if [[ "$VARIANT" == "arm64-diarization" ]]; then
        cp "${RELEASES_DIR}/onnxruntime-LICENSE.txt" \
            "${RELEASES_DIR}/onnxruntime-ThirdPartyNotices.txt" "$APP_DIR/Contents/Resources/"
    fi

    # Drop any existing rpath entry first so re-runs are idempotent. The
    # delete fails harmlessly if the rpath wasn't already there.
    install_name_tool -delete_rpath "@executable_path/../Frameworks" \
        "$APP_DIR/Contents/MacOS/voxtype-bin" 2>/dev/null || true
    install_name_tool -add_rpath "@executable_path/../Frameworks" \
        "$APP_DIR/Contents/MacOS/voxtype-bin"

    # install_name_tool invalidates the existing linker signature; re-sign
    # adhoc so Gatekeeper sees a valid (if untrusted) signature. The
    # outer .app gets signed with Developer ID by sign-macos.sh later, if
    # available.
    codesign --force --sign - "$APP_DIR/Contents/MacOS/voxtype-bin"
fi

# Copy VoxtypeMenubar.app
cp -R "$MENUBAR_APP" "$APP_DIR/Contents/MacOS/"

# Copy VoxtypeSetup.app
cp -R "$SETUP_APP" "$APP_DIR/Contents/MacOS/"

# Copy engine icons for notifications
if [[ -f "${PROJECT_DIR}/assets/engines/parakeet.png" ]]; then
    cp "${PROJECT_DIR}/assets/engines/parakeet.png" "$APP_DIR/Contents/Resources/"
fi
if [[ -f "${PROJECT_DIR}/assets/engines/whisper.png" ]]; then
    cp "${PROJECT_DIR}/assets/engines/whisper.png" "$APP_DIR/Contents/Resources/"
fi

# Copy app icon if it exists
if [[ -f "${PROJECT_DIR}/assets/icon.icns" ]]; then
    cp "${PROJECT_DIR}/assets/icon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi

# Create Info.plist
cat > "$APP_DIR/Contents/Info.plist" << EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>voxtype-bin</string>
    <key>CFBundleIdentifier</key>
    <string>io.voxtype.daemon</string>
    <key>CFBundleName</key>
    <string>Voxtype</string>
    <key>CFBundleDisplayName</key>
    <string>Voxtype</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>${MINIMUM_MACOS}</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>LSUIElement</key>
    <true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>Voxtype needs microphone access to record your voice for transcription.</string>
    <key>NSAppleEventsUsageDescription</key>
    <string>Voxtype uses AppleScript to type transcribed text into applications.</string>
    <key>NSInputMonitoringUsageDescription</key>
    <string>Voxtype monitors keyboard input to detect your push-to-talk hotkey.</string>
</dict>
</plist>
EOF

echo -e "${GREEN}App bundle created:${NC}"
echo "  $APP_DIR"
du -sh "$APP_DIR"
echo

fi  # end app-build phase

if [[ "${VOXTYPE_SKIP_DMG:-}" == "1" ]]; then
    echo "VOXTYPE_SKIP_DMG=1 set, stopping before DMG creation."
    exit 0
fi

# Create DMG with Applications symlink for drag-to-install
echo -e "${YELLOW}Creating DMG...${NC}"
rm -f "$DMG_PATH"

# Create a staging directory with the app and an Applications symlink
DMG_STAGING="${RELEASES_DIR}/dmg-staging"
rm -rf "$DMG_STAGING"
mkdir -p "$DMG_STAGING"
cp -R "$APP_DIR" "$DMG_STAGING/"
ln -s /Applications "$DMG_STAGING/Applications"

hdiutil create -volname "Voxtype ${VERSION}" \
    -srcfolder "$DMG_STAGING" \
    -ov -format UDZO \
    "$DMG_PATH"

rm -rf "$DMG_STAGING"

# Get DMG size
SIZE=$(du -h "$DMG_PATH" | cut -f1)

echo
echo -e "${GREEN}DMG created successfully!${NC}"
echo "  DMG:  $DMG_PATH"
echo "  Size: $SIZE"

# Generate checksum
echo
echo "SHA256 checksum:"
shasum -a 256 "$DMG_PATH"

# Update the checksum file
CHECKSUM=$(shasum -a 256 "$DMG_PATH" | cut -d' ' -f1)
echo "${CHECKSUM}  $(basename "$DMG_PATH")" > "${RELEASES_DIR}/macos-SHA256SUMS.txt"

echo
echo "Next steps:"
echo "  1. Test the DMG: open '$DMG_PATH'"
if [[ "$VARIANT" == "universal" ]]; then
    echo "  2. Update Homebrew cask with new SHA256: $CHECKSUM"
fi
