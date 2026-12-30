//! `voxtype cloud` subcommands.

use clap::Subcommand;

pub const CLOUD_AFTER_HELP: &str = "\
The free tier needs no account or key: 160 minutes of audio a month and
at most 60 a day, meetings included. Voxtype Cloud keeps no recordings
and no transcripts. The free tier is tied to this computer by a device ID:
a one-way hash of /etc/machine-id made only for voxtype, with no hostname,
user name or hardware serial in it. `voxtype cloud device-id` prints it.

PLANS:
  Free / Early Tester   Available now (160 min/mo free tier, or issued key)
  Voxtype Cloud Pro     Coming soon
  Voxtype Enterprise    Coming soon

Early testers with an issued license key can set it now:
  voxtype keys set voxtype-cloud
  VOXTYPE_CLOUD_LICENSE_KEY=...
  [voxtype-cloud] license_key_file = \"~/keys/voxtype-cloud\"

EXAMPLES:
  voxtype cloud trial                  Start the free tier and dictate through it
  voxtype cloud trial --bridge         Use the cloud only while a local model downloads
  voxtype cloud trial --yes --json     For settings panels: no prompt, JSON result
  voxtype cloud status                 Key, token and device, without the network
  voxtype cloud status --online        Also this month's usage
  voxtype cloud plans                  Show Voxtype Cloud plans and key setup";

#[derive(Subcommand, Debug, Clone, PartialEq)]
pub enum CloudAction {
    /// Start Voxtype Cloud's free tier on this computer
    ///
    /// Shows what the device ID is and asks before sending it. On success
    /// the license key is saved to ~/.config/voxtype/keys/voxtype-cloud
    /// (mode 0600) and the config is pointed at the cloud: `engine =
    /// "voxtype-cloud"`, or with --bridge only `[voxtype-cloud] bridge =
    /// true`, which dictates through the cloud until the local model has
    /// downloaded. Restart the daemon afterwards.
    Trial {
        /// Do not ask; the caller has already shown the device ID notice
        #[arg(long, short = 'y')]
        yes: bool,

        /// Use the cloud only while the local model downloads
        #[arg(long, conflicts_with = "no_activate")]
        bridge: bool,

        /// Start the trial but leave the config unchanged
        #[arg(long)]
        no_activate: bool,

        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },

    /// Show the license key's source, the token and the device ID
    Status {
        /// Also ask the service for this month's usage
        #[arg(long)]
        online: bool,

        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },

    /// Print this computer's device ID and what it is made from
    ///
    /// With --json: {"device_id", "short", "disclosure"}, where disclosure
    /// is the text to show before `voxtype cloud trial --yes`.
    DeviceId {
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },

    /// Show Voxtype Cloud plans (Free / Early Tester, Pro, Enterprise)
    Plans {
        /// Print the result as JSON
        #[arg(long)]
        json: bool,
    },
}
