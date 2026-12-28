---
name: build-release
description: Build and publish voxtype release binaries across Linux, macOS, and Nix. Covers the 2.0 unified Linux binary + companions, GitHub release sequencing, checksum verification, and handoff to packaging and docs. Use when preparing a new release.
user-invocable: true
allowed-tools:
  - Bash
  - Read
  - Glob
---

# Build Release Binaries

Build and publish all release binaries for Voxtype 2.0+.

## Release Artifacts Produced by CI on a Tag Push

Tagging `vX.Y.Z` (stable) or `vX.Y.Z-rc.N` (pre-release) triggers three build workflows:

| Workflow | Outputs |
|----------|---------|
| `.github/workflows/build-linux.yml` | Unified Linux binaries (`voxtype-<ver>-linux-{x86_64,aarch64}`), 5 companion binaries per arch (`-osd`, `-osd-gtk4`, `-osd-quickshell`, `-audio-bridge`, `-meetings-gtk4`), `x86_64`/`aarch64` AppImages + `.zsync`, detached `.asc` signatures (CI key `9CCF7915B750CAE8B095ED1AA3FC9F33FD209279`), `SHA256SUMS.txt` + `SHA256SUMS.txt.asc` |
| `.github/workflows/build-macos.yml` | Universal macOS `.dmg` (`Voxtype-<ver>-macos-universal.dmg`, signed/notarized when Apple secrets are present, ad-hoc signed otherwise) |
| `.github/workflows/build-nix.yml` | Builds `.#default`, `.#meetings-gtk4`, `.#osd-gtk4` on `x86_64-linux` and `aarch64-linux` and pushes closures to Cachix (`https://voxtype.cachix.org`) |

> **Legacy 1.x note:** The old 6-11 variant Docker matrix (`avx2`, `avx512`, `vulkan`, `onnx-*`) is retired in 2.0. Unified 2.0 Linux binaries use `Dockerfile.x86_64`, `Dockerfile.aarch64`, and `Dockerfile.companions` (runtime CPU SIMD dispatch + `dlopen` Vulkan via `voxasr`).

## Workflow

### 1. Pre-Tag Version Sync

Before cutting a tag, keep every versioned file in sync:
- `Cargo.toml` and `Cargo.lock` (`cargo check` updates `Cargo.lock` so `cargo fetch --locked` works for source builders)
- `Dockerfile.x86_64` and `Dockerfile.aarch64` (`ARG VERSION=...`)
- `omarchy-plugin/manifest.json` (`"version": "<ver>"`, verified by `stage-omarchy-plugin.sh`)
- `nix/packages.nix` (verify `voxasr` rev and NAR SRI hash if `Cargo.lock` changed)
- `CHANGELOG.md`

Commit signed (`git commit -S`) and push the release branch.

### 2. Push Signed Tag and Create the GitHub Release Immediately

**Race-proof rule:** Always run `gh release create` by hand right after pushing the signed tag, BEFORE any CI workflow's `action-gh-release` step finishes (otherwise the first workflow creates a stub release with default flags and can flip `releases/latest` on an RC).

```bash
export VERSION=2.0.0-rc.3   # or 2.0.0 for stable
git tag -s "v${VERSION}" -m "Release v${VERSION}"
git push origin "v${VERSION}"

# For RC tags, always pass --prerelease:
gh release create "v${VERSION}" \
  --verify-tag \
  --prerelease \
  --title "v${VERSION}: Title" \
  --notes-file ~/Documents/markdown-notes/Voxtype/v2-launch/v${VERSION}-release-notes.md
```

Verify immediately afterward that `isPrerelease` is right and `releases/latest` still points where expected.

### 3. Wait for All Tag Builds and Verify Uploaded Assets

Avoid tight `gh run watch` loops (they burn GitHub REST API quota); check with one-shot `gh run view` or direct `curl` of `SHA256SUMS.txt`.

Confirm before proceeding to packaging or website merge:
- Both `linux-x86_64` and `linux-aarch64` unified binaries + all 10 companion binaries + `.asc` signatures are attached
- `SHA256SUMS.txt` and `SHA256SUMS.txt.asc` are attached and verify with `9CCF7915B750CAE8B095ED1AA3FC9F33FD209279`
- `.deb` / `.rpm` packages (and AppImage if shipped on this release) are attached
- macOS `.dmg` status is checked and matches what docs/Homebrew Cask claim
- `Build (Nix)` passed and seeded `voxtype.cachix.org`

### 4. Local Docker Build (When Testing Locally Before Tagging)

```bash
export VERSION=2.0.0-rc.3
mkdir -p "releases/${VERSION}"

# Core unified x86_64 binary (Ubuntu 22.04, GLIBC_2.35 cap)
docker build --no-cache -f Dockerfile.x86_64 -t voxtype-x86_64 --build-arg "VERSION=${VERSION}" .
docker run --rm -e "VERSION=${VERSION}" -v "${PWD}/releases/${VERSION}:/output" voxtype-x86_64

# Verify version, glibc cap, and dynamic deps (must NOT link libonnxruntime, libstdc++, libggml, or libvulkan)
"releases/${VERSION}/voxtype-${VERSION}-linux-x86_64" --version
objdump -p "releases/${VERSION}/voxtype-${VERSION}-linux-x86_64" | awk '/NEEDED/{print $2}'
```

### 5. Handoff — Keep Every Artifact AND Its Docs Up to Date

A release is NOT done when GitHub binaries finish uploading. Run all three follow-up skills in order:
1. **`/package-release`** — update `.deb`/`.rpm`, AppImage, Homebrew (`Formula/voxtype.rb` + `Casks/voxtype.rb` for stable GA ONLY; `Formula/voxtype-rc.rb` for `-rc` pre-releases ONLY — never push RC builds to `Formula/voxtype.rb`), Nix/Cachix, and macOS artifacts.
2. **`/aur-publish`** — update AUR (`voxtype-bin` + `voxtype` for stable, `voxtype-bin-rc` for RCs, `voxtype-git` on layout changes) from CI-signed `SHA256SUMS.txt`.
3. **`/update-docs`** — update `docs/INSTALL.md`, `docs/INSTALL_MACOS.md`, `website/news/index.html`, `website/index.html`, `website/download/index.html`, `website/compare/*.html`, `README.md`, `CHANGELOG.md`, `skills/voxtype-setup/SKILL.md`, and run `./scripts/check-website-versions.sh` before merging to `main`.
