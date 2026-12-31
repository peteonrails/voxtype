# Voxtype Installation Guide

This guide covers installing Voxtype on Linux and macOS.

## Table of Contents

- [System Requirements](#system-requirements)
- [Quick Install](#quick-install)
- [Installation Methods](#installation-methods)
  - [Arch Linux](#arch-linux)
  - [Debian / Ubuntu](#debian--ubuntu)
  - [Fedora / RHEL](#fedora--rhel)
  - [macOS](#macos)
  - [NixOS](#nixos)
  - [AppImage](#appimage)
  - [Build from Source](#build-from-source)
- [Post-Install Setup](#post-install-setup)
- [GPU Acceleration](#gpu-acceleration)
- [Verifying the Install](#verifying-the-install)
- [Uninstall](#uninstall)
- [Troubleshooting](#troubleshooting)

---

## System Requirements

### Platforms

- **Linux:** any desktop. Optimized for Wayland, works on X11.
- **macOS:** Apple Silicon (arm64), macOS 13 Ventura or later.
- Architectures: x86_64 (x86-64-v2 or newer) and aarch64 on Linux; arm64 on macOS.

### CPU and architecture (prebuilt Linux binaries)

Voxtype 2.0 ships one unified Linux binary per architecture backed by `voxasr`:

- `voxtype-2.0.0-linux-x86_64` (requires **x86-64-v2**: SSE4.2, POPCNT, SSSE3, CMPXCHG16B - Intel Nehalem 2008+ or AMD Bulldozer 2011+ and newer)
- `voxtype-2.0.0-linux-aarch64` (ARM64 / Snapdragon X / Raspberry Pi 4 and 5 / Ampere / Graviton)

CPU SIMD kernels (AVX-512, AVX2, ARM64 NEON / `FEAT_DotProd` / `FEAT_I8MM`) and Vulkan GPU (`libvulkan` via `dlopen`) are detected at runtime. Hexagon NPU is detected automatically on Snapdragon X laptops. No separate `avx2`, `avx512`, `vulkan`, `onnx-cuda`, or `onnx-migraphx` binary variants are needed. Below x86-64-v2, [build from source](#build-from-source) with `-C target-cpu=native`. Voxtype installs a SIGILL handler at startup that prints which case you hit instead of a raw "Illegal instruction" crash.

### glibc (Linux prebuilt binaries, .deb, and .rpm)

The unified `voxtype` binary (including runtime CPU SIMD and `dlopen` Vulkan GPU acceleration) requires **glibc 2.34+**:

| Distro | Minimum version (core `voxtype`) | glibc |
|--------|----------------------------------|-------|
| Ubuntu | 22.04 (Jammy) | 2.35 |
| Debian | Bookworm (12) | 2.36 |
| Fedora | 39 | 2.38 |
| AlmaLinux / RHEL | 9 | 2.34 |
| openSUSE | Leap 16.0 / Tumbleweed | 2.38+ |
| Arch Linux | Rolling | 2.40+ |

Optional GTK4 companion binaries (`voxtype-osd-gtk4`, `voxtype-meetings-gtk4`) require glibc 2.39+ and GTK 4.14+ (Ubuntu 24.04+, Debian 13+, Fedora 40+, openSUSE Tumbleweed). On older distros you can run core `voxtype` natively or [build from source](#build-from-source).

### Runtime dependencies

| Component | Required? | Purpose |
|-----------|-----------|---------|
| PipeWire (with `pipewire-alsa`) or PulseAudio | Yes | Audio capture |
| `input` group membership | No (only for the built-in evdev hotkey) | Lets voxtype read the keyboard itself. It lets every program read every keystroke, so prefer compositor keybindings ([trade-off](USER_MANUAL.md#the-input-group-trade-off)) |
| `wtype` | Recommended (Wayland) | Best Unicode/CJK typing support |
| `kwin-type` / `kwtype` | Optional (KDE Plasma Wayland) | Native KWin typing via `driver_order` (no uinput needed) |
| `dotool` | Recommended (KDE/GNOME Wayland) | Typing on compositors that don't speak the virtual-keyboard protocol |
| `ydotool` | Fallback (X11/TTY) | Requires a daemon |
| `wl-clipboard` | Recommended | Clipboard fallback |
| `libnotify` | Optional | Desktop notifications |
| `playerctl` | Not needed | Media pausing talks D-Bus directly since v1.0.0; earlier versions shelled out to it |
| `gtk4-layer-shell` | Optional | Runtime for the GTK4 OSD visualizer |

> **PipeWire users:** install `pipewire-alsa` so ALSA-based apps like Voxtype can capture audio. Without it you get "device not available" errors.

### Build dependencies (source builds only)

| Package | Arch | Debian/Ubuntu | Fedora |
|---------|------|---------------|--------|
| Rust toolchain | `rustup` | `cargo rustc` | `rust cargo` |
| ALSA dev | `alsa-lib` | `libasound2-dev` | `alsa-lib-devel` |
| Clang | `clang` | `libclang-dev` | `clang-devel` |
| CMake | `cmake` | `cmake` | `cmake` |
| pkg-config | `pkgconf` | `pkg-config` | `pkgconf` |

For the GTK4 OSD frontend, additionally install `gtk4` + `gtk4-layer-shell`.

---

## Quick Install

Pick your distro from the list below. The fastest path on each:

- **Arch:** `paru -S voxtype-bin`
- **Debian/Ubuntu:** `sudo apt install ./voxtype_2.0.0-1_amd64.deb` (or `voxtype_2.0.0-1_arm64.deb` on ARM64)
- **Fedora / openSUSE / AlmaLinux / RHEL:** `sudo dnf install ./voxtype-2.0.0-1.x86_64.rpm` or `sudo zypper install ./voxtype-2.0.0-1.x86_64.rpm` (or `aarch64.rpm` on ARM64)
- **Homebrew (Linux & macOS CLI):** `brew install peteonrails/voxtype/voxtype`
- **macOS (App):** `brew install --cask peteonrails/voxtype/voxtype`
- **NixOS:** `nix profile install github:peteonrails/voxtype/v2.0.0`
- **Standalone Linux binaries:** `voxtype-2.0.0-linux-x86_64` and `voxtype-2.0.0-linux-aarch64` from [GitHub Releases](https://github.com/peteonrails/voxtype/releases/tag/v2.0.0)
- **AppImage (Linux / Silverblue / Bazzite):** `voxtype-2.0.0-x86_64.AppImage` or `voxtype-2.0.0-aarch64.AppImage` from [GitHub Releases](https://github.com/peteonrails/voxtype/releases/tag/v2.0.0); see [AppImage](#appimage)

After install, see [Post-Install Setup](#post-install-setup) for the model download, hotkey, and systemd-service steps.

---

## Installation Methods

### Arch Linux

Three AUR packages, two prebuilt channels plus a from-source option:

- **`voxtype-bin`** - prebuilt unified binary from the latest stable release. **Recommended for most users.**
- **`voxtype-bin-rc`** - prebuilt unified binary from the latest GitHub *pre-release* (e.g., `v2.0.0-rc.5`). Use this if you want to help test upcoming features before they ship to stable. Otherwise stay on `voxtype-bin`.
- **`voxtype`** - builds from source via cargo.

```bash
# Recommended: stable prebuilt binaries
paru -S voxtype-bin       # or: yay -S voxtype-bin

# Release-candidate channel (for testers)
paru -S voxtype-bin-rc    # or: yay -S voxtype-bin-rc

# Or build from source
paru -S voxtype           # or: yay -S voxtype

# Or manual AUR clone
git clone https://aur.archlinux.org/voxtype-bin.git
cd voxtype-bin && makepkg -si
```

`voxtype-bin-rc` conflicts with both `voxtype-bin` and `voxtype`. Switching channels is a remove-then-install:

```bash
# stable -> RC
yay -R voxtype-bin && yay -S voxtype-bin-rc

# RC -> stable (do this once the next stable ships)
yay -R voxtype-bin-rc && yay -S voxtype-bin
```

Recommended optional packages:

```bash
sudo pacman -S wtype wl-clipboard libnotify gtk4-layer-shell pipewire-alsa
```

`voxtype-bin` installs the single unified `/usr/bin/voxtype` binary directly with no wrapper script and no variant selection flags needed.

The deb, rpm and AUR packages also install the Omarchy Settings panel at
`/usr/share/voxtype/omarchy-plugin/io.voxtype.settings`. On Omarchy the daemon
links it into `~/.config/omarchy/plugins` on first start, or run
`voxtype setup omarchy`. See the user manual's "Omarchy Settings panel" section.

#### Development source package

For unreleased fixes, the repository includes a [`voxtype-git` PKGBUILD](https://github.com/peteonrails/voxtype/blob/dev/packaging/arch-git/README.md)
that builds the latest `dev` branch along with the OSD frontends and the GTK4
meetings window. Build it locally from a repository checkout:

```bash
cd packaging/arch-git
makepkg -si
```

This replaces the installed stable package. Development builds may contain
regressions and require compilation on each update. The package is tuned for
the CPU it is built on, so build it on the machine that will run it. See the
packaging README for included engines, optional runtime dependencies, CPU
tuning, and rebuild instructions.

### Debian / Ubuntu

Core `voxtype` runs on Ubuntu 22.04+ and Debian 12+ (glibc 2.34+). Optional GTK4 companions (`voxtype-osd-gtk4`, `voxtype-meetings-gtk4`) need Ubuntu 24.04+ or Debian 13+.

```bash
# x86_64
wget https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype_2.0.0-1_amd64.deb
sudo apt install ./voxtype_2.0.0-1_amd64.deb

# ARM64 / Snapdragon X
wget https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype_2.0.0-1_arm64.deb
sudo apt install ./voxtype_2.0.0-1_arm64.deb
```

Recommended optional packages:

```bash
sudo apt install wtype wl-clipboard libnotify-bin pipewire-alsa libvulkan1
```

The `.deb` installs the unified `/usr/bin/voxtype` binary directly. CPU SIMD, Vulkan GPU (`libvulkan1`), and Snapdragon X Hexagon NPU are detected automatically at runtime.

### Fedora / openSUSE / AlmaLinux / RHEL

The `.rpm` uses ELF soname dependencies and weak `Recommends`, so it installs cleanly on Fedora 39+, openSUSE Tumbleweed / Leap 16.0, AlmaLinux / RHEL 9+, and ALT Linux (glibc 2.34+ for core `voxtype`).

```bash
# x86_64 (Fedora / AlmaLinux / RHEL)
wget https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-1.x86_64.rpm
sudo dnf install ./voxtype-2.0.0-1.x86_64.rpm

# x86_64 (openSUSE Tumbleweed / Leap)
sudo zypper install --allow-unsigned-rpm ./voxtype-2.0.0-1.x86_64.rpm

# x86_64 (ALT Linux; the path must be absolute)
sudo apt-get update && sudo apt-get install "$PWD/voxtype-2.0.0-1.x86_64.rpm"

# ARM64 / Snapdragon X
wget https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-1.aarch64.rpm
sudo dnf install ./voxtype-2.0.0-1.aarch64.rpm
```

Recommended optional packages:

```bash
sudo dnf install wtype wl-clipboard libnotify pipewire-alsa vulkan-loader
```

Fedora's ydotool ships as a system service that needs extra setup. See [TROUBLESHOOTING.md](TROUBLESHOOTING.md#ydotool-daemon-not-running) if you need ydotool specifically. Otherwise `wtype` (Wayland) or `dotool` (KDE/GNOME Wayland) is the better default.

### macOS

Universal binary: Apple Silicon and Intel. Runs every local GGUF engine in-process via `voxasr` with no ONNX Runtime companion libraries.

```bash
brew install --cask peteonrails/voxtype/voxtype
voxtype setup first-run --download   # download the recommended model for this Mac
# or, to dictate with a cloud engine instead:
voxtype configure
```

Installing downloads no speech model. Until there is a model or a cloud engine, Voxtype asks how to transcribe in a dialog: **Download a model** (the recommended one for this Mac, with progress notifications), **Use the cloud** (opens `voxtype configure` in Terminal) or **Later**, which leaves a notification naming the two commands above. `voxtype setup first-run` on its own shows the recommended model and why.

Or download the universal macOS disk image (`voxtype-2.0.0-macos-universal.dmg`) from the [latest release](https://github.com/peteonrails/voxtype/releases/latest). First launch opens a setup wizard that walks you through accessibility permissions and the FN-key hotkey. Run `voxtype setup first-run --download` (or `voxtype configure` for the cloud) to choose how to transcribe.

### Snapdragon X and ARM64 Linux

Voxtype 2.0 ships first-class ARM64 packages (`voxtype_2.0.0-1_arm64.deb`, `voxtype-2.0.0-1.aarch64.rpm`) and a standalone unified binary (`voxtype-2.0.0-linux-aarch64`):

- Runtime-dispatched ARM64 NEON, `FEAT_DotProd`, and `FEAT_I8MM` kernels (`voxasr-arm`) run out of the box.
- Runtime `dlopen` Vulkan GPU support and Hexagon NPU detection on Snapdragon X laptops.
- Cohere Transcribe and Parakeet run at 14-15x real-time on CPU out of the box.
- Settings displays the active backend in the hardware acceleration badge, backed by `voxtype info accel --json`.

### NixOS

A flake ships the unified `voxasr` binary with runtime `vulkan-loader` support built in:

```bash
# Imperative install
nix profile install github:peteonrails/voxtype/v2.0.0

# Optional GTK4 companion
nix build github:peteonrails/voxtype/v2.0.0#meetings-gtk4

# Or pin in your flake inputs
inputs.voxtype.url = "github:peteonrails/voxtype/v2.0.0";
```

#### Binary Cache (Cachix)

Pre-built NixOS closures for `x86_64-linux` and `aarch64-linux` are published to Cachix (`https://voxtype.cachix.org`) so you don't have to compile from source. `flake.nix` declares the cache via `nixConfig` (used automatically with `--accept-flake-config`), or you can add it permanently in `configuration.nix`:

```nix
nix.settings = {
  extra-substituters = [ "https://voxtype.cachix.org" ];
  extra-trusted-public-keys = [
    "voxtype.cachix.org-1:HCgWuyuRjPY4M1bb/gVJn2FLKDxmIfrE0/C4iNbXcMc="
  ];
};
```

Each voxtype package includes the unified binary, the Quickshell QML tree (the OSD and the Voxtype Meetings view), the Voxtype Configuration and Voxtype Meetings desktop entries, and the `voxtype` icon. The GTK4 companion (`voxtype-meetings-gtk4`), which provides both `voxtype settings` on desktops without the Omarchy panel and `voxtype meeting view` on desktops without Quickshell, is its own output, `meetings-gtk4`. Install it beside the voxtype package so the daemon finds it on `PATH`. The wrapper puts the typing and clipboard tools on `PATH`, and appends ffmpeg, the PulseAudio client tools (`parec`, `pactl`, `paplay`), xdg-utils and bubblewrap for the meeting features, plus curl for model downloads and `which` for the output driver probes, so the system's own copies take precedence when present.

Two things the meeting features use are not included:

- **PipeWire tools** (`pw-dump` for call detection, `pw-play` for playback). They only work against a running PipeWire, and `services.pipewire.enable = true` already installs them.
- **Quickshell.** The meeting view and the Quickshell OSD need it, so add `pkgs.quickshell` to your packages to use them.

### Standalone Linux binaries (manual install)

If you prefer a standalone binary over `.deb`, `.rpm`, or AUR, grab the unified binary for your architecture:

```bash
# x86_64
curl -L https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-linux-x86_64 \
  -o /tmp/voxtype
chmod 755 /tmp/voxtype
sudo mv /tmp/voxtype /usr/local/bin/voxtype
voxtype --version

# aarch64 (Snapdragon X, Raspberry Pi 4/5, Ampere, AWS Graviton)
curl -L https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-linux-aarch64 \
  -o /tmp/voxtype
chmod 755 /tmp/voxtype
sudo mv /tmp/voxtype /usr/local/bin/voxtype
voxtype --version
```

Once installed, the rest of the setup (models, keybinding) is the same on both architectures. Skip to [Post-Install Setup](#post-install-setup).

### AppImage

Official GPG-signed Voxtype 2.0 single-binary AppImages ship for both `x86_64` and `aarch64`:

- `voxtype-2.0.0-x86_64.AppImage` (x86-64-v2+ Linux)
- `voxtype-2.0.0-aarch64.AppImage` (ARM64 / Snapdragon X / Raspberry Pi 4 and 5)

Each AppImage uses the static-FUSE3 `type2-runtime` (works out of the box with `fuse3`—no `libfuse.so.2` or `fuse-libs` package required), detects CPU SIMD, Vulkan GPU, and Hexagon NPU at runtime with no variant suffix selection, and embeds `.zsync` update metadata (`voxtype-2.0.0-x86_64.AppImage.zsync` / `voxtype-2.0.0-aarch64.AppImage.zsync`).

#### Download and verify (GPG + SHA-256)

```bash
# x86_64:
curl -LO https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-x86_64.AppImage
curl -LO https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-x86_64.AppImage.asc

# aarch64 (uncomment instead of x86_64 on ARM64):
# curl -LO https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-aarch64.AppImage
# curl -LO https://github.com/peteonrails/voxtype/releases/download/v2.0.0/voxtype-2.0.0-aarch64.AppImage.asc

curl -LO https://github.com/peteonrails/voxtype/releases/download/v2.0.0/SHA256SUMS.txt
curl -LO https://github.com/peteonrails/voxtype/releases/download/v2.0.0/SHA256SUMS.txt.asc

# Verify the GPG signatures and SHA-256 checksum
gpg --verify SHA256SUMS.txt.asc SHA256SUMS.txt
gpg --verify voxtype-2.0.0-x86_64.AppImage.asc voxtype-2.0.0-x86_64.AppImage
sha256sum -c --ignore-missing SHA256SUMS.txt
```

#### Install to `~/.local/bin` (or Gear Lever)

```bash
mkdir -p ~/.local/bin
chmod +x voxtype-2.0.0-x86_64.AppImage
mv voxtype-2.0.0-x86_64.AppImage ~/.local/bin/voxtype.AppImage
ln -sf ~/.local/bin/voxtype.AppImage ~/.local/bin/voxtype
voxtype --version
```

Ensure `~/.local/bin` is in your `PATH`. To manage desktop integration and delta updates via the embedded `.zsync` metadata (`voxtype-2.0.0-x86_64.AppImage.zsync` or `voxtype-2.0.0-aarch64.AppImage.zsync`), open the `.AppImage` file in **Gear Lever** instead of moving it manually, or update later with `appimageupdatetool`.

#### Fedora Silverblue / Bluefin / Bazzite / Aurora

Voxtype 2.0 AppImages run on immutable ostree/bootc desktops without `rpm-ostree` layering or `fuse-libs`:

1. **Place the AppImage in `~/.local/bin` and restore its SELinux label** (or integrate with **Gear Lever**):

   ```bash
   mkdir -p ~/.local/bin
   chmod +x voxtype-2.0.0-x86_64.AppImage
   mv voxtype-2.0.0-x86_64.AppImage ~/.local/bin/voxtype.AppImage
   ln -sf ~/.local/bin/voxtype.AppImage ~/.local/bin/voxtype
   restorecon -v ~/.local/bin/voxtype.AppImage
   ```

   SELinux enforces execution labels for `systemd --user` services; keeping the AppImage inside `~/.local/bin` and running `restorecon` prevents `status=203/EXEC` startup failures.

2. **Initialize your config and RemoteDesktop portal output (`[output] driver_order = ["portal"]`):**

   ```bash
   ~/.local/bin/voxtype setup first-run --download
   ```

   On GNOME (Silverblue, Bluefin) and KDE Plasma (Kinoite, Bazzite, Aurora) Wayland with no CLI typing tools installed, `voxtype setup` automatically sets `[output] driver_order = ["portal"]` in new configs so Voxtype types via the persistent XDG RemoteDesktop portal with zero host package layering. On an existing `~/.config/voxtype/config.toml`, add or update:

   ```toml
   [output]
   driver_order = ["portal"]
   ```

   (On wlroots atomic spins such as Sway Atomic / Sericea, you can layer `wtype` with `rpm-ostree install wtype`.)

3. **Bind a desktop keyboard shortcut to `voxtype record toggle`:**

   Disable the built-in evdev hotkey in `~/.config/voxtype/config.toml`:

   ```toml
   [hotkey]
   enabled = false
   ```

   Then add a custom shortcut in GNOME Settings → Keyboard → Custom Shortcuts or KDE System Settings → Shortcuts → Custom Shortcuts running `~/.local/bin/voxtype record toggle` (or `voxtype record toggle` if `~/.local/bin` is on your session `PATH`).

4. **Install and start the `systemd --user` service:**

   ```bash
   ~/.local/bin/voxtype.AppImage setup systemd
   # Or, with ~/.local/bin on PATH:
   # voxtype setup systemd
   ```

   This writes `~/.config/systemd/user/voxtype.service` pointing to `~/.local/bin/voxtype.AppImage` and enables it. On your first dictation with `driver_order = ["portal"]`, approve the desktop's one-time RemoteDesktop permission dialog.

5. **Optional `input` group (`nss-altfiles`) if you want built-in evdev hotkeys:**

   Most users should keep desktop shortcuts (`voxtype record toggle`) and skip the `input` group. If you intentionally enable `[hotkey] enabled = true` on Silverblue, Bluefin, Bazzite, or Aurora, note that base groups live in `/usr/lib/group` via `nss-altfiles` rather than `/etc/group`. See [TROUBLESHOOTING.md](TROUBLESHOOTING.md#nss-altfiles-input-group-missing-on-silverblue-or-atomic-fedora) before running `usermod -aG input "$USER"`.

### Build from Source

For older distros, custom CPU targets (pre-Haswell hardware), or non-default feature combinations.

```bash
# 1. Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# 2. Install build dependencies for your distro
# Arch:
sudo pacman -S rustup alsa-lib clang cmake pkgconf
# Debian/Ubuntu:
sudo apt install cargo libasound2-dev libclang-dev cmake pkg-config
# Fedora:
sudo dnf install rust cargo alsa-lib-devel clang-devel cmake pkgconf

# 3. Clone and build
git clone https://github.com/peteonrails/voxtype
cd voxtype
cargo build --release

# 4. Install
sudo install -Dm755 target/release/voxtype /usr/local/bin/voxtype
```

#### Feature flags

A default `cargo build --release` includes the full native `voxasr` GGUF engine lineup (Whisper, Parakeet, Cohere, Canary-1B-v2, Qwen3-ASR, Voxtral Mini, Kyutai STT, Paraformer, Moonshine, SenseVoice, GigaAM, Omnilingual, Dolphin, Sortformer + ECAPA diarization, GTCRN, XLM-R punctuation, and Silero VAD), runtime CPU SIMD dispatch, and `dlopen` Vulkan loading. Optional companion features:

| Feature | What it adds |
|---------|--------------|
| `osd-gtk4` | GTK4 on-screen visualizer |
| `osd-native` | Lightweight software-rendered Wayland OSD with the Quickshell look (no GPU) |
| `meetings-gtk4` | GTK4 meetings window (`voxtype-meetings-gtk4`) |

#### Pre-Haswell CPUs

If you're on a pre-2013 Intel or pre-2015 AMD CPU, set `target-cpu=native` to use whatever instructions your CPU actually supports:

```bash
RUSTFLAGS="-C target-cpu=native" cargo build --release
```

---

## Post-Install Setup

> Most settings can be configured interactively with `voxtype settings` (opens the Omarchy panel on Omarchy, or the GTK4 settings window when `voxtype-meetings-gtk4` is installed) or `voxtype configure` in a terminal (also available as "Voxtype Configuration" in Walker, fuzzel, rofi, KRunner, or GNOME Activities). The steps below cover first-run transcription setup and the system-level pieces the settings UI does not change for you.

### 1. Bind a key to `voxtype record`

Bind `voxtype record start` and `voxtype record stop` (push-to-talk) or `voxtype record toggle` in your compositor or desktop, and set `[hotkey] enabled = false`. Instructions for each desktop are in the [User Manual](USER_MANUAL.md#compositor-keybindings). This needs no extra permissions.

The built-in evdev hotkey is a fallback for desktops where nothing can run `voxtype record`. It needs `input` group membership, which lets every program you run read every keystroke. Don't add it on Hyprland or Omarchy, which removes users from the group on purpose; see [The `input` group trade-off](USER_MANUAL.md#the-input-group-trade-off).

### 2. Choose how to transcribe (first run)

Installing Voxtype does not automatically download a speech model. On first run with no model downloaded and no cloud provider configured, `voxtype settings` and `voxtype setup first-run` offer two choices:

- **Download a local model** (recommended for this machine, with its size shown): `voxtype setup first-run --download`
- **Use the cloud** (no download): start the **Voxtype Cloud** free tier with `voxtype cloud trial` or pick a provider in `voxtype settings` / `voxtype configure` under **Cloud**.

```bash
# Inspect the recommended local model for a language and this machine's hardware
voxtype info recommend --language en
voxtype setup first-run --language en

# Download the recommended model
voxtype setup first-run --download

# Or open the settings window (Omarchy panel or GTK4 companion) / TUI
voxtype settings
voxtype configure

# Or pick any model manually, or calibrate installed models on your voice
voxtype setup model
voxtype setup calibrate
```

Upgrading from Voxtype 1.x? Run `voxtype setup migrate` to map retired ONNX or deprecated Whisper quantizations (`Q4_0`, `Q4_1`, `Q5_0`, `Q5_1`, `Q6_K`) to 2.0 GGUF equivalents (existing model files are never auto-deleted) and `voxtype setup migrate --cleanup-binaries` to clean up leftover 1.x variant shims or systemd overrides.

| Model | Size | Speed (CPU) | Best for |
|-------|------|-------------|----------|
| `tiny.en` | 39 MB | Fastest | Quick notes, low-end hardware |
| **`base.en`** | 142 MB | Fast | **Recommended default** |
| `small.en` | 466 MB | Medium | Higher accuracy |
| `medium.en` | 1.5 GB | Slow | Professional transcription |
| `large-v3-turbo` | 1.6 GB | Fast on GPU | Multilingual, best accuracy |

`.en` models are English-only but faster than their multilingual siblings.

For the other engines (Parakeet, Cohere, etc.) the equivalent is `voxtype setup model`: pick an engine and it downloads the right model from Voxtype's model mirror at `models.voxtype.io`, checking each file's SHA-256.

### 3. Start the daemon

```bash
# Via systemd user service (recommended; auto-starts on login)
systemctl --user enable --now voxtype

# Or run in foreground for testing
voxtype -v daemon  # -v goes before the subcommand
```

### 4. Wire up a hotkey

The default is **Pause** key via evdev (kernel-level). To change, run `voxtype configure` and edit the `[hotkey]` section.

**Compositor keybindings (preferred):** disable evdev (`[hotkey] enabled = false`) and bind in your compositor instead. Voxtype provides `voxtype record start/stop/toggle` commands.

```toml
# ~/.config/voxtype/config.toml
[hotkey]
enabled = false
```

Hyprland (`~/.config/hypr/hyprland.conf`):

```
bind  = SUPER, V, exec, voxtype record start
bindr = SUPER, V, exec, voxtype record stop
```

Sway (`~/.config/sway/config`):

```
bindsym $mod+v exec voxtype record start
bindsym --release $mod+v exec voxtype record stop
```

River (`~/.config/river/init`):

```
riverctl map normal Super V spawn 'voxtype record start'
riverctl map -release normal Super V spawn 'voxtype record stop'
```

KDE Plasma: System Settings → Shortcuts → Custom Shortcuts. See [USER_MANUAL.md](USER_MANUAL.md#kde-plasma) for the full walkthrough.

GNOME / X11 / other: leave evdev enabled (`[hotkey] enabled = true`) and use the configured key.

### 5. Dictation history (optional)

Voxtype can keep a private record of your dictations: what the engine heard, the text after cleanup, and whether it reached the window. It is stored as one file per day in `~/.local/share/voxtype/history`, readable only by you, and kept for 30 days. Audio is not kept.

A config written by `voxtype setup` turns history on. A config from before 1.3.1 keeps it off after an upgrade, and so does the system-wide `/etc/voxtype/config.toml`. `voxtype setup check` shows whether it is on and prints the command to change it:

```bash
voxtype setup check       # shows the history state
voxtype history enable    # turn it on
voxtype history disable   # turn it off
voxtype history pause     # stop recording for a while, e.g. before dictating a password
```

See [USER_MANUAL.md](USER_MANUAL.md#voxtype-history) for searching, copying and correcting past dictations.

---

## GPU Acceleration

Voxtype 2.0 auto-detects GPU and NPU hardware inside the single unified binary. No wrapper switching, no ONNX Runtime, and no CUDA or ROCm companion libraries.

- **Vulkan GPU (AMD, NVIDIA, Intel):** `voxasr` loads `libvulkan` at runtime via `dlopen` on both `x86_64` and `aarch64`. Install your distro's Vulkan loader (`vulkan-icd-loader` on Arch, `libvulkan1` on Debian/Ubuntu, `vulkan-loader` on Fedora) plus your GPU's Vulkan ICD driver.
- **CPU SIMD:** Automatic runtime dispatch to AVX-512, AVX2, or ARM64 NEON / `FEAT_DotProd` / `FEAT_I8MM`.
- **Snapdragon X Hexagon NPU:** Detected automatically on `aarch64` Snapdragon X laptops.

Verify what your machine picked:

```bash
voxtype info accel
```

To force CPU or pick a specific Vulkan device, set `[inference]` in `~/.config/voxtype/config.toml` (see [CONFIGURATION.md](CONFIGURATION.md)).

---

## Verifying the Install

```bash
voxtype doctor
```

Checks:

- [x] Leftover 1.x multi-binary/shim/systemd artifacts and retired ONNX/quant models
- [x] Keyboard access for the built-in hotkey (only if it is enabled)
- [x] Audio source accessible
- [x] Typing backend present (`wtype` / `kwin-type` / `dotool` / `ydotool` / clipboard)
- [x] Configured speech model downloaded and valid
- [x] Configuration parses cleanly
- [x] Hardware acceleration status (CPU SIMD, Vulkan GPU, or Hexagon NPU)

Test transcription against a WAV file:

```bash
arecord -d 5 -f S16_LE -r 16000 test.wav
voxtype transcribe test.wav
rm test.wav
```

Or use the smoke-test command which exercises the full pipeline:

```bash
voxtype info             # daemon state, active binary, engine, model
systemctl --user status voxtype
journalctl --user -u voxtype -f
# If that prints nothing: journalctl _SYSTEMD_USER_UNIT=voxtype.service -f
```

---

## Uninstall

```bash
# Arch
sudo pacman -R voxtype          # or voxtype-bin

# Debian / Ubuntu
sudo apt remove voxtype

# Fedora
sudo dnf remove voxtype

# macOS
brew uninstall --cask voxtype

# Manual / cargo install
sudo rm /usr/local/bin/voxtype
cargo uninstall voxtype

# Remove user data (optional)
rm -rf ~/.config/voxtype ~/.local/share/voxtype
systemctl --user disable --now voxtype
rm -f ~/.config/systemd/user/voxtype.service
systemctl --user daemon-reload
```

---

## Troubleshooting

For the full troubleshooting guide see [TROUBLESHOOTING.md](TROUBLESHOOTING.md). Common quick fixes:

**"Cannot open input device"** or "built-in hotkey unavailable": the built-in evdev hotkey can't read the keyboard. Bind `voxtype record start/stop` in your compositor instead and set `[hotkey] enabled = false` ([how](USER_MANUAL.md#compositor-keybindings)). Granting the `input` group fixes the message too, but lets every program read every keystroke; see [the trade-off](USER_MANUAL.md#the-input-group-trade-off).

**Text isn't typing (Wayland)** - Install `wtype` for wlroots compositors, or `dotool` for KDE/GNOME:

```bash
sudo apt install wtype     # or pacman -S / dnf install
```

**No audio captured / "device not available"** - PipeWire users need the ALSA bridge:

```bash
sudo apt install pipewire-alsa
```

**Daemon shows CPU instead of Vulkan GPU** - Check that `libvulkan` and your GPU Vulkan ICD are installed, then inspect with:

```bash
voxtype info accel
```

**SIGILL ("Illegal instruction") on startup**: the message says which case you hit. If the CPU is below x86-64-v2 (no SSE4.2 or POPCNT, such as a Core 2), no prebuilt binary runs on it: build from source with `RUSTFLAGS="-C target-cpu=native"`, or open an issue with your `lscpu` output. See [CPU and architecture](#cpu-and-architecture-prebuilt-linux-binaries).

---

## Getting Help

- **Website:** [voxtype.io](https://voxtype.io)
- **User manual:** [USER_MANUAL.md](USER_MANUAL.md)
- **Configuration reference:** [CONFIGURATION.md](CONFIGURATION.md)
- **Issues:** [github.com/peteonrails/voxtype/issues](https://github.com/peteonrails/voxtype/issues)
- **Discussions:** [github.com/peteonrails/voxtype/discussions](https://github.com/peteonrails/voxtype/discussions)
