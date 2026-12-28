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
#      "v2.0.0-rc.3" becomes pkgver=2.0.0.rc.3. The `_upstream_ver` line below
#      reverses the substitution for the GitHub download URLs.
#   2. Reset `pkgrel=1`. New binaries always need a fresh pkgver so AUR helpers
#      re-download instead of trusting their cache.
#   3. Fill in `sha256sums_*` from the uploaded release SHA256SUMS.txt.
#   4. Run `makepkg --printsrcinfo > .SRCINFO`.

pkgname=voxtype-bin-rc
pkgver=2.0.0.rc.3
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
# pkgver=2.0.0.rc.3 -> _upstream_ver=2.0.0-rc.3 -> tag v2.0.0-rc.3.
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
    '8ab7bf74c533ff2f5bf6ae68ffdd019b08f889915e4f2538e86ba2aa83a816fc'
)

sha256sums_x86_64=(
    '4169e5e4d49e627ea7ff78cdde0b26fa68f562dc97ebd9cc9516972e32c06294'
    'SKIP'
    '45b4d63b60295081a3f042d2fabf7f3540e82edbaaca501041b7e7c927bd883a'
    'SKIP'
    '6ec3b9b4976977a994fb89c49d05330461baa5e5cc2ed37fa1754c0ffb6dfda9'
    'SKIP'
    '4c10bf7fddec795c451a7e06f10d8a0275f5fb8a3f24125a228999a6c7f437d9'
    'SKIP'
    '1925ec5ad399ba5da1693971139f5aafc7dc95dcb0e6236d9790724e4c442367'
    'SKIP'
    '4d973605691403efe8a909d05543acf799d4862d82d78be84cff59065b5bfd4e'
    'SKIP'
)

sha256sums_aarch64=(
    '9e7cab8213471a684d5ba717ca79573ed3f716ea9a5d3baf9121581ab2e5f145'
    'SKIP'
    '4d104ab07dde1578354657679a893021a48427b163ad5424f1be7fd50183de9f'
    'SKIP'
    'f3f320b201ee23e5e0987bebfdec6efe6402255d3a17a71bd7c9fc4acbfdc076'
    'SKIP'
    '72eaf9e7af63d1a5322d225f8b5fa5fcfd258cbcd627faaf2411324528ef9ca6'
    'SKIP'
    '048d7335c416423004582323ad3a95380b0a5b3a45f25f6950dfc83d356c08db'
    'SKIP'
    '74ec818f53aa1cd3ba230fba93f4b57e54bbd76caa3eecf6128aac5ed57d9bd4'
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
