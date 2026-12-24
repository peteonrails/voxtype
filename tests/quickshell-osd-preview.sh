#!/usr/bin/env bash
# Runs the real quickshell/shell.qml offscreen the way `voxtype osd preview`
# starts it, with stand-ins for the windows the offscreen platform cannot
# host, and checks that a preview instance:
#   - reads its state from VOXTYPE_OSD_STATE_FILE, not the daemon's state;
#   - creates only the OSD, never the engine picker or meeting controls,
#     which follow the live session's flag files.
# A normal (non-preview) run must still create both popups.
# No live daemon, compositor, audio, or user config is touched.
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
mkdir -p "$root/target"
work=$(mktemp -d "$root/target/q.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/r/voxtype" "$work/c" "$work/t" "$work/shell"
chmod 700 "$work/r"
cp -R "$root/quickshell/." "$work/shell/"
cp "$root"/tests/qml/osd-preview-stubs/*.qml "$work/shell/"
echo recording > "$work/preview-state"
# The daemon's own state file says idle: a preview must not read it.
echo idle > "$work/r/voxtype/state"

qs_bin=$(command -v qs)
timeout_bin=$(command -v timeout)

run() {
    local preview=$1 log=$2
    env -i HOME="$work" PATH=/nonexistent \
        QT_QPA_PLATFORM=offscreen QT_QPA_PLATFORMTHEME= QT_IM_MODULE= \
        QT_QUICK_BACKEND=software QML_DISABLE_DISK_CACHE=1 LANG=C.UTF-8 \
        XDG_RUNTIME_DIR="$work/r" XDG_CACHE_HOME="$work/c" TMPDIR="$work/t" \
        VOXTYPE_AUDIO_BRIDGE_BINARY=/nonexistent \
        VOXTYPE_AUDIO_BRIDGE_SOCKET="$work/r/none.sock" \
        VOXTYPE_OSD_STATE_FILE="$work/preview-state" \
        VOXTYPE_OSD_PREVIEW="$preview" \
        "$timeout_bin" 20s "$qs_bin" -p "$work/shell" --no-color > "$log" 2>&1 || true
}

fail() {
    echo "FAIL: $1"
    tail -60 "$2"
    exit 1
}

run 1 "$work/preview.log"
grep -q 'OSD_SURFACE state=recording' "$work/preview.log" \
    || fail "preview OSD did not read the preview state file" "$work/preview.log"
grep -qE 'LOADED (EnginePicker|MeetingControls)' "$work/preview.log" \
    && fail "preview created a popup" "$work/preview.log"
grep -qE 'Failed to load configuration|ReferenceError|TypeError|Unable to assign' "$work/preview.log" \
    && fail "QML error in preview mode" "$work/preview.log"

run 0 "$work/normal.log"
grep -q 'LOADED EnginePicker' "$work/normal.log" \
    || fail "normal run did not create the engine picker" "$work/normal.log"
grep -q 'LOADED MeetingControls' "$work/normal.log" \
    || fail "normal run did not create the meeting controls" "$work/normal.log"
grep -qE 'Failed to load configuration|ReferenceError|TypeError|Unable to assign' "$work/normal.log" \
    && fail "QML error in normal mode" "$work/normal.log"

echo "OSD_PREVIEW_QML_PASS"
