---
name: update-docs
description: Update voxtype documentation for releases and features. Use when adding features, fixing bugs, or preparing releases. Covers user manual, install guides across every supported artifact (deb, rpm, AUR, Homebrew, AppImage, Nix/Cachix, macOS), troubleshooting, website, release notes, and contributor credits.
user-invocable: true
allowed-tools:
  - Read
  - Edit
  - Write
  - Glob
  - Grep
  - Bash
  - Skill
---

# Update Documentation

Guide for updating voxtype documentation across all locations.

**Core release rule — Artifact & Doc Parity:** Every release must update documentation for **every supported distribution artifact** alongside the binaries themselves. Never ship a binary/package update without checking its install docs, download URLs, caveats, and version pins, and never document or link to an artifact (such as AppImage or macOS `.dmg`) that was not actually built and uploaded to the release.

## Documentation Locations

| Document | Location | When to Update |
|----------|----------|----------------|
| Install Guide (Linux, macOS, Homebrew, AUR, Nix/Cachix, AppImage, Standalone, Source) | `docs/INSTALL.md` | Every release: pinned versions, binary names, package commands, AppImage status, Cachix cache info |
| macOS Install & Troubleshooting | `docs/INSTALL_MACOS.md`, `docs/MACOS_TROUBLESHOOTING.md` | Every release affecting macOS `.dmg`, Homebrew Cask/Formula, signing/notarization, or setup flow |
| User Manual | `docs/USER_MANUAL.md` | New features, usage changes |
| Configuration Guide | `docs/CONFIGURATION.md` | New or changed config options |
| Troubleshooting | `docs/TROUBLESHOOTING.md` | New error conditions, fixes |
| FAQ | `docs/FAQ.md` | Common questions |
| README & Changelog | `README.md`, `CHANGELOG.md` | Every release: highlights, install options, contributor credits |
| Homebrew Tap Docs & Caveats | `packaging/homebrew/voxtype.rb` (stable), `packaging/homebrew/voxtype-rc.rb` (RC), `packaging/homebrew/Casks/voxtype.rb`, `peteonrails/homebrew-voxtype` | Every release: version, checksums, caveats, setup commands, tap README (never put `-rc` builds in `Formula/voxtype.rb`) |
| AUR Post-Upgrade Notes | `packaging/arch-bin/voxtype-bin.install`, `packaging/arch-bin-rc/voxtype-bin-rc.install` | Every release / RC: `post_upgrade()` highlights and instructions |
| User Setup Skill | `skills/voxtype-setup/SKILL.md` | Every release: commands, flags, config keys, engines, models, output drivers |
| Website Downloads & Home | `website/index.html`, `website/download/index.html`, `website/compare/*.html` | Every release: version badges, verified download links for every shipped artifact |
| Website News | `website/news/index.html` | Every release: matching article for GitHub release notes |
| GitHub Release Notes | GitHub Releases | Every release (created by hand immediately after tag push) |
| Obsidian Vault | `~/Documents/markdown-notes/Voxtype/` | Session notes, release drafts, decisions |

## Writing Style

**Avoid AI writing patterns:**
- No em-dashes (—) - use colons or separate sentences
- No "delve", "leverage", "utilize", "streamline", "robust", "seamless"
- No excessive hedging ("It's worth noting that...", "Interestingly...")
- No punchy one-liners ("And that's the point.", "Simple as that.")
- No sentence fragments for effect ("The result? Faster builds.")
- Write plainly and directly

## Install & Artifact Documentation Sync

Before merging any release to `main` (which deploys `voxtype.io`), check every supported distribution channel:

1. **Debian / Ubuntu & Fedora / RHEL:** `.deb` (`amd64`, `arm64`) and `.rpm` (`x86_64`, `aarch64`) filenames and URLs in `docs/INSTALL.md`, `website/index.html`, and `website/download/index.html` match the uploaded release assets.
2. **Standalone Linux binaries:** `voxtype-<ver>-linux-{x86_64,aarch64}` commands in `docs/INSTALL.md` and `website/download/index.html` match the uploaded assets.
3. **Homebrew:** `Formula/voxtype.rb` and `Casks/voxtype.rb` track stable GA releases ONLY; `Formula/voxtype-rc.rb` tracks `-rc` pre-releases (`brew install peteonrails/voxtype/voxtype-rc`). Both `peteonrails/homebrew-voxtype` and `packaging/homebrew/` stay in sync, and their `caveats` plus `docs/INSTALL.md` / `docs/INSTALL_MACOS.md` / `README.md` / `website/download/index.html` agree on install commands.
4. **AppImage:**
   - If AppImage IS built and attached to the release: update `docs/INSTALL.md` (`### AppImage` and Quick Install), `website/download/index.html`, `README.md`, `scripts/check-website-versions.sh`, and `scripts/test-install-appimage-guidance.py`.
   - If AppImage is NOT attached to the release: run `python3 scripts/test-install-appimage-guidance.py` to guarantee no fabricated `.AppImage` download links exist.
5. **Arch Linux / AUR:** `docs/INSTALL.md` (`### Arch Linux`) and `.install` `post_upgrade()` notes reflect current stable (`voxtype-bin`, `voxtype`) and RC (`voxtype-bin-rc`) channels.
6. **NixOS & Cachix:** `docs/INSTALL.md` (`### NixOS` and `#### Binary Cache (Cachix)`) pins the release tag and current Cachix cache URL/public key (`https://voxtype.cachix.org`).
7. **macOS:** `docs/INSTALL_MACOS.md`, `docs/INSTALL.md` (`### macOS`), and `website/download/index.html` match the actual macOS `.dmg` filename and signing/notarization state.

Run automated checks:
```bash
./scripts/check-website-versions.sh
python3 scripts/test-install-appimage-guidance.py
```

## User Manual Updates

Location: `docs/USER_MANUAL.md`

When adding a feature:
1. Add to table of contents if significant
2. Create new section with clear heading
3. Include usage examples with code blocks
4. Explain the "why" not just the "how"

## Configuration Guide Updates

Location: `docs/CONFIGURATION.md`

For new config options:
1. Add to the relevant section
2. Show the TOML syntax
3. Document the default value
4. Explain what it does and when to use it

```markdown
### new_option

Enable the new feature.

```toml
[section]
new_option = true  # default: false
```

When enabled, this does X which is useful for Y.
```

## Troubleshooting Updates

Location: `docs/TROUBLESHOOTING.md`

Format for new issues:

```markdown
### Error: The specific error message

**Cause:** Why this happens

**Solution:**
1. Step one
2. Step two

**Example:**
```bash
command to fix
```
```

## Website News Articles

Location: `website/news/index.html`

Every GitHub release needs a matching news article. Follow v0.4.10/v0.4.11 as examples.

Structure:
```html
<article class="news-article" id="v200">
    <div class="article-meta">
        <time datetime="2026-12-28">December 28, 2026</time>
        <span class="article-tag">Release</span>
    </div>
    <h2>v2.0.0: Feature Summary</h2>
    <div class="article-body">
        <p>Intro paragraph...</p>

        <h3>Feature Name</h3>
        <p>Description.</p>
        <p><strong>Why use it:</strong> User benefit.</p>

        <div class="code-block">
            <div class="code-header"><span>config.toml</span></div>
            <pre><code>[section]
option = "value"</code></pre>
        </div>
    </div>
</article>
```

Add new articles at the TOP of the articles list.

## GitHub Release Notes

Format:
- Title: `v2.0.0: Feature Summary`
- Brief intro paragraph
- `###` sections for each feature
- `**Why use it:**` callouts
- Bug fixes as bullet list
- Downloads table with checksums

## Obsidian Vault Notes

Location: `~/Documents/markdown-notes/Voxtype/`

Include:
- Summary of work completed
- Key decisions and rationale
- Links to PRs/issues
- Next steps

## Crediting Contributors

### In Commits

Add co-authors to commit messages:
```
Co-authored-by: Name <email@example.com>
```

### In Cargo.toml

Add to the authors array:
```toml
authors = [
    "Peter Jackson <pete@peteonrails.com>",
    "Contributor Name <contributor@example.com>",
]
```

### In README

Add to Contributors section with GitHub profile link.

### On Website

Add to the website's contributors or about page if significant contribution.

## Release Documentation Checklist

- [ ] Update `CHANGELOG.md` and `README.md` (including contributor credits in `Cargo.toml` and `README.md`)
- [ ] Update `docs/USER_MANUAL.md`, `docs/CONFIGURATION.md`, `docs/TROUBLESHOOTING.md`, and `docs/FAQ.md` for new features/options/errors
- [ ] Update `docs/INSTALL.md` and `docs/INSTALL_MACOS.md` for **every** supported artifact (`.deb`, `.rpm`, Standalone Linux, AUR, Homebrew Formula & Cask, NixOS + Cachix, macOS `.dmg`, AppImage status/links, Source)
- [ ] Update `packaging/homebrew/voxtype.rb` + `Casks/voxtype.rb` caveats (and `peteonrails/homebrew-voxtype` tap)
- [ ] Update `packaging/arch-bin/voxtype-bin.install` / `packaging/arch-bin-rc/voxtype-bin-rc.install` `post_upgrade()` highlights
- [ ] Update `website/news/index.html`, `website/index.html`, `website/download/index.html`, and `website/compare/*.html`
- [ ] Run `./scripts/check-website-versions.sh` and `python3 scripts/test-install-appimage-guidance.py` (or verify live AppImage URLs if shipped)
- [ ] Create GitHub release with notes by hand immediately after pushing the tag
- [ ] Check `skills/voxtype-setup/SKILL.md`: every command and config key it names still exists (`voxtype --help`, `voxtype config schema`), its recommendations cover what shipped, and anything it called planned is updated once released
- [ ] Save release notes and session context to `~/Documents/markdown-notes/Voxtype/`

## CLI Help Text

When adding new CLI options, update the clap attributes in `src/cli.rs`:

```rust
/// Clear description of what this option does
#[arg(long, short = 'x')]
pub new_option: bool,
```

The `--help` output IS documentation. Make it clear and complete.
