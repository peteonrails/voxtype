---
name: package-release
description: Package and update all supported voxtype distribution artifacts AND their documentation for a release. Covers deb, rpm, AppImage, Homebrew (Formula + Cask), AUR, Nix/Cachix, macOS dmg, and Omarchy plugin. Use when packaging or shipping any release.
user-invocable: true
allowed-tools:
  - Bash
  - Read
  - Edit
  - Glob
---

# Package Release (Artifacts + Documentation Parity)

Every Voxtype release must keep **all supported distribution artifacts AND their corresponding documentation** in sync. Never ship updated binaries while leaving Homebrew, AppImage, Nix, AUR, macOS, or install docs stale — and never publish doc links pointing at artifacts that were not actually built and uploaded.

## Complete Artifact & Documentation Matrix

| Channel | Build / Packaging Source | External Repo / Output | Docs & Metadata to Update Together |
|---------|--------------------------|------------------------|------------------------------------|
| **GitHub Binaries & Companions** | `.github/workflows/build-linux.yml`, `Dockerfile.{x86_64,aarch64,companions}` | GitHub Release (`linux-{x86_64,aarch64}` + 5 companions/arch + `.asc` + `SHA256SUMS.txt`) | `docs/INSTALL.md` (Standalone section), `website/download/index.html`, GitHub Release notes |
| **Debian & RPM (`.deb` / `.rpm`)** | `nfpm.yaml`, `scripts/package.sh`, `packaging/debian/`, `packaging/rpm/voxtype.spec` | `releases/${VERSION}/voxtype_${VERSION}-1_{amd64,arm64}.deb`, `voxtype-${VERSION}-1.{x86_64,aarch64}.rpm` | `packaging/debian/changelog`, `packaging/rpm/voxtype.spec`, `docs/INSTALL.md`, `website/index.html`, `website/download/index.html` |
| **AppImage** | `scripts/build-appimage.sh`, `packaging/appimage/` | GitHub Release `.AppImage` + `.asc` + `SHA256SUMS.txt` (when enabled) | `docs/INSTALL.md` (`### AppImage` + Quick Install), `website/download/index.html`, `README.md`, `scripts/check-website-versions.sh`, `scripts/test-install-appimage-guidance.py` |
| **Homebrew Formula (Linux + macOS CLI)** | `packaging/homebrew/voxtype.rb` (stable), `packaging/homebrew/voxtype-rc.rb` (RC) | `peteonrails/homebrew-voxtype` (`Formula/voxtype.rb` for GA releases ONLY; `Formula/voxtype-rc.rb` for `-rc` pre-releases) | Formula `caveats`, `service` block, tap `README.md`, `docs/INSTALL.md`, `README.md`, `website/download/index.html` |
| **Homebrew Cask (macOS `.app`/`.dmg`)** | `packaging/homebrew/Casks/voxtype.rb` | `peteonrails/homebrew-voxtype` (`Casks/voxtype.rb`) | Cask `caveats`, `docs/INSTALL_MACOS.md`, `docs/INSTALL.md` (`### macOS`), `website/download/index.html` |
| **Arch Linux / AUR** | `packaging/arch-bin/`, `packaging/arch-bin-rc/`, `packaging/arch/`, `packaging/arch-git/` | `ssh://aur.archlinux.org/{voxtype-bin,voxtype-bin-rc,voxtype,voxtype-git}.git` | `.install` `post_upgrade()` highlights, `docs/INSTALL.md` (`### Arch Linux`), `website/download/index.html` (see `/aur-publish`) |
| **NixOS Flake & Cachix** | `flake.nix`, `nix/packages.nix`, `.github/workflows/build-nix.yml` | `https://voxtype.cachix.org` (`x86_64-linux` + `aarch64-linux`) | `docs/INSTALL.md` (`### NixOS` + `#### Binary Cache (Cachix)`), `README.md`, `website/download/index.html` |
| **macOS Universal `.dmg`** | `.github/workflows/build-macos.yml`, `scripts/build-macos-dmg.sh`, `macos/` | GitHub Release `Voxtype-${VERSION}-macos-universal.dmg` | `docs/INSTALL_MACOS.md`, `docs/INSTALL.md` (`### macOS`), `Casks/voxtype.rb`, `website/download/index.html` |
| **Omarchy Settings Plugin** | `omarchy-plugin/manifest.json`, `scripts/stage-omarchy-plugin.sh`, `packaging/omarchy/` | Bundled inside `.deb`, `.rpm`, AUR (`io.voxtype.settings/<ver>/Panel.qml`) | `omarchy-plugin/manifest.json` version, `packaging/omarchy/README.md`, Omarchy `omarchy-pkgs` coordination |

## 1. Debian and RPM Packages

Prerequisites: `nfpm`, `rpm` and `zstd` (package validation), `cargo` (for `cargo xtask man`), and pre-built binaries in `releases/${VERSION}/`.

```bash
# Package from existing binaries
./scripts/package.sh --skip-build ${VERSION}

# Single format or architecture
./scripts/package.sh --deb-only --skip-build ${VERSION}
./scripts/package.sh --rpm-only --skip-build ${VERSION}
./scripts/package.sh --arch aarch64 --skip-build ${VERSION}
./scripts/package.sh --formats "deb rpm archlinux" --skip-build ${VERSION}
```

Verify:
- `packaging/debian/changelog` and `packaging/rpm/voxtype.spec` match `${VERSION}`
- `docs/INSTALL.md`, `website/index.html`, and `website/download/index.html` pin the exact `.deb`/`.rpm` filenames and versions uploaded to the release.

## 2. AppImage

**Strict parity rule (learned from #622 / #631):** Never document or link to an AppImage filename unless that exact `.AppImage` is built, signed, checksummed in `SHA256SUMS.txt`, and uploaded to the GitHub release.

- **When AppImage IS shipped on a release:**
  1. Build with `./scripts/build-appimage.sh --skip-build ${VERSION}` (ensure `scripts/build-appimage.sh` and `packaging/appimage/` reflect the 2.0 unified binary layout before shipping!).
  2. Sign, add to `SHA256SUMS.txt`, and upload to the GitHub release.
  3. Update `docs/INSTALL.md` (`### AppImage` and Quick Install), `website/download/index.html`, `README.md`, `scripts/check-website-versions.sh` (stop skipping `AppImage`), and `scripts/test-install-appimage-guidance.py`.
- **When AppImage is NOT shipped on a release:**
  1. Run `python3 scripts/test-install-appimage-guidance.py` and confirm it passes.
  2. Verify `docs/INSTALL.md`, `website/download/index.html`, and `README.md` do not offer dead AppImage download links.

## 3. Homebrew Tap (`peteonrails/homebrew-voxtype`)

**Stable vs. RC channel rule:** Never push `-rc` pre-releases to `Formula/voxtype.rb` — Homebrew has no per-formula pre-release channel, so `Formula/voxtype.rb` is strictly for GA stable releases (mirroring AUR's `voxtype-bin` vs. `voxtype-bin-rc` split). Put `-rc` builds exclusively in `Formula/voxtype-rc.rb` (`conflicts_with "voxtype"`).

Always update **both** the tap repository (`git@github.com:peteonrails/homebrew-voxtype.git`) **and** the in-repo mirrors under `packaging/homebrew/`:

1. **`Formula/voxtype.rb`** (stable GA releases ONLY, mirrored at `packaging/homebrew/voxtype.rb`) or **`Formula/voxtype-rc.rb`** (`-rc` pre-releases ONLY, mirrored at `packaging/homebrew/voxtype-rc.rb`):
   - Bump `version` to `${VERSION}`.
   - Update Linux `on_intel` (`voxtype-${VERSION}-linux-x86_64`) and `on_arm` (`voxtype-${VERSION}-linux-aarch64`) URLs and SHA-256 checksums directly from the CI-signed `SHA256SUMS.txt`.
   - Update macOS source tarball URL (`archive/refs/tags/v${VERSION}.tar.gz`) and its SHA-256.
   - Review `depends_on`, `conflicts_with`, `caveats`, and `service` block so setup commands match the current CLI (e.g., `voxtype setup first-run --download`, `voxtype doctor`).
   - Syntax-check with `ruby -c Formula/voxtype.rb Formula/voxtype-rc.rb`.
2. **`Casks/voxtype.rb`** (stable GA macOS `.dmg` releases, mirrored at `packaging/homebrew/Casks/voxtype.rb`):
   - Whenever a stable macOS `.dmg` is attached to the release, bump `version`, update `sha256` from the uploaded `.dmg`, and review `caveats` + `depends_on macos:`.
   - Syntax-check with `ruby -c Casks/voxtype.rb`.
3. Commit signed (`git commit -S`) and push `peteonrails/homebrew-voxtype`, copy the updated formula/cask back to `packaging/homebrew/`, and verify `docs/INSTALL.md`, `docs/INSTALL_MACOS.md`, `README.md`, and `website/download/index.html` match the tap instructions.

## 4. AUR Packages & Omarchy (`omarchy-pkgs`)

Follow `/aur-publish` for `voxtype-bin` + `voxtype` (stable), `voxtype-bin-rc` (RCs), and `voxtype-git` (when packaging layout/dependencies change). Always mirror `PKGBUILD`/`.SRCINFO`/`.install` changes into `packaging/arch-bin-rc/` (or the corresponding packaging directory) and update `docs/INSTALL.md` if package names, dependencies, or commands changed.

**1.x → 2.0 `pacman` upgrade rule:** All Arch/Omarchy 2.0 PKGBUILDs (`voxtype-bin`, `voxtype-bin-rc`, `voxtype`, `voxtype-git`, `omacom/omarchy-pkgs`) must install the unified binary to `/usr/lib/voxtype/voxtype` and create `/usr/bin/voxtype -> /usr/lib/voxtype/voxtype` in `post_install()`/`post_upgrade()` (removing it in `post_remove()`), because 1.x left an untracked `/usr/bin/voxtype` symlink/wrapper that causes `pacman` to abort before `pre_upgrade()` if `$pkgdir/usr/bin/voxtype` is packaged directly.

## 5. NixOS Flake & Cachix

1. Confirm `flake.nix` and `nix/packages.nix` match `Cargo.toml` / `Cargo.lock` (including `voxasr` rev and NAR SRI hash if `Cargo.lock` moved).
2. Confirm `.github/workflows/build-nix.yml` succeeded on the tag so prebuilt closures for `x86_64-linux` and `aarch64-linux` are live on `https://voxtype.cachix.org`.
3. Verify `docs/INSTALL.md` (`### NixOS` and `#### Binary Cache (Cachix)`) pins the release tag and current Cachix public key.

## 6. Verification Checklist (Before Merging to `main`)

- [ ] Every artifact listed in `docs/INSTALL.md`, `docs/INSTALL_MACOS.md`, `README.md`, and `website/download/index.html` actually exists on the GitHub release (HEAD-check URLs; zero 404s)
- [ ] `./scripts/check-website-versions.sh` passes
- [ ] `python3 scripts/test-install-appimage-guidance.py` passes (or AppImage is live and all docs/tests are updated together)
- [ ] `peteonrails/homebrew-voxtype` updated (`Formula/voxtype.rb` + `Casks/voxtype.rb` for stable GA ONLY; `Formula/voxtype-rc.rb` for `-rc` pre-releases ONLY), `ruby -c` clean, pushed, and mirrored to `packaging/homebrew/`
- [ ] AUR packages published via `/aur-publish` with current `post_upgrade()` notes
- [ ] `Build (Nix)` green and Cachix populated
- [ ] All user-facing docs updated via `/update-docs`
