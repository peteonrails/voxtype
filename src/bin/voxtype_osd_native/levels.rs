//! The audio-driven numbers the OSD draws: waveform history, meter fill,
//! held peak and voice energy, smoothed the way the Quickshell OSD smooths
//! them (`onFrameReceived` in OsdSurface.qml and `_tick` in
//! RecipeRenderer.qml), so both frontends move alike.
//!
//! Frames go in through [`Levels::push`] at the daemon's 100 Hz; [`Levels::tick`]
//! advances the smoothing once per drawn frame with that frame's interval.

use std::collections::VecDeque;

/// Waveform history: 3 s of 10 ms frames.
const RING_CAP: usize = 300;
/// Smoothed waveform levels across the layer (`_waveLevels`).
pub const WAVE_LEVELS: usize = 96;
const METER_FLOOR_DBFS: f32 = -60.0;

fn approach(cur: f32, target: f32, stiffness: f32, dt: f32) -> f32 {
    cur + (target - cur) * (1.0 - (-stiffness.max(0.01) * dt).exp())
}

/// Linear peak to the waveform's -52..-6 dBFS display scale.
fn perceptual(linear: f32) -> f32 {
    if linear > 0.0 {
        ((20.0 * linear.log10() + 52.0) / 46.0).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn meter_fill(dbfs: f32) -> f32 {
    if !dbfs.is_finite() || dbfs <= METER_FLOOR_DBFS {
        0.0
    } else {
        ((dbfs.min(0.0) - METER_FLOOR_DBFS) / -METER_FLOOR_DBFS).clamp(0.0, 1.0)
    }
}

pub struct Levels {
    decay_db_per_sec: f32,
    ring: VecDeque<f32>,
    peak_in: f32,
    rms_in: f32,
    vad_in: bool,
    peak_dbfs: f32,
    held_dbfs: f32,
    peak: f32,
    rms: f32,
    vad: f32,
    energy: f32,
    /// Meter fill, 0..=1 of the track.
    pub live_fill: f32,
    /// Held-peak tick position, 0..=1 of the track.
    pub held_fill: f32,
    /// Speech detected, smoothed: drives the card's opacity.
    pub voice_activity: f32,
    /// Loudness, smoothed: drives the glow and halo.
    pub voice_energy: f32,
    /// Seconds of ticks, for the transcribing ripple and the spinner.
    pub phase: f32,
    wave: [f32; WAVE_LEVELS],
}

impl Levels {
    pub fn new(decay_db_per_sec: f32) -> Levels {
        Levels {
            decay_db_per_sec: if decay_db_per_sec.is_finite() {
                decay_db_per_sec.max(0.0)
            } else {
                6.0
            },
            ring: VecDeque::with_capacity(RING_CAP),
            peak_in: 0.0,
            rms_in: 0.0,
            vad_in: false,
            peak_dbfs: -120.0,
            held_dbfs: -120.0,
            peak: 0.0,
            rms: 0.0,
            vad: 0.0,
            energy: 0.0,
            live_fill: 0.0,
            held_fill: 0.0,
            voice_activity: 0.0,
            voice_energy: 0.0,
            phase: 0.0,
            wave: [0.0; WAVE_LEVELS],
        }
    }

    pub fn reset(&mut self) {
        *self = Levels::new(self.decay_db_per_sec);
    }

    /// One 10 ms frame: its sample range and the daemon's peak dBFS. The
    /// RMS and voice flags are derived the way voxtype-audio-bridge derives
    /// them for the Quickshell OSD.
    pub fn push(&mut self, min: f32, max: f32, wire_dbfs: f32) {
        let peak = min.abs().max(max.abs()).clamp(0.0, 1.0);
        let lin = if wire_dbfs <= -120.0 {
            0.0
        } else {
            10f32.powf(wire_dbfs / 20.0)
        };
        self.peak_in = peak;
        self.rms_in = (lin / std::f32::consts::SQRT_2).clamp(0.0, 1.0);
        self.vad_in = wire_dbfs > -40.0;
        if self.ring.len() == RING_CAP {
            self.ring.pop_front();
        }
        self.ring.push_back(peak);
        let dbfs = if peak > 0.0 {
            20.0 * peak.log10()
        } else {
            -120.0
        };
        self.peak_dbfs = dbfs;
        self.held_dbfs = if dbfs > self.held_dbfs {
            dbfs
        } else {
            (self.held_dbfs - self.decay_db_per_sec * 0.01).max(-120.0)
        };
    }

    fn sample_ring(&self, index: usize, count: usize) -> f32 {
        let len = self.ring.len();
        if len == 0 {
            let breath = 0.5 + 0.5 * ((self.phase + index as f32 * 0.17) * 0.35).sin();
            return 0.010 + breath * 0.006;
        }
        let cap = len.max(RING_CAP) as i64;
        let pad = cap - len as i64;
        let start = (index as i64 * cap / count as i64) - pad;
        let end = ((index as i64 + 1) * cap / count as i64 - pad).max(start + 1);
        let mut loudest = 0.0f32;
        for i in start.max(0)..end.min(len as i64) {
            loudest = loudest.max(self.ring[i as usize]);
        }
        perceptual(loudest)
    }

    /// Advance the smoothing by `dt` seconds. `live`: recording or
    /// streaming; `working`: transcribing.
    pub fn tick(&mut self, dt: f32, live: bool, working: bool) {
        let dt = dt.clamp(0.001, 0.05);
        let (peak_in, rms_in, vad_in, peak_dbfs, held_in) = if live {
            (
                self.peak_in,
                self.rms_in,
                self.vad_in,
                self.peak_dbfs,
                self.held_dbfs,
            )
        } else {
            (0.0, 0.0, false, -120.0, -120.0)
        };
        self.peak = approach(self.peak, peak_in, 14.0, dt);
        self.rms = approach(self.rms, rms_in, 10.0, dt);
        self.vad = approach(self.vad, if vad_in { 1.0 } else { 0.0 }, 8.0, dt);
        self.energy = approach(
            self.energy,
            self.peak.max(self.rms * 1.6).max(self.vad * 0.08),
            7.0,
            dt,
        );
        if live {
            self.live_fill = meter_fill(peak_dbfs)
                .max(self.energy * 0.08)
                .clamp(0.0, 1.0);
            self.held_fill = meter_fill(held_in);
        } else {
            self.live_fill = approach(self.live_fill, 0.0, 10.0, dt);
            self.held_fill = approach(self.held_fill, 0.0, 10.0, dt);
        }
        let raw_voice = (rms_in * 6.0 + peak_in * 0.85).clamp(0.0, 1.0);
        self.voice_energy = approach(self.voice_energy, raw_voice, 18.0, dt);
        self.voice_activity = approach(
            self.voice_activity,
            if vad_in { 1.0 } else { 0.0 },
            25.0,
            dt,
        );
        for i in 0..WAVE_LEVELS {
            let target = if live {
                self.sample_ring(i, WAVE_LEVELS)
            } else if working {
                // A slow travelling ripple that says "working".
                let t = i as f32 / (WAVE_LEVELS - 1) as f32;
                0.10 + 0.22
                    * (0.5 + 0.5 * (self.phase * 3.2 - t * std::f32::consts::PI * 4.0).sin())
                        .powi(2)
            } else {
                0.0
            };
            let k = if working {
                6.0
            } else if target > self.wave[i] {
                30.0
            } else {
                14.0
            };
            self.wave[i] = approach(self.wave[i], target, k, dt);
        }
        self.phase += dt;
    }

    /// The waveform's envelope: half-heights in logical pixels at `n`
    /// evenly spaced points, with 3-tap smoothing, `gain`, and tapered ends.
    pub fn envelope(&self, n: usize, amp: f32, gain: f32) -> Vec<f32> {
        let level_at = |i: usize| {
            let f = i as f32 / (n - 1) as f32 * (WAVE_LEVELS - 1) as f32;
            let lo = f.floor() as usize;
            let hi = (lo + 1).min(WAVE_LEVELS - 1);
            self.wave[lo] * (1.0 - (f - lo as f32)) + self.wave[hi] * (f - lo as f32)
        };
        let raw: Vec<f32> = (0..n).map(level_at).collect();
        (0..n)
            .map(|i| {
                let s =
                    raw[i.saturating_sub(1)] * 0.25 + raw[i] * 0.5 + raw[(i + 1).min(n - 1)] * 0.25;
                let t = i as f32 / (n - 1) as f32;
                let taper = 1f32.min(t * 12.0).min((1.0 - t) * 12.0);
                ((s * gain).clamp(0.0, 1.0) * taper).max(0.02) * amp
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loud_speech_fills_the_meter_and_settles_back() {
        let mut l = Levels::new(6.0);
        for _ in 0..20 {
            l.push(-0.5, 0.5, -6.0);
            l.tick(0.01, true, false);
        }
        assert!(l.live_fill > 0.85, "{}", l.live_fill);
        assert!(l.voice_energy > 0.5 && l.voice_activity > 0.8);
        for _ in 0..200 {
            l.tick(0.01, false, false);
        }
        assert!(l.live_fill < 0.01 && l.voice_energy < 0.01);
    }

    #[test]
    fn envelope_is_tapered_and_never_flat_zero() {
        let mut l = Levels::new(6.0);
        for _ in 0..300 {
            l.push(-0.3, 0.3, -10.0);
            l.tick(0.01, true, false);
        }
        let env = l.envelope(40, 10.0, 1.0);
        assert!(env[0] > 0.0 && env[0] < env[20]);
        assert!(env[20] > 5.0);
    }
}
