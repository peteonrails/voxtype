//! Shell completion rendering, shared by `build.rs` and `cargo xtask completions`.
//!
//! `build.rs` includes this file via `#[path]` so release builds produce shell
//! completions in `OUT_DIR/completions`, while `cargo xtask completions`
//! regenerates the checked-in files under `packaging/completions/` without
//! compiling voxtype itself.

use clap::Command;
use clap_complete::{generate_to, shells};
use std::fs;
use std::io::Error;
use std::path::Path;

/// Render bash (`voxtype.bash`), zsh (`voxtype.zsh`), and fish
/// (`voxtype.fish`) completion scripts into `dir`.
pub fn write_completions(cmd: &Command, dir: &Path) -> Result<(), Error> {
    fs::create_dir_all(dir)?;

    let mut cmd = cmd.clone();
    generate_to(shells::Bash, &mut cmd, "voxtype", dir)?;
    generate_to(shells::Zsh, &mut cmd, "voxtype", dir)?;
    generate_to(shells::Fish, &mut cmd, "voxtype", dir)?;

    // clap_complete names zsh completions `_voxtype`, whereas our packaging
    // configs (nfpm, deb, rpm, PKGBUILD, Nix, scripts/package.sh) expect
    // `voxtype.zsh` and rename it to `_voxtype` on install.
    fs::rename(dir.join("_voxtype"), dir.join("voxtype.zsh"))?;

    Ok(())
}
