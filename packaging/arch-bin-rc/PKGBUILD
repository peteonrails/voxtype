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
pkgver=2.1.0.rc.1
pkgrel=1
pkgdesc="Push-to-talk voice-to-text for Linux (pre-built unified binary, release candidate channel)"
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
    'faf4dc6a349da4d9008279748fb09494db119d6e404ba5595c7b03fdda470494'
)

sha256sums_x86_64=(
    'bf97ec8c01e4ceebd4cd0b9d3d8092b9dd2266ba5130d7617c9c2a197bde2972'
    'SKIP'
    'f6886d3b71fb99bf1157db330c9e7dd7c9c9ea1833f3625a3b17ceb0e3d9f6a5'
    'SKIP'
    '2ead8c0e19aa931892e23d194817a9fd59d2783f7c52bc2624653fc6a559bc09'
    'SKIP'
    'd11cabbaee6e568eba55948df0b5ab9dcb4d099ba52cf6cf317561ad7a99703c'
    'SKIP'
    '99abb4ba13270a8f74507c7b904ddc9cc9bde05f2c4ac170b6e3cfab7318c808'
    'SKIP'
    '58cc00e9b6586fb3ba8f8ce28ecd69c940eb0dee4ae0d1d9183e47aef3c36057'
    'SKIP'
)

sha256sums_aarch64=(
    '704ed85f29694b3e1d549ab3017fd2d6c8bd3e047b8d7f5d33ecb5f303a4caa6'
    'SKIP'
    '688e6732ea2ae49399cec57fce85c5255e7d18f15776c300aaaa2ebca27f9dc4'
    'SKIP'
    'ad622866ff8946ca0c3865c5765c46217e1716f2cf41314fb0effe9a59363df1'
    'SKIP'
    '022a5a7f92366d8eb03b5b15f28c3a60ad9366f5f7027c1a479e3f1dce4e4975'
    'SKIP'
    'a822a38dcd5663ff89b55383ad41a8f4e0c382c4f2f0b5a7f3d621a50c06a6e0'
    'SKIP'
    'b749446d4ff1e5cd796a1fa479efe372827c0b6c71e7b5476e31b387209fe353'
    'SKIP'
)

package() {
    local src="$srcdir/voxtype-${pkgname}-${pkgver}-${CARCH}"
    local tree="$srcdir/voxtype-${_upstream_ver}"

    # Install unified 2.0 binary at /usr/lib/voxtype/voxtype; post_install and
    # post_upgrade link /usr/bin/voxtype -> /usr/lib/voxtype/voxtype.
    # Keeping /usr/bin/voxtype out of the package manifest prevents pacman
    # file-conflict errors when upgrading from 1.x packages where /usr/bin/voxtype
    # was an untracked symlink or wrapper script created in post_install.
    install -Dm755 "${src}" "$pkgdir/usr/lib/voxtype/voxtype"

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
    install -Dm644 "$tree/packaging/voxtype.desktop" \
        "$pkgdir/usr/share/applications/voxtype.desktop"
    if [[ -f "$tree/packaging/io.voxtype.Settings.desktop" ]]; then
        install -Dm644 "$tree/packaging/io.voxtype.Settings.desktop" \
            "$pkgdir/usr/share/applications/io.voxtype.Settings.desktop"
        install -Dm644 "$tree/packaging/io.voxtype.Meetings.desktop" \
            "$pkgdir/usr/share/applications/io.voxtype.Meetings.desktop"
        install -Dm644 "$tree/packaging/io.voxtype.History.desktop" \
            "$pkgdir/usr/share/applications/io.voxtype.History.desktop"
    else
        # Compatibility with pre-2.0.1 RC source tarballs (e.g. 2.0.0-rc.5)
        install -Dm644 "$tree/packaging/voxtype-configure.desktop" \
            "$pkgdir/usr/share/applications/voxtype-configure.desktop"
        install -Dm644 "$tree/packaging/voxtype-meetings.desktop" \
            "$pkgdir/usr/share/applications/voxtype-meetings.desktop"
    fi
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
