//! Software drawing for the native OSD: premultiplied ARGB pixels, shapes
//! anti-aliased from signed distances, the state icons, and text.
//!
//! Every shape is described in logical pixels. A [`Canvas`] maps logical
//! coordinates to its buffer with a scale and a whole-pixel origin, so the
//! same drawing code serves any output scale, fractional ones included.
//!
//! Blending works on packed `u32` pixels, two channels per multiply, since
//! it runs for every changed pixel of every frame.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

use crate::look::Rgba;

// ----- pixels -----

/// A straight-alpha colour as a premultiplied ARGB pixel.
pub fn premul(c: Rgba) -> u32 {
    let a = c.a.clamp(0.0, 1.0);
    pack(c.r * a, c.g * a, c.b * a, a)
}

/// Premultiplied channels in 0..=1 as an ARGB pixel.
pub fn pack(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let a8 = ch(a);
    (a8 << 24) | (ch(r).min(a8) << 16) | (ch(g).min(a8) << 8) | ch(b).min(a8)
}

/// Premultiplied `s` over `d`.
#[inline]
pub fn over(d: u32, s: u32) -> u32 {
    let inv = 255 - (s >> 24);
    let mut rb = (d & 0x00FF_00FF) * inv + 0x0080_0080;
    rb = ((rb + ((rb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let mut ag = ((d >> 8) & 0x00FF_00FF) * inv + 0x0080_0080;
    ag = (ag + ((ag >> 8) & 0x00FF_00FF)) & 0xFF00_FF00;
    s.wrapping_add(rb | ag)
}

/// A premultiplied pixel scaled by `cov` in 0..=256.
#[inline]
pub fn fade(s: u32, cov: u32) -> u32 {
    ((((s & 0x00FF_00FF) * cov) >> 8) & 0x00FF_00FF)
        | ((((s >> 8) & 0x00FF_00FF) * cov) & 0xFF00_FF00)
}

#[inline]
pub fn cov256(c: f32) -> u32 {
    (c.clamp(0.0, 1.0) * 256.0) as u32
}

// ----- signed distances (logical px) -----

pub fn sd_round_rect(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let qx = (px - (x + w / 2.0)).abs() - (w / 2.0 - r);
    let qy = (py - (y + h / 2.0)).abs() - (h / 2.0 - r);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Distance to the segment from (ax, ay) to (bx, by).
pub fn seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
    let (ex, ey) = (px - ax - t * dx, py - ay - t * dy);
    (ex * ex + ey * ey).sqrt()
}

/// Coverage of a pixel by a filled shape at signed distance `d` (logical),
/// at `s` pixels per logical pixel.
pub fn fill_cov(d: f32, s: f32) -> f32 {
    (0.5 - d * s).clamp(0.0, 1.0)
}

/// Coverage of a pixel by a stroke of `width` centred on a curve `d` away.
pub fn stroke_cov(d: f32, width: f32, s: f32) -> f32 {
    ((width / 2.0 - d) * s + 0.5).clamp(0.0, 1.0)
}

// ----- canvas -----

/// A pixel buffer addressed in logical coordinates.
pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub w: i32,
    pub h: i32,
    /// Pixels per logical pixel.
    pub s: f32,
    /// Pixel position of the logical origin, on both axes.
    pub o: i32,
}

impl Canvas<'_> {
    /// Pixel column or row of a logical coordinate.
    #[inline]
    pub fn to_px(&self, v: f32) -> f32 {
        v * self.s + self.o as f32
    }

    /// Logical coordinate of a pixel centre.
    #[inline]
    pub fn to_logical(&self, p: i32) -> f32 {
        (p - self.o) as f32 / self.s + 0.5 / self.s
    }

    #[inline]
    pub fn over_at(&mut self, x: i32, y: i32, s: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            let i = (y * self.w + x) as usize;
            self.px[i] = over(self.px[i], s);
        }
    }

    /// Paint a logical box; `f` maps a pixel centre (logical) to
    /// (coverage, colour).
    pub fn paint(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        f: impl Fn(f32, f32) -> (f32, Rgba),
    ) {
        let px0 = (self.to_px(x0).floor() as i32).max(0);
        let px1 = (self.to_px(x1).ceil() as i32).min(self.w);
        let py0 = (self.to_px(y0).floor() as i32).max(0);
        let py1 = (self.to_px(y1).ceil() as i32).min(self.h);
        for py in py0..py1 {
            let y = self.to_logical(py);
            for px in px0..px1 {
                let (cov, c) = f(self.to_logical(px), y);
                if cov > 0.0 {
                    let i = (py * self.w + px) as usize;
                    self.px[i] = over(self.px[i], premul(c.fade(cov.min(1.0))));
                }
            }
        }
    }

    /// Stroke the outline of a rounded rectangle: the band between its edge
    /// and `width` inside it. Only pixels near the outline are visited.
    pub fn ring(&mut self, rect: (f32, f32, f32, f32), radius: f32, width: f32, color: Rgba) {
        let (x, y, w, h) = rect;
        let s = self.s;
        let reach = radius.max(width) + 2.0 / s;
        let mut band = |x0: f32, y0: f32, x1: f32, y1: f32| {
            self.paint(x0, y0, x1, y1, |px, py| {
                let outer = fill_cov(sd_round_rect(px, py, x, y, w, h, radius), s);
                let inner = fill_cov(
                    sd_round_rect(
                        px,
                        py,
                        x + width,
                        y + width,
                        w - 2.0 * width,
                        h - 2.0 * width,
                        (radius - width).max(0.0),
                    ),
                    s,
                );
                ((outer - inner).max(0.0), color)
            });
        };
        let pad = 1.0 / s;
        band(x - pad, y - pad, x + w + pad, y + reach);
        band(x - pad, y + h - reach, x + w + pad, y + h + pad);
        band(x - pad, y + reach, x + width + 2.0 * pad, y + h - reach);
        band(
            x + w - width - 2.0 * pad,
            y + reach,
            x + w + pad,
            y + h - reach,
        );
    }
}

// ----- icons (StateIcon.qml, 24x24 paths) -----

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Icon {
    Mic,
    Lines,
    Spinner,
    Done,
    NoSpeech,
    Error,
}

fn circle(u: f32, v: f32, r: f32) -> f32 {
    (((u - 12.0).powi(2) + (v - 12.0).powi(2)).sqrt() - r).abs()
}

/// Distance to the microphone outline.
fn mic_dist(u: f32, v: f32) -> f32 {
    let capsule = sd_round_rect(u, v, 9.0, 2.5, 6.0, 11.5, 3.0).abs();
    let arc = if v >= 11.5 {
        (((u - 12.0).powi(2) + (v - 11.5).powi(2)).sqrt() - 6.5).abs()
    } else {
        f32::MAX
    };
    capsule
        .min(arc)
        .min(seg(u, v, 5.5, 10.5, 5.5, 11.5))
        .min(seg(u, v, 18.5, 11.5, 18.5, 10.5))
        .min(seg(u, v, 12.0, 18.0, 12.0, 21.5))
}

/// Distance to an icon's strokes, in icon units. The spinner's faint ring
/// is drawn separately; `phase` is seconds since the spinner started.
fn icon_dist(kind: Icon, u: f32, v: f32, phase: f32) -> f32 {
    match kind {
        Icon::Mic => mic_dist(u, v),
        Icon::NoSpeech => mic_dist(u, v).min(seg(u, v, 3.5, 3.5, 20.5, 20.5)),
        Icon::Done => seg(u, v, 4.5, 12.5, 9.5, 17.5).min(seg(u, v, 9.5, 17.5, 19.5, 6.5)),
        Icon::Error => circle(u, v, 9.0)
            .min(seg(u, v, 9.0, 9.0, 15.0, 15.0))
            .min(seg(u, v, 15.0, 9.0, 9.0, 15.0)),
        Icon::Lines => seg(u, v, 3.0, 10.5, 3.0, 13.5)
            .min(seg(u, v, 7.5, 7.0, 7.5, 17.0))
            .min(seg(u, v, 12.0, 3.5, 12.0, 20.5))
            .min(seg(u, v, 16.5, 7.5, 16.5, 16.5))
            .min(seg(u, v, 21.0, 10.5, 21.0, 13.5)),
        Icon::Spinner => {
            // A 110 degree arc from 12 o'clock, turning 300 degrees a second.
            let start = (-90.0 + phase * 300.0).rem_euclid(360.0);
            let ang = (v - 12.0).atan2(u - 12.0).to_degrees().rem_euclid(360.0);
            if (ang - start).rem_euclid(360.0) <= 110.0 {
                circle(u, v, 8.5)
            } else {
                let end = |a: f32| {
                    let r = a.to_radians();
                    let (x, y) = (12.0 + 8.5 * r.cos(), 12.0 + 8.5 * r.sin());
                    ((u - x).powi(2) + (v - y).powi(2)).sqrt()
                };
                end(start).min(end(start + 110.0))
            }
        }
    }
}

/// Draw `kind` centred on (cx, cy) at `k` logical pixels per icon unit,
/// with a stroke of 2 icon units.
pub fn draw_icon(c: &mut Canvas, kind: Icon, cx: f32, cy: f32, k: f32, color: Rgba, phase: f32) {
    let s = c.s;
    let half = 12.0 * k;
    if kind == Icon::Spinner {
        let faint = color.fade(0.25);
        c.paint(cx - half, cy - half, cx + half, cy + half, |x, y| {
            let (u, v) = (12.0 + (x - cx) / k, 12.0 + (y - cy) / k);
            (stroke_cov(circle(u, v, 8.5) * k, 2.0 * k, s), faint)
        });
    }
    c.paint(cx - half, cy - half, cx + half, cy + half, |x, y| {
        let (u, v) = (12.0 + (x - cx) / k, 12.0 + (y - cy) / k);
        (
            stroke_cov(icon_dist(kind, u, v, phase) * k, 2.0 * k, s),
            color,
        )
    });
}

// ----- text -----

struct Glyph {
    xmin: i32,
    /// Rows above the baseline.
    top: i32,
    w: usize,
    h: usize,
    advance: f32,
    cov: Vec<u8>,
}

/// Glyphs of one font at one pixel size, rasterized on first use.
pub struct Text {
    font: fontdue::Font,
    px: f32,
    glyphs: HashMap<char, Glyph>,
    ascent: f32,
    descent: f32,
    tabular: bool,
    digit_advance: f32,
}

impl Text {
    /// `px` is the size in buffer pixels. `tabular` gives every digit the
    /// widest digit's advance, like Qt's `font.features: { "tnum": 1 }`.
    pub fn new(font: &fontdue::Font, px: f32, tabular: bool) -> Text {
        let (ascent, descent) = font
            .horizontal_line_metrics(px)
            .map_or((px * 0.8, -px * 0.2), |m| (m.ascent, m.descent));
        let digit_advance = ('0'..='9')
            .map(|c| font.metrics(c, px).advance_width)
            .fold(0.0, f32::max);
        Text {
            font: font.clone(),
            px,
            glyphs: HashMap::new(),
            ascent,
            descent,
            tabular,
            digit_advance,
        }
    }

    /// Height of a line in buffer pixels (Qt's implicit text height).
    pub fn line_height(&self) -> f32 {
        self.ascent - self.descent
    }

    fn ensure(&mut self, text: &str) {
        for ch in text.chars() {
            if !self.glyphs.contains_key(&ch) {
                let (m, cov) = self.font.rasterize(ch, self.px);
                self.glyphs.insert(
                    ch,
                    Glyph {
                        xmin: m.xmin,
                        top: m.ymin + m.height as i32,
                        w: m.width,
                        h: m.height,
                        advance: m.advance_width,
                        cov,
                    },
                );
            }
        }
    }

    fn advance(&self, ch: char) -> f32 {
        if self.tabular && ch.is_ascii_digit() {
            self.digit_advance
        } else {
            self.glyphs.get(&ch).map_or(0.0, |g| g.advance)
        }
    }

    /// Width of `text` in buffer pixels.
    pub fn width(&mut self, text: &str) -> f32 {
        self.ensure(text);
        text.chars().map(|ch| self.advance(ch)).sum()
    }

    /// Draw `text` with its left edge at `left` or, when that is `None`, its
    /// right edge at `right` (logical), its line box centred on `center_y`.
    pub fn draw(
        &mut self,
        c: &mut Canvas,
        text: &str,
        left: Option<f32>,
        right: f32,
        center_y: f32,
        color: Rgba,
    ) {
        let width = self.width(text);
        let mut pen = match left {
            Some(l) => c.to_px(l),
            None => c.to_px(right) - width,
        };
        let baseline =
            (c.to_px(center_y) - (self.ascent - self.descent) / 2.0 + self.ascent).round() as i32;
        let col = premul(color);
        for ch in text.chars() {
            let Some(g) = self.glyphs.get(&ch) else {
                continue;
            };
            let offset = if self.tabular && ch.is_ascii_digit() {
                (self.digit_advance - g.advance) / 2.0
            } else {
                0.0
            };
            let x0 = (pen + offset).round() as i32 + g.xmin;
            let y0 = baseline - g.top;
            for gy in 0..g.h {
                for gx in 0..g.w {
                    let cov = g.cov[gy * g.w + gx];
                    if cov > 0 {
                        c.over_at(x0 + gx as i32, y0 + gy as i32, fade(col, cov as u32 + 1));
                    }
                }
            }
            pen += self.advance(ch);
        }
    }
}

/// The desktop's sans-serif font at regular and medium weight, as
/// fontconfig picks them (Qt's default application font comes from the same
/// place). `None` when no font can be loaded; the OSD then draws no text.
pub fn load_fonts() -> Option<(fontdue::Font, fontdue::Font)> {
    let regular = load_font("sans-serif:weight=regular", REGULAR_FALLBACKS)?;
    let medium =
        load_font("sans-serif:weight=medium", MEDIUM_FALLBACKS).unwrap_or_else(|| regular.clone());
    Some((regular, medium))
}

const REGULAR_FALLBACKS: &[&str] = &[
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

const MEDIUM_FALLBACKS: &[&str] = &[
    "/usr/share/fonts/noto/NotoSans-Medium.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Medium.ttf",
];

fn load_font(pattern: &str, fallbacks: &[&str]) -> Option<fontdue::Font> {
    let matched = Command::new("fc-match")
        .args(["-f", "%{file}\n%{index}", pattern])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            let out = String::from_utf8_lossy(&o.stdout).into_owned();
            let mut lines = out.lines();
            let file = PathBuf::from(lines.next()?.trim());
            let index = lines
                .next()
                .and_then(|i| i.trim().parse().ok())
                .unwrap_or(0);
            Some((file, index))
        });
    let candidates = matched
        .into_iter()
        .chain(fallbacks.iter().map(|p| (PathBuf::from(p), 0)));
    for (path, index) in candidates {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let settings = fontdue::FontSettings {
            collection_index: index,
            ..fontdue::FontSettings::default()
        };
        match fontdue::Font::from_bytes(bytes, settings) {
            Ok(font) => {
                tracing::debug!("OSD font for {pattern}: {}", path.display());
                return Some(font);
            }
            Err(e) => tracing::debug!("skipping font {}: {e}", path.display()),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn over_matches_float_compositing() {
        let d = premul(Rgba::new(0.2, 0.4, 0.6, 1.0));
        let s = premul(Rgba::new(1.0, 0.0, 0.0, 0.5));
        let out = over(d, s);
        let ch = |p: u32, shift: u32| ((p >> shift) & 255) as i32;
        assert_eq!(ch(out, 24), 255);
        assert!((ch(out, 16) - (0.5 * 255.0 + 0.5 * 0.2 * 255.0) as i32).abs() <= 1);
        assert!((ch(out, 8) - (0.5 * 0.4 * 255.0) as i32).abs() <= 1);
    }

    #[test]
    fn ring_leaves_the_inside_untouched() {
        let mut px = vec![0u32; 40 * 40];
        let mut c = Canvas {
            px: &mut px,
            w: 40,
            h: 40,
            s: 1.0,
            o: 0,
        };
        c.ring(
            (5.0, 5.0, 30.0, 30.0),
            4.0,
            2.0,
            Rgba::new(1.0, 1.0, 1.0, 1.0),
        );
        assert_eq!(px[20 * 40 + 20], 0, "centre");
        assert_eq!(px[20 * 40 + 5] >> 24, 255, "left edge");
        assert_eq!(px[2 * 40 + 20], 0, "outside");
    }
}
