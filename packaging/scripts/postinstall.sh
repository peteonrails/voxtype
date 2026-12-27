#!/bin/bash

# Remove obsolete 1.x multi-binary/worker/ONNX artifacts left from earlier
# packages while preserving all 2.0 companion binaries (voxtype-osd*,
# voxtype-audio-bridge, voxtype-meetings-gtk4, meeting-speaker-host).
for dir in /usr/lib/voxtype /usr/lib64/voxtype; do
    [ -d "$dir" ] || continue
    for name in voxtype-avx2 voxtype-avx512 voxtype-vulkan voxtype-rocm voxtype-baseline \
        voxtype-native voxtype-cpu voxtype-wrapper.sh; do
        rm -f "$dir/$name"
    done
    for path in "$dir"/voxtype-cuda* "$dir"/voxtype-rocm* "$dir"/voxtype-onnx* \
        "$dir"/voxtype-parakeet* "$dir"/voxtype-gguf-worker* "$dir"/voxtype-aarch64-*; do
        [ -e "$path" ] || [ -L "$path" ] || continue
        rm -f "$path"
    done
    for subdir in cuda-12 cuda-13 migraphx package-variants; do
        if [ -L "$dir/$subdir" ] || [ -f "$dir/$subdir" ]; then
            rm -f "$dir/$subdir"
        elif [ -d "$dir/$subdir" ]; then
            rm -rf "$dir/$subdir"
        fi
    done
done
rm -f /run/voxtype-backend-upgrade

echo ""
echo "=== Voxtype Post-Installation ==="
echo ""
echo "To complete setup:"
echo ""
echo "  1. Start voxtype:"
echo "     systemctl --user enable --now voxtype"
echo ""
echo "     With no model yet, voxtype offers to download one for this machine or to use the cloud."
echo "     To download the recommended model now: voxtype setup first-run --download"
echo ""
echo "=== Hotkey Configuration ==="
echo ""
echo "RECOMMENDED: Use compositor keybindings (no special permissions)"
echo ""
echo "  Add to your compositor config:"
echo ""
echo "  Hyprland:  bind = SUPER, V, exec, voxtype record start"
echo "             bindr = SUPER, V, exec, voxtype record stop"
echo ""
echo "  Sway:      bindsym \$mod+v exec voxtype record start"
echo "             bindsym --release \$mod+v exec voxtype record stop"
echo ""
echo "  Then disable built-in hotkey in ~/.config/voxtype/config.toml:"
echo "    [hotkey]"
echo "    enabled = false"
echo ""
echo "ALTERNATIVE: Built-in hotkey (GNOME, KDE, X11)"
echo ""
echo "  If your desktop doesn't support key release events, you can use"
echo "  voxtype's built-in hotkey. This requires the 'input' group:"
echo ""
echo "     sudo usermod -aG input \$USER"
echo "     # Log out and back in for changes to take effect"
echo ""
echo "  WARNING: The input group grants access to ALL keyboard input."
echo "  Only use this if compositor keybindings aren't available."
echo ""
echo "See: https://github.com/peteonrails/voxtype/blob/main/docs/USER_MANUAL.md"
echo ""
