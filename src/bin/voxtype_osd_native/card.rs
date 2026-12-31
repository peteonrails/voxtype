//! The compact card, its glow and the model chip, drawn the way
//! quickshell/OsdSurface.qml and RecipeRenderer.qml draw them.
//!
//! The card is redrawn every frame, but only its moving parts are worked
//! out: [`Statics`] holds everything fixed for a given scale, style and
//! border colour (the card, its border, the meter track, the recording
//! microphone, the meter's full gradient, the waveform's row colours), and
//! [`render`] draws the icon, waveform, meter, clock, result text, countdown
//! and halo on a copy of it.
//!
//! The glow and the chip never change while shown, so they are built once
//! as bitmaps; the compositor fades and scales them.

use crate::levels::Levels;
use crate::look::{Look, Rgba};
use crate::paint::{
    cov256, draw_icon, fade, fill_cov, over, pack, premul, sd_round_rect, stroke_cov, Canvas, Icon,
    Text,
};

// Compact layout, logical pixels (OsdSurface.qml).
pub const CARD_W: f32 = 400.0;
pub const CARD_H: f32 = 72.0;
const RADIUS: f32 = 12.0;
const BORDER: f32 = 2.0;
const INSET: f32 = 14.0;
const ICON_W: f32 = 28.0;
const GAP: f32 = 10.0;
const CLOCK_W: f32 = 38.0;
/// The renderer's box: narrower when the session clock takes its column
/// (the clock is laid out whenever a session exists).
fn area(with_clock: bool) -> (f32, f32, f32, f32) {
    let clock = if with_clock { CLOCK_W + GAP } else { 0.0 };
    (
        INSET + ICON_W + GAP,
        INSET,
        CARD_W - 2.0 * INSET - ICON_W - GAP - clock,
        CARD_H - 2.0 * INSET,
    )
}
const ICON_CX: f32 = INSET + ICON_W / 2.0;
const ICON_CY: f32 = CARD_H / 2.0;
/// StateIcon's 24x24 paths in its 28x22 box.
const ICON_K: f32 = 22.0 / 24.0;
const CLOCK_RIGHT: f32 = CARD_W - INSET;
const CLOCK_PX: f32 = 13.0;
const FLASH_PX: f32 = 15.0;
const CHIP_PX: f32 = 12.0;

/// Room around the card on its surface for the halo, logical pixels.
pub const CARD_PAD: f32 = 4.0;
pub const CARD_SURFACE: (i32, i32) = (
    (CARD_W + 2.0 * CARD_PAD) as i32,
    (CARD_H + 2.0 * CARD_PAD) as i32,
);
/// Room around the card on the glow's surface.
pub const GLOW_PAD: f32 = 56.0;
/// The glow at rest is a copy of the card's outline this much larger
/// (MultiEffect `shadowScale` midway between quiet and loud).
pub const GLOW_SCALE: f32 = 1.045;
const GLOW_SIGMA: f32 = 13.0;
const GLOW_GAIN: f32 = 1.1;

/// A finished bitmap for a surface: premultiplied pixels and its size in
/// pixels and in logical pixels.
pub struct Bitmap {
    pub px: Vec<u32>,
    pub w: i32,
    pub h: i32,
    pub logical: (i32, i32),
}

/// Pixel size of a logical length at scale `s`.
pub fn px_len(logical: f32, s: f32) -> i32 {
    (logical * s).round().max(1.0) as i32
}

/// What a frame shows besides the levels.
pub struct View {
    pub icon: Icon,
    pub icon_color: Rgba,
    /// The waveform and meter; hidden while the result text shows.
    pub renderer: bool,
    /// The clock's text and colour; `bold` in the final countdown.
    pub clock: Option<(String, Rgba)>,
    pub clock_bold: bool,
    pub flash: Option<String>,
    /// Colour of the result text.
    pub text_color: Rgba,
    /// The countdown bar: fraction left and colour.
    pub countdown: Option<(f32, Rgba)>,
    /// The halo outside the card: stroke width and colour (alpha included).
    pub halo: Option<(f32, Rgba)>,
}

struct WaveGeom {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    stroke: u32,
    /// Body colour per pixel row, and the same over the card's fill.
    rows: Vec<u32>,
    solid: Vec<u32>,
    row0: i32,
    gain: f32,
}

struct MeterGeom {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    low: Rgba,
    mid: Rgba,
    high: Rgba,
    opacity: f32,
    tick: Rgba,
    /// The bar filled end to end.
    bar: Vec<u32>,
    bar_x0: i32,
    bar_y0: i32,
    bar_w: i32,
    bar_h: i32,
}

impl MeterGeom {
    /// The fill gradient: low, warning at 72%, error at the end.
    fn colour(&self, x: f32) -> Rgba {
        let g = ((x - self.x) / self.w).clamp(0.0, 1.0);
        let c = if g < 0.72 {
            self.low.mix(self.mid, g / 0.72)
        } else {
            self.mid.mix(self.high, (g - 0.72) / 0.28)
        };
        c.fade(self.opacity)
    }
}

/// Everything about the card that only changes with the scale, the style
/// or the border colour.
pub struct Statics {
    pub scale: f32,
    pub border: Option<Rgba>,
    pub with_clock: bool,
    pub w: i32,
    pub h: i32,
    o: i32,
    pub template: Vec<u32>,
    card_fill: u32,
    mic: Vec<u32>,
    mic_x0: i32,
    mic_y0: i32,
    mic_w: i32,
    wave: Option<WaveGeom>,
    meter: Option<MeterGeom>,
    area: (f32, f32, f32, f32),
    clock: Option<Text>,
    clock_bold: Option<Text>,
    flash: Option<Text>,
}

impl Statics {
    pub fn build(
        s: f32,
        look: &Look,
        fonts: Option<&(fontdue::Font, fontdue::Font)>,
        border: Option<Rgba>,
        with_clock: bool,
    ) -> Statics {
        let area = area(with_clock);
        let w = px_len(CARD_SURFACE.0 as f32, s);
        let h = px_len(CARD_SURFACE.1 as f32, s);
        let o = (CARD_PAD * s).round() as i32;
        let mut template = vec![0; (w * h) as usize];
        let mut c = Canvas {
            px: &mut template,
            w,
            h,
            s,
            o,
        };

        // The card, and its border inside its edge. Fill and border cover
        // separate parts of a pixel, so their premultiplied colours add.
        let fill = look.card;
        let bw = if border.is_some() { BORDER } else { 0.0 };
        let edge = border.unwrap_or(Rgba::TRANSPARENT);
        let (px0, px1) = (0, w);
        for py in 0..h {
            let y = c.to_logical(py);
            for px in px0..px1 {
                let x = c.to_logical(px);
                let outer = fill_cov(sd_round_rect(x, y, 0.0, 0.0, CARD_W, CARD_H, RADIUS), s);
                if outer <= 0.0 {
                    continue;
                }
                let inner = if bw > 0.0 {
                    fill_cov(
                        sd_round_rect(
                            x,
                            y,
                            bw,
                            bw,
                            CARD_W - 2.0 * bw,
                            CARD_H - 2.0 * bw,
                            RADIUS - bw,
                        ),
                        s,
                    )
                } else {
                    outer
                };
                let (fa, ea) = (fill.a * inner, edge.a * (outer - inner).max(0.0));
                c.px[(py * w + px) as usize] = pack(
                    fill.r * fa + edge.r * ea,
                    fill.g * fa + edge.g * ea,
                    fill.b * fa + edge.b * ea,
                    fa + ea,
                );
            }
        }
        let card_fill = premul(fill);

        let meter = look.meter.map(|m| {
            let (x, y, mw, mh) = m.rect.place(area);
            let radius = m.radius.unwrap_or(mh / 2.0).clamp(0.0, mw.min(mh) / 2.0);
            let track = look.muted.fade(0.28 * m.opacity);
            c.paint(x, y, x + mw, y + mh, |px, py| {
                (
                    fill_cov(sd_round_rect(px, py, x, y, mw, mh, radius), s),
                    track,
                )
            });
            let mut g = MeterGeom {
                x,
                y,
                w: mw,
                h: mh,
                radius,
                low: m.low,
                mid: look.warning,
                high: look.error,
                opacity: m.opacity,
                tick: m.tick.fade(m.opacity),
                bar: Vec::new(),
                bar_x0: c.to_px(x).floor() as i32,
                bar_y0: c.to_px(y).floor() as i32,
                bar_w: 0,
                bar_h: 0,
            };
            g.bar_w = (c.to_px(x + mw).ceil() as i32).min(w) - g.bar_x0;
            g.bar_h = (c.to_px(y + mh).ceil() as i32).min(h) - g.bar_y0;
            g.bar = vec![0; (g.bar_w * g.bar_h) as usize];
            for by in 0..g.bar_h {
                let ly = c.to_logical(g.bar_y0 + by);
                for bx in 0..g.bar_w {
                    let lx = c.to_logical(g.bar_x0 + bx);
                    let cov = fill_cov(sd_round_rect(lx, ly, x, y, mw, mh, radius), s);
                    g.bar[(by * g.bar_w + bx) as usize] = premul(g.colour(lx).fade(cov));
                }
            }
            g
        });

        let wave = look.wave.map(|wv| {
            let (x, y, ww, wh) = wv.rect.place(area);
            let row0 = c.to_px(y - 2.0).floor() as i32;
            let row1 = c.to_px(y + wh + 2.0).ceil() as i32;
            let rows: Vec<u32> = (row0..row1)
                .map(|py| {
                    let g = ((c.to_logical(py) - y) / wh).clamp(0.0, 1.0);
                    let a = 0.04 + 0.38 * (1.0 - (g - 0.5).abs() * 2.0);
                    premul(wv.tint.fade(a * wv.opacity))
                })
                .collect();
            let solid = rows.iter().map(|&r| over(card_fill, r)).collect();
            WaveGeom {
                x,
                y,
                w: ww,
                h: wh,
                stroke: premul(wv.tint.fade(0.95 * wv.opacity)),
                rows,
                solid,
                row0,
                gain: wv.gain,
            }
        });

        // The recording microphone, prebuilt: it shows for most of a session.
        let mic_x0 = c.to_px(ICON_CX - 12.0).floor() as i32;
        let mic_y0 = c.to_px(ICON_CY - 12.0).floor() as i32;
        let mic_w = c.to_px(ICON_CX + 12.0).ceil() as i32 - mic_x0;
        let mut mic = vec![0; (mic_w * mic_w) as usize];
        {
            let mut m = Canvas {
                px: &mut mic,
                w: mic_w,
                h: mic_w,
                s,
                o: 0,
            };
            // Shift so the icon lands on the same pixels as in the card.
            let dx = (mic_x0 - o) as f32 / s;
            let dy = (mic_y0 - o) as f32 / s;
            let color = icon_color(look.recording, look.foreground, false);
            draw_icon(
                &mut m,
                Icon::Mic,
                ICON_CX - dx,
                ICON_CY - dy,
                ICON_K,
                color,
                0.0,
            );
        }

        let (clock, clock_bold, flash) = match fonts {
            Some((regular, medium)) => (
                Some(Text::new(regular, CLOCK_PX * s, true)),
                Some(Text::new(medium, CLOCK_PX * s, true)),
                Some(Text::new(medium, FLASH_PX * s, false)),
            ),
            None => (None, None, None),
        };

        Statics {
            scale: s,
            border,
            with_clock,
            w,
            h,
            o,
            template,
            card_fill,
            mic,
            mic_x0,
            mic_y0,
            mic_w,
            wave,
            meter,
            area,
            clock,
            clock_bold,
            flash,
        }
    }
}

/// The icon's colour: the state colour lifted toward the foreground
/// (Qt.tint with the foreground at 50%, or 20% for a result).
pub fn icon_color(base: Rgba, foreground: Rgba, result: bool) -> Rgba {
    base.tint(foreground.with_alpha(if result { 0.2 } else { 0.5 }))
}

/// Draw a frame's moving parts onto `px`, which holds a copy of the
/// template.
pub fn render(
    px: &mut [u32],
    st: &mut Statics,
    halo: Option<&mut Halo>,
    levels: &Levels,
    view: &View,
) {
    let mut c = Canvas {
        px,
        w: st.w,
        h: st.h,
        s: st.scale,
        o: st.o,
    };
    let s = st.scale;

    if let (Some((width, color)), Some(halo)) = (view.halo, halo) {
        halo.draw(c.px, width, color);
    }

    if view.icon == Icon::Mic && view.flash.is_none() {
        for my in 0..st.mic_w {
            for mx in 0..st.mic_w {
                let p = st.mic[(my * st.mic_w + mx) as usize];
                if p != 0 {
                    c.over_at(st.mic_x0 + mx, st.mic_y0 + my, p);
                }
            }
        }
    } else {
        draw_icon(
            &mut c,
            view.icon,
            ICON_CX,
            ICON_CY,
            ICON_K,
            view.icon_color,
            levels.phase,
        );
    }

    if view.renderer {
        if let Some(wave) = &st.wave {
            draw_waveform(&mut c, wave, levels);
        }
        if let Some(meter) = &st.meter {
            draw_meter(&mut c, meter, levels);
        }
    } else if let Some(m) = &st.meter {
        // The track belongs to the meter layer, which the result replaces.
        for py in m.bar_y0..m.bar_y0 + m.bar_h {
            let base = (py * c.w) as usize;
            c.px[base + m.bar_x0 as usize..base + (m.bar_x0 + m.bar_w) as usize].fill(st.card_fill);
        }
    }

    let clock = if view.clock_bold {
        st.clock_bold.as_mut()
    } else {
        st.clock.as_mut()
    };
    if let (Some((text, col)), Some(clock)) = (&view.clock, clock) {
        clock.draw(&mut c, text, None, CLOCK_RIGHT, CARD_H / 2.0, *col);
    }
    let area = st.area;
    if let (Some(text), Some(flash)) = (&view.flash, st.flash.as_mut()) {
        flash.draw(
            &mut c,
            text,
            Some(area.0),
            0.0,
            area.1 + area.3 / 2.0,
            view.text_color,
        );
    }
    if let Some((frac, col)) = view.countdown {
        let y = CARD_H - (RADIUS / 3.0).max(2.0) - 2.0;
        let w = (CARD_W - 2.0 * RADIUS) * frac;
        c.paint(RADIUS, y, RADIUS + w, y + 2.0, |x, yy| {
            (
                fill_cov(sd_round_rect(x, yy, RADIUS, y, w, 2.0, 1.0), s),
                col,
            )
        });
    }
}

/// Stroke widths the halo is prepared at, from 1 (quiet) to 2.4 (loud).
const HALO_LEVELS: usize = 8;
const HALO_MIN: f32 = 1.0;
const HALO_MAX: f32 = 2.4;

/// The halo: a thin outline just outside the card whose width and opacity
/// follow the voice. Its coverage is rasterized once per scale for a few
/// widths, kept as (pixel, coverage) pairs, and blended per frame.
pub struct Halo {
    pub scale: f32,
    w: i32,
    h: i32,
    o: i32,
    masks: Vec<Option<Vec<(u32, u8)>>>,
}

impl Halo {
    pub fn new(s: f32) -> Halo {
        Halo {
            scale: s,
            w: px_len(CARD_SURFACE.0 as f32, s),
            h: px_len(CARD_SURFACE.1 as f32, s),
            o: (CARD_PAD * s).round() as i32,
            masks: vec![None; HALO_LEVELS],
        }
    }

    fn mask(&mut self, level: usize) -> &[(u32, u8)] {
        if self.masks[level].is_none() {
            let width = HALO_MIN + (HALO_MAX - HALO_MIN) * level as f32 / (HALO_LEVELS - 1) as f32;
            let mut px = vec![0u32; (self.w * self.h) as usize];
            let mut c = Canvas {
                px: &mut px,
                w: self.w,
                h: self.h,
                s: self.scale,
                o: self.o,
            };
            c.ring(
                (-1.5, -1.5, CARD_W + 3.0, CARD_H + 3.0),
                RADIUS + 1.5,
                width,
                Rgba::new(1.0, 1.0, 1.0, 1.0),
            );
            let mask = px
                .iter()
                .enumerate()
                .filter_map(|(i, &p)| {
                    let a = (p >> 24) as u8;
                    (a > 0).then_some((i as u32, a))
                })
                .collect();
            self.masks[level] = Some(mask);
        }
        self.masks[level].as_deref().unwrap_or(&[])
    }

    /// Blend the halo at stroke `width` in `color` onto `px`.
    pub fn draw(&mut self, px: &mut [u32], width: f32, color: Rgba) {
        let t = ((width - HALO_MIN) / (HALO_MAX - HALO_MIN)).clamp(0.0, 1.0);
        let level = (t * (HALO_LEVELS - 1) as f32).round() as usize;
        let col = premul(color);
        if col >> 24 == 0 {
            return;
        }
        for &(i, a) in self.mask(level) {
            let d = &mut px[i as usize];
            *d = over(*d, fade(col, a as u32 + 1));
        }
    }
}

/// Mirrored envelope, gradient body and a 1.5 px outline, worked column by
/// column. The outline distance is the vertical distance corrected for the
/// segment's slope; rows fully inside the body take a fixed colour per row.
fn draw_waveform(c: &mut Canvas, g: &WaveGeom, levels: &Levels) {
    let s = c.s;
    let n = 24usize.max(80usize.min((g.w / 6.0) as usize));
    let half = g.h / 2.0;
    let env = levels.envelope(n, (half - 1.5).max(1.0), g.gain);
    let cy = c.to_px(g.y + half);
    let hw = 1.5 * s / 2.0;
    let x_start = c.to_px(g.x);
    let x_end = c.to_px(g.x + g.w);
    let seg_w = g.w * s / (n - 1) as f32;
    let col0 = ((x_start - hw).floor() as i32).max(0);
    let col1 = ((x_end + hw).ceil() as i32).min(c.w);
    if col1 <= col0 {
        return;
    }
    let last_row = g.rows.len() as i32 - 1;
    let mut spans = vec![(0i32, 0i32); (col1 - col0) as usize];
    for px in col0..col1 {
        let xc = px as f32 + 0.5;
        let t = ((xc - x_start) / seg_w).clamp(0.0, (n - 1) as f32);
        let i = (t.floor() as usize).min(n - 2);
        let e = (env[i] + (env[i + 1] - env[i]) * (t - i as f32)) * s;
        let slope = (env[i + 1] - env[i]) * s / seg_w;
        let inv_norm = 1.0 / (1.0 + slope * slope).sqrt();
        let outside = (x_start - xc).max(xc - x_end).max(0.0);
        let (top, bot) = (cy - e, cy + e);
        let reach = (hw + 0.5) / inv_norm;
        let edge0 = (top - reach).floor() as i32;
        let in0 = (top + reach).ceil() as i32;
        let in1 = (bot - reach).floor() as i32;
        let edge1 = (bot + reach).ceil() as i32;
        let (in0, in1) = if outside == 0.0 && in1 > in0 {
            (in0, in1)
        } else {
            (edge1, edge1)
        };
        spans[(px - col0) as usize] = (in0, in1);
        for py in (edge0..in0).chain(in1..edge1) {
            if py < 0 || py >= c.h {
                continue;
            }
            let idx = (py * c.w + px) as usize;
            let mut d = c.px[idx];
            if outside == 0.0 {
                let body = ((py + 1) as f32).min(bot) - (py as f32).max(top);
                if body > 0.0 {
                    let row = g.rows[(py - g.row0).clamp(0, last_row) as usize];
                    d = over(
                        d,
                        if body >= 1.0 {
                            row
                        } else {
                            fade(row, cov256(body))
                        },
                    );
                }
            }
            let yc = py as f32 + 0.5;
            let dv = (yc - top).abs().min((yc - bot).abs()) * inv_norm;
            let dist = if outside > 0.0 {
                (dv * dv + outside * outside).sqrt()
            } else {
                dv
            };
            let sc = hw - dist + 0.5;
            if sc > 0.0 {
                d = over(
                    d,
                    if sc >= 1.0 {
                        g.stroke
                    } else {
                        fade(g.stroke, cov256(sc))
                    },
                );
            }
            c.px[idx] = d;
        }
    }
    let inside = spans.iter().filter(|sp| sp.1 > sp.0);
    let y_lo = inside.clone().map(|sp| sp.0).min().unwrap_or(0).max(0);
    let y_hi = inside.map(|sp| sp.1).max().unwrap_or(0).min(c.h);
    for py in y_lo..y_hi {
        let solid = g.solid[(py - g.row0).clamp(0, last_row) as usize];
        let row = &mut c.px[(py * c.w + col0) as usize..(py * c.w + col1) as usize];
        for (p, &(a, b)) in row.iter_mut().zip(&spans) {
            if a <= py && py < b {
                *p = solid;
            }
        }
    }
}

/// Copy the prebuilt bar up to the level, work out only its moving rounded
/// end per pixel, then draw the held-peak tick.
fn draw_meter(c: &mut Canvas, m: &MeterGeom, levels: &Levels) {
    let s = c.s;
    let fill_w = m.w * levels.live_fill;
    if fill_w > 0.0 {
        let end_r = m.radius.min(fill_w / 2.0);
        let cut = if fill_w >= 2.0 * m.radius {
            ((c.to_px(m.x + fill_w - m.radius)).floor() as i32 - 1).max(m.bar_x0)
        } else {
            m.bar_x0
        };
        for by in 0..m.bar_h {
            let row = &m.bar[(by * m.bar_w) as usize..((by + 1) * m.bar_w) as usize];
            let base = ((m.bar_y0 + by) * c.w) as usize;
            for px in m.bar_x0..cut {
                let i = base + px as usize;
                c.px[i] = over(c.px[i], row[(px - m.bar_x0) as usize]);
            }
        }
        let from = (cut - c.o) as f32 / s;
        c.paint(from, m.y, m.x + fill_w, m.y + m.h, |x, y| {
            let cov = fill_cov(sd_round_rect(x, y, m.x, m.y, fill_w, m.h, end_r), s);
            (cov, m.colour(x))
        });
    }
    if levels.held_fill > 0.01 {
        let x = m.x + (m.w * levels.held_fill - 1.5).max(0.0);
        let (y, h) = (m.y - 2.0, m.h + 4.0);
        c.paint(x, y, x + 3.0, y + h, |px, py| {
            (
                fill_cov(sd_round_rect(px, py, x, y, 3.0, h, 1.5), s),
                m.tick,
            )
        });
    }
}

/// The frame glow: the card's outline in `color`, blurred, at full
/// strength. The compositor applies its voice-driven opacity.
pub fn build_glow(s: f32, color: Rgba) -> Bitmap {
    let lw = (CARD_W + 2.0 * GLOW_PAD) as i32;
    let lh = (CARD_H + 2.0 * GLOW_PAD) as i32;
    let (w, h) = (px_len(lw as f32, s), px_len(lh as f32, s));
    let (rw, rh) = (CARD_W * GLOW_SCALE, CARD_H * GLOW_SCALE);
    let (rx, ry) = ((lw as f32 - rw) / 2.0, (lh as f32 - rh) / 2.0);
    let stroke = BORDER * GLOW_SCALE;
    let mut mask = vec![0f32; (w * h) as usize];
    for py in 0..h {
        let y = (py as f32 + 0.5) / s;
        for px in 0..w {
            let x = (px as f32 + 0.5) / s;
            let d = sd_round_rect(x, y, rx, ry, rw, rh, RADIUS * GLOW_SCALE);
            mask[(py * w + px) as usize] = stroke_cov((d + stroke / 2.0).abs(), stroke, s);
        }
    }
    blur(&mut mask, w as usize, h as usize, GLOW_SIGMA * s);
    let px = mask
        .iter()
        .map(|&a| premul(color.fade((a * GLOW_GAIN).min(1.0))))
        .collect();
    Bitmap {
        px,
        w,
        h,
        logical: (lw, lh),
    }
}

/// Approximate a Gaussian blur of standard deviation `sigma` (pixels) with
/// three box blurs per axis.
fn blur(buf: &mut [f32], w: usize, h: usize, sigma: f32) {
    let r = ((sigma * sigma * 4.0 + 1.0).sqrt() / 2.0).round().max(1.0) as usize;
    let mut tmp = vec![0f32; buf.len()];
    for _ in 0..3 {
        box_pass(buf, &mut tmp, w, h, r, true);
        box_pass(&tmp, buf, w, h, r, false);
    }
}

fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len, stride, step) = if horizontal {
        (h, w, w, 1)
    } else {
        (w, h, 1, w)
    };
    let norm = 1.0 / (2 * r + 1) as f32;
    for line in 0..lines {
        let base = line * stride;
        let at = |i: isize| -> f32 {
            if i < 0 || i >= len as isize {
                0.0
            } else {
                src[base + i as usize * step]
            }
        };
        let mut sum: f32 = (-(r as isize)..=r as isize).map(at).sum();
        for i in 0..len {
            dst[base + i * step] = sum * norm;
            sum += at(i as isize + r as isize + 1) - at(i as isize - r as isize);
        }
    }
}

/// The engine and model chip: a pill in the card's background with a faint
/// foreground outline and the text in the foreground colour.
pub fn build_chip(s: f32, look: &Look, font: &fontdue::Font, text: &str) -> Bitmap {
    let mut label = Text::new(font, CHIP_PX * s, false);
    let lw = (label.width(text) / s + 20.0).ceil() as i32;
    let lh = (label.line_height() / s + 8.0).ceil() as i32;
    let (w, h) = (px_len(lw as f32, s), px_len(lh as f32, s));
    let mut px = vec![0u32; (w * h) as usize];
    let mut c = Canvas {
        px: &mut px,
        w,
        h,
        s,
        o: 0,
    };
    let (fw, fh) = (lw as f32, lh as f32);
    let r = fh / 2.0;
    let fill = look.background;
    let edge = look.foreground.fade(0.18);
    for py in 0..h {
        let y = c.to_logical(py);
        for x_px in 0..w {
            let x = c.to_logical(x_px);
            let outer = fill_cov(sd_round_rect(x, y, 0.0, 0.0, fw, fh, r), s);
            if outer <= 0.0 {
                continue;
            }
            let inner = fill_cov(
                sd_round_rect(x, y, 1.0, 1.0, fw - 2.0, fh - 2.0, r - 1.0),
                s,
            );
            let (fa, ea) = (fill.a * inner, edge.a * (outer - inner).max(0.0));
            c.px[(py * w + x_px) as usize] = pack(
                fill.r * fa + edge.r * ea,
                fill.g * fa + edge.g * ea,
                fill.b * fa + edge.b * ea,
                fa + ea,
            );
        }
    }
    let text_w = label.width(text) / s;
    label.draw(
        &mut c,
        text,
        Some((fw - text_w) / 2.0),
        0.0,
        fh / 2.0,
        look.foreground,
    );
    Bitmap {
        px,
        w,
        h,
        logical: (lw, lh),
    }
}
