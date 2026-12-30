//! Binary-side entry points. `src/main.rs` is a thin shim: it installs signal
//! handlers, sets up logging, parses CLI, loads config, then hands off to
//! `app::run(cli, config_path, config).await`.
//!
//! The rest of this module is organised by subcommand — each long handler
//! lives in its own file (`record.rs`, `status.rs`, `meeting.rs`,
//! `transcribe_file.rs`, `info.rs`, `config_show.rs`, `config_set.rs`,
//! `config_get.rs`, `config_schema.rs`, `learn.rs`,
//! `updates.rs`, `macos.rs`). Shared binary-side plumbing lives in
//! `dispatch.rs` (the top-level subcommand router), `overrides.rs` (CLI →
//! Config layering), `sigpipe.rs` (signal handling) and `exit.rs` (process
//! exit without static destructors). Cross-binary helpers like daemon
//! liveness sit in the library at `voxtype::daemon_status`, so the TUI and
//! any future external caller resolve to the same lockfile path and
//! liveness check.

use std::path::PathBuf;
use voxtype::{config, Cli};

mod advise;
mod calibrate;
mod cloud;
mod config_get;
mod config_schema;
mod config_set;
mod config_show;
mod dictate;
mod dispatch;
pub(crate) mod exit;
mod first_run;
mod history;
mod info;
mod keys;
mod learn;
#[cfg(target_os = "macos")]
mod macos;
mod meeting;
mod meeting_assistant;
mod meeting_recover;
mod meeting_soundcheck;
mod meeting_watch;
mod migrate;
mod osd;
mod overrides;
mod record;
pub(crate) mod rtkit;
mod settings;
pub(crate) mod sigpipe;
mod stats;
mod status;
mod transcribe_file;
mod updates;

/// Apply CLI overrides to `config`, then dispatch the subcommand.
///
/// `main` keeps the bare minimum that can't be moved out of the binary
/// entry point: tokio runtime attribute, SIGILL handler, SIGPIPE reset,
/// log init, `Cli::parse()`, and the initial config load. Everything
/// downstream of that flows through here.
pub(crate) async fn run(
    cli: Cli,
    config_path: Option<PathBuf>,
    mut config: config::Config,
) -> anyhow::Result<()> {
    let top_level_model = overrides::apply_cli_overrides(&mut config, &cli);
    dispatch::dispatch(cli, config_path, config, top_level_model).await
}
