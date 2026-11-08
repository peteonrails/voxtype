//! `voxtype osd` subcommand actions.

use clap::builder::PossibleValuesParser;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum OsdAction {
    /// Show a sample of the on-screen display without recording
    ///
    /// Launches an OSD frontend and feeds it a synthetic, looping waveform,
    /// so a style can be judged on screen before it is saved. The sample has
    /// its own private socket and configuration: no microphone is opened,
    /// the daemon is not contacted, and nothing is written to config.toml.
    /// Settings you do not override come from your current `[osd]` section,
    /// which is only read.
    ///
    /// Only one sample shows at a time: starting another replaces it, and
    /// --stop dismisses it. A sample closes after --duration seconds (30 by
    /// default), when the program that started it exits, or as soon as you
    /// start dictating. It will not start while you are recording or
    /// transcribing.
    ///
    /// Layout, palette and style only affect the Quickshell frontend; the
    /// gtk4 and native frontends use position, size, margin, opacity and
    /// gain.
    #[command(after_help = "\
Examples:
  voxtype osd preview
  voxtype osd preview aegis-hud
  voxtype osd preview --frontend quickshell --layout orb --position top-right
  voxtype osd preview --frontend gtk4 --width-px 600 --opacity 0.8 --duration 0
  voxtype osd preview --stop
  voxtype osd preview --probe --json")]
    Preview {
        /// Style name, installed package name, or package path (Quickshell
        /// frontend). `voxtype info styles` lists what is installed.
        #[arg(value_name = "STYLE")]
        style: Option<String>,

        /// OSD frontend to show (default: [osd] frontend)
        #[arg(
            long,
            value_name = "FRONTEND",
            value_parser = PossibleValuesParser::new(super::OSD_FRONTENDS),
        )]
        frontend: Option<String>,

        /// Layout preset (Quickshell frontend)
        #[arg(
            long,
            value_name = "LAYOUT",
            value_parser = PossibleValuesParser::new(super::OSD_LAYOUTS),
        )]
        layout: Option<String>,

        /// Screen anchor
        #[arg(
            long,
            value_name = "POSITION",
            value_parser = PossibleValuesParser::new(super::OSD_POSITIONS),
        )]
        position: Option<String>,

        /// Palette source (Quickshell frontend)
        #[arg(
            long,
            value_name = "PALETTE",
            value_parser = PossibleValuesParser::new(super::OSD_PALETTES),
        )]
        palette: Option<String>,

        /// Surface width in physical pixels
        #[arg(long, value_name = "PX")]
        width_px: Option<u32>,

        /// Surface height in physical pixels
        #[arg(long, value_name = "PX")]
        height_px: Option<u32>,

        /// Margin from the screen edge in physical pixels
        #[arg(long, value_name = "PX")]
        margin_px: Option<u32>,

        /// Background opacity, 0.0 to 1.0
        #[arg(long, value_name = "OPACITY")]
        opacity: Option<f32>,

        /// Visual gain applied to the waveform
        #[arg(long, value_name = "GAIN")]
        gain: Option<f32>,

        /// Close the sample after this many seconds; 0 keeps it until it
        /// is stopped
        #[arg(long, value_name = "SECS", default_value_t = 30.0)]
        duration: f32,

        /// Dismiss the sample on screen without starting another
        #[arg(
            long,
            conflicts_with_all = [
                "style", "frontend", "layout", "position", "palette", "width_px",
                "height_px", "margin_px", "opacity", "gain", "duration", "probe",
            ],
        )]
        stop: bool,

        /// Report whether a sample can be shown, and why not when it cannot
        ///
        /// Checks each OSD frontend: whether it is installed, whether the
        /// compositor supports the layer-shell overlays it draws with, and
        /// for Quickshell whether `qs` is on PATH. Shows nothing on screen
        /// and always exits 0, so scripts read the result.
        #[arg(long, conflicts_with_all = ["style", "duration"])]
        probe: bool,

        /// With --probe, print machine-readable JSON
        #[arg(long, requires = "probe")]
        json: bool,
    },
}
