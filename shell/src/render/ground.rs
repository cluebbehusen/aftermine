//! The fixed ground: the terrain layers that read the map alone. Terrain never
//! changes during a match, so its art is recorded once, as geometry, and every
//! frame draws that geometry under the camera's one transform; see
//! [`static_ground`]. A pan or zoom never redraws the ground, and nothing in it
//! can step or shake against the rest.
//!
//! Two layers bracket the ground's live overlays. The floor lies under
//! salvage; the raised layer of blockers, pits, slabs and terraces lies over
//! it, so a slab's overhang still covers the scrap at its foot.

use super::{GroundLayout, boulders, pits, terraces, world};
use crate::assets::Sprites;
use crate::numeric;
use aftermine_sim::Scenario;
use aftermine_sim::map::Map;
use chassis::grid::TilePos;
use macroquad::prelude::*;
use std::thread::JoinHandle;

mod static_ground;

pub(crate) use static_ground::GroundShade;

/// Where the ground passes draw, in logical pixels. While the zoom holds
/// still, world `(0, 0)` lands on a whole pixel.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GroundView {
    zoom: f32,
    /// Where world `(0, 0)` lands.
    origin: Vec2,
    /// The world rectangle to cover; the passes draw every tile that can
    /// reach into it.
    lo: Vec2,
    hi: Vec2,
}

impl GroundView {
    /// The camera's view of the ground this frame.
    pub(super) fn live(camera: &crate::camera::Camera) -> Self {
        let exact = camera.to_screen(Vec2::ZERO);
        // A gliding view stays exact. Rounded, the ground hops a whole pixel
        // at a time against a slower true motion, so sharp art like rocks
        // jumps together and drifts back as the zoom creeps to rest.
        let origin = if camera.zooming() {
            exact
        } else {
            exact.round()
        };
        // The screen as drawn, not the camera's world rectangle, which leaves
        // out the rounding, landing nudge and shake that move `origin`.
        Self {
            zoom: camera.zoom,
            origin,
            lo: -origin / camera.zoom,
            hi: (camera.viewport() - origin) / camera.zoom,
        }
    }

    /// Logical pixels per tile.
    pub(super) fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Logical pixels for a world point.
    pub(super) fn to_screen(&self, world: Vec2) -> Vec2 {
        world * self.zoom + self.origin
    }

    /// The world rectangle `[lo, hi]` the view covers.
    pub(super) fn world_rect(&self) -> (Vec2, Vec2) {
        (self.lo, self.hi)
    }

    /// The map tiles the view covers, `[min, max)`.
    pub(super) fn tiles(&self, map: &Map) -> (TilePos, TilePos) {
        (
            TilePos::new(
                numeric::to_i32(self.lo.x.floor()).max(0),
                numeric::to_i32(self.lo.y.floor()).max(0),
            ),
            TilePos::new(
                numeric::to_i32(self.hi.x.ceil()).min(map.width()),
                numeric::to_i32(self.hi.y.ceil()).min(map.height()),
            ),
        )
    }
}

/// What the ground passes draw from: the map's terrain and the layouts built
/// from it, none of which changes during a match.
#[derive(Clone, Copy)]
pub(super) struct Ground<'a> {
    pub(super) map: &'a Map,
    pub(super) scenario: &'a Scenario,
    pub(super) layout: &'a GroundLayout,
    pub(super) grade: super::grade::Grade,
}

impl<'a> Ground<'a> {
    pub(super) fn of(game: &crate::game::Scene<'a>) -> Self {
        Self {
            map: game.state.map(),
            scenario: game.scenario,
            layout: game.ground(),
            grade: super::grade::Grade::of(game.scenario.meta.as_ref().and_then(|meta| meta.theme)),
        }
    }
}

/// The two ground layers, in draw order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Layer {
    /// Ground, washes, grit, dressing and level steps: under salvage.
    Floor,
    /// Blockers, pit drops, slabs and terraces: over salvage, under frames.
    Raised,
}

impl Layer {
    /// Draws this layer's passes into `view`.
    fn draw(self, ground: &Ground<'_>, view: &GroundView, sprites: &Sprites) {
        match self {
            Layer::Floor => world::draw_floor(ground, view, sprites),
            Layer::Raised => {
                let layout = ground.layout;
                let grade = ground.grade;
                world::draw_blockers(view, sprites, &layout.blockers, grade);
                pits::draw_pits(ground.map, view, &layout.pits, grade);
                boulders::draw_boulders(view, sprites, &layout.slabs, grade);
                terraces::draw_terraces(ground.map, view, &layout.terraces, grade);
            }
        }
    }

    /// The world rectangle this layer can draw in.
    fn extent(self, map: &Map) -> (Vec2, Vec2) {
        let size = vec2(map.width() as f32, map.height() as f32);
        match self {
            Layer::Floor => (Vec2::ZERO, size),
            Layer::Raised => {
                let margin = Vec2::splat(terraces::MARGIN as f32);
                (-margin, size + margin)
            }
        }
    }
}

/// The ground of one match, kept by its presentation. Created empty: the
/// first frame that draws the match records the ground and hands the rest of
/// the build to a worker, so headless sessions never touch the GPU. Until the
/// worker is done, and should the build fail, the passes draw straight to the
/// screen.
#[derive(Default)]
pub(crate) struct GroundCache {
    build: Build,
}

#[derive(Default)]
enum Build {
    #[default]
    Unbuilt,
    Building(JoinHandle<anyhow::Result<static_ground::Built>>),
    Ready(static_ground::StaticGround),
    Failed,
}

impl GroundCache {
    /// Whether the ground holds GPU resources, or a build that will.
    pub(crate) fn holds_textures(&self) -> bool {
        matches!(self.build, Build::Building(_) | Build::Ready(_))
    }

    /// Starts the build on the first frame, and puts it on the GPU on the
    /// frame the worker finishes.
    pub(super) fn prepare(&mut self, ground: &Ground<'_>, sprites: &Sprites) {
        self.build = match std::mem::take(&mut self.build) {
            Build::Unbuilt => match static_ground::start(ground, sprites) {
                Ok(handle) => Build::Building(handle),
                Err(error) => failed(&error),
            },
            Build::Building(handle) if handle.is_finished() => match handle.join() {
                Ok(Ok(built)) => Build::Ready(static_ground::StaticGround::upload(built)),
                Ok(Err(error)) => failed(&error),
                Err(_) => failed(&anyhow::anyhow!("the ground build panicked")),
            },
            build => build,
        };
    }

    /// Draws `layer` from the built ground, or straight to the screen before
    /// it is ready.
    pub(super) fn draw(
        &self,
        layer: Layer,
        ground: &Ground<'_>,
        view: &GroundView,
        sprites: &Sprites,
    ) {
        match &self.build {
            Build::Ready(built) => built.draw(layer, view, sprites.ground_shade()),
            _ => layer.draw(ground, view, sprites),
        }
    }
}

fn failed(error: &anyhow::Error) -> Build {
    eprintln!("the ground draws straight to the screen: {error:#}");
    Build::Failed
}

#[cfg(test)]
mod tests;
