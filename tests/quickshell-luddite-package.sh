#!/usr/bin/env bash
# Load the shipped luddite OSD package offscreen and drive it through each
# phase, with no live daemon, shell, PipeWire or user-config access.
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
package="$root/examples/osd-packages/luddite"
mkdir -p "$root/target"
work=$(mktemp -d "$root/target/q.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/r" "$work/c" "$work/t"
chmod 700 "$work/r"
cp -R "$root/quickshell/voxtype-shared" "$work/voxtype-shared"
cp "$root/tests/qml/tst_luddite_package.qml" "$work/shell.qml"
# The resolved style the launcher would write for `style = "luddite"`, with
# fixed shell tokens so the run does not depend on the active theme.
cat > "$work/style.json" <<EOF
{"style": "luddite", "palette": "omarchy", "layout": "shell",
 "position": "bottom-center", "margin_px": 24, "top_margin": 0.85,
 "package_dir": "$package", "asset_root": "$package",
 "custom_qml": "$package/LudditeOsd.qml",
 "colors": {"accent": "#7aa2f7", "background": "#1a1b26",
            "foreground": "#c0caf5", "error": "#f7768e"},
 "frame": {"background": "background", "border": "accent", "glow": false, "halo": false},
 "visual": {"layers": []},
 "shell": {"text": "foreground", "border_colors": ["#739fd2", "#fa40a9"],
           "border_angle": 45, "border_alpha": 1, "border_width": 2,
           "spacing_scale": 1, "font_size": 12}}
EOF
# XDG_RUNTIME_DIR points at an empty directory, so the package's PipeWire
# mute watcher cannot reach the user's session.
if ! env -u HYPRLAND_INSTANCE_SIGNATURE -u WAYLAND_DISPLAY -u DISPLAY \
    QT_QPA_PLATFORM=offscreen QT_QPA_PLATFORMTHEME= QT_IM_MODULE= \
    QT_QUICK_BACKEND=software QML_DISABLE_DISK_CACHE=1 \
    VOXTYPE_OSD_STYLE_FILE="$work/style.json" \
    LUDDITE_QML="file://$package/LudditeOsd.qml" \
    XDG_RUNTIME_DIR="$work/r" XDG_CACHE_HOME="$work/c" TMPDIR="$work/t" \
    timeout 20s qs -p "$work" --no-color > "$work/result.log" 2>&1; then
    tail -80 "$work/result.log"
    exit 1
fi
if ! grep -q 'LUDDITE_PASS' "$work/result.log" || grep -qE 'LUDDITE_FAIL|Failed to load configuration|ReferenceError|TypeError|Unable to assign|is not a type' "$work/result.log"; then
    tail -80 "$work/result.log"
    exit 1
fi
grep 'LUDDITE_PASS' "$work/result.log"
