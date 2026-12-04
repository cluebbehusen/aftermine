use super::*;
use kira::Decibels;
use kira::effect::eq_filter::{EqFilterBuilder, EqFilterKind};
use kira::effect::filter::{FilterBuilder, FilterMode};
use kira::info::MockInfoBuilder;

/// Tones over noise, with a stretch of silence and a hit far past full
/// scale, so each filter's state carries across many chunks.
fn signal(frames: usize, rate: u32) -> Vec<Frame> {
    let mut noise = 0x2545_f491_u32;
    (0..frames)
        .map(|index| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = f64::from(noise >> 8) / f64::from(1_u32 << 24) - 0.5;
            let t = index as f64 / f64::from(rate);
            let tone = 0.5 * (std::f64::consts::TAU * 220.0 * t).sin()
                + 0.2 * (std::f64::consts::TAU * 9_000.0 * t).sin();
            let gate = if (2_000..3_000).contains(&index) {
                0.0
            } else {
                1.0
            };
            let hit = if index == 4_000 { 8.0 } else { 0.0 };
            let left = to_f32(gate * (tone + 0.3 * hiss) + hit);
            Frame::new(left, -0.5 * left + to_f32(0.1 * hiss))
        })
        .collect()
}

fn run(effect: &mut dyn Effect, input: &[Frame], rate: u32) -> Vec<Frame> {
    let info = MockInfoBuilder::new().build();
    let dt = 1.0 / f64::from(rate);
    let mut output = input.to_vec();
    for chunk in output.chunks_mut(128) {
        effect.on_start_processing();
        effect.process(chunk, dt, &info);
    }
    output
}

#[test]
fn each_shape_sounds_exactly_as_the_kira_filter_it_stands_for() {
    let shapes = [
        Shape::HighPass {
            cutoff_hz: 40.0,
            resonance: 0.0,
        },
        Shape::LowPass {
            cutoff_hz: 3_000.0,
            resonance: 0.3,
        },
        Shape::LowPass {
            cutoff_hz: 7_000.0,
            resonance: 0.3,
        },
        Shape::LowPass {
            cutoff_hz: 30_000.0,
            resonance: 1.5,
        },
        Shape::HighShelf {
            frequency_hz: 2_500.0,
            gain_db: -4.0,
            q: 0.7,
        },
        Shape::HighShelf {
            frequency_hz: 100.0,
            gain_db: 6.0,
            q: 0.0,
        },
    ];
    for rate in [48_000, 44_100] {
        let input = signal(10_000, rate);
        for shape in shapes {
            let mut kira = match shape {
                Shape::LowPass {
                    cutoff_hz,
                    resonance,
                } => kira_filter(FilterMode::LowPass, cutoff_hz, resonance),
                Shape::HighPass {
                    cutoff_hz,
                    resonance,
                } => kira_filter(FilterMode::HighPass, cutoff_hz, resonance),
                Shape::HighShelf {
                    frequency_hz,
                    gain_db,
                    q,
                } => {
                    EqFilterBuilder::new(
                        EqFilterKind::HighShelf,
                        frequency_hz,
                        Decibels(gain_db),
                        q,
                    )
                    .build()
                    .0
                }
            };
            let (mut steady, ()) = shape.build();
            let expected = run(kira.as_mut(), &input, rate);
            let actual = run(steady.as_mut(), &input, rate);
            for (index, (expected, actual)) in expected.iter().zip(&actual).enumerate() {
                assert!(
                    expected.left == actual.left && expected.right == actual.right,
                    "{shape:?} at {rate} Hz, frame {index}: kira {expected:?}, steady {actual:?}"
                );
            }
        }
    }
}

fn kira_filter(mode: FilterMode, cutoff_hz: f64, resonance: f64) -> Box<dyn Effect> {
    FilterBuilder::new()
        .mode(mode)
        .cutoff(cutoff_hz)
        .resonance(resonance)
        .build()
        .0
}
