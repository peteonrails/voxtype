//! `voxtype advise` subcommand actions (#1016).

use clap::Subcommand;

#[derive(Subcommand)]
pub enum AdviseAction {
    /// Preview the exact config changes a suggestion would make without writing
    Review {
        /// Suggestion id (from `voxtype advise` or `voxtype advise --json`)
        id: String,
    },

    /// Apply a suggestion to config.toml (preserves comments and saves undo state)
    Apply {
        /// Suggestion id to apply
        id: String,

        /// Apply without prompting for confirmation
        #[arg(long, short = 'y')]
        yes: bool,
    },

    /// Dismiss or snooze a suggestion until its snooze expires or evidence changes
    Dismiss {
        /// Suggestion id to dismiss
        id: String,

        /// Snooze for this many days instead of dismissing permanently
        #[arg(long, value_name = "DAYS")]
        snooze_days: Option<u64>,
    },

    /// Restore the previous configuration from the last applied suggestion
    Undo,

    /// Run an optional local benchmark for resident vs subprocess isolation
    ///
    /// Uses a short synthetic local WAV fixture (never records from the
    /// microphone and never uploads audio). Requires explicit --consent.
    Benchmark {
        /// Confirm consent to run a local synthetic-audio benchmark
        #[arg(long)]
        consent: bool,

        /// Delete any previously stored local benchmark results
        #[arg(long)]
        clear: bool,

        /// Maximum seconds to wait before timing out
        #[arg(long, default_value_t = 30)]
        timeout_secs: u64,
    },
}
