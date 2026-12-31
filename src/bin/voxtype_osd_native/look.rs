//! The colours and layer settings the native OSD draws with, taken from the
//! same resolved style the Quickshell OSD reads.
//!
//! `voxtype::osd::style::resolve_runtime_style` merges `[osd]`, the selected
//! style package and the Omarchy palette into semantic colour roles, a frame
//! description and a list of visual layers. This module turns that into
//! concrete colours, following `StyleLoader.color()` in
//! `quickshell/voxtype-shared/StyleLoader.qml`: a value is a literal colour
//! (`#RRGGBB`, `#AARRGGBB`, `rgb()`, `rgba()`) or the name of a role.
//!
//! Only the compact card is drawn, with the waveform and meter layers. Other
//! layer types in a style are skipped; a style with neither of the two gets
//! the default pair.

use voxtype::osd::config::{OsdLayerConfig, OsdLayerKind, OsdPosition};
use voxtype::osd::style::RuntimeOsdStyle;

/// A straight-alpha colour, channels in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba::new(0.0, 0.0, 0.0, 0.0);

    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Rgba {
        Rgba { r, g, b, a }
    }

    pub fn with_alpha(self, a: f32) -> Rgba {
        Rgba { a, ..self }
    }

    /// `self` scaled to `k` of its alpha.
    pub fn fade(self, k: f32) -> Rgba {
        Rgba {
            a: self.a * k,
            ..self
        }
    }

    /// Linear interpolation of every channel, alpha included.
    pub fn mix(self, other: Rgba, t: f32) -> Rgba {
        Rgba {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// Qt.tint(self, tint): `tint` composited over `self`.
    pub fn tint(self, tint: Rgba) -> Rgba {
        let t = tint.a;
        Rgba {
            r: self.r + (tint.r - self.r) * t,
            g: self.g + (tint.g - self.g) * t,
            b: self.b + (tint.b - self.b) * t,
            a: self.a,
        }
    }
}

/// Parse a colour the way Qt does for the forms voxtype styles use:
/// `#RGB`, `#RRGGBB`, `#AARRGGBB`, `rgb(r, g, b)`, `rgba(r, g, b, a)` and a
/// few names. `None` for anything else, which callers treat as a role name.
pub fn parse_color(s: &str) -> Option<Rgba> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#') {
        let digits: Vec<u32> = hex.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
        let byte = |i: usize| (digits[i] * 16 + digits[i + 1]) as f32 / 255.0;
        return match digits.len() {
            3 => {
                let n = |i: usize| digits[i] as f32 / 15.0;
                Some(Rgba::new(n(0), n(1), n(2), 1.0))
            }
            6 => Some(Rgba::new(byte(0), byte(2), byte(4), 1.0)),
            8 => Some(Rgba::new(byte(2), byte(4), byte(6), byte(0))),
            _ => None,
        };
    }
    let lower = s.to_ascii_lowercase();
    let args = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'));
    if let Some(args) = args {
        let parts: Vec<f32> = args
            .split(',')
            .map(|p| p.trim().parse::<f32>().ok())
            .collect::<Option<_>>()?;
        let channel = |v: f32| (v / 255.0).clamp(0.0, 1.0);
        return match parts.as_slice() {
            [r, g, b] => Some(Rgba::new(channel(*r), channel(*g), channel(*b), 1.0)),
            [r, g, b, a] => Some(Rgba::new(
                channel(*r),
                channel(*g),
                channel(*b),
                a.clamp(0.0, 1.0),
            )),
            _ => None,
        };
    }
    match lower.as_str() {
        "transparent" => Some(Rgba::TRANSPARENT),
        "white" => Some(Rgba::new(1.0, 1.0, 1.0, 1.0)),
        "black" => Some(Rgba::new(0.0, 0.0, 0.0, 1.0)),
        _ => None,
    }
}

/// How the card's border is coloured (`[frame] border`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Border {
    None,
    /// The daemon state's colour, and the result's colour while it shows.
    State,
    Fixed(Rgba),
}

/// A layer's box inside the renderer area: values up to 1 are fractions
/// of the area, larger ones logical pixels (`LayerItem` in
/// RecipeRenderer.qml).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl LayerBox {
    fn from_layer(layer: &OsdLayerConfig) -> LayerBox {
        LayerBox {
            x: layer.x.unwrap_or(0.0),
            y: layer.y.unwrap_or(0.0),
            w: layer.width.unwrap_or(1.0),
            h: layer.height.unwrap_or(1.0),
        }
    }

    /// The box in card coordinates, given the renderer area.
    pub fn place(&self, area: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        let (ax, ay, aw, ah) = area;
        let pick = |v: f32, span: f32| if v <= 1.0 { v * span } else { v };
        (
            ax + pick(self.x, aw),
            ay + pick(self.y, ah),
            pick(self.w, aw).max(1.0),
            pick(self.h, ah).max(1.0),
        )
    }
}

/// The waveform layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wave {
    pub tint: Rgba,
    pub opacity: f32,
    pub gain: f32,
    pub rect: LayerBox,
}

/// The level meter layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meter {
    /// Low end of the fill gradient; the middle and top always use the
    /// warning and error roles.
    pub low: Rgba,
    /// The held-peak tick.
    pub tick: Rgba,
    pub opacity: f32,
    pub radius: Option<f32>,
    pub rect: LayerBox,
}

/// Everything the renderer needs to know about the selected style.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub background: Rgba,
    pub foreground: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub error: Rgba,
    pub recording: Rgba,
    pub streaming: Rgba,
    pub transcribing: Rgba,
    pub idle: Rgba,
    /// Card fill; transparent for `[frame] background = "none"`.
    pub card: Rgba,
    pub border: Border,
    pub glow: bool,
    pub halo: bool,
    pub wave: Option<Wave>,
    pub meter: Option<Meter>,
    pub position: OsdPosition,
    pub margin_px: f32,
    pub top_margin: f32,
}

// StyleLoader.qml's built-in defaults, used when a role is missing.
const FALLBACK_ACCENT: Rgba = Rgba::new(0.4, 0.78, 1.0, 1.0);
const FALLBACK_BACKGROUND: Rgba = Rgba::new(0.102, 0.102, 0.122, 0.85);
const FALLBACK_FOREGROUND: Rgba = Rgba::new(0.922, 0.922, 0.949, 1.0);
const FALLBACK_SUCCESS: Rgba = Rgba::new(0.302, 0.851, 0.451, 1.0);
const FALLBACK_WARNING: Rgba = Rgba::new(0.949, 0.8, 0.302, 1.0);
const FALLBACK_ERROR: Rgba = Rgba::new(0.949, 0.349, 0.302, 1.0);

impl Look {
    /// `waveform_gain` is native's `[osd]` sensitivity (10 = neutral); it
    /// scales the style's own waveform gain.
    pub fn from_style(style: &RuntimeOsdStyle, waveform_gain: f32) -> Look {
        let color = |role: &str, fallback: Rgba| -> Rgba {
            if role.is_empty() {
                return fallback;
            }
            if let Some(c) = parse_color(role) {
                return c;
            }
            style
                .colors
                .get(role)
                .and_then(|v| parse_color(v))
                .unwrap_or(fallback)
        };

        let accent = color("accent", FALLBACK_ACCENT);
        let background = color("background", FALLBACK_BACKGROUND);
        let foreground = color("foreground", FALLBACK_FOREGROUND);
        let error = color("error", FALLBACK_ERROR);
        let warning = color("warning", FALLBACK_WARNING);
        let success = color("success", FALLBACK_SUCCESS);

        let frame = &style.frame;
        let card = match frame.background.trim() {
            "none" | "transparent" => Rgba::TRANSPARENT,
            "" => background,
            role => color(role, background),
        };
        // `aura` is an animated gradient edge the native OSD doesn't draw;
        // the state colour is the closest still equivalent.
        let border = match frame.border.trim() {
            "none" | "transparent" => Border::None,
            "" | "state" | "aura" => Border::State,
            role => match parse_color(role)
                .or_else(|| style.colors.get(role).and_then(|v| parse_color(v)))
            {
                Some(c) => Border::Fixed(c),
                None => Border::State,
            },
        };

        let layers = &style.visual.layers;
        let first = |kind: OsdLayerKind| {
            let mut found: Vec<&OsdLayerConfig> =
                layers.iter().filter(|l| l.kind == kind).collect();
            found.sort_by_key(|l| l.order);
            found.first().copied().cloned()
        };
        let mut wave_layer = first(OsdLayerKind::Waveform);
        let mut meter_layer = first(OsdLayerKind::Meter);
        if wave_layer.is_none() && meter_layer.is_none() {
            let defaults = voxtype::osd::config::OsdVisualConfig::default().layers;
            wave_layer = defaults
                .iter()
                .find(|l| l.kind == OsdLayerKind::Waveform)
                .cloned();
            meter_layer = defaults
                .iter()
                .find(|l| l.kind == OsdLayerKind::Meter)
                .cloned();
        }

        let gain_scale = if waveform_gain.is_finite() && waveform_gain > 0.0 {
            waveform_gain / voxtype::osd::visual::WAVEFORM_REFERENCE_GAIN
        } else {
            1.0
        };
        let wave = wave_layer.map(|l| Wave {
            tint: color(l.color.as_deref().unwrap_or("accent"), FALLBACK_ACCENT),
            opacity: l.opacity.unwrap_or(1.0).clamp(0.0, 1.0),
            gain: l.gain.unwrap_or(1.0).max(0.0) * gain_scale,
            rect: LayerBox::from_layer(&l),
        });
        let meter = meter_layer.map(|l| Meter {
            low: color(l.color.as_deref().unwrap_or("success"), FALLBACK_SUCCESS),
            tick: color(
                l.secondary_color.as_deref().unwrap_or("foreground"),
                Rgba::new(0.988, 0.984, 0.973, 1.0),
            ),
            opacity: l.opacity.unwrap_or(1.0).clamp(0.0, 1.0),
            radius: l.radius,
            rect: LayerBox::from_layer(&l),
        });

        Look {
            background,
            foreground,
            muted: color("muted", foreground.fade(0.65)),
            accent,
            success,
            warning,
            error,
            recording: color("recording", error),
            streaming: color("streaming", accent),
            transcribing: color("transcribing", warning),
            idle: color("idle", foreground.fade(0.75)),
            card,
            border,
            glow: frame.glow,
            halo: frame.halo,
            wave,
            meter,
            position: style.position,
            margin_px: style.margin_px as f32,
            top_margin: style.top_margin,
        }
    }

    /// The colour a daemon state is shown in (OsdSurface.qml `stateColor`).
    pub fn state_color(&self, state: &str) -> Rgba {
        match state {
            "recording" => self.recording,
            "streaming" => self.streaming,
            "transcribing" => self.transcribing,
            _ => self.idle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_colour_forms_styles_use() {
        assert_eq!(parse_color("#FF0000"), Some(Rgba::new(1.0, 0.0, 0.0, 1.0)));
        assert_eq!(parse_color("#f00"), Some(Rgba::new(1.0, 0.0, 0.0, 1.0)));
        // Qt reads eight digits as #AARRGGBB.
        let c = parse_color("#80FF0000").unwrap();
        assert!((c.a - 128.0 / 255.0).abs() < 1e-6 && c.r == 1.0);
        let c = parse_color("rgba(255, 0, 0, 0.250)").unwrap();
        assert_eq!((c.r, c.a), (1.0, 0.25));
        assert_eq!(parse_color("rgb(0, 255, 0)").unwrap().g, 1.0);
        assert_eq!(parse_color("transparent"), Some(Rgba::TRANSPARENT));
        assert_eq!(parse_color("accent"), None);
        assert_eq!(parse_color("#12345"), None);
    }

    #[test]
    fn layer_values_up_to_one_are_fractions() {
        let b = LayerBox {
            x: 0.0,
            y: 0.86,
            w: 1.0,
            h: 12.0,
        };
        let (x, y, w, h) = b.place((52.0, 14.0, 286.0, 44.0));
        assert_eq!((x, w, h), (52.0, 286.0, 12.0));
        assert!((y - (14.0 + 0.86 * 44.0)).abs() < 1e-4);
    }
}
