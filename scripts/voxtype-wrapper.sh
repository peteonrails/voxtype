#!/bin/sh
# Legacy 1.x compatibility shim — Voxtype 2.0 ships a single unified binary
# at /usr/bin/voxtype with runtime CPU SIMD dispatch and dlopen Vulkan GPU
# acceleration. Run `voxtype setup migrate --cleanup-binaries` to remove
# obsolete 1.x wrapper scripts and variant binaries.

VOXTYPE_LIB="${VOXTYPE_LIB:-/usr/lib/voxtype}"

if [ -x "$VOXTYPE_LIB/voxtype" ]; then
    exec "$VOXTYPE_LIB/voxtype" "$@"
fi

if [ -x /usr/bin/voxtype ] && [ "$0" != "/usr/bin/voxtype" ]; then
    exec /usr/bin/voxtype "$@"
fi

echo "Error: No unified voxtype binary found at /usr/bin/voxtype or $VOXTYPE_LIB/voxtype." >&2
echo "Please reinstall Voxtype 2.0 or run: voxtype setup migrate --cleanup-binaries" >&2
exit 1
