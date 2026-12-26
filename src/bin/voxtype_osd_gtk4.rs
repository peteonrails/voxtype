//! `voxtype-osd-gtk4` — GTK4 + gtk4-layer-shell on-screen mic visualizer
//! for the Voxtype daemon.
//!
//! Renders a click-through, layer-shell-anchored window containing the
//! scrolling waveform plus a segmented peak meter. Audio frames arrive on
//! the daemon's audio Unix socket via [`voxtype::osd::ipc::run_ipc_loop`],
//! decoded into [`AudioFrame`]s by a tokio runtime on a worker thread, and
//! pushed into a shared [`FrameRing`] + [`LevelMeter`]. The GTK frame clock
//! redraws the `DrawingArea` while visible, including between audio arrivals.
//!
//! When the IPC socket is silent for `idle_timeout_secs` (Idle proxy) the
//! window is hidden, and the visibility timer and the frame-clock redraw
//! stop with it, so the binary does no rendering work and never wakes: it
//! sleeps in the main loop until the IPC worker sees the next frame and
//! starts the timer again.
//!
//! Run with `RUST_LOG=debug` for verbose logs.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cairo::{Context, RectangleInt, Region};
use clap::Parser;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow, DrawingArea, Overlay};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use voxtype::audio::levels::{AudioFrame, FRAME_HZ};
use voxtype::config::Config as VoxtypeConfig;
use voxtype::osd::config::{OsdConfig, OsdPosition};
use voxtype::osd::gtk_env;
use voxtype::osd::ipc::{resolve_socket_path, run_ipc_loop, FrameRing};
use voxtype::osd::placement::card_top;
use voxtype::osd::theme::ThemeWatcher;
use voxtype::osd::visual::{
    level_dbfs, project_envelope, waveform_gain_db, waveform_level, LevelMeter, MeterZone, Palette,
};

/// Load the `[osd]` section from the voxtype config file, falling back to
/// `OsdConfig::default()` on any error (file missing, unreadable, parse
/// failure, or `[osd]` section absent).
///
/// We deliberately ignore parse errors instead of returning them: the OSD
/// is a side car, and a malformed config shouldn't prevent it from running
/// with sensible defaults — the user will see the daemon complain about
/// the same file separately.
fn load_osd_config_from_file(explicit: Option<&std::path::Path>) -> OsdConfig {
    let path = explicit
        .map(std::path::Path::to_path_buf)
        .or_else(VoxtypeConfig::default_path);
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
        Err(_) => OsdConfig::default(),
    }
}

/// Application id for the GTK4 frontend.
const APP_ID: &str = "io.voxtype.OsdGtk4";

/// Visibility polling period while frames arrive. Drawing follows the GTK
/// frame clock; hidden, nothing polls at all.
const RENDER_TICK_MS: u32 = 16;

/// How long we wait without frames before treating the daemon as idle and
/// hiding the surface. Matches the BRIEF's "Idle: surface destroyed" rule.
const IDLE_TIMEOUT_SECS: f32 = 0.15;

/// True while the daemon has marked the in-flight recording as OSD-suppressed
/// (`voxtype record start --no-osd`).
///
/// Frames stop flowing for a suppressed recording too, so the idle timeout
/// alone would hide the surface. This is checked anyway so suppression is
/// immediate rather than waiting out IDLE_TIMEOUT_SECS, and so the behaviour
/// matches the Quickshell frontend exactly.
fn osd_suppressed() -> bool {
    let base = std::env::var("XDG_RUNTIME_DIR")
        .unwrap_or_else(|_| format!("/run/user/{}", unsafe { libc::getuid() }));
    std::path::Path::new(&base)
        .join("voxtype/osd_suppressed")
        .exists()
}

/// Number of segments in the vertical peak meter.
const METER_SEGMENTS: usize = 10;

#[derive(Parser, Debug, Clone)]
#[command(
    name = "voxtype-osd-gtk4",
    version,
    about = "Voxtype on-screen mic visualizer (GTK4 + gtk4-layer-shell)"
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

    /// Seconds to wait between reconnect attempts when the daemon is down.
    #[arg(long, default_value = "1.0", env = "VOXTYPE_OSD_RECONNECT_SECS")]
    reconnect_secs: f32,

    /// Print one debug line per N frames received (0 = quiet).
    #[arg(long, default_value = "0", env = "VOXTYPE_OSD_LOG_EVERY")]
    log_every: u32,

    /// Held-peak decay rate in dB/sec (overrides config; default 6.0).
    #[arg(long, env = "VOXTYPE_OSD_PEAK_DECAY")]
    peak_decay_db_per_sec: Option<f32>,

    /// Surface width in physical pixels.
    #[arg(long, env = "VOXTYPE_OSD_WIDTH")]
    width_px: Option<u32>,

    /// Surface height in physical pixels.
    #[arg(long, env = "VOXTYPE_OSD_HEIGHT")]
    height_px: Option<u32>,

    /// Margin from the screen edge in physical pixels.
    #[arg(long, env = "VOXTYPE_OSD_MARGIN")]
    margin_px: Option<u32>,

    /// Waveform sensitivity. 10 is neutral; each doubling shows the input
    /// 6 dB louder. Reduce for hot mics (e.g. 5.0); raise for quiet
    /// sources (e.g. 20.0). The waveform always stays inside the card.
    #[arg(long, env = "VOXTYPE_OSD_GAIN")]
    waveform_gain: Option<f32>,
}

/// State shared between the IPC worker and the GTK redraw timer.
struct SharedState {
    ring: Mutex<FrameRing>,
    window_frames: f64,
    /// Level meter plus the time of the last draw that advanced it.
    meter: Mutex<(LevelMeter, Option<Instant>)>,
    last_seq: Mutex<u64>,
    last_frame_at: Mutex<Instant>,
    /// True while the visibility timer is scheduled on the GTK main loop. The
    /// timer clears it when it stops for an idle surface; the IPC worker sets
    /// it on the next frame and starts the timer again.
    polling: AtomicBool,
}

impl SharedState {
    fn new(decay_db_per_sec: f32, window_secs: f32) -> Self {
        let window_frames = window_secs.max(0.01) as f64 * FRAME_HZ as f64;
        Self {
            ring: Mutex::new(FrameRing::for_window(window_secs)),
            window_frames,
            meter: Mutex::new((LevelMeter::new(decay_db_per_sec), None)),
            last_seq: Mutex::new(0),
            last_frame_at: Mutex::new(Instant::now() - Duration::from_secs(3600)),
            // `build_window` starts the first timer itself.
            polling: AtomicBool::new(true),
        }
    }

    /// Seconds since the last audio frame arrived.
    fn since_last_frame(&self) -> f32 {
        self.last_frame_at
            .lock()
            .map(|t| t.elapsed().as_secs_f32())
            .unwrap_or(f32::MAX)
    }
}

/// What the visibility timer works on. Lives on the GTK main thread.
struct Surface {
    app: Application,
    window: ApplicationWindow,
    drawing_area: DrawingArea,
    state: Arc<SharedState>,
    surface_lost: Arc<AtomicBool>,
    /// Tracks GTK visibility.
    visible: Cell<bool>,
    /// The frame-clock redraw, present while the surface shows.
    redraw: RefCell<Option<gtk4::TickCallbackId>>,
}

impl Surface {
    /// Redraw on every frame-clock tick, so fractional scrolling continues
    /// between audio deliveries.
    fn start_redraw(&self) {
        let mut redraw = self.redraw.borrow_mut();
        if redraw.is_none() {
            *redraw = Some(self.drawing_area.add_tick_callback(|area, _clock| {
                area.queue_draw();
                glib::ControlFlow::Continue
            }));
        }
    }

    /// Hiding the window only unmaps it: the widget stays realized, and a
    /// tick callback left on it kept the frame clock firing 60 times a
    /// second with nothing on screen. So it goes while the surface is hidden.
    fn stop_redraw(&self) {
        if let Some(id) = self.redraw.borrow_mut().take() {
            id.remove();
        }
    }
}

thread_local! {
    /// The surface of this process, for the wake-up the IPC worker sends to
    /// the main loop (a GTK window can't cross threads).
    static SURFACE: RefCell<Option<Rc<Surface>>> = const { RefCell::new(None) };
}

fn main() -> anyhow::Result<()> {
    // Keep GDK off dmabuf rendering. The OSD is a small overlay;
    // shared-memory buffers cost nothing here. Respect an explicit
    // GDK_DISABLE from the user (they may be working around something else,
    // or testing the dmabuf path deliberately).
    if std::env::var_os("GDK_DISABLE").is_none() {
        std::env::set_var("GDK_DISABLE", "dmabuf");
    }

    // GDK_DISABLE=dmabuf does not stop GDK binding zwp_linux_dmabuf_v1 and
    // handling its feedback, which is where unfixed GTK releases munmap the
    // wrong pointer on output hotplug (gtk#8366; #580, #656). Only
    // GDK_WAYLAND_DISABLE keeps the interface unbound. Must run before GDK
    // opens the display.
    let (major, minor, micro) = (
        gtk4::major_version(),
        gtk4::minor_version(),
        gtk4::micro_version(),
    );
    let skip_dmabuf = gtk_env::gtk_lacks_dmabuf_feedback_fix(major, minor, micro);
    if skip_dmabuf {
        let existing = std::env::var("GDK_WAYLAND_DISABLE").ok();
        std::env::set_var(
            "GDK_WAYLAND_DISABLE",
            gtk_env::wayland_disable_with(existing.as_deref(), gtk_env::LINUX_DMABUF_INTERFACE),
        );
    }

    tracing_subscriber::fmt()
        .with_env_filter(voxtype::logging::env_filter("info"))
        .init();

    if skip_dmabuf {
        tracing::info!(
            "GTK {major}.{minor}.{micro} predates the gtk#8366 fix; not binding {}",
            gtk_env::LINUX_DMABUF_INTERFACE
        );
    }

    let args = Args::parse();
    let socket_path = resolve_socket_path(args.socket.clone());

    // Layer config: defaults < config file [osd] < CLI/env overrides.
    let mut osd_cfg = load_osd_config_from_file(args.config.as_deref());
    if let Some(w) = args.width_px {
        osd_cfg.width_px = w;
    }
    if let Some(h) = args.height_px {
        osd_cfg.height_px = h;
    }
    if let Some(m) = args.margin_px {
        osd_cfg.margin_px = m;
    }
    if let Some(g) = args.waveform_gain {
        osd_cfg.waveform_gain = g;
    }
    // Only an explicit flag overrides the config file; it used to carry a
    // clap default, which silently replaced the configured value.
    if let Some(d) = args.peak_decay_db_per_sec {
        osd_cfg.peak_decay_db_per_sec = d;
    }

    tracing::info!(
        "voxtype-osd-gtk4 starting; socket={:?} size={}x{} margin={} pos={:?}",
        socket_path,
        osd_cfg.width_px,
        osd_cfg.height_px,
        osd_cfg.margin_px,
        osd_cfg.position,
    );

    let theme = ThemeWatcher::new();
    let palette = theme.palette();

    let state = Arc::new(SharedState::new(
        osd_cfg.peak_decay_db_per_sec,
        osd_cfg.waveform_window_secs,
    ));

    // Spawn the tokio IPC worker on a side thread.
    spawn_ipc_worker(
        state.clone(),
        socket_path,
        args.reconnect_secs,
        args.log_every,
    );

    // GTK application owns the main thread.
    let app = Application::builder().application_id(APP_ID).build();
    let surface_lost = Arc::new(AtomicBool::new(false));

    let cfg = osd_cfg.clone();
    let state_for_activate = state.clone();
    let lost_for_activate = surface_lost.clone();
    app.connect_activate(move |app| {
        build_window(
            app,
            &cfg,
            palette,
            state_for_activate.clone(),
            lost_for_activate.clone(),
        );
    });

    // GTK's run() consumes argv; we've already parsed via clap, so feed
    // it an empty vector to keep it from re-parsing.
    let exit = app.run_with_args::<&str>(&[]);
    if surface_lost.load(Ordering::Acquire) {
        anyhow::bail!("Wayland layer surface lost; exiting for respawn");
    }
    let code: u8 = exit.into();
    if code != 0 {
        anyhow::bail!("GTK application exited with status {}", code);
    }
    Ok(())
}

/// Spawn the tokio runtime + IPC loop on a dedicated thread.
fn spawn_ipc_worker(
    state: Arc<SharedState>,
    socket_path: PathBuf,
    reconnect_secs: f32,
    log_every: u32,
) {
    std::thread::Builder::new()
        .name("voxtype-osd-ipc".into())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    tracing::error!("Failed to build tokio runtime: {e}");
                    return;
                }
            };

            let mut total: u64 = 0;
            let mut last_log = Instant::now();

            let on_frame = move |frame: AudioFrame| {
                if let Ok(mut r) = state.ring.lock() {
                    r.push(frame);
                }
                // Deliveries only feed the meter; the draw step advances it
                // at the display's frame rate.
                if let Ok(mut m) = state.meter.lock() {
                    m.0.push(frame.peak_dbfs);
                }
                if let Ok(mut s) = state.last_seq.lock() {
                    *s = s.wrapping_add(1);
                }
                if let Ok(mut t) = state.last_frame_at.lock() {
                    *t = Instant::now();
                }
                // The visibility timer stops while the surface is hidden: the
                // first frame of a recording starts it again on the main loop.
                if !state.polling.swap(true, Ordering::AcqRel) {
                    let state = state.clone();
                    glib::MainContext::default().invoke(move || resume_visibility_timer(&state));
                }

                total += 1;
                if log_every > 0 && total.is_multiple_of(u64::from(log_every)) {
                    let elapsed = last_log.elapsed().as_secs_f32();
                    let rate = if elapsed > 0.0 {
                        log_every as f32 / elapsed
                    } else {
                        0.0
                    };
                    tracing::debug!(
                        target: "osd::frames",
                        frontend = "gtk4",
                        seq = frame.seq,
                        peak_dbfs = frame.peak_dbfs,
                        min = frame.min,
                        max = frame.max,
                        rate_hz = rate,
                        "frame batch"
                    );
                    last_log = Instant::now();
                }
            };

            rt.block_on(run_ipc_loop(socket_path, reconnect_secs, on_frame));
        })
        .expect("spawn ipc worker thread");
}

/// Build the GTK window, attach layer-shell config, mount the DrawingArea,
/// and start the redraw tick.
fn build_window(
    app: &Application,
    cfg: &OsdConfig,
    palette: Palette,
    state: Arc<SharedState>,
    surface_lost: Arc<AtomicBool>,
) {
    let window = ApplicationWindow::builder()
        .application(app)
        .default_width(cfg.width_px as i32)
        .default_height(cfg.height_px as i32)
        // Resizable, so GTK takes the full output height the compositor
        // configures for the top+bottom anchored surface.
        .decorated(false)
        .build();

    // On compositors without wlr-layer-shell (such as GNOME Shell), GTK4
    // falls back to an ordinary toplevel window that steals keyboard focus
    // and swallows the first typed characters of fast dictations (#1240).
    // Refuse to map a normal window when layer-shell is unavailable.
    if !gtk4_layer_shell::is_supported() {
        tracing::warn!(
            "OSD disabled: compositor does not support wlr-layer-shell (e.g. GNOME/Mutter); \
             refusing to map an ordinary window that would steal keyboard focus (#1240). \
             Set [osd] enabled = false to silence this."
        );
        return;
    }

    // Layer-shell setup: top layer, no keyboard, anchored per config.
    window.init_layer_shell();
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_namespace(Some("voxtype-osd"));

    // The surface spans the full height of whichever output the compositor
    // puts it on (no monitor is set, so Hyprland and Sway choose the
    // focused output when the surface maps). The
    // card is then placed inside it from that height, so placement only
    // ever uses the geometry of the output the OSD is on, in its logical
    // pixels. Horizontal placement stays with the layer-shell anchors.
    let (anchor_left, anchor_right) = match cfg.position {
        OsdPosition::BottomLeft | OsdPosition::TopLeft => (true, false),
        OsdPosition::BottomRight | OsdPosition::TopRight => (false, true),
        OsdPosition::BottomCenter | OsdPosition::TopCenter => (false, false),
    };
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Left, anchor_left);
    window.set_anchor(Edge::Right, anchor_right);
    let m = cfg.margin_px as i32;
    window.set_margin(Edge::Left, if anchor_left { m } else { 0 });
    window.set_margin(Edge::Right, if anchor_right { m } else { 0 });
    install_transparent_background(&window);

    // Don't reserve space on the output: the OSD floats over windows.
    window.set_exclusive_zone(0);

    // An empty, card-sized base keeps the surface's requested width at
    // `width_px`; the drawing area floats over it at the computed offset.
    let base = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    base.set_size_request(cfg.width_px as i32, cfg.height_px as i32);
    let overlay = Overlay::new();
    overlay.set_child(Some(&base));

    let drawing_area = DrawingArea::new();
    drawing_area.set_content_width(cfg.width_px as i32);
    drawing_area.set_content_height(cfg.height_px as i32);
    // `[osd] opacity`, fixed for as long as the card is shown.
    drawing_area.set_opacity(cfg.opacity.clamp(0.0, 1.0) as f64);
    let state_for_draw = state.clone();
    let gain_db = waveform_gain_db(cfg.waveform_gain) as f64;
    drawing_area.set_draw_func(move |_area, cr, w, h| {
        draw(cr, w, h, &palette, &state_for_draw, gain_db);
    });
    overlay.add_overlay(&drawing_area);

    let (position, card_w, card_h) = (cfg.position, cfg.width_px as i32, cfg.height_px as i32);
    let (margin, top_margin) = (cfg.margin_px as f32, cfg.top_margin);
    overlay.connect_get_child_position(move |overlay, _child| {
        let area_height = overlay.height();
        let y = card_top(
            position,
            area_height as f32,
            card_h as f32,
            margin,
            top_margin,
        );
        let x = ((overlay.width() - card_w) / 2).max(0);
        Some(gtk4::gdk::Rectangle::new(
            x,
            y.round() as i32,
            card_w,
            card_h,
        ))
    });
    window.set_child(Some(&overlay));

    // Click-through: install an empty input region on the window's surface
    // on realize and map so re-mapped surfaces never intercept clicks.
    {
        let window_ref = window.clone();
        window.connect_realize(move |_| {
            apply_click_through(&window_ref);
        });
    }
    {
        let window_ref = window.clone();
        window.connect_map(move |_| {
            apply_click_through(&window_ref);
        });
    }

    // Exit when the compositor disconnects or closes the layer surface
    // (compositor restart, display reconfiguration, output removal) so the
    // daemon's OSD supervisor or systemd can respawn us with a fresh surface
    // instead of silently logging show/hide on a dead connection (#745).
    {
        let app_ref = app.clone();
        let lost_ref = surface_lost.clone();
        WidgetExt::display(&window).connect_closed(move |_display, is_error| {
            let reason = if is_error {
                "Wayland display connection lost (compositor restarted?)"
            } else {
                "Wayland display closed"
            };
            exit_on_surface_loss(&app_ref, &lost_ref, reason);
        });
    }
    {
        let app_ref = app.clone();
        let lost_ref = surface_lost.clone();
        window.connect_destroy(move |_| {
            exit_on_surface_loss(
                &app_ref,
                &lost_ref,
                "OSD layer surface closed by compositor",
            );
        });
    }

    // Visibility is polled separately, and only while frames arrive: a hidden
    // widget has no frame clock ticks with which to notice the next
    // recording, so the IPC worker restarts this timer when one begins.
    // Starts visible because `window.present()` below maps the surface; the
    // first tick's idle check then hides it.
    let surface = Rc::new(Surface {
        app: app.clone(),
        window: window.clone(),
        drawing_area: drawing_area.clone(),
        state: state.clone(),
        surface_lost,
        visible: Cell::new(true),
        redraw: RefCell::new(None),
    });
    surface.start_redraw();
    SURFACE.with(|s| *s.borrow_mut() = Some(surface.clone()));
    start_visibility_timer(surface);

    // Map the layer-shell surface once. The redraw timer will hide it
    // immediately on its first tick (no frames yet → idle), and toggle
    // visibility from there. Mapping once at startup keeps Hyprland's
    // layer-shell state machine happy across hide/show cycles.
    window.present();
}

/// What a tick of the visibility timer does next.
#[derive(Debug, PartialEq, Eq)]
enum Tick {
    /// Frames are arriving and the OSD may show: keep the surface visible.
    Show,
    /// Frames are arriving but the recording is OSD-suppressed: hide, and
    /// keep watching until the frames stop or the suppression ends.
    HideAndWatch,
    /// No frames: hide and stop polling until the IPC worker sees one.
    HideAndStop,
}

fn tick_decision(since_last_frame_secs: f32, suppressed: bool) -> Tick {
    if since_last_frame_secs > IDLE_TIMEOUT_SECS {
        Tick::HideAndStop
    } else if suppressed {
        Tick::HideAndWatch
    } else {
        Tick::Show
    }
}

/// Run the visibility timer until the surface goes idle.
///
/// It used to run for the life of the process: 62 wake-ups a second, each
/// with a `stat` of the suppression marker, whether or not anything was
/// being recorded. Now it stops with the last frame, takes the frame-clock
/// redraw with it, and the hidden OSD sleeps in the main loop.
fn start_visibility_timer(surface: Rc<Surface>) {
    glib::timeout_add_local(Duration::from_millis(RENDER_TICK_MS as u64), move || {
        let state = &surface.state;
        let since = state.since_last_frame();
        let decision = tick_decision(since, osd_suppressed());

        if decision != Tick::Show {
            if surface.visible.get() {
                tracing::info!("hiding (idle for {:.2}s)", since);
                surface.stop_redraw();
                surface.window.set_visible(false);
                surface.visible.set(false);
            }
            if decision == Tick::HideAndWatch {
                return glib::ControlFlow::Continue;
            }
            state.polling.store(false, Ordering::Release);
            // A frame that landed between the check above and the store
            // found the timer still marked as running and woke nothing:
            // keep going for it, unless its own wake-up got there first.
            if state.since_last_frame() <= IDLE_TIMEOUT_SECS
                && !state.polling.swap(true, Ordering::AcqRel)
            {
                return glib::ControlFlow::Continue;
            }
            return glib::ControlFlow::Break;
        }

        if !surface.visible.get() {
            if WidgetExt::display(&surface.window).is_closed() {
                exit_on_surface_loss(
                    &surface.app,
                    &surface.surface_lost,
                    "Wayland display is closed",
                );
                return glib::ControlFlow::Break;
            }
            let cur_seq = state.last_seq.lock().map(|s| *s).unwrap_or(0);
            tracing::info!("showing (frame seq={}, last_at={:.3}s ago)", cur_seq, since);
            surface.window.set_visible(true);
            if surface.window.surface().is_none() {
                exit_on_surface_loss(
                    &surface.app,
                    &surface.surface_lost,
                    "OSD window has no Wayland surface after show",
                );
                return glib::ControlFlow::Break;
            }
            surface.visible.set(true);
            surface.start_redraw();
        }

        glib::ControlFlow::Continue
    });
}

/// Tear down the local surface handle and quit the GTK main loop with
/// `surface_lost` set so `main()` exits non-zero and the supervisor (or
/// systemd) respawns a fresh OSD process.
fn exit_on_surface_loss(app: &Application, surface_lost: &AtomicBool, reason: &str) {
    if !surface_lost.swap(true, Ordering::AcqRel) {
        tracing::warn!("{reason}; exiting so supervisor can respawn");
    }
    SURFACE.with(|s| {
        if let Some(surface) = s.borrow_mut().take() {
            surface.stop_redraw();
        }
    });
    app.quit();
}

/// On the main loop, from the IPC worker: a frame arrived while the
/// visibility timer was stopped.
fn resume_visibility_timer(state: &SharedState) {
    match SURFACE.with(|s| s.borrow().clone()) {
        Some(surface) => start_visibility_timer(surface),
        // No window (it never got built): let the next frame ask again.
        None => state.polling.store(false, Ordering::Release),
    }
}

/// Make everything outside the card transparent: the window spans the full
/// height of its output, and only the drawing area paints anything.
///
/// A user's `~/.config/gtk-4.0/gtk.css` must not be able to undo this, or a
/// full theme installed there paints an opaque column down the screen. Two
/// things keep it out. GTK gives every window the `background` style class,
/// which is what themes hang the window color on, so that class is removed
/// (GTK adds it once, when the window is created). And the rule below is
/// registered above the user priority, since GTK's cascade puts provider
/// priority before selector specificity and a user rule on the bare `window`
/// node would otherwise still win. The rule only matches this window.
fn transparent_window_css(gtk_major: u32, gtk_minor: u32) -> &'static str {
    // GTK 4.22 added `backdrop-filter` (used by global glass/blur themes like
    // Omarchy's `window { backdrop-filter: blur(20px); }`). Gate it on 4.22+
    // so older GTK4 releases do not emit a CSS parser warning.
    if (gtk_major, gtk_minor) >= (4, 22) {
        "window.voxtype-osd { background: none; box-shadow: none; backdrop-filter: none; }"
    } else {
        "window.voxtype-osd { background: none; box-shadow: none; }"
    }
}

fn install_transparent_background(window: &ApplicationWindow) {
    window.remove_css_class("background");
    window.add_css_class("voxtype-osd");
    let provider = gtk4::CssProvider::new();
    provider.load_from_data(transparent_window_css(
        gtk4::major_version(),
        gtk4::minor_version(),
    ));
    gtk4::style_context_add_provider_for_display(
        &WidgetExt::display(window),
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_USER + 1,
    );
}

/// Set an empty input region on the GdkSurface so clicks pass through.
fn apply_click_through(window: &ApplicationWindow) {
    let Some(surface) = window.surface() else {
        tracing::warn!("Window has no surface yet; click-through not applied");
        return;
    };
    let empty = Region::create_rectangle(&RectangleInt::new(0, 0, 0, 0));
    surface.set_input_region(Some(&empty));
}

/// Render the waveform + peak meter into the given Cairo context.
fn draw(
    cr: &Context,
    width: i32,
    height: i32,
    palette: &Palette,
    state: &Arc<SharedState>,
    gain_db: f64,
) {
    let w = width as f64;
    let h = height as f64;
    if w <= 0.0 || h <= 0.0 {
        return;
    }

    // Clear background.
    cr.set_source_rgba(
        palette.background.r as f64,
        palette.background.g as f64,
        palette.background.b as f64,
        palette.background.a as f64,
    );
    cr.set_operator(cairo::Operator::Source);
    cr.paint().ok();
    cr.set_operator(cairo::Operator::Over);

    // Layout: waveform area on the left (~92% width), gap (1%), then peak
    // meter on the right (~7% width).
    let meter_width = (w * 0.07).max(8.0);
    let gap = (w * 0.01).max(2.0);
    let wave_width = (w - meter_width - gap).max(0.0);

    draw_waveform(
        cr,
        &Rect {
            x: 0.0,
            y: 0.0,
            w: wave_width,
            h,
        },
        palette,
        state,
        gain_db,
    );
    draw_peak_meter(
        cr,
        &Rect {
            x: wave_width + gap,
            y: 0.0,
            w: meter_width,
            h,
        },
        palette,
        state,
        gain_db as f32,
    );
}

/// Pixel-space rectangle for the draw helpers, so geometry travels as one
/// argument instead of four loose floats.
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn draw_waveform(
    cr: &Context,
    r: &Rect,
    palette: &Palette,
    state: &Arc<SharedState>,
    gain_db: f64,
) {
    let Rect { x, y, w, h } = *r;
    if w < 1.0 {
        return;
    }
    let n_columns = w.floor() as usize;
    if n_columns == 0 {
        return;
    }

    let cols = match state.ring.lock() {
        Ok(r) => {
            let frames: Vec<AudioFrame> = r.iter().collect();
            project_envelope(
                &frames,
                n_columns,
                state.window_frames,
                r.scroll_offset(Instant::now()),
            )
        }
        Err(_) => return,
    };

    let mid = y + h * 0.5;
    let half = h * 0.5;

    // Mirrored envelope filled polygon. We trace the top edge left-to-right
    // following `max`, then the bottom edge right-to-left following `min`.
    cr.set_source_rgba(
        palette.accent.r as f64,
        palette.accent.g as f64,
        palette.accent.b as f64,
        palette.accent.a as f64,
    );

    cr.new_path();
    // Top edge.
    for (i, col) in cols.iter().enumerate() {
        let px = x + i as f64 + 0.5;
        let py = mid - sample_to_pixels(col.max, half, gain_db);
        if i == 0 {
            cr.move_to(px, py);
        } else {
            cr.line_to(px, py);
        }
    }
    // Bottom edge, right-to-left.
    for (i, col) in cols.iter().enumerate().rev() {
        let px = x + i as f64 + 0.5;
        let py = mid - sample_to_pixels(col.min, half, gain_db);
        cr.line_to(px, py);
    }
    cr.close_path();
    cr.fill().ok();

    // Subtle centerline.
    cr.set_source_rgba(
        palette.foreground.r as f64,
        palette.foreground.g as f64,
        palette.foreground.b as f64,
        0.15,
    );
    cr.set_line_width(1.0);
    cr.move_to(x, mid);
    cr.line_to(x + w, mid);
    cr.stroke().ok();
}

fn sample_to_pixels(sample: f32, half_height: f64, gain_db: f64) -> f64 {
    waveform_level(sample, gain_db as f32) as f64 * half_height
}

fn draw_peak_meter(
    cr: &Context,
    r: &Rect,
    palette: &Palette,
    state: &Arc<SharedState>,
    gain_db: f32,
) {
    let Rect { x, y, w, h } = *r;
    if w < 1.0 || h < 1.0 {
        return;
    }

    // Advance the meter by the time since the previous drawn frame. A
    // long gap (the window was hidden) restarts it from the floor.
    let (fill_frac, held_frac) = match state.meter.lock() {
        Ok(mut m) => {
            let now = Instant::now();
            let dt = m.1.map_or(0.0, |t| now.duration_since(t).as_secs_f32());
            if dt > 0.5 {
                m.0.reset();
            }
            m.1 = Some(now);
            let (level, held) = m.0.advance(dt, gain_db);
            (level as f64, held as f64)
        }
        Err(_) => return,
    };

    let segments = METER_SEGMENTS;
    let gap = 1.5_f64;
    let total_gap = gap * (segments as f64 - 1.0);
    let seg_h = ((h - total_gap) / segments as f64).max(1.0);

    for i in 0..segments {
        // Segment 0 is the bottom of the bar.
        let frac_bottom = i as f64 / segments as f64;
        let frac_top = (i as f64 + 1.0) / segments as f64;
        // dBFS at the *top* of this segment for color zone classification.
        let seg_top_db = level_dbfs(frac_top as f32, gain_db);
        let zone = MeterZone::from_dbfs(seg_top_db);
        let zone_color = zone.color(palette);

        let py = y + h - (i as f64 + 1.0) * seg_h - i as f64 * gap;

        cr.set_source_rgba(
            zone_color.r as f64,
            zone_color.g as f64,
            zone_color.b as f64,
            0.18,
        );
        cr.rectangle(x, py, w, seg_h);
        cr.fill().ok();

        // Light the segment as far as the level reaches into it, so the
        // meter moves smoothly instead of in tenths.
        let lit = ((fill_frac - frac_bottom) / (frac_top - frac_bottom)).clamp(0.0, 1.0);
        if lit > 0.0 {
            cr.set_source_rgba(
                zone_color.r as f64,
                zone_color.g as f64,
                zone_color.b as f64,
                zone_color.a as f64,
            );
            cr.rectangle(x, py + seg_h * (1.0 - lit), w, seg_h * lit);
            cr.fill().ok();
        }
    }

    // Held-peak tick (1.5 px line at the held position).
    if held_frac > 0.0 {
        let py = y + h - held_frac * h;
        cr.set_source_rgba(
            palette.foreground.r as f64,
            palette.foreground.g as f64,
            palette.foreground.b as f64,
            0.95,
        );
        cr.set_line_width(1.5);
        cr.move_to(x, py);
        cr.line_to(x + w, py);
        cr.stroke().ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_arriving_show_the_osd() {
        assert_eq!(tick_decision(0.0, false), Tick::Show);
        assert_eq!(tick_decision(IDLE_TIMEOUT_SECS, false), Tick::Show);
    }

    #[test]
    fn a_suppressed_recording_hides_but_keeps_watching() {
        assert_eq!(tick_decision(0.01, true), Tick::HideAndWatch);
    }

    #[test]
    fn no_frames_stops_the_timer_suppressed_or_not() {
        assert_eq!(
            tick_decision(IDLE_TIMEOUT_SECS + 0.01, false),
            Tick::HideAndStop
        );
        assert_eq!(tick_decision(3600.0, true), Tick::HideAndStop);
    }

    #[test]
    fn a_new_state_reports_no_recent_frame_and_a_scheduled_timer() {
        let state = SharedState::new(20.0, 1.0);
        assert!(state.since_last_frame() > IDLE_TIMEOUT_SECS);
        assert!(state.polling.load(Ordering::Acquire));
    }

    #[test]
    fn transparent_window_css_clears_backdrop_filter_on_gtk_4_22_plus() {
        assert!(transparent_window_css(4, 22).contains("backdrop-filter: none"));
        assert!(transparent_window_css(4, 24).contains("backdrop-filter: none"));
        assert!(!transparent_window_css(4, 20).contains("backdrop-filter"));
        assert!(!transparent_window_css(4, 14).contains("backdrop-filter"));
    }
}
