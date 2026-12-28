---
name: aur-publish
description: Publish voxtype to AUR. Updates PKGBUILDs, fills checksums from the CI-signed SHA256SUMS.txt, and pushes to AUR. Covers stable packages (voxtype, voxtype-bin), the rc channel (voxtype-bin-rc), and voxtype-git. Use after a GitHub release is published.
user-invocable: true
allowed-tools:
  - Bash
  - Read
  - Edit
  - Glob
---

# AUR Publish

Update and publish voxtype packages to the Arch User Repository.

## Packages

| Package | Type | Tracks | Repo / Mirror |
|---------|------|--------|---------------|
| `voxtype` | Source build | Latest stable tag | `packaging/arch/` (gitignored nested AUR repo) |
| `voxtype-bin` | Pre-built unified 2.0 binary + companions | Latest stable release | `packaging/arch-bin/` (gitignored nested AUR repo) |
| `voxtype-bin-rc` | Pre-built unified 2.0 binary + companions | Latest pre-release tag | `ssh://aur.archlinux.org/voxtype-bin-rc.git` (mirrored in-repo at `packaging/arch-bin-rc/`) |
| `voxtype-git` | Source build from `dev` | Live `dev` HEAD | `ssh://aur.archlinux.org/voxtype-git.git` (mirrored in-repo at `packaging/arch-git/`) |

Each AUR repo pushes to `ssh://aur.archlinux.org/<name>.git` on `master`.

## Prerequisites

- GitHub release already published with the full asset set and
  `SHA256SUMS.txt` uploaded (CI signs it with `9CCF7915B750CAE8B095ED1AA3FC9F33FD209279`)
- AUR maintainer GPG key configured: `E79F5BAF8CD51A806AA27DBB7DA2709247D75BC6`

## 2.0 Binary Asset Set per Architecture

For each arch (`x86_64` and `aarch64`), a 2.0 release ships 6 binaries + 6 `.asc` signatures (12 per arch):
- `voxtype-<ver>-linux-<arch>` (unified binary installed to `/usr/lib/voxtype/voxtype` with `/usr/bin/voxtype` symlinked in `post_install`/`post_upgrade` to avoid `pacman` file conflicts on 1.x upgrades)
- `voxtype-<ver>-linux-<arch>-osd`
- `voxtype-<ver>-linux-<arch>-osd-gtk4`
- `voxtype-<ver>-linux-<arch>-osd-quickshell`
- `voxtype-<ver>-linux-<arch>-audio-bridge`
- `voxtype-<ver>-linux-<arch>-meetings-gtk4`

Plus the tag source tarball `v<ver>.tar.gz` (provides `quickshell/`, `omarchy-plugin/`, `examples/osd-*`, `browser-extension/`, desktop files, completions, `config/default.toml`, systemd unit, `README.md`, `THIRD_PARTY.md`, `LICENSE`).

## Checksums: the rules (learned the hard way at 1.1.0)

1. **The CI-signed `SHA256SUMS.txt` from the release is the only source of
   truth for binary sums.** Never trust a locally downloaded file's hash on
   its own — cross-check every non-SKIP binary sum in the PKGBUILD against
   that file before pushing.
2. **Do not let `updpkgsums` rewrite this PKGBUILD.** It strips per-entry
   comments and can leave orphan lines that break sourcing.
3. **Never hash local downloads for the other architecture.** Always take
   `sha256sums_x86_64` and `sha256sums_aarch64` directly from
   `SHA256SUMS.txt` by remote filename.
4. `.asc` entries are `SKIP` (signatures are verified via `validpgpkeys`).
   Hash the downloaded tag tarball `v<ver>.tar.gz` and verify its contents
   match the signed tag.

## Workflow for `voxtype-bin` (stable) and `voxtype-bin-rc` (pre-release)

For `voxtype-bin-rc`: AUR forbids hyphens in `pkgver`, so `v2.0.0-rc.3` becomes
`pkgver=2.0.0.rc.3` and `_upstream_ver="${pkgver/.rc/-rc}"` derives `2.0.0-rc.3`
for the GitHub download URLs.

```bash
# Example for voxtype-bin-rc (adapt paths for packaging/arch-bin on stable)
UPSTREAM_VER=2.0.0-rc.3
PKGVER=2.0.0.rc.3

# 1. Fetch authoritative checksums from the GitHub release
curl -fsSL "https://github.com/peteonrails/voxtype/releases/download/v${UPSTREAM_VER}/SHA256SUMS.txt" -o /tmp/sums.txt
curl -fsSL "https://github.com/peteonrails/voxtype/archive/refs/tags/v${UPSTREAM_VER}.tar.gz" | sha256sum

# 2. Update pkgver, reset pkgrel=1, update sha256sums / sha256sums_x86_64 / sha256sums_aarch64
#    from /tmp/sums.txt by exact remote filename.

# 3. Verify every path copied in package() exists in the tag tarball (including
#    omarchy-plugin/manifest.json matching UPSTREAM_VER).

# 4. Update post_upgrade() highlights in the .install file (never hardcode old
#    version numbers in the banner).

# 5. Regenerate .SRCINFO, validate, commit signed, and push to AUR
makepkg --printsrcinfo > .SRCINFO
bash -n PKGBUILD && bash -n *.install
git add PKGBUILD .SRCINFO *.install
git commit -S -m "Update voxtype-bin-rc to ${PKGVER}-1"
git push origin master

# 6. Mirror updated PKGBUILD / .SRCINFO / .install back into the main repo's
#    packaging/arch-bin-rc/ (or packaging/arch-git/) and commit signed.
```

## Workflow for `voxtype` (source) and `voxtype-git`

- **`voxtype`**: Update `pkgver`, reset `pkgrel=1`, hash the tag archive tarball, verify `Cargo.lock` matches `Cargo.toml` at the tag (or `cargo fetch --locked` fails for every builder), regenerate `.SRCINFO`, commit signed, push.
- **`voxtype-git`**: Check whenever dependencies, companion binaries, or installed file layout change; sync `packaging/arch-git/` with the AUR repo.

## Important Rules

- **Arch / Omarchy 1.x → 2.0 `pacman` conflict rule (CRITICAL):** In 1.x packages (`voxtype-bin`, `voxtype`, `voxtype-bin-rc`, `voxtype-git`, and `omacom/omarchy-pkgs`), `/usr/bin/voxtype` was created dynamically in `post_install()` as an untracked symlink or wrapper script. Because `pacman` checks file conflicts *before* `pre_upgrade()` runs, owning `/usr/bin/voxtype` in `$pkgdir` breaks every 1.x → 2.0 upgrade with `exists in filesystem`. Always install the unified binary at `$pkgdir/usr/lib/voxtype/voxtype`, create `/usr/bin/voxtype -> /usr/lib/voxtype/voxtype` via `_link_unified_binary()` in `post_install()`/`post_upgrade()`, and remove that symlink in `post_remove()`.
- **Always bump `pkgver`, never just `pkgrel`, when binaries change.** Download URLs include `pkgver` only; a `pkgrel`-only bump causes AUR helpers to reuse cached files against new checksums.
- **`pkgrel` bumps are for packaging-only changes** (install script, deps).
- **Never re-upload different binaries to an existing GitHub release.** Cut a new version instead.
- **Keep docs in sync:** If package names, optional dependencies, channel instructions, or post-install steps changed, update `docs/INSTALL.md` (`### Arch Linux`) and `website/download/index.html` in the same release.

## Checklist

- [ ] GitHub release exists, all 12 Linux binaries + `.asc` + `SHA256SUMS.txt` present
- [ ] `pkgver` bumped, `pkgrel` reset to 1
- [ ] Every binary sum cross-checked against CI-signed `SHA256SUMS.txt` (both `x86_64` and `aarch64`)
- [ ] Source tarball hash matches the signed tag archive; `omarchy-plugin/manifest.json` matches version
- [ ] `.install` `post_upgrade()` highlights updated (no stale release notes)
- [ ] `.SRCINFO` regenerated; `bash -n` passes on `PKGBUILD` and `.install`
- [ ] Committed signed, pushed to AUR, and mirrored back to `packaging/` in the main repo
- [ ] `docs/INSTALL.md` Arch section verified against the published packages
