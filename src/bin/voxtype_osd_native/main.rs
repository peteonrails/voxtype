//! `voxtype-osd-native`: Voxtype's recording overlay, drawn in software.
//!
//! What: the same compact card as the Quickshell OSD's default look —
//! state icon, scrolling waveform, level meter with a held peak, session
//! clock and countdown, transcribing spinner, result card, state-coloured
//! border, voice-driven glow and halo, and the engine/model chip — in the
//! colours of the selected style and the live Omarchy theme.
//!
//! Why: the Quickshell OSD costs about a third of a CPU core and hundreds of
//! wake-ups a second while recording, and the previous native frontend
//! needed a working Vulkan or GLES driver (wgpu + egui), woke 20 times a
//! second while idle, and showed only a waveform. This one needs nothing
//! but a Wayland compositor with wlr-layer-shell, costs a few percent of a
//! core while recording, and nothing while idle.
//!
//! Design notes:
//! - Looks and rules are transcribed from quickshell/OsdSurface.qml,
//!   voxtype-shared/RecipeRenderer.qml and StateIcon.qml; colours come from
//!   `osd::style::resolve_runtime_style`, the resolver the Quickshell
//!   launcher uses, so styles and Omarchy themes recolour both alike.
//! - It follows the daemon's runtime files (state, recording.json,
//!   outcome.json, osd_suppressed) through inotify, and reads `audio.sock`
//!   only while shown. See daemon.rs.
//! - Software rendering into shared memory; the compositor fades, zooms and
//!   composites the parts. See app.rs and card.rs.
//!
//! Gotchas:
//! - Only the compact layout with the waveform and meter layers is drawn.
//!   Other layouts and layer types of a style fall back to that card, and a
//!   style's custom QML is not loaded. The engine picker and meeting
//!   controls exist only in the Quickshell OSD.
//! - `width_px`, `height_px` and `opacity` from `[osd]` are accepted but
//!   unused: the card follows the Quickshell layout. `waveform_gain` scales
//!   the style's waveform gain (10 = as the style sets it).
//! - Text uses fontconfig's sans-serif (via `fc-match`); without it, a few
//!   common font paths are tried, and failing those the OSD draws no text.

mod app;
mod card;
mod daemon;
mod levels;
mod look;
mod paint;

use std::os::unix::net::UnixStream;
use std::path::PathBuf;

use anyhow::Context as _;
use clap::Parser;

use voxtype::config::Config;
use voxtype::osd::config::OsdConfig;
use voxtype::osd::ipc::resolve_socket_path;
use voxtype::osd::style::{follow_omarchy_theme, resolve_runtime_style};

use crate::look::Look;

#[derive(Parser, Debug)]
#[command(
    name = "voxtype-osd-native",
    version,
    about = "Voxtype on-screen recording overlay (native, software-rendered)"
)]
struct Args {
    /// Path to the voxtype config file. Defaults to
    /// `~/.config/voxtype/config.toml`. Only the `[osd]` section is read.
    #[arg(long, env = "VOXTYPE_CONFIG")]
    config: Option<PathBuf>,

    /// Path to the audio-frame Unix socket. Defaults to
    /// `$XDG_RUNTIME_DIR/voxtype/audio.sock`.
    #[arg(long, env = "VOXTYPE_OSD_SOCKET")]
    socket: Option<PathBuf>,

    /// Style name, installed package name, or package path (overrides
    /// `[osd] style`).
    #[arg(long, env = "VOXTYPE_OSD_STYLE")]
    style: Option<String>,

    /// Margin from the screen edge in logical pixels (overrides config).
    #[arg(long, env = "VOXTYPE_OSD_MARGIN")]
    margin_px: Option<u32>,

    /// Waveform sensitivity. 10 shows the style's own gain; each doubling
    /// draws the waveform twice as tall.
    #[arg(long, env = "VOXTYPE_OSD_GAIN")]
    waveform_gain: Option<f32>,

    /// How fast the meter's held-peak tick falls, in dB per second.
    #[arg(long, env = "VOXTYPE_OSD_PEAK_DECAY")]
    peak_decay_db_per_sec: Option<f32>,

    /// Frames per second while the overlay moves; 0 draws on every frame
    /// the compositor offers (the display's refresh rate).
    #[arg(long, default_value = "30", env = "VOXTYPE_OSD_FPS")]
    fps: f32,

    /// Accepted for compatibility; the card size follows the style.
    #[arg(long, env = "VOXTYPE_OSD_WIDTH", hide = true)]
    width_px: Option<u32>,

    /// Accepted for compatibility; the card size follows the style.
    #[arg(long, env = "VOXTYPE_OSD_HEIGHT", hide = true)]
    height_px: Option<u32>,

    /// Accepted for compatibility; the card's opacity follows the voice,
    /// as in the Quickshell OSD.
    #[arg(long, env = "VOXTYPE_OSD_OPACITY", hide = true)]
    opacity: Option<f32>,

    /// Accepted for compatibility; the socket is reconnected while shown.
    #[arg(long, env = "VOXTYPE_OSD_RECONNECT_SECS", hide = true)]
    reconnect_secs: Option<f32>,

    /// Accepted for compatibility; unused.
    #[arg(long, env = "VOXTYPE_OSD_LOG_EVERY", hide = true)]
    log_every: Option<u32>,

    /// Play a scripted session of this many seconds with a synthetic voice
    /// instead of following the daemon, then exit (for trying styles).
    #[arg(long, value_name = "SECONDS", hide = true)]
    demo: Option<f32>,
}

/// Load the `[osd]` section from the voxtype config file, falling back to
/// `OsdConfig::default()` on any error (file missing, unreadable, parse
/// failure, or `[osd]` section absent).
fn load_osd_config_from_file(explicit: Option<&std::path::Path>) -> OsdConfig {
    let path = explicit
        .map(std::path::Path::to_path_buf)
        .or_else(Config::default_path);
    let Some(path) = path else {
        return OsdConfig::default();
    };
    let content = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => return OsdConfig::default(),
    };

    #[derive(serde::Deserialize, Default)]
    struct PartialConfig {
        #[serde(default)]
        osd: Option<OsdConfig>,
    }

    match toml::from_str::<PartialConfig>(&content) {
        Ok(p) => p.osd.unwrap_or_default(),
        Err(e) => {
            tracing::warn!("could not read [osd] from {}: {e}", path.display());
            OsdConfig::default()
        }
    }
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(voxtype::logging::env_filter("info"))
        .init();

    let args = Args::parse();
    let mut osd = load_osd_config_from_file(args.config.as_deref());
    if let Some(m) = args.margin_px {
        osd.margin_px = m;
    }
    if let Some(g) = args.waveform_gain {
        osd.waveform_gain = g;
    }
    if let Some(d) = args.peak_decay_db_per_sec {
        osd.peak_decay_db_per_sec = d;
    }
    if !osd.enabled {
        tracing::info!("OSD disabled in config; exiting");
        return Ok(());
    }
    if args.width_px.is_some() || args.height_px.is_some() || args.opacity.is_some() {
        tracing::info!("width, height and opacity are set by the style; ignoring those overrides");
    }
    let _ = (args.reconnect_secs, args.log_every);

    let style_override = args.style.clone();
    let resolve = {
        let osd = osd.clone();
        move || match resolve_runtime_style(&osd, style_override.as_deref()) {
            Ok(style) => Some(style),
            Err(e) => {
                tracing::warn!("OSD style: {e}; using the default look");
                resolve_runtime_style(&osd, Some("default")).ok()
            }
        }
    };
    let style = resolve().context("resolve the OSD style")?;
    if style.custom_qml.is_some() {
        tracing::info!(
            "style {:?} uses custom QML, which only the Quickshell OSD runs; drawing its colours on the default card",
            style.style
        );
    }
    let gain = osd.waveform_gain;
    let look = Look::from_style(&style, gain);

    // Theme switches wake the loop through a socket pair; the loop then
    // resolves the style again.
    let (theme_rx, theme_tx) = UnixStream::pair().context("theme wake-up pipe")?;
    theme_rx.set_nonblocking(true).ok();
    theme_tx.set_nonblocking(true).ok();
    let _theme_watch = follow_omarchy_theme(&style, move || app::notify(&theme_tx));
    let theme_changed = _theme_watch.as_ref().map(|_| theme_rx);
    let resolve_again = resolve;
    let reload_look = Box::new(move || resolve_again().map(|s| Look::from_style(&s, gain)));

    let fonts = paint::load_fonts();
    if fonts.is_none() {
        tracing::warn!(
            "no usable font found (is fontconfig installed?); the OSD will show no text"
        );
    }

    let daemon = if args.demo.is_some() {
        None
    } else {
        let dir = std::env::var_os("VOXTYPE_OSD_RUNTIME_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(Config::runtime_dir);
        let state_file = std::env::var_os("VOXTYPE_OSD_STATE_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir.join("state"));
        let socket = resolve_socket_path(args.socket.clone());
        tracing::info!(
            "voxtype-osd-native starting; runtime dir {}, socket {}",
            dir.display(),
            socket.display()
        );
        Some(
            daemon::Daemon::open(dir, state_file, socket)
                .context("watch the daemon's runtime files")?,
        )
    };

    app::run(
        app::Inputs {
            look,
            fonts,
            peak_decay_db_per_sec: osd.peak_decay_db_per_sec,
            daemon,
            theme_changed,
            reload_look,
        },
        app::Options {
            fps: if args.fps.is_finite() {
                args.fps.max(0.0)
            } else {
                30.0
            },
            demo: args.demo,
        },
    )
}
