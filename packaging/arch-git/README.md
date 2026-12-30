# voxtype-git packaging

A development source package prepared for the upstream maintainer to publish
and maintain on AUR. Adding this directory to the GitHub repository does not
publish an AUR package.

The source tracks `dev`, where upstream merges contributions. `main` contains
stable releases and would not deliver unreleased fixes. `pkgver()` derives the
version from the latest reachable stable tag, commit distance, and commit hash.
The PKGBUILD does not need a version bump for every upstream commit.

## Build and install locally

With `base-devel` installed, run from this directory:

```bash
makepkg -s
sudo pacman -U voxtype-git-*.pkg.tar.zst
```

The package provides and conflicts with `voxtype`, so pacman will offer to
replace an installed stable package (including packages providing `voxtype`,
such as `voxtype-bin`). `/etc/voxtype/config.toml` is a backed-up configuration
file; personal configuration and models are not installed or removed by the
package. Restart the user service after switching packages or rebuilding.

`/usr/bin/voxtype` is installed directly as a single unified 2.0 binary backed
by `voxasr` (no wrapper script or variant symlinks). When upgrading from 1.x,
the install script cleans up obsolete `/usr/lib/voxtype` variant/ONNX/worker
files while keeping all companion binaries (`voxtype-osd*`,
`voxtype-audio-bridge`, `voxtype-meetings-gtk4`, `meeting-speaker-host`).

Re-running `makepkg -s` fetches the latest `dev` and rebuilds it. To rebuild the
same revision, use `makepkg --holdver -f`. Once published on AUR, users can also
use their AUR helper's development-package update option, such as
`paru -Syu --devel` or `yay -Syu --devel`.

## Included builds

- Unified 2.0 binary (`/usr/bin/voxtype`) with all native `voxasr` GGUF
  engines (Whisper, Parakeet, Cohere, Canary-1B-v2, Qwen3-ASR, Voxtral Mini,
  Kyutai STT, Moonshine, SenseVoice, Paraformer, GigaAM, Dolphin, and
  Omnilingual), runtime CPU SIMD dispatch, and `dlopen` Vulkan GPU support.
- OSD launcher, GTK4 and native frontends, Quickshell launcher and QML files,
  OSD style packages and recipes, and the audio bridge. The GTK4 and native
  frontends include the waveform code.
- The GTK4 meetings window (`voxtype-meetings-gtk4`) and its launcher entry.
- The Omarchy Settings panel under `/usr/share/voxtype/omarchy-plugin`. Its
  QML sits in a directory named after the plugin manifest's version, and
  Omarchy reloads a panel only when that path changes. Two builds between
  releases share the version, so restart the Omarchy shell to see panel
  changes from an update.
- Configuration, systemd user service, configure desktop entry, icon,
  completions, documentation, and man pages.

The optional OSD and meeting-mode runtime dependencies are listed separately
in the PKGBUILD (`vulkan-icd-loader` enables runtime Vulkan GPU acceleration).

## Build directory

`prepare()` runs `cargo fetch`, which downloads dependencies in `Cargo.lock`.
`check()` runs upstream's test suite. One test runs `bwrap`, which needs
unprivileged user namespaces; where `bwrap` cannot create one (containers,
some build chroots, hardened kernels) the recipe skips that test.

## Maintainer handoff

Before publication, build in a clean Arch chroot and inspect the result:

```bash
extra-x86_64-build
namcap PKGBUILD voxtype-git-*.pkg.tar.zst
makepkg --printsrcinfo > .SRCINFO
```

`extra-x86_64-build` is provided by `devtools`; install `namcap` separately.
The `aarch64` entry follows the stable source package and needs validation on
that architecture.

The AUR repository needs `PKGBUILD`, `.SRCINFO`, and `voxtype-git.install`.
Keep those files in sync when changing the recipe. If the install script
changes, regenerate its checksum with `updpkgsums` (from `pacman-contrib`)
before regenerating `.SRCINFO`. Only the moving Git source skips checksums.
