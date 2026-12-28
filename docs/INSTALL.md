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

### CPU (prebuilt Linux binaries)

The minimum for every prebuilt x86_64 binary is **x86-64-v2**: SSE4.2, POPCNT, SSSE3 and CMPXCHG16B. That means Intel Nehalem (2008) or newer, or AMD Bulldozer (2011) or newer. Intel Core 2 and older, and AMD CPUs before Bulldozer, are below this floor and no prebuilt binary runs on them, the OSD and audio bridge included.

| Binaries | Built for | Runs on |
|----------|-----------|---------|
| `baseline` daemon, OSD (`voxtype-osd*`), GTK4 settings & meetings window, audio bridge | x86-64-v2 | Nehalem / Bulldozer and newer |
| `avx2`, `vulkan`, `onnx-avx2` and the GPU ONNX variants | Haswell (AVX2, FMA, BMI1/2) | Intel Haswell (2013) and newer, AMD Excavator (2015), any Ryzen or EPYC |
| `avx512`, `onnx-avx512` | AVX-512 | CPUs with AVX-512F |

Packages pick the right daemon variant for your CPU. On a CPU with SSE4.2 but no AVX2 (Ivy Bridge, Sandy Bridge, early Atom), that is the `baseline` build. Below x86-64-v2, [build from source](#build-from-source) with `-C target-cpu=native`. Voxtype installs a SIGILL handler at startup that prints which case you hit instead of a raw "Illegal instruction" crash.

### glibc (Linux .deb and .rpm)

| Distro | Minimum version | glibc |
|--------|----------------|-------|
| Ubuntu | 24.04 (Noble) | 2.39 |
| Debian | Trixie (13) | 2.41 |
| Fedora | 40 | 2.39 |
| Arch Linux | Rolling | 2.40+ |

Older distros (Ubuntu 22.04, Debian Bookworm, Fedora 39) can [build from source](#build-from-source) instead.

### Runtime dependencies

| Component | Required? | Purpose |
|-----------|-----------|---------|
| PipeWire (with `pipewire-alsa`) or PulseAudio | Yes | Audio capture |
| `input` group membership | No (only for the built-in evdev hotkey) | Lets voxtype read the keyboard itself. It lets every program read every keystroke, so prefer compositor keybindings ([trade-off](USER_MANUAL.md#the-input-group-trade-off)) |
| `wtype` | Recommended (Wayland) | Best Unicode/CJK typing support |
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
- **Debian/Ubuntu:** `sudo apt install ./voxtype_1.4.5-1_amd64.deb`
- **Fedora:** `sudo dnf install ./voxtype-1.4.5-1.x86_64.rpm`
- **macOS:** `brew install --cask peteonrails/voxtype/voxtype`
- **NixOS:** `nix profile install github:peteonrails/voxtype/v1.4.5#vulkan`
- **Snapdragon X / ARM64 Linux:** `voxtype-1.4.5-linux-aarch64-cpu` from [GitHub Releases](https://github.com/peteonrails/voxtype/releases/tag/v1.4.5) (built-in NEON `FEAT_DotProd` + `FEAT_I8MM` acceleration out of the box)
- **AppImage:** not currently published; see [available alternatives](#appimage).

After install, see [Post-Install Setup](#post-install-setup) for the model download, hotkey, and systemd-service steps.

---

## Installation Methods

### Arch Linux

Three AUR packages, two prebuilt channels plus a from-source option:

- **`voxtype-bin`** — prebuilt binaries from the latest stable release. **Recommended for most users.**
- **`voxtype-bin-rc`** — prebuilt binaries from the latest GitHub *pre-release* (e.g., `v0.7.3-rc1`). Use this if you want to help test upcoming features (streaming, new engines, etc.) before they ship to stable. Otherwise stay on `voxtype-bin`.
- **`voxtype`** — builds from source via cargo, 20+ minutes.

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

The post-install hook auto-picks the right CUDA variant (`cuda-12` vs `cuda-13`) based on your installed libcudart, and sets up `/usr/bin/voxtype` as a wrapper that dispatches to the matching binary.

`voxtype-bin` downloads only the variants your machine uses: the CPU build for
your processor, the baseline build, the Vulkan build, and whichever variant
`/usr/bin/voxtype` runs now. That is about 170 MB instead of 914 MB. Variants
you ask for are remembered for later upgrades in
`/usr/lib/voxtype/package-variants`. To add one, set `VOXTYPE_VARIANTS` when
you build:

```bash
VOXTYPE_VARIANTS=onnx-cuda-13 yay -S --rebuild voxtype-bin
VOXTYPE_VARIANTS=onnx-migraphx paru -S --rebuild voxtype-bin
VOXTYPE_VARIANTS=onnx-avx2 makepkg -si      # from a clone of the AUR repo
```

Names: `baseline`, `avx2`, `avx512`, `vulkan`, `onnx-avx2`, `onnx-avx512`,
`onnx-cuda-12`, `onnx-cuda-13`, `onnx-migraphx` (aarch64: `cpu`, `onnx`).
Separate several with commas. `all` downloads every variant, as before 1.2.1;
`default` forgets the variants you asked for earlier. Clean-chroot builds
(`makechrootpkg`, `pkgctl build`, `paru --chroot`, `aurutils --chroot`) pass no
environment and cannot see your current backend, so they build the default
set. Build on the host, or set the variable in your helper's chroot
environment. Repackagers should build with `VOXTYPE_VARIANTS=all`.

The deb, rpm and AUR packages also install the Omarchy Settings panel at
`/usr/share/voxtype/omarchy-plugin/io.voxtype.settings`. On Omarchy the daemon
links it into `~/.config/omarchy/plugins` on first start, or run
`voxtype setup omarchy`. See the user manual's "Omarchy Settings panel" section.

#### Development source package

For unreleased fixes, the repository includes a [`voxtype-git` PKGBUILD](https://github.com/peteonrails/voxtype/blob/dev/packaging/arch-git/README.md)
that builds the latest `dev` branch: the Whisper CPU and Vulkan builds, an ONNX
build that uses the system ONNX Runtime, the GGUF workers, the OSD frontends
and, from 1.3.0, the GTK4 meetings window. It is prepared for AUR publication
by the upstream maintainer; until it is published, build it locally from a
repository checkout:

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

Requires Ubuntu 24.04+ or Debian Trixie+ (glibc 2.39+). Older versions: [build from source](#build-from-source).

```bash
wget https://github.com/peteonrails/voxtype/releases/download/v1.4.5/voxtype_1.4.5-1_amd64.deb
sudo apt install ./voxtype_1.4.5-1_amd64.deb
```

Recommended optional packages:

```bash
sudo apt install wtype wl-clipboard libnotify-bin pipewire-alsa
```

The .deb ships every Linux binary variant (baseline for pre-AVX2 CPUs, avx2, avx512, vulkan, plus ONNX CPU/CUDA/MIGraphX) under `/usr/lib/voxtype/`. Run `sudo voxtype setup gpu --enable` after install to pick a GPU binary.

### Fedora / RHEL

Requires Fedora 40+ (glibc 2.39+).

```bash
wget https://github.com/peteonrails/voxtype/releases/download/v1.4.5/voxtype-1.4.5-1.x86_64.rpm
sudo dnf install ./voxtype-1.4.5-1.x86_64.rpm
```

Recommended optional packages:

```bash
sudo dnf install wtype wl-clipboard libnotify pipewire-alsa
```

Fedora's ydotool ships as a system service that needs extra setup. See [TROUBLESHOOTING.md](TROUBLESHOOTING.md#ydotool-daemon-not-running) if you need ydotool specifically; otherwise `wtype` (Wayland) or `dotool` (KDE/GNOME Wayland) is the better default.

### macOS

Universal binary: Apple Silicon and Intel. The macOS build includes Whisper (local with Metal acceleration, or remote Whisper), Parakeet (native GGUF), and the cloud engines (Soniox, Deepgram, xAI, AssemblyAI, ElevenLabs, Voxtype Cloud). Moonshine, SenseVoice, Paraformer, Dolphin, Omnilingual, Cohere, the GGUF worker engine and OpenVINO are Linux-only for now.

```bash
brew install --cask peteonrails/voxtype/voxtype
voxtype setup first-run --download   # download the recommended model for this Mac
# or, to dictate with a cloud engine instead:
voxtype configure
```

Installing downloads no speech model. Until there is a model or a cloud engine, Voxtype asks how to transcribe in a dialog: **Download a model** (the recommended one for this Mac, with progress notifications), **Use the cloud** (opens `voxtype configure` in Terminal) or **Later**, which leaves a notification naming the two commands above. `voxtype setup first-run` on its own shows the recommended model and why.

Or download the universal macOS disk image (`voxtype-<version>-macos-universal.dmg`) from the [latest release](https://github.com/peteonrails/voxtype/releases/latest). First launch opens a setup wizard that walks you through accessibility permissions and the FN-key hotkey; run `voxtype setup first-run --download` (or `voxtype configure` for the cloud) to choose how to transcribe.

### Snapdragon X and ARM64 Linux

Starting in v1.4.0, the built-in `voxasr` engine ships runtime-dispatched ARM64 NEON, `FEAT_DotProd`, and `FEAT_I8MM` kernels (`voxasr-arm`). On Qualcomm Snapdragon X laptops (like the Asus Zenbook 14 / Oryon) and other ARM64 Linux machines, install the standard `voxtype-1.4.5-linux-aarch64-cpu` binary:

- No Vulkan driver or NPU setup is required.
- Cohere Transcribe and Parakeet run at 14-15x real-time on CPU out of the box.
- Settings displays `CPU · NEON i8mm` (or `CPU · NEON dotprod` / `CPU · NEON`) in the hardware acceleration badge, backed by `voxtype info accel --json`.

### NixOS

A flake ships every variant, with the native `voxasr` engine and runtime `vulkan-loader` support built in:

```bash
# Imperative install
nix profile install github:peteonrails/voxtype/v1.4.5#vulkan

# Available outputs: default, vulkan, rocm, onnx, onnx-cuda, onnx-migraphx,
# osd-gtk4, osd-native, meetings-gtk4
nix build github:peteonrails/voxtype/v1.4.5#meetings-gtk4

# Or pin in your flake inputs
inputs.voxtype.url = "github:peteonrails/voxtype/v1.4.5";
```

Pick the backend by installing its output. `voxtype setup gpu --enable`, `setup onnx --enable` and `setup variant` switch binaries under `/usr/lib/voxtype` on deb, rpm and AUR installs only; on Nix they name the output to install instead.

Each voxtype package includes the GGUF worker, the Quickshell QML tree (the OSD and the Voxtype Meetings view), the Voxtype Configuration and Voxtype Meetings desktop entries, and the `voxtype` icon. The GTK4 companion (`voxtype-meetings-gtk4`), which provides both `voxtype settings` on desktops without the Omarchy panel and `voxtype meeting view` on desktops without Quickshell, is its own output, `meetings-gtk4`; install it beside the voxtype package so the daemon finds it on `PATH`. The wrapper puts the typing and clipboard tools on `PATH`, and appends ffmpeg, the PulseAudio client tools (`parec`, `pactl`, `paplay`), xdg-utils and bubblewrap for the meeting features, plus curl for model downloads and `which` for the output driver probes, so the system's own copies take precedence when present.

Two things the meeting features use are not included:

- **PipeWire tools** (`pw-dump` for call detection, `pw-play` for playback). They only work against a running PipeWire, and `services.pipewire.enable = true` already installs them.
- **Quickshell.** The meeting view and the Quickshell OSD need it, so add `pkgs.quickshell` to your packages to use them.

### Linux arm64 (aarch64) — manual install

Each release ships two experimental arm64 Linux binaries for
Raspberry Pi 4/5, Ampere servers, Snapdragon X laptops, and AWS
Graviton instances. They are not yet wired into the .deb / .rpm / AUR
packages, so install is manual:

```bash
# Whisper engine, CPU-only
curl -L https://github.com/peteonrails/voxtype/releases/download/v1.4.5/voxtype-1.4.5-linux-aarch64-cpu \
  -o /tmp/voxtype
chmod 755 /tmp/voxtype
sudo mv /tmp/voxtype /usr/local/bin/voxtype
voxtype --version

# Or, for the ONNX engines (Parakeet, Moonshine, SenseVoice, Paraformer, etc.)
curl -L https://github.com/peteonrails/voxtype/releases/download/v1.4.5/voxtype-1.4.5-linux-aarch64-onnx \
  -o /tmp/voxtype
chmod 755 /tmp/voxtype
sudo mv /tmp/voxtype /usr/local/bin/voxtype
```

These binaries are CPU-only. No CUDA, MIGraphX, or Vulkan support on
arm64 because the Jetson CUDA toolchain is awkward and there
is no mainstream consumer arm64 hardware with Vulkan GPUs yet.

Once installed, the rest of the setup (models, keybinding)
is the same as on x86_64. Skip to [Post-Install Setup](#post-install-setup).

If you run into issues, please file a GitHub issue with your hardware
details (CPU, distro, kernel). Real-world reports from arm64 users
inform the v0.7.3 work that will integrate arm64 into the package
tooling.

### AppImage

AppImage builds are not currently published. The download commands in older
versions of this guide point to assets that do not exist.

For now, use one of the packaged installation methods above or
[build from source](#build-from-source). Check the release's asset list before
following any AppImage download instructions; do not construct a filename from
the version number.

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

| Feature | What it adds |
|---------|--------------|
| `gpu-vulkan` | Vulkan GPU for Whisper (NVIDIA/AMD/Intel) |
| `gpu-cuda` | CUDA GPU for Whisper (NVIDIA) |
| `gpu-hipblas` | ROCm/HIP for Whisper (AMD) |
| `parakeet` | Parakeet ASR engine (ONNX-based) |
| `parakeet-migraphx` | Parakeet on AMD MIGraphX |
| `parakeet-cuda` | Parakeet on NVIDIA CUDA |
| `moonshine`, `sensevoice`, `paraformer`, `dolphin`, `omnilingual`, `cohere` | Additional ONNX engines |
| `osd-gtk4` | GTK4 on-screen visualizer |
| `osd-native` | wgpu + egui on-screen visualizer |
| `meetings-gtk4` | GTK4 meetings window (`voxtype-meetings-gtk4`) |

Example: full ONNX engine set with MIGraphX:

```bash
cargo build --release --features parakeet-migraphx,moonshine,sensevoice,paraformer,dolphin,omnilingual,cohere,ml-diarization
```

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
# Inspect the recommended local model for this machine
voxtype setup first-run

# Download the recommended model
voxtype setup first-run --download

# Or open the settings window (Omarchy panel or GTK4 companion) / TUI
voxtype settings
voxtype configure

# Or pick any model manually
voxtype setup model
```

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

Linux packages ship a Vulkan Whisper binary and per-vendor ONNX engine binaries. After install, point the wrapper at the right one:

```bash
sudo voxtype setup gpu --enable
```

The command auto-detects your GPU and installs the matching runtime symlinks. To override:

```bash
sudo voxtype setup gpu --enable --backend vulkan      # Whisper on Vulkan
sudo voxtype setup gpu --enable --backend onnx-cuda   # ONNX engines on NVIDIA
sudo voxtype setup gpu --enable --backend onnx-migraphx  # ONNX engines on AMD
```

### Runtime packages

| Vendor | Whisper (Vulkan) | ONNX (engine-specific) |
|--------|------------------|------------------------|
| NVIDIA | `vulkan-icd-loader` (Arch) / `libvulkan1` (Debian) / `vulkan-loader` (Fedora) | `cuda` (CUDA 13, driver 580+) or `cuda12.6` (CUDA 12, driver 525+) |
| AMD | same Vulkan loader | `rocm-hip-runtime` 7.x for MIGraphX |
| Intel | same Vulkan loader | n/a (CPU only) |

NVIDIA users: the AUR `voxtype-bin` post-install hook auto-picks `voxtype-onnx-cuda-12` or `-13` based on your installed libcudart. The .deb/.rpm don't have that hook; run `voxtype setup gpu --enable` after install.

AMD users on ROCm < 7.x will silently fall back to CPU when the MIGraphX EP fails to register. First MIGraphX inference compiles the model graph (~30-60s on Radeon RX 7000-class); subsequent runs are fast.

For details on what each ONNX engine supports per GPU, see the matrix in [CONFIGURATION.md](CONFIGURATION.md#engine-and-backend-matrix).

---

## Verifying the Install

```bash
voxtype setup
```

Checks:

- [x] Keyboard access for the built-in hotkey (only if it is enabled)
- [x] Audio source accessible
- [x] Typing backend present (`wtype` / `dotool` / `ydotool` / clipboard)
- [x] Whisper model downloaded
- [x] Configuration parses cleanly
- [x] GPU backend is registering (for variants with GPU support)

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

**Text isn't typing (Wayland)** — Install `wtype` for wlroots compositors, or `dotool` for KDE/GNOME:

```bash
sudo apt install wtype     # or pacman -S / dnf install
```

**No audio captured / "device not available"** — PipeWire users need the ALSA bridge:

```bash
sudo apt install pipewire-alsa
```

**Daemon shows "CPU (native)" but I installed the GPU binary** — Run the wrapper setup so `/usr/bin/voxtype` points at the right variant:

```bash
sudo voxtype setup gpu --enable
```

**SIGILL ("Illegal instruction") on startup**: the message says which case you hit. If the CPU has no AVX2, switch to the baseline build with `sudo voxtype setup variant --to voxtype-baseline`. If it says the CPU is below x86-64-v2 (no SSE4.2 or POPCNT, such as a Core 2), no prebuilt binary runs on it: build from source with `RUSTFLAGS="-C target-cpu=native"`, or open an issue with your `lscpu` output. See [CPU](#cpu-prebuilt-linux-binaries).

---

## Getting Help

- **Website:** [voxtype.io](https://voxtype.io)
- **User manual:** [USER_MANUAL.md](USER_MANUAL.md)
- **Configuration reference:** [CONFIGURATION.md](CONFIGURATION.md)
- **Issues:** [github.com/peteonrails/voxtype/issues](https://github.com/peteonrails/voxtype/issues)
- **Discussions:** [github.com/peteonrails/voxtype/discussions](https://github.com/peteonrails/voxtype/discussions)
