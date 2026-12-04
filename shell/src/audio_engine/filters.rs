//! Filters with fixed settings. kira's `Filter` and `EqFilter` work their
//! coefficients out again for every sample in case a setting is gliding, a
//! `tan` and more per sample and filter even over silence. These work them
//! out once per sample rate, then run the same state-variable filter with
//! the same arithmetic, so they sound exactly as kira's would.

use std::f64::consts::PI;

use kira::Frame;
use kira::effect::{Effect, EffectBuilder};
use kira::info::Info;

use crate::numeric::to_f32;

/// What a filter does to the signal, with kira's names for its settings.
#[derive(Clone, Copy, Debug)]
pub(super) enum Shape {
    /// kira's `Filter` in `FilterMode::LowPass` with the mix fully wet.
    LowPass { cutoff_hz: f64, resonance: f64 },
    /// kira's `Filter` in `FilterMode::HighPass` with the mix fully wet.
    HighPass { cutoff_hz: f64, resonance: f64 },
    /// kira's `EqFilter` of `EqFilterKind::HighShelf`.
    HighShelf {
        frequency_hz: f64,
        gain_db: f32,
        q: f64,
    },
}

impl EffectBuilder for Shape {
    type Handle = ();

    fn build(self) -> (Box<dyn Effect>, ()) {
        (Box::new(SteadyFilter::new(self)), ())
    }
}

/// How the filter's outputs combine into the shape's.
#[derive(Clone, Copy, Debug)]
enum Output {
    Low,
    /// The input less the band output times `k` and the low output.
    High {
        k: f32,
    },
    /// The input, band and low outputs, weighted.
    Mixed {
        m0: f32,
        m1: f32,
        m2: f32,
    },
}

#[derive(Clone, Copy, Debug)]
struct Coefficients {
    a1: f32,
    a2: f32,
    a3: f32,
    output: Output,
}

impl Coefficients {
    /// What kira works out for `shape` when a frame lasts `dt` seconds.
    fn of(shape: Shape, dt: f64) -> Self {
        let (g, k, output) = match shape {
            Shape::LowPass {
                cutoff_hz,
                resonance,
            }
            | Shape::HighPass {
                cutoff_hz,
                resonance,
            } => {
                let sample_rate = 1.0 / dt;
                let g = (PI * (cutoff_hz / sample_rate).clamp(0.0001, 0.5)).tan();
                let k = 2.0 - (1.9 * resonance.clamp(0.0, 1.0));
                let output = if matches!(shape, Shape::LowPass { .. }) {
                    Output::Low
                } else {
                    Output::High { k: to_f32(k) }
                };
                (g, k, output)
            }
            Shape::HighShelf {
                frequency_hz,
                gain_db,
                q,
            } => {
                let relative = (frequency_hz * dt).clamp(0.0001, 0.5);
                let a = 10.0f64.powf(f64::from(gain_db) / 40.0);
                let g = (PI * relative).tan() * a.sqrt();
                let k = 1.0 / q.max(0.01);
                let output = Output::Mixed {
                    m0: to_f32(a * a),
                    m1: to_f32(k * (1.0 - a) * a),
                    m2: to_f32(1.0 - a * a),
                };
                (g, k, output)
            }
        };
        let a1 = 1.0 / (1.0 + (g * (g + k)));
        let a2 = g * a1;
        let a3 = g * a2;
        Self {
            a1: to_f32(a1),
            a2: to_f32(a2),
            a3: to_f32(a3),
            output,
        }
    }
}

pub(super) struct SteadyFilter {
    shape: Shape,
    /// The frame length the coefficients were worked out for.
    dt: Option<f64>,
    coefficients: Coefficients,
    ic1eq: Frame,
    ic2eq: Frame,
}

impl SteadyFilter {
    fn new(shape: Shape) -> Self {
        Self {
            shape,
            dt: None,
            coefficients: Coefficients::of(shape, 1.0 / 48_000.0),
            ic1eq: Frame::ZERO,
            ic2eq: Frame::ZERO,
        }
    }
}

impl Effect for SteadyFilter {
    fn process(&mut self, input: &mut [Frame], dt: f64, _info: &Info) {
        if self.dt != Some(dt) {
            self.coefficients = Coefficients::of(self.shape, dt);
            self.dt = Some(dt);
        }
        let Coefficients { a1, a2, a3, output } = self.coefficients;
        for frame in input {
            let v3 = *frame - self.ic2eq;
            let v1 = (self.ic1eq * a1) + (v3 * a2);
            let v2 = self.ic2eq + (self.ic1eq * a2) + (v3 * a3);
            self.ic1eq = (v1 * 2.0) - self.ic1eq;
            self.ic2eq = (v2 * 2.0) - self.ic2eq;
            *frame = match output {
                Output::Low => v2,
                Output::High { k } => *frame - v1 * k - v2,
                Output::Mixed { m0, m1, m2 } => *frame * m0 + v1 * m1 + v2 * m2,
            };
        }
    }
}

#[cfg(test)]
mod tests;
