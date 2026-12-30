//! Wayland side of `voxtype-osd-native`: surfaces, frame pacing and the
//! event loop.
//!
//! While the OSD is on screen it is one transparent layer surface spanning
//! the focused output (so the card can be placed with `osd::placement`,
//! like every frontend) carrying three subsurfaces: the glow, the card and
//! the model chip. Only the card's pixels change from frame to frame. The
//! fades, the voice-driven glow and the enter/exit zoom are left to the
//! compositor through `wp_alpha_modifier_v1` and `wp_viewporter`, so they
//! cost no drawing. Without those protocols the OSD still works: faded
//! pixels are drawn instead, and the zoom is skipped.
//!
//! While hidden there is no surface, no timer and no audio connection: the
//! process sleeps in poll() until the daemon's runtime files change.

use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context as _};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_registry, delegate_shm,
    delegate_subcompositor,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{
        slot::{Buffer, SlotPool},
        Shm, ShmHandler,
    },
    subcompositor::SubcompositorState,
};
use voxtype::osd::config::OsdPosition;
use voxtype::osd::placement;
use voxtype::osd::session::now_unix_ms;
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_shm, wl_subsurface::WlSubsurface, wl_surface::WlSurface},
    Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols::wp::{
    alpha_modifier::v1::client::{
        wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1,
        wp_alpha_modifier_v1::WpAlphaModifierV1,
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};

use crate::card::{
    build_chip, build_glow, icon_color, render, Bitmap, Halo, Statics, View, CARD_H, CARD_SURFACE,
    CARD_W, GLOW_SCALE,
};
use crate::daemon::{Daemon, Session, Snapshot, Ui};
use crate::levels::Levels;
use crate::look::{Border, Look, Rgba};
use crate::paint::{cov256, fade, Icon};

/// How the event loop is driven.
pub struct Options {
    /// Frames per second while animating; 0 draws on every frame callback.
    pub fps: f32,
    /// Play a scripted session of this many seconds instead of following
    /// the daemon, then exit.
    pub demo: Option<f32>,
}

/// Everything the loop needs from main.
pub struct Inputs {
    pub look: Look,
    pub fonts: Option<(fontdue::Font, fontdue::Font)>,
    pub peak_decay_db_per_sec: f32,
    pub daemon: Option<Daemon>,
    /// Readable when the theme changed; carries no data.
    pub theme_changed: Option<UnixStream>,
    /// Re-resolves the style after a theme change.
    pub reload_look: Box<dyn FnMut() -> Option<Look>>,
}

// ----- animation -----

#[derive(Clone, Copy)]
enum Ease {
    OutCubic,
    InCubic,
}

/// A value animated toward a target over a fixed time.
struct Tween {
    value: f32,
    from: f32,
    to: f32,
    start: Instant,
    secs: f32,
    ease: Ease,
    running: bool,
}

impl Tween {
    fn new(value: f32) -> Tween {
        Tween {
            value,
            from: value,
            to: value,
            start: Instant::now(),
            secs: 0.0,
            ease: Ease::OutCubic,
            running: false,
        }
    }

    fn target(&self) -> f32 {
        if self.running {
            self.to
        } else {
            self.value
        }
    }

    fn set(&mut self, to: f32, secs: f32, ease: Ease, now: Instant) {
        if self.target() == to {
            return;
        }
        *self = Tween {
            value: self.value,
            from: self.value,
            to,
            start: now,
            secs,
            ease,
            running: true,
        };
    }

    fn step(&mut self, now: Instant) {
        if !self.running {
            return;
        }
        let u = (now.duration_since(self.start).as_secs_f32() / self.secs.max(1e-3)).min(1.0);
        let e = match self.ease {
            Ease::OutCubic => 1.0 - (1.0 - u).powi(3),
            Ease::InCubic => u * u * u,
        };
        self.value = self.from + (self.to - self.from) * e;
        if u >= 1.0 {
            self.value = self.to;
            self.running = false;
        }
    }
}

// ----- surfaces -----

/// One subsurface of the overlay.
struct Part {
    surface: WlSurface,
    sub: WlSubsurface,
    viewport: Option<WpViewport>,
    alpha: Option<WpAlphaModifierSurfaceV1>,
    buffers: Vec<Buffer>,
    /// Fixed content (glow, chip); `None` for the card.
    bitmap: Option<Bitmap>,
    /// What this part shows; the chip's text.
    key: String,
    /// Alpha baked into the attached pixels when there is no alpha modifier.
    baked: Option<u32>,
    sent_alpha: Option<u32>,
    sent_dest: Option<(i32, i32)>,
    pos: Option<(i32, i32)>,
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Some(v) = self.viewport.take() {
            v.destroy();
        }
        if let Some(a) = self.alpha.take() {
            a.destroy();
        }
        self.sub.destroy();
        self.surface.destroy();
    }
}

impl Part {
    /// Logical size at rest.
    fn logical(&self) -> (i32, i32) {
        match &self.bitmap {
            Some(b) => b.logical,
            None => CARD_SURFACE,
        }
    }

    /// Set this part's opacity and its size on screen (logical), as part
    /// of its next commit.
    fn set_alpha_and_size(&mut self, alpha: f32, dest: (i32, i32)) {
        if let Some(modifier) = &self.alpha {
            let mult = (alpha.clamp(0.0, 1.0) as f64 * u32::MAX as f64) as u32;
            if self.sent_alpha != Some(mult) {
                modifier.set_multiplier(mult);
                self.sent_alpha = Some(mult);
            }
        }
        if let Some(viewport) = &self.viewport {
            if self.sent_dest != Some(dest) {
                viewport.set_destination(dest.0.max(1), dest.1.max(1));
                self.sent_dest = Some(dest);
            }
        }
    }

    /// Show the fixed bitmap at `alpha`: attach it once, or re-attach a
    /// faded copy when the compositor can't fade it.
    fn show_bitmap(&mut self, pool: &mut SlotPool, alpha: f32, dest: (i32, i32)) {
        let Some(bitmap) = &self.bitmap else {
            return;
        };
        let want = if self.alpha.is_some() {
            256
        } else {
            // 64 steps are smooth enough and spare most redraws.
            (cov256(alpha) + 2) / 4 * 4
        };
        let attach = self.baked != Some(want);
        if attach {
            let free = self.buffers.iter().position(|b| b.canvas(pool).is_some());
            let index = match free {
                Some(i) => i,
                None => match pool.create_buffer(
                    bitmap.w,
                    bitmap.h,
                    bitmap.w * 4,
                    wl_shm::Format::Argb8888,
                ) {
                    Ok((b, _)) => {
                        self.buffers.push(b);
                        self.buffers.len() - 1
                    }
                    Err(e) => {
                        tracing::warn!("OSD buffer: {e}");
                        return;
                    }
                },
            };
            let Some(bytes) = self.buffers[index].canvas(pool) else {
                return;
            };
            let out = as_pixels(bytes);
            if want >= 256 {
                out.copy_from_slice(&bitmap.px);
            } else {
                for (o, &p) in out.iter_mut().zip(&bitmap.px) {
                    *o = fade(p, want);
                }
            }
            self.surface.damage_buffer(0, 0, bitmap.w, bitmap.h);
            if self.buffers[index].attach_to(&self.surface).is_err() {
                return;
            }
            self.baked = Some(want);
        }
        self.set_alpha_and_size(alpha, dest);
        self.surface.commit();
    }
}

/// The overlay while it is on screen.
struct Overlay {
    // Declared before `layer` so the subsurfaces go first.
    glow: Option<Part>,
    card: Option<Part>,
    chip: Option<Part>,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    base: Option<Buffer>,
    layer: LayerSurface,
    /// Logical size of the output area, from the configure.
    size: Option<(u32, u32)>,
    frame_ready: bool,
    parent_dirty: bool,
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.glow = None;
        self.card = None;
        self.chip = None;
        if let Some(v) = self.viewport.take() {
            v.destroy();
        }
        if let Some(f) = self.fractional.take() {
            f.destroy();
        }
    }
}

/// The scripted session of `--demo`.
struct Demo {
    start: Instant,
    record_secs: f32,
    next_seq: u64,
    stage: u8,
}

pub struct App {
    registry: RegistryState,
    outputs: OutputState,
    shm: Shm,
    pool: SlotPool,
    compositor: CompositorState,
    subcompositor: SubcompositorState,
    layer_shell: LayerShell,
    viewporter: Option<WpViewporter>,
    fractional_mgr: Option<WpFractionalScaleManagerV1>,
    alpha_mgr: Option<WpAlphaModifierV1>,
    overlay: Option<Overlay>,
    scale: f32,
    look: Look,
    fonts: Option<(fontdue::Font, fontdue::Font)>,
    statics: Option<Statics>,
    halo: Option<Halo>,
    levels: Levels,
    ui: Ui,
    daemon: Option<Daemon>,
    demo: Option<Demo>,
    presence: Tween,
    rec: Tween,
    chip: Tween,
    /// Something changed that the next frame must show.
    dirty: bool,
    last_draw: Instant,
}

/// Run the OSD until the connection drops (or a demo ends).
pub fn run(inputs: Inputs, opts: Options) -> anyhow::Result<()> {
    let conn = Connection::connect_to_env().context("connect to the Wayland display")?;
    let (globals, mut queue) = registry_queue_init(&conn).context("read Wayland globals")?;
    let qh = queue.handle();
    let shm = Shm::bind(&globals, &qh).context("wl_shm")?;
    let compositor = CompositorState::bind(&globals, &qh).context("wl_compositor")?;
    let subcompositor = SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &qh)
        .context("wl_subcompositor")?;
    let layer_shell = LayerShell::bind(&globals, &qh).context(
        "OSD disabled: compositor does not support wlr-layer-shell (e.g. GNOME/Mutter). \
         Set [osd] enabled = false to silence this.",
    )?;
    let Inputs {
        look,
        fonts,
        peak_decay_db_per_sec,
        daemon,
        theme_changed,
        mut reload_look,
    } = inputs;
    let mut app = App {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        pool: SlotPool::new(1 << 20, &shm).context("shared memory pool")?,
        shm,
        compositor,
        subcompositor,
        layer_shell,
        viewporter: globals.bind::<WpViewporter, _, _>(&qh, 1..=1, ()).ok(),
        fractional_mgr: globals
            .bind::<WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ())
            .ok(),
        alpha_mgr: globals.bind::<WpAlphaModifierV1, _, _>(&qh, 1..=1, ()).ok(),
        overlay: None,
        scale: 1.0,
        look,
        fonts,
        statics: None,
        halo: None,
        levels: Levels::new(peak_decay_db_per_sec),
        ui: Ui::new(),
        daemon,
        demo: None,
        presence: Tween::new(0.0),
        rec: Tween::new(0.0),
        chip: Tween::new(0.0),
        dirty: true,
        last_draw: Instant::now(),
    };
    if app.viewporter.is_none() {
        tracing::info!("no wp_viewporter: integer scaling, no zoom animation");
    }
    if app.alpha_mgr.is_none() {
        tracing::info!("no wp_alpha_modifier_v1: fades are drawn in software");
    }
    queue.roundtrip(&mut app).context("Wayland roundtrip")?;

    match opts.demo {
        Some(secs) => {
            app.demo = Some(Demo {
                start: Instant::now(),
                record_secs: secs.max(1.0),
                next_seq: 0,
                stage: 0,
            });
            let session = Session {
                started_at_ms: now_unix_ms(),
                max_secs: 0,
                engine: "whisper".into(),
                model: "base.en".into(),
            };
            app.apply(Snapshot {
                state: "recording".into(),
                suppressed: false,
                session: Some(session),
                outcome: None,
            });
        }
        None => {
            if let Some(d) = &app.daemon {
                // Results that ended before this process started are old news.
                app.ui.skip_outcome(d.latest_outcome().as_ref());
                let snap = d.snapshot();
                app.apply(snap);
            }
        }
    }

    let slot = if opts.fps > 0.0 {
        Duration::from_secs_f32(1.0 / opts.fps)
    } else {
        Duration::ZERO
    };
    let mut next = Instant::now();
    loop {
        let now = Instant::now();
        if app.step_demo(now) {
            break;
        }
        if app.ui.flash.as_ref().is_some_and(|f| now >= f.until) {
            app.ui.flash = None;
            app.dirty = true;
        }
        app.update_targets(now);
        app.step(now);
        if !app.ui.shown()
            && !app.presence.running
            && app.presence.value == 0.0
            && app.overlay.is_some()
        {
            app.hide();
        }
        if app.ui.shown() && app.overlay.is_none() {
            app.show(&qh);
            next = now;
        }

        let wants = app.animating() || app.dirty;
        let ready = app
            .overlay
            .as_ref()
            .is_some_and(|o| o.size.is_some() && o.frame_ready);
        if ready && wants && now >= next {
            app.draw(&qh);
            app.dirty = false;
            next = if slot.is_zero() {
                now
            } else {
                (next + slot).max(now)
            };
        }
        conn.flush().context("Wayland flush")?;

        // Sleep until the compositor, the daemon or the theme says
        // something, or the next deadline.
        let mut deadline: Option<Instant> = None;
        let mut bump = |t: Instant| deadline = Some(deadline.map_or(t, |d: Instant| d.min(t)));
        if ready && (app.animating() || app.dirty) {
            bump(next);
        }
        if let Some(f) = &app.ui.flash {
            bump(f.until);
        }
        if let Some(t) = app.ui.chip_until.filter(|t| *t > now) {
            bump(t);
        }
        if app.demo.is_some() {
            bump(now + Duration::from_millis(100));
        }
        let timeout = deadline.map_or(-1, |d| {
            d.saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, i32::MAX as u128) as i32
        });

        let Some(guard) = queue.prepare_read() else {
            queue
                .dispatch_pending(&mut app)
                .context("Wayland dispatch")?;
            continue;
        };
        let mut fds = [
            libc::pollfd {
                fd: guard.connection_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: app.daemon.as_ref().map_or(-1, |d| d.fd()),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: theme_changed.as_ref().map_or(-1, |s| s.as_raw_fd()),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: three valid pollfds; poll ignores negative fds.
        let ready_fds = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if ready_fds > 0 && fds[0].revents != 0 {
            if let Err(e) = guard.read() {
                return Err(anyhow!("Wayland connection lost: {e}"));
            }
        } else {
            drop(guard);
        }
        queue
            .dispatch_pending(&mut app)
            .context("Wayland dispatch")?;
        if fds[1].revents != 0 && app.demo.is_none() {
            let changed = app.daemon.as_mut().is_some_and(|d| d.drain());
            if changed {
                if let Some(snap) = app.daemon.as_ref().map(|d| d.snapshot()) {
                    app.apply(snap);
                }
            }
        }
        if fds[2].revents != 0 {
            if let Some(mut s) = theme_changed.as_ref() {
                let mut sink = [0u8; 64];
                while matches!(s.read(&mut sink), Ok(n) if n > 0) {}
            }
            if let Some(look) = reload_look() {
                if look != app.look {
                    tracing::info!("theme changed; reloading OSD colours");
                    app.look = look;
                    app.invalidate();
                }
            }
        }
    }
    Ok(())
}

/// A writer that wakes the loop's theme pipe; used by main.
pub fn notify(stream: &UnixStream) {
    let mut s = stream;
    let _ = s.write(&[1]);
}

fn as_pixels(bytes: &mut [u8]) -> &mut [u32] {
    let (head, body, _) = unsafe {
        // SAFETY: u32 has no invalid bit patterns; align_to only yields the
        // aligned middle part.
        bytes.align_to_mut::<u32>()
    };
    debug_assert!(head.is_empty(), "shm buffers are page aligned");
    body
}

/// (synthetic min, max) for frame `seq`: the looping sample voice of
/// `voxtype osd preview` (src/osd/preview.rs).
fn synthetic_frame(seq: u64) -> (f32, f32) {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let smoothstep = |e0: f32, e1: f32, x: f32| {
        let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let phase = (seq % 400) as f32 / 400.0;
    let gate = smoothstep(0.02, 0.25, 0.5 - 0.5 * (TAU * phase).cos());
    let syllable = (0.5 + 0.5 * (TAU * 14.0 * phase - FRAC_PI_2).sin()).powf(1.5);
    let phrase = 0.65 + 0.35 * (TAU * 2.0 * phase + 1.0).sin();
    let amplitude = 0.002 + 0.4 * gate * syllable * phrase;
    let min = -amplitude * (0.85 + 0.15 * (TAU * 37.0 * phase).sin());
    let max = amplitude * (0.85 + 0.15 * (TAU * 29.0 * phase).cos());
    (min, max)
}

impl App {
    fn apply(&mut self, snap: Snapshot) {
        if self.ui.apply(snap, Instant::now()) {
            self.levels.reset();
        }
        self.dirty = true;
    }

    /// Advance the demo script; true when it has finished.
    fn step_demo(&mut self, now: Instant) -> bool {
        let Some(demo) = &mut self.demo else {
            return false;
        };
        let t = now.duration_since(demo.start).as_secs_f32();
        let upto = (t.min(demo.record_secs) * 100.0) as u64;
        while demo.next_seq < upto {
            let (min, max) = synthetic_frame(demo.next_seq);
            let peak = min.abs().max(max.abs());
            let dbfs = if peak <= 1e-6 {
                -120.0
            } else {
                (20.0 * peak.log10()).max(-120.0)
            };
            self.levels.push(min, max, dbfs);
            demo.next_seq += 1;
        }
        let (stage, record) = (demo.stage, demo.record_secs);
        if stage == 0 && t >= record {
            demo_stage(self, 1);
            self.apply(Snapshot {
                state: "transcribing".into(),
                suppressed: false,
                session: None,
                outcome: None,
            });
        } else if stage == 1 && t >= record + 1.2 {
            demo_stage(self, 2);
            let outcome = crate::daemon::Outcome {
                kind: "ok".into(),
                at_ms: now_unix_ms(),
                session_started_at_ms: self.ui.chip_session,
                suppressed: Some(false),
                chars: 36,
                limit: false,
            };
            self.apply(Snapshot {
                state: "idle".into(),
                suppressed: false,
                session: None,
                outcome: Some(outcome),
            });
        } else if stage == 2 && !self.ui.shown() && self.overlay.is_none() {
            return true;
        }
        fn demo_stage(app: &mut App, stage: u8) {
            if let Some(d) = &mut app.demo {
                d.stage = stage;
            }
        }
        false
    }

    /// Point the animations at what the UI state asks for.
    fn update_targets(&mut self, now: Instant) {
        if self.ui.shown() {
            if self.presence.value == 0.0 && !self.presence.running {
                // Whatever the levels held is stale (OsdSurface onVisibleChanged).
                self.levels.reset();
            }
            self.presence.set(1.0, 0.22, Ease::OutCubic, now);
        } else {
            self.presence.set(0.0, 0.16, Ease::InCubic, now);
        }
        let recording = if self.ui.shown_state == "recording" {
            1.0
        } else {
            0.0
        };
        self.rec.set(recording, 0.13, Ease::OutCubic, now);
        let chip = if self.ui.chip_on(now) && !self.ui.chip_text().is_empty() {
            1.0
        } else {
            0.0
        };
        self.chip.set(chip, 0.18, Ease::OutCubic, now);
    }

    fn step(&mut self, now: Instant) {
        self.presence.step(now);
        self.rec.step(now);
        self.chip.step(now);
    }

    /// Whether frames should keep coming: the waveform moves while the
    /// daemon is busy; a result card is still unless something animates.
    fn animating(&self) -> bool {
        self.presence.running || self.rec.running || self.chip.running || self.ui.busy()
    }

    fn invalidate(&mut self) {
        self.statics = None;
        if let Some(o) = &mut self.overlay {
            o.glow = None;
            o.chip = None;
            if let Some(card) = &mut o.card {
                card.buffers.clear();
            }
        }
        self.dirty = true;
    }

    fn show(&mut self, qh: &QueueHandle<Self>) {
        let surface = self.compositor.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("voxtype-osd"),
            None,
        );
        // The whole output, under panels too, like the Quickshell OSD; the
        // card is placed inside it.
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        if let Ok(region) = Region::new(&self.compositor) {
            layer
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
        }
        let viewport = self
            .viewporter
            .as_ref()
            .map(|vp| vp.get_viewport(layer.wl_surface(), qh, ()));
        let fractional = match (&self.fractional_mgr, &viewport) {
            (Some(m), Some(_)) => Some(m.get_fractional_scale(layer.wl_surface(), qh, ())),
            _ => None,
        };
        layer.commit();
        self.overlay = Some(Overlay {
            glow: None,
            card: None,
            chip: None,
            viewport,
            fractional,
            base: None,
            layer,
            size: None,
            frame_ready: false,
            parent_dirty: true,
        });
        self.dirty = true;
    }

    fn hide(&mut self) {
        self.overlay = None;
        if let Some(d) = &mut self.daemon {
            // Reconnect on the next show: frames queued while hidden are stale.
            d.close_audio();
        }
    }

    fn new_part(
        &self,
        qh: &QueueHandle<Self>,
        parent: &WlSurface,
        bitmap: Option<Bitmap>,
        key: String,
    ) -> Part {
        let (sub, surface) = self.subcompositor.create_subsurface(parent.clone(), qh);
        sub.set_desync();
        if let Ok(region) = Region::new(&self.compositor) {
            surface.set_input_region(Some(region.wl_region()));
        }
        let viewport = self
            .viewporter
            .as_ref()
            .map(|vp| vp.get_viewport(&surface, qh, ()));
        if viewport.is_none() {
            surface.set_buffer_scale(self.scale.round().max(1.0) as i32);
        }
        let alpha = self
            .alpha_mgr
            .as_ref()
            .map(|m| m.get_surface(&surface, qh, ()));
        Part {
            surface,
            sub,
            viewport,
            alpha,
            buffers: Vec::new(),
            bitmap,
            key,
            baked: None,
            sent_alpha: None,
            sent_dest: None,
            pos: None,
        }
    }

    /// The card border's colour for this frame, `None` for no border.
    fn border(&self) -> Option<Rgba> {
        match self.look.border {
            Border::None => None,
            Border::Fixed(c) => Some(c),
            Border::State => Some(match &self.ui.flash {
                Some(f) => self.flash_color(&f.kind),
                None => self.look.state_color(&self.ui.shown_state),
            }),
        }
    }

    fn flash_color(&self, kind: &str) -> Rgba {
        match kind {
            "ok" => self.look.success,
            "no_speech" | "empty" => self.look.warning,
            k if k.starts_with("copied_") => self.look.warning,
            _ => self.look.error,
        }
    }

    fn view(&self, card_alpha: f32) -> View {
        let look = &self.look;
        let (icon, icon_col) = match &self.ui.flash {
            Some(f) => {
                let icon = match f.kind.as_str() {
                    "ok" => Icon::Done,
                    k if k.starts_with("copied_") => Icon::Done,
                    "no_speech" | "empty" => Icon::NoSpeech,
                    _ => Icon::Error,
                };
                (
                    icon,
                    icon_color(self.flash_color(&f.kind), look.foreground, true),
                )
            }
            None => {
                let icon = match self.ui.shown_state.as_str() {
                    "transcribing" => Icon::Spinner,
                    "streaming" => Icon::Lines,
                    _ => Icon::Mic,
                };
                let state = look.state_color(&self.ui.shown_state);
                (icon, icon_color(state, look.foreground, false))
            }
        };

        let mut clock = None;
        let mut clock_bold = false;
        let mut countdown = None;
        if let (Some(s), true, None) = (&self.ui.session, self.ui.session_live(), &self.ui.flash) {
            let elapsed = now_unix_ms().saturating_sub(s.started_at_ms) as f32 / 1000.0;
            let limit = s.max_secs as f32;
            let remaining = (limit - elapsed).max(0.0);
            let fmt = |secs: f32| {
                let s = secs.max(0.0).floor() as u32;
                format!("{}:{:02}", s / 60, s % 60)
            };
            let window = 15f32.min(limit / 2.0);
            if limit > 0.0 && remaining <= window {
                let col = if remaining <= 5.0 {
                    look.error
                } else {
                    look.warning
                };
                clock = Some((fmt(remaining.ceil()), col));
                clock_bold = true;
                countdown = Some(((remaining / window.max(1.0)).min(1.0), col));
            } else {
                clock = Some((fmt(elapsed), look.muted));
            }
        }

        let halo = (look.halo && self.rec.value > 0.0).then(|| {
            let e = self.levels.voice_energy;
            // The halo sits outside the card and does not dim with it.
            let alpha = (0.12 + 0.28 * e) * self.rec.value / card_alpha.max(0.05);
            (1.0 + 1.4 * e, look.accent.fade(alpha.min(1.0)))
        });

        View {
            icon,
            icon_color: icon_col,
            renderer: self.ui.flash.is_none(),
            clock,
            clock_bold,
            flash: self.ui.flash.as_ref().map(Ui::flash_text),
            text_color: look.foreground,
            countdown,
            halo,
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_draw).as_secs_f32();
        self.last_draw = now;

        let audio = match &mut self.daemon {
            Some(d) if self.demo.is_none() => {
                d.pump(&mut self.levels);
                d.audio_connected()
            }
            _ => true,
        };
        if self.ui.busy() {
            self.levels
                .tick(dt, self.ui.live(), self.ui.state == "transcribing");
        }

        let border = self.border();
        let with_clock = self.ui.session.is_some();
        let s = self.scale;
        let stale = self
            .statics
            .as_ref()
            .is_none_or(|st| st.scale != s || st.border != border || st.with_clock != with_clock);
        if stale {
            tracing::debug!("rebuilding the card template");
            self.statics = Some(Statics::build(
                s,
                &self.look,
                self.fonts.as_ref(),
                border,
                with_clock,
            ));
            if let Some(card) = self.overlay.as_mut().and_then(|o| o.card.as_mut()) {
                card.buffers.clear();
            }
        }

        let Some((area_w, area_h)) = self.overlay.as_ref().and_then(|o| o.size) else {
            return;
        };
        let (area_w, area_h) = (area_w as f32, area_h as f32);
        let look = &self.look;
        let card_x = placement::card_left(look.position, area_w, CARD_W, look.margin_px);
        let card_y = placement::card_top(
            look.position,
            area_h,
            CARD_H,
            look.margin_px,
            look.top_margin,
        );
        let from_top = matches!(
            look.position,
            OsdPosition::TopCenter | OsdPosition::TopLeft | OsdPosition::TopRight
        );
        let p = self.presence.value;
        let zoom = if self.viewporter.is_some() {
            0.94 + 0.06 * p
        } else {
            1.0
        };
        let slide = (1.0 - p) * if from_top { -12.0 } else { 12.0 };
        let (cx, cy) = (card_x + CARD_W / 2.0, card_y + CARD_H / 2.0 + slide);
        // Text outside the card goes below it, unless the card is near the
        // bottom edge; the chip takes the other side.
        let outside_below = card_y + CARD_H + 60.0 < area_h;

        let card_opacity = if self.ui.shown_state == "recording" && audio {
            0.78 + 0.22 * self.levels.voice_activity
        } else {
            1.0
        };
        let view = self.view(card_opacity);
        let glow_alpha = p * self.rec.value * (0.18 + 0.34 * self.levels.voice_energy);
        let glow_zoom = zoom * (1.02 + 0.055 * self.levels.voice_energy) / GLOW_SCALE;
        let chip_text = self.ui.chip_text();

        // Build the parts this frame needs.
        let want_glow = self.look.glow;
        let glow_color = self.look.accent;
        let want_chip = !chip_text.is_empty()
            && self.fonts.is_some()
            && (self.chip.value > 0.0 || self.chip.running);
        let parent = match &self.overlay {
            Some(o) => o.layer.wl_surface().clone(),
            None => return,
        };
        let need_glow = want_glow && self.overlay.as_ref().is_some_and(|o| o.glow.is_none());
        let glow_part = need_glow
            .then(|| self.new_part(qh, &parent, Some(build_glow(s, glow_color)), String::new()));
        let need_card = self.overlay.as_ref().is_some_and(|o| o.card.is_none());
        let card_part = need_card.then(|| self.new_part(qh, &parent, None, String::new()));
        let need_chip = want_chip
            && self
                .overlay
                .as_ref()
                .is_some_and(|o| o.chip.as_ref().is_none_or(|c| c.key != chip_text));
        let chip_part = if need_chip {
            let font = &self.fonts.as_ref().expect("checked above").0;
            Some(self.new_part(
                qh,
                &parent,
                Some(build_chip(s, &self.look, font, &chip_text)),
                chip_text.clone(),
            ))
        } else {
            None
        };

        let Some(overlay) = self.overlay.as_mut() else {
            return;
        };
        let pool = &mut self.pool;
        if glow_part.is_some() {
            overlay.glow = glow_part;
        }
        if !want_glow {
            overlay.glow = None;
        }
        if card_part.is_some() {
            overlay.card = card_part;
            overlay.parent_dirty = true;
        }
        if chip_part.is_some() {
            overlay.chip = chip_part;
            overlay.parent_dirty = true;
        }
        if !want_chip {
            overlay.chip = None;
        }

        let place = |part: &mut Part, center: (f32, f32), z: f32| -> (i32, i32) {
            let (lw, lh) = part.logical();
            let dest = (
                (lw as f32 * z).round() as i32,
                (lh as f32 * z).round() as i32,
            );
            let pos = (
                (center.0 - dest.0 as f32 / 2.0).round() as i32,
                (center.1 - dest.1 as f32 / 2.0).round() as i32,
            );
            if part.pos != Some(pos) {
                part.sub.set_position(pos.0, pos.1);
                part.pos = Some(pos);
            }
            dest
        };

        let mut parent_dirty = overlay.parent_dirty;
        if let Some(glow) = &mut overlay.glow {
            let before = glow.pos;
            let dest = place(glow, (cx, cy), glow_zoom);
            parent_dirty |= before != glow.pos;
            glow.show_bitmap(pool, glow_alpha, dest);
        }

        if let (Some(card), Some(st)) = (&mut overlay.card, self.statics.as_mut()) {
            let before = card.pos;
            let dest = place(card, (cx, cy), zoom);
            parent_dirty |= before != card.pos;
            let alpha = (card_opacity * p).clamp(0.0, 1.0);
            let free = card.buffers.iter().position(|b| b.canvas(pool).is_some());
            let index = match free {
                Some(i) => Some(i),
                None => match pool.create_buffer(st.w, st.h, st.w * 4, wl_shm::Format::Argb8888) {
                    Ok((b, _)) => {
                        card.buffers.push(b);
                        Some(card.buffers.len() - 1)
                    }
                    Err(e) => {
                        tracing::warn!("OSD buffer: {e}");
                        None
                    }
                },
            };
            if let Some(i) = index {
                if let Some(bytes) = card.buffers[i].canvas(pool) {
                    let out = as_pixels(bytes);
                    out.copy_from_slice(&st.template);
                    let halo = if view.halo.is_some() {
                        if self.halo.as_ref().is_none_or(|h| h.scale != s) {
                            self.halo = Some(Halo::new(s));
                        }
                        self.halo.as_mut()
                    } else {
                        None
                    };
                    render(out, st, halo, &self.levels, &view);
                    if card.alpha.is_none() && alpha < 1.0 {
                        let a = cov256(alpha);
                        for px in out.iter_mut() {
                            *px = fade(*px, a);
                        }
                    }
                    card.surface.damage_buffer(0, 0, st.w, st.h);
                    if card.buffers[i].attach_to(&card.surface).is_ok() {
                        card.set_alpha_and_size(alpha, dest);
                        card.surface.frame(qh, card.surface.clone());
                        card.surface.commit();
                        overlay.frame_ready = false;
                    }
                }
            }
        }

        if let Some(chip) = &mut overlay.chip {
            let (_, lh) = chip.logical();
            let rest_y = if outside_below {
                card_y - lh as f32 / 2.0 - 10.0
            } else {
                card_y + CARD_H + 10.0 + lh as f32 / 2.0
            };
            let center_y = cy + (rest_y + slide - cy) * zoom;
            let before = chip.pos;
            let dest = place(chip, (cx, center_y), zoom);
            parent_dirty |= before != chip.pos;
            chip.show_bitmap(pool, p * self.chip.value, dest);
        }

        if parent_dirty {
            overlay.layer.wl_surface().commit();
            overlay.parent_dirty = false;
        }
    }

    /// The first configure: give the full-output surface its (invisible)
    /// content so it maps.
    fn map_overlay(&mut self, size: (u32, u32)) {
        let Some(overlay) = self.overlay.as_mut() else {
            return;
        };
        let first = overlay.size.is_none();
        overlay.size = Some(size);
        let (w, h) = (size.0.max(1) as i32, size.1.max(1) as i32);
        let surface = overlay.layer.wl_surface().clone();
        if let Some(viewport) = &overlay.viewport {
            viewport.set_destination(w, h);
        }
        if first || overlay.viewport.is_none() {
            // One transparent pixel, stretched over the output; without a
            // viewporter a full transparent buffer at scale 1.
            let (bw, bh) = if overlay.viewport.is_some() {
                (1, 1)
            } else {
                (w, h)
            };
            match self
                .pool
                .create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888)
            {
                Ok((buffer, canvas)) => {
                    canvas.fill(0);
                    let _ = buffer.attach_to(&surface);
                    surface.damage_buffer(0, 0, bw, bh);
                    overlay.base = Some(buffer);
                }
                Err(e) => tracing::warn!("OSD buffer: {e}"),
            }
        }
        if first {
            overlay.frame_ready = true;
        }
        overlay.parent_dirty = false;
        overlay.layer.commit();
        self.dirty = true;
    }
}

// ----- protocol plumbing -----

impl Dispatch<WpFractionalScaleV1, ()> for App {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let scale = scale as f32 / 120.0;
            if scale != state.scale {
                state.scale = scale;
                state.invalidate();
            }
        }
    }
}

macro_rules! no_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for App {
            fn event(
                _: &mut Self,
                _: &$t,
                _: <$t as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}
no_events!(
    WpFractionalScaleManagerV1,
    WpViewporter,
    WpViewport,
    WpAlphaModifierV1,
    WpAlphaModifierSurfaceV1
);

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        factor: i32,
    ) {
        let is_parent = self
            .overlay
            .as_ref()
            .is_some_and(|o| o.layer.wl_surface() == surface);
        if is_parent && self.viewporter.is_none() && factor as f32 != self.scale {
            self.scale = factor as f32;
            self.invalidate();
            if let Some(o) = &mut self.overlay {
                // Parts are rebuilt with the new buffer scale.
                o.card = None;
            }
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        if let Some(o) = &mut self.overlay {
            if o.card.as_ref().is_some_and(|c| &c.surface == surface) {
                o.frame_ready = true;
            }
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.overlay.as_ref().is_some_and(|o| &o.layer == layer) {
            // The compositor took it away (output gone); a new one is made
            // if the OSD is still wanted.
            self.overlay = None;
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if self.overlay.as_ref().is_some_and(|o| &o.layer == layer) {
            let (w, h) = configure.new_size;
            self.map_overlay((w, h));
        }
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

delegate_compositor!(App);
delegate_subcompositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_layer!(App);
delegate_registry!(App);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{px_len, CARD_PAD};

    #[test]
    fn tween_reaches_its_target_with_the_chosen_easing() {
        let t0 = Instant::now();
        let mut t = Tween::new(0.0);
        t.set(1.0, 0.2, Ease::OutCubic, t0);
        t.step(t0 + Duration::from_millis(100));
        assert!(t.value > 0.8 && t.running, "{}", t.value);
        t.step(t0 + Duration::from_millis(250));
        assert_eq!((t.value, t.running), (1.0, false));
        t.set(1.0, 0.2, Ease::OutCubic, t0);
        assert!(!t.running, "same target is a no-op");
    }

    #[test]
    fn card_surface_has_room_for_the_halo() {
        assert_eq!(
            CARD_SURFACE,
            (
                (CARD_W + 2.0 * CARD_PAD) as i32,
                (CARD_H + 2.0 * CARD_PAD) as i32
            )
        );
        assert!(px_len(CARD_SURFACE.0 as f32, 1.8) >= 734);
    }
}
