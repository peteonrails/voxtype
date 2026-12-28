# Maintainer: Peter Jackson <pete@peteonrails.com>
#
# voxtype-bin-rc tracks the latest GitHub pre-release of voxtype (e.g.,
# v2.0.0-rc.3). Stable users should stay on `voxtype-bin`.
# This package conflicts with `voxtype-bin` and `voxtype` so users do not
# accidentally have two daemons fighting over /usr/bin/voxtype.
#
# Updating for a new RC tag:
#   1. Set `pkgver` to the upstream tag with the hyphen before "rc" replaced
#      by a dot. AUR forbids hyphens in pkgver (they delimit pkgrel), so
#      "v2.0.0-rc.3" becomes pkgver=2.0.0.rc.4. The `_upstream_ver` line below
#      reverses the substitution for the GitHub download URLs.
#   2. Reset `pkgrel=1`. New binaries always need a fresh pkgver so AUR helpers
#      re-download instead of trusting their cache.
#   3. Fill in `sha256sums_*` from the uploaded release SHA256SUMS.txt.
#   4. Run `makepkg --printsrcinfo > .SRCINFO`.

pkgname=voxtype-bin-rc
pkgver=2.0.0.rc.5
pkgrel=1
pkgdesc="Push-to-talk voice-to-text for Linux (pre-built unified 2.0 binary, release candidate channel)"
arch=('x86_64' 'aarch64')
url="https://voxtype.io"
license=('MIT')
depends=(
    'alsa-lib'
    'curl'
    'glibc'
    'libgcc'
)
optdepends=(
    'wtype: keyboard simulation for Wayland (recommended, best CJK support)'
    'dotool: keyboard simulation with layout support (KDE/GNOME compatible)'
    'ydotool: keyboard simulation fallback (X11/TTY support)'
    'wl-clipboard: clipboard support'
    'libnotify: desktop notifications'
    'pipewire: audio server (recommended)'
    'pipewire-alsa: ALSA compatibility for PipeWire (required if using PipeWire)'
    'pulseaudio: audio server (alternative to PipeWire)'
    'vulkan-icd-loader: GPU acceleration via Vulkan (auto-detected at runtime)'
    'ollama: local AI summarization for meeting mode'
    'gtk4-layer-shell: runtime for the GTK4 on-screen mic visualizer (voxtype-osd-gtk4)'
    'gtk4: the meeting/settings window on desktops without Quickshell (voxtype-meetings-gtk4)'
    'quickshell: Quickshell-based OSD and meeting frontend (opt in via [osd] frontend = "quickshell")'
)
provides=('voxtype')
conflicts=('voxtype' 'voxtype-bin')
backup=('etc/voxtype/config.toml')
install=voxtype-bin-rc.install
validpgpkeys=(
    # Peter Jackson's offline maintainer primary. Signed binary .asc files
    # through v0.7.4 and cross-signed the CI primary below.
    'E79F5BAF8CD51A806AA27DBB7DA2709247D75BC6'
    # Voxtype CI release signing primary (cross-signed by E79F5BAF...).
    # Signs every release asset from v0.7.5 on, including this RC.
    '9CCF7915B750CAE8B095ED1AA3FC9F33FD209279'
)

# Reverse the rc-pkgver mangling so GitHub URLs use the real tag name.
# pkgver=2.0.0.rc.4 -> _upstream_ver=2.0.0-rc.3 -> tag v2.0.0-rc.3.
_upstream_ver="${pkgver/.rc/-rc}"
_github="https://github.com/peteonrails/voxtype/releases/download/v${_upstream_ver}"

source=(
    "voxtype-${_upstream_ver}.tar.gz::https://github.com/peteonrails/voxtype/archive/refs/tags/v${_upstream_ver}.tar.gz"
)

source_x86_64=(
    "voxtype-${pkgname}-${pkgver}-x86_64::${_github}/voxtype-${_upstream_ver}-linux-x86_64"
    "voxtype-${pkgname}-${pkgver}-x86_64.asc::${_github}/voxtype-${_upstream_ver}-linux-x86_64.asc"
    "voxtype-${pkgname}-${pkgver}-x86_64-osd::${_github}/voxtype-${_upstream_ver}-linux-x86_64-osd"
    "voxtype-${pkgname}-${pkgver}-x86_64-osd.asc::${_github}/voxtype-${_upstream_ver}-linux-x86_64-osd.asc"
    "voxtype-${pkgname}-${pkgver}-x86_64-osd-gtk4::${_github}/voxtype-${_upstream_ver}-linux-x86_64-osd-gtk4"
    "voxtype-${pkgname}-${pkgver}-x86_64-osd-gtk4.asc::${_github}/voxtype-${_upstream_ver}-linux-x86_64-osd-gtk4.asc"
    "voxtype-${pkgname}-${pkgver}-x86_64-osd-quickshell::${_github}/voxtype-${_upstream_ver}-linux-x86_64-osd-quickshell"
    "voxtype-${pkgname}-${pkgver}-x86_64-osd-quickshell.asc::${_github}/voxtype-${_upstream_ver}-linux-x86_64-osd-quickshell.asc"
    "voxtype-${pkgname}-${pkgver}-x86_64-audio-bridge::${_github}/voxtype-${_upstream_ver}-linux-x86_64-audio-bridge"
    "voxtype-${pkgname}-${pkgver}-x86_64-audio-bridge.asc::${_github}/voxtype-${_upstream_ver}-linux-x86_64-audio-bridge.asc"
    "voxtype-${pkgname}-${pkgver}-x86_64-meetings-gtk4::${_github}/voxtype-${_upstream_ver}-linux-x86_64-meetings-gtk4"
    "voxtype-${pkgname}-${pkgver}-x86_64-meetings-gtk4.asc::${_github}/voxtype-${_upstream_ver}-linux-x86_64-meetings-gtk4.asc"
)

source_aarch64=(
    "voxtype-${pkgname}-${pkgver}-aarch64::${_github}/voxtype-${_upstream_ver}-linux-aarch64"
    "voxtype-${pkgname}-${pkgver}-aarch64.asc::${_github}/voxtype-${_upstream_ver}-linux-aarch64.asc"
    "voxtype-${pkgname}-${pkgver}-aarch64-osd::${_github}/voxtype-${_upstream_ver}-linux-aarch64-osd"
    "voxtype-${pkgname}-${pkgver}-aarch64-osd.asc::${_github}/voxtype-${_upstream_ver}-linux-aarch64-osd.asc"
    "voxtype-${pkgname}-${pkgver}-aarch64-osd-gtk4::${_github}/voxtype-${_upstream_ver}-linux-aarch64-osd-gtk4"
    "voxtype-${pkgname}-${pkgver}-aarch64-osd-gtk4.asc::${_github}/voxtype-${_upstream_ver}-linux-aarch64-osd-gtk4.asc"
    "voxtype-${pkgname}-${pkgver}-aarch64-osd-quickshell::${_github}/voxtype-${_upstream_ver}-linux-aarch64-osd-quickshell"
    "voxtype-${pkgname}-${pkgver}-aarch64-osd-quickshell.asc::${_github}/voxtype-${_upstream_ver}-linux-aarch64-osd-quickshell.asc"
    "voxtype-${pkgname}-${pkgver}-aarch64-audio-bridge::${_github}/voxtype-${_upstream_ver}-linux-aarch64-audio-bridge"
    "voxtype-${pkgname}-${pkgver}-aarch64-audio-bridge.asc::${_github}/voxtype-${_upstream_ver}-linux-aarch64-audio-bridge.asc"
    "voxtype-${pkgname}-${pkgver}-aarch64-meetings-gtk4::${_github}/voxtype-${_upstream_ver}-linux-aarch64-meetings-gtk4"
    "voxtype-${pkgname}-${pkgver}-aarch64-meetings-gtk4.asc::${_github}/voxtype-${_upstream_ver}-linux-aarch64-meetings-gtk4.asc"
)

sha256sums=(
    '2f29d06c3f5f094a5ce207d6db5f292f24d7f59244fa3be2f4cd410df2024e3d'
)

sha256sums_x86_64=(
    'd0205bcba01ef5563ab72e582eb8f272fd1e34bb73dc0b9a7870d40963b5820b'
    'SKIP'
    '59f0bcf77ac15cf4c0926b191ba710cd7a2f1713ee7d0a91fb7b2656dc84b559'
    'SKIP'
    '490cb0e7a71bb8a69a3bc36eda47e06b7593e38f05f11d7e5c837b09ed96fc81'
    'SKIP'
    '2aecc62eb00e133c332dbfc7e72b5c3866a4bad68fa6e92c0ed1a380d30b1611'
    'SKIP'
    'dbfdb8bae510bf0dcded771d2fb0ce79e5c1dc61f0f03bd1e51fe4579355929f'
    'SKIP'
    '28246f41d7c8b6d5dd6bc611f6513d74f3139e1111d63204d5f771b6bbd0135d'
    'SKIP'
)

sha256sums_aarch64=(
    '36cab867e15ab56a1dbe426cab493f06f2ce1445d5511d090262083f0c6a2388'
    'SKIP'
    '9784be5c1fc6ab9f6f9c33bf9ffae512ea514a585a8f4ec3b8023925634ce912'
    'SKIP'
    '47b3a7797a1b845585879031ea816ea4930817ba8df226abd49fff0b5193aff2'
    'SKIP'
    '8bff5ca53e0514652cc364e849f1a9380e9071ccfb5d9aeb66c87c9881b618e4'
    'SKIP'
    'a05fbaf7059b7d92f440f303814eeeddb62320e98133c3165a67fe73f6050f9e'
    'SKIP'
    '7f3c4d3058791cddfa1b555c311b3c88ac62d9b06205f60402c122067e35f34b'
    'SKIP'
)

package() {
    local src="$srcdir/voxtype-${pkgname}-${pkgver}-${CARCH}"
    local tree="$srcdir/voxtype-${_upstream_ver}"

    # Install unified 2.0 binary directly to /usr/bin/voxtype
    install -Dm755 "${src}" "$pkgdir/usr/bin/voxtype"

    # Companion binaries: OSD launcher + frontends + GTK4 meetings/settings window
    install -Dm755 "${src}-osd" "$pkgdir/usr/lib/voxtype/voxtype-osd"
    install -Dm755 "${src}-osd-gtk4" "$pkgdir/usr/lib/voxtype/voxtype-osd-gtk4"
    install -Dm755 "${src}-osd-quickshell" "$pkgdir/usr/lib/voxtype/voxtype-osd-quickshell"
    install -Dm755 "${src}-meetings-gtk4" "$pkgdir/usr/lib/voxtype/voxtype-meetings-gtk4"
    install -d "$pkgdir/usr/bin"
    ln -sf /usr/lib/voxtype/voxtype-osd "$pkgdir/usr/bin/voxtype-osd"

    # voxtype-audio-bridge: NDJSON sidecar for Quickshell OSD
    install -Dm755 "${src}-audio-bridge" "$pkgdir/usr/bin/voxtype-audio-bridge"

    # Native messaging host for the meeting speaker browser extension
    install -Dm755 "$tree/packaging/scripts/meeting-speaker-host" \
        "$pkgdir/usr/lib/voxtype/meeting-speaker-host"

    # Quickshell QML tree (OSD and standalone meeting view)
    install -d "$pkgdir/usr/share/voxtype"
    cp -a "$tree/quickshell" "$pkgdir/usr/share/voxtype/"
    find "$pkgdir/usr/share/voxtype/quickshell" -type f -exec chmod 644 {} +
    find "$pkgdir/usr/share/voxtype/quickshell" -type d -exec chmod 755 {} +

    # Omarchy Settings plugin in versioned layout: io.voxtype.settings/<version>/Panel.qml
    bash "$tree/scripts/stage-omarchy-plugin.sh" \
        "$tree/omarchy-plugin" \
        "$pkgdir/usr/share/voxtype/omarchy-plugin"
    local _plugin="$pkgdir/usr/share/voxtype/omarchy-plugin/io.voxtype.settings"
    if [[ ! -f $_plugin/$_upstream_ver/Panel.qml ]] ||
        ! grep -q "\"version\"[[:space:]]*:[[:space:]]*\"$_upstream_ver\"" "$_plugin/manifest.json"; then
        printf '==> ERROR: voxtype-bin-rc: Omarchy plugin manifest does not match version %s\n' \
            "$_upstream_ver" >&2
        return 1
    fi

    # OSD style packages, recipes, and browser extension
    install -d "$pkgdir/usr/share/voxtype/osd" \
        "$pkgdir/usr/share/voxtype/osd-recipes" \
        "$pkgdir/usr/share/voxtype/browser-extension"
    cp -a "$tree/examples/osd-packages/." "$pkgdir/usr/share/voxtype/osd/"
    find "$pkgdir/usr/share/voxtype/osd" -type f -exec chmod 644 {} +
    find "$pkgdir/usr/share/voxtype/osd" -type d -exec chmod 755 {} +
    cp -a "$tree/examples/osd-recipes/." "$pkgdir/usr/share/voxtype/osd-recipes/"
    find "$pkgdir/usr/share/voxtype/osd-recipes" -type f -exec chmod 644 {} +
    find "$pkgdir/usr/share/voxtype/osd-recipes" -type d -exec chmod 755 {} +
    cp -a "$tree/browser-extension/extension/." "$pkgdir/usr/share/voxtype/browser-extension/"
    find "$pkgdir/usr/share/voxtype/browser-extension" -type f -exec chmod 644 {} +
    find "$pkgdir/usr/share/voxtype/browser-extension" -type d -exec chmod 755 {} +

    # Desktop entries, terminal launcher, and icons
    install -Dm755 "$tree/packaging/scripts/voxtype-configure-launcher" \
        "$pkgdir/usr/bin/voxtype-configure-launcher"
    install -Dm644 "$tree/packaging/voxtype-configure.desktop" \
        "$pkgdir/usr/share/applications/voxtype-configure.desktop"
    install -Dm644 "$tree/packaging/voxtype.desktop" \
        "$pkgdir/usr/share/applications/voxtype.desktop"
    install -Dm644 "$tree/packaging/voxtype-meetings.desktop" \
        "$pkgdir/usr/share/applications/voxtype-meetings.desktop"
    install -Dm644 "$tree/assets/icon.svg" \
        "$pkgdir/usr/share/icons/hicolor/scalable/apps/voxtype.svg"
    install -Dm644 "$tree/assets/icon.png" \
        "$pkgdir/usr/share/icons/hicolor/128x128/apps/voxtype.png"

    # Default configuration and systemd user service
    install -Dm644 "$tree/config/default.toml" "$pkgdir/etc/voxtype/config.toml"
    install -Dm644 "$tree/packaging/systemd/voxtype.service" \
        "$pkgdir/usr/lib/systemd/user/voxtype.service"

    # Documentation and license
    install -Dm644 "$tree/README.md" "$pkgdir/usr/share/doc/$pkgname/README.md"
    install -Dm644 "$tree/THIRD_PARTY.md" "$pkgdir/usr/share/doc/$pkgname/THIRD_PARTY.md"
    install -Dm644 "$tree/LICENSE" "$pkgdir/usr/share/licenses/$pkgname/LICENSE"

    # Shell completions
    install -Dm644 "$tree/packaging/completions/voxtype.bash" \
        "$pkgdir/usr/share/bash-completion/completions/voxtype"
    install -Dm644 "$tree/packaging/completions/voxtype.zsh" \
        "$pkgdir/usr/share/zsh/site-functions/_voxtype"
    install -Dm644 "$tree/packaging/completions/voxtype.fish" \
        "$pkgdir/usr/share/fish/vendor_completions.d/voxtype.fish"
}
