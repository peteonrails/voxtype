#!/bin/sh
# Voxtype post-installation script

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

# The pacman package leaves /usr/bin/voxtype to this script: 1.x created an
# untracked file there, and pacman refuses to install over one.
if [ -x /usr/lib/voxtype/voxtype ]; then
    ln -sf /usr/lib/voxtype/voxtype /usr/bin/voxtype
fi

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
