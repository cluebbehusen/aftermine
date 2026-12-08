//! Records the matches that play behind Home.

use aftermine_kit::build::BuildIdentity;
use aftermine_kit::fights::{self, Fight};
use aftermine_kit::keyframes::{KEYFRAME_EVERY, Keyframes};
use aftermine_kit::playback::Playback;
use aftermine_kit::{runner, save_recording};
use aftermine_sim::{Event, TICKS_PER_SECOND};
use anyhow::{Context, Result};
use chassis::fx::Vec2Fx;
use chassis::grid::TilePos;
use std::path::Path;

/// One map of each team size and free-for-all shape Home shows.
pub const MAPS: [&str; 6] = [
    "highwall",
    "crosswinds",
    "trident-plateau",
    "derelict-belt",
    "crossroads",
    "eight-pits",
];

/// Ticks a scene plays from its checkpoint before Home starts it over: three
/// minutes.
const CLIP: u64 = 3_600;
/// The latest a scene's checkpoint can sit: late enough for matches to field
/// experimentals and fire warheads.
const LATEST: u64 = 28 * KEYFRAME_EVERY;
/// Scrap a second of an experimental firing in view weighs against the scrap
/// destroyed there.
const EXPERIMENTAL_SECOND: u64 = 150;
/// Scrap a warhead launched, landing or stopped in view weighs.
const WARHEAD: u64 = 2_000;

/// Records every scene into `out`. A fixed build label keeps a re-recording
/// byte-identical until the simulation or a bot changes.
pub fn record(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let build = BuildIdentity::default();
    for name in MAPS {
        let mut scenario = runner::load_scenario(&format!("scenarios/{name}.json"))?;
        aftermine_kit::bench::all_bots(&mut scenario);
        let replay = runner::run_scenario(&scenario, LATEST + CLIP, true, Some(&build))?
            .replay
            .context("a recorded run keeps its replay")?;
        let clip = best_clip(&mut Playback::load(replay)?)
            .with_context(|| format!("{name} never reaches a fight"))?;
        let replay = runner::run_scenario(&scenario, clip.start + CLIP, true, Some(&build))?
            .replay
            .context("a recorded run keeps its replay")?;
        let mut playback = Playback::load(replay.clone())?;
        playback.seek(clip.start);
        let keyframes = Keyframes::single(&playback.state)?;
        let path = out.join(format!("{name}.amreplay"));
        save_recording(&path, &replay, &keyframes)?;
        let seconds = clip.start / u64::from(TICKS_PER_SECOND);
        eprintln!(
            "{name}: starts at {}:{:02} with {} scrap lost, {}s of experimentals firing and {} warheads in view, {} KB",
            seconds / 60,
            seconds % 60,
            clip.lost,
            clip.experimental_seconds,
            clip.warheads,
            std::fs::metadata(&path)?.len() / 1024
        );
    }
    Ok(())
}

/// The clip from a keyframe up to [`LATEST`] that shows the most in the view
/// of its start's fiercest fight, which is where Home frames it. Ties go to
/// the earliest, and a clip the match ends during is never chosen.
fn best_clip(playback: &mut Playback) -> Option<Clip> {
    let mut open: Vec<Clip> = Vec::new();
    let mut best: Option<Clip> = None;
    while !playback.at_end() {
        let tick = playback.position();
        if tick.is_multiple_of(KEYFRAME_EVERY)
            && (KEYFRAME_EVERY..=LATEST).contains(&tick)
            && let Some(fight) = fights::fiercest(&playback.state)
        {
            open.push(Clip::new(tick, fight));
        }
        for event in playback.advance(1) {
            for clip in &mut open {
                clip.note(tick, &event);
            }
        }
        if playback.state.result().is_some() {
            break;
        }
        let now = playback.position();
        open.retain(|clip| {
            if now < clip.start + CLIP {
                return true;
            }
            if best.as_ref().is_none_or(|best| clip.score() > best.score()) {
                best = Some(*clip);
            }
            false
        });
    }
    best
}

/// What a view held on one fight shows over a clip.
#[derive(Debug, Clone, Copy)]
struct Clip {
    start: u64,
    fight: Fight,
    /// Scrap destroyed in view.
    lost: u64,
    /// Seconds in which an experimental fired in view.
    experimental_seconds: u64,
    /// The last second counted in `experimental_seconds`.
    last_experimental_second: Option<u64>,
    /// Warheads launched, landing or stopped in view.
    warheads: u64,
}

impl Clip {
    fn new(start: u64, fight: Fight) -> Self {
        Self {
            start,
            fight,
            lost: 0,
            experimental_seconds: 0,
            last_experimental_second: None,
            warheads: 0,
        }
    }

    /// Notes `event`, emitted by tick `tick`.
    fn note(&mut self, tick: u64, event: &Event) {
        match *event {
            Event::UnitDied { kind, pos, .. } => {
                self.lose(pos, u64::from(kind.stats().cost));
            }
            Event::BuildingDestroyed {
                kind, tier, pos, ..
            } => self.lose(pos, u64::from(kind.invested_cost(tier))),
            Event::AttackHit {
                attacker_kind,
                attacker_pos,
                ..
            } if attacker_kind.assembled()
                && self.fight.shows(TilePos::containing(attacker_pos)) =>
            {
                let second = tick / u64::from(TICKS_PER_SECOND);
                if self.last_experimental_second != Some(second) {
                    self.last_experimental_second = Some(second);
                    self.experimental_seconds += 1;
                }
            }
            Event::WarheadLaunched { from: at, .. }
            | Event::WarheadLanded { at, .. }
            | Event::WarheadIntercepted { at, .. }
                if self.fight.shows(TilePos::containing(at)) =>
            {
                self.warheads += 1;
            }
            _ => {}
        }
    }

    fn lose(&mut self, pos: Vec2Fx, scrap: u64) {
        if self.fight.shows(TilePos::containing(pos)) {
            self.lost += scrap;
        }
    }

    fn score(&self) -> u64 {
        self.lost + self.experimental_seconds * EXPERIMENTAL_SECOND + self.warheads * WARHEAD
    }
}

#[cfg(test)]
mod tests;
