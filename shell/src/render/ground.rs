//! The fixed ground: the terrain layers that read the map alone. Terrain never
//! changes during a match, so these layers are baked into textures a chunk at a
//! time and the frame draws the textures.
//!
//! A zoom never redraws the ground. It stretches the chunks it started from, over
//! a low-resolution image of the whole map for ground they do not hold, while
//! fresh chunks bake for where it will land, and those go on show as soon as they
//! are ready, with the view still moving to hide the change. Images cannot move
//! against themselves, so nothing in the ground steps or shakes.
//!
//! Two layers bracket the ground's live overlays. The floor lies under
//! salvage; the raised layer of blockers, pits, slabs and terraces lies over
//! it, so a slab's overhang still covers the scrap at its foot. Chunks hold
//! premultiplied color, which composites onto the frame as the passes
//! themselves would have blended there.

use super::{GroundLayout, boulders, pits, terraces, world};
use crate::assets::Sprites;
use crate::numeric;
use aftermine_sim::Scenario;
use aftermine_sim::map::{Map, Terrain};
use chassis::grid::TilePos;
use macroquad::prelude::*;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Logical pixels on a side of one chunk. Chunks are a fixed size on screen,
/// so the cache holds about a screen of them per layer at any zoom.
const CHUNK: f32 = 256.0;
/// Time a frame spends baking before it leaves the rest to the next frames.
/// Chunks of the view still missing draw straight to the screen meanwhile.
const BAKE_BUDGET: Duration = Duration::from_millis(3);
/// Most chunks baked in one frame. [`BAKE_BUDGET`] counts the CPU's time
/// and, for chunks of a settled view, handing each bake to the graphics
/// driver, which costs a slow device more than drawing it; each bake also
/// queues a GPU pass over a whole chunk.
const BAKES_PER_FRAME: usize = 12;
/// Most fresh chunks baked in one frame behind the stretched ones on show.
/// The frame is not waiting on them, so the work can spread out, but a zoom
/// rests on stretched chunks until they are all ready.
const FRESH_BAKES_PER_FRAME: usize = 4;
/// Most chunks of the ring around a settled view baked in one frame. The
/// ring only guesses where a pan goes next, and at one a frame it still
/// keeps ahead of a pan's new rows and columns.
const RING_BAKES_PER_FRAME: usize = 1;
/// Tiles past a chunk's edge whose art can still reach into it: dressing,
/// pit relief and wear marks overhang their tile by less than one. Slabs reach
/// further and pad their own window.
const REACH: f32 = 1.0;
/// Tiles the whole-map bake queues before handing them to the GPU: about what
/// a chunk holds at the widest zoom, so the bake never sets how large
/// macroquad's batch buffers grow. Each hand-over keeps some graphics driver
/// memory of its own, so handing over more often costs more than it saves.
const FLUSH_TILES: u32 = 1024;

/// Where the ground passes draw, in logical pixels: the screen, or one chunk
/// of the cache. While the zoom holds still, world `(0, 0)` lands on a whole
/// pixel, so ground drawn straight to the screen floors to the same pixels as a
/// chunk baked at the same zoom and moved into place.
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
    /// The camera's view of the ground once its zoom glide comes to rest.
    fn landing(camera: &crate::camera::Camera) -> Self {
        let (zoom, origin) = camera.landing();
        Self {
            zoom,
            origin,
            lo: -origin / zoom,
            hi: (camera.viewport() - origin) / zoom,
        }
    }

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

    /// The view baked into `chunk` at `zoom`.
    fn chunk(zoom: f32, chunk: (i32, i32)) -> Self {
        let corner = vec2(chunk.0 as f32, chunk.1 as f32) * CHUNK;
        Self {
            zoom,
            origin: -corner,
            lo: corner / zoom - Vec2::splat(REACH),
            hi: (corner + Vec2::splat(CHUNK)) / zoom + Vec2::splat(REACH),
        }
    }

    /// The part of `self` that `block` covers, covering every tile a bake of
    /// any chunk in it would.
    fn block(&self, block: Block) -> Self {
        let corner = |(x, y): (i32, i32)| vec2(x as f32, y as f32) * CHUNK;
        Self {
            zoom: self.zoom,
            origin: self.origin,
            lo: corner(block.lo) / self.zoom - Vec2::splat(REACH),
            hi: corner((block.hi.0 + 1, block.hi.1 + 1)) / self.zoom + Vec2::splat(REACH),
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

/// When a ground pass hands its queued draws to the GPU. macroquad keeps its
/// batch buffers as large as the most it has queued at once, for the life of
/// the app, so the whole map drawn as one batch would keep that much memory
/// for nothing. Handing draws over midway keeps their order, so the pixels do
/// not change.
pub(super) struct Flush<'a> {
    /// Submits what is queued; `None` leaves the batch whole.
    submit: Option<&'a dyn Fn()>,
    tiles: u32,
}

impl<'a> Flush<'a> {
    /// For a chunk or the screen, no more than a frame queues anyway.
    pub(super) fn never() -> Self {
        Self {
            submit: None,
            tiles: 0,
        }
    }

    /// Submits every [`FLUSH_TILES`] tiles.
    fn in_pieces(submit: &'a dyn Fn()) -> Self {
        Self {
            submit: Some(submit),
            tiles: 0,
        }
    }

    /// Counts a tile or placed piece a pass has drawn.
    pub(super) fn tile(&mut self) {
        let Some(submit) = self.submit else {
            return;
        };
        self.tiles += 1;
        if self.tiles == FLUSH_TILES {
            self.tiles = 0;
            submit();
        }
    }
}

/// The two baked layers, in draw order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Layer {
    /// Ground, washes, grit, dressing and level steps: under salvage.
    Floor,
    /// Blockers, pit drops, slabs and terraces: over salvage, under frames.
    Raised,
}

impl Layer {
    /// Draws this layer's passes into `view`.
    fn draw(self, ground: &Ground<'_>, view: &GroundView, sprites: &Sprites, flush: &mut Flush) {
        match self {
            Layer::Floor => world::draw_floor(ground, view, sprites, flush),
            Layer::Raised => {
                let layout = ground.layout;
                let grade = ground.grade;
                world::draw_blockers(view, sprites, &layout.blockers, grade, flush);
                pits::draw_pits(ground.map, view, &layout.pits, grade, flush);
                boulders::draw_boulders(view, sprites, &layout.slabs, grade, flush);
                terraces::draw_terraces(ground.map, view, &layout.terraces, grade, flush);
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

type ChunkKey = (Layer, i32, i32);

/// The columns and rows `[x0, x1) × [y0, y1)` of the chunks `side` logical
/// pixels across that hold the rectangle `lo` to `hi`, in logical pixels from
/// world `(0, 0)`.
fn chunk_span(lo: Vec2, hi: Vec2, side: f32) -> (i32, i32, i32, i32) {
    let first = (lo / side).floor();
    let last = (hi / side).ceil();
    (
        numeric::to_i32(first.x),
        numeric::to_i32(first.y),
        numeric::to_i32(last.x),
        numeric::to_i32(last.y),
    )
}

/// The span of the chunks of a layer's `extent` (world) that a screen of
/// `viewport` logical pixels shows through `view`, with a chunk `side` logical
/// pixels across.
fn span_in_view(
    view: &GroundView,
    viewport: Vec2,
    extent: (Vec2, Vec2),
    side: f32,
) -> (i32, i32, i32, i32) {
    let lo = (-view.origin).max(extent.0 * view.zoom);
    let hi = (viewport - view.origin).min(extent.1 * view.zoom);
    chunk_span(lo, hi, side)
}

/// The chunks of [`span_in_view`].
fn chunks_in_view(
    view: &GroundView,
    viewport: Vec2,
    extent: (Vec2, Vec2),
    side: f32,
) -> impl Iterator<Item = (i32, i32)> {
    let (x0, y0, x1, y1) = span_in_view(view, viewport, extent, side);
    (y0..y1).flat_map(move |y| (x0..x1).map(move |x| (x, y)))
}

/// The chunks of a layer's `extent` in the ring just outside those
/// [`chunks_in_view`] gives, where a pan reaches next.
fn chunks_around(
    view: &GroundView,
    viewport: Vec2,
    extent: (Vec2, Vec2),
    side: f32,
) -> impl Iterator<Item = (i32, i32)> {
    let (x0, y0, x1, y1) = span_in_view(view, viewport, extent, side);
    let (ex0, ey0, ex1, ey1) = chunk_span(extent.0 * view.zoom, extent.1 * view.zoom, side);
    let (rx0, ry0, rx1, ry1) = if x0 < x1 && y0 < y1 {
        (
            (x0 - 1).max(ex0),
            (y0 - 1).max(ey0),
            (x1 + 1).min(ex1),
            (y1 + 1).min(ey1),
        )
    } else {
        (0, 0, 0, 0)
    };
    (ry0..ry1)
        .flat_map(move |y| (rx0..rx1).map(move |x| (x, y)))
        .filter(move |(x, y)| !((x0..x1).contains(x) && (y0..y1).contains(y)))
}

/// The chunks `chunks` gives for each layer's extent, both layers together.
fn of_both_layers<I: Iterator<Item = (i32, i32)>>(
    map: &Map,
    chunks: impl Fn((Vec2, Vec2)) -> I,
) -> Vec<ChunkKey> {
    [Layer::Floor, Layer::Raised]
        .into_iter()
        .flat_map(|layer| chunks(layer.extent(map)).map(move |(x, y)| (layer, x, y)))
        .collect()
}

/// The chunks of both layers that `view` shows.
fn chunks_of_view(map: &Map, view: &GroundView, viewport: Vec2, side: f32) -> Vec<ChunkKey> {
    of_both_layers(map, |extent| chunks_in_view(view, viewport, extent, side))
}

/// The chunks of both layers in the ring around those `view` shows.
fn chunks_around_view(map: &Map, view: &GroundView, viewport: Vec2, side: f32) -> Vec<ChunkKey> {
    of_both_layers(map, |extent| chunks_around(view, viewport, extent, side))
}

/// Puts first the chunks of `ring` the view heads for, its camera having moved
/// `heading` logical pixels since the last frame. A still view keeps their
/// order.
fn ahead_first(ring: &mut [ChunkKey], view: &GroundView, viewport: Vec2, heading: Vec2) {
    let lead = |&(_, x, y): &ChunkKey| {
        let center = view.origin + (vec2(x as f32, y as f32) + 0.5) * CHUNK - viewport * 0.5;
        center.dot(heading)
    };
    // Not `total_cmp`, which would order the signed zeros of a still view.
    ring.sort_by(|a, b| {
        lead(b)
            .partial_cmp(&lead(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// How many chunks the cache keeps for a view of `view` chunks with `ring`
/// around it: those, and half again the view's, so panning back finds them.
fn keep(view: usize, ring: usize) -> usize {
    view + ring + view / 2
}

/// The screen rectangle `[lo, hi)` of chunk `(x, y)`. Neighbors compute their
/// shared edge identically, so stretched chunks leave no seams, and it stays
/// exact so no chunk steps against the next.
fn chunk_on_screen(view: &GroundView, (x, y): (i32, i32), side: f32) -> (Vec2, Vec2) {
    let corner = |x: i32, y: i32| view.origin + vec2(x as f32, y as f32) * side;
    (corner(x, y), corner(x + 1, y + 1))
}

/// The parts of the rectangle `whole` outside `covered`.
fn parts_outside(whole: (Vec2, Vec2), covered: (Vec2, Vec2)) -> Vec<(Vec2, Vec2)> {
    let (lo, hi) = whole;
    let (c_lo, c_hi) = covered;
    if c_hi.x <= lo.x || c_hi.y <= lo.y || c_lo.x >= hi.x || c_lo.y >= hi.y {
        return vec![whole];
    }
    let (top, bottom) = (c_lo.y.max(lo.y), c_hi.y.min(hi.y));
    [
        (lo, vec2(hi.x, top)),
        (vec2(lo.x, bottom), hi),
        (vec2(lo.x, top), vec2(c_lo.x.min(hi.x), bottom)),
        (vec2(c_hi.x.max(lo.x), top), vec2(hi.x, bottom)),
    ]
    .into_iter()
    .filter(|(a, b)| a.x < b.x && a.y < b.y)
    .collect()
}

/// The parts of the rectangle `whole` that none of `covered` reach. Images on
/// show never overlap, so their translucent edges blend once, as they baked.
fn uncovered_parts(whole: (Vec2, Vec2), covered: &[(Vec2, Vec2)]) -> Vec<(Vec2, Vec2)> {
    covered.iter().fold(vec![whole], |parts, &rect| {
        parts
            .into_iter()
            .flat_map(|part| parts_outside(part, rect))
            .collect()
    })
}

/// Whether fresh chunks of on-screen size `fresh` look sharper than chunks of
/// size `chunks`: whichever is resampled least.
fn fresh_goes_on_top(chunks: f32, fresh: f32) -> bool {
    (fresh / CHUNK).ln().abs() <= (chunks / CHUNK).ln().abs()
}

/// Whether nothing raised can reach into the chunk `view` bakes: every tile
/// that can is open floor inside the map.
fn raised_is_empty(map: &Map, view: &GroundView) -> bool {
    let (lo, hi) = view.world_rect();
    let reach = Vec2::splat(boulders::DRAW_PAD as f32);
    let (lo, hi) = (lo - reach, hi + reach);
    let (x0, y0) = (numeric::to_i32(lo.x.floor()), numeric::to_i32(lo.y.floor()));
    let (x1, y1) = (numeric::to_i32(hi.x.ceil()), numeric::to_i32(hi.y.ceil()));
    (y0..y1).all(|y| {
        (x0..x1).all(|x| {
            map.tile(TilePos::new(x, y))
                .is_some_and(|tile| matches!(tile.terrain, Terrain::Ground | Terrain::Cliff))
        })
    })
}

/// The `count` least recently used of `chunks`, oldest first.
fn stalest(chunks: &BTreeMap<ChunkKey, Chunk>, count: usize) -> Vec<ChunkKey> {
    let mut by_use: Vec<(u64, ChunkKey)> = chunks.iter().map(|(&key, c)| (c.used, key)).collect();
    by_use.sort_unstable();
    by_use.into_iter().take(count).map(|(_, key)| key).collect()
}

/// Whether a frame that has baked `baked` chunks over `spent` may bake
/// another: the first always, so the cache keeps filling however slow a bake
/// runs, then more while both the count and the time allow.
fn may_bake(baked: usize, cap: usize, spent: Duration) -> bool {
    baked == 0 || (baked < cap && spent < BAKE_BUDGET)
}

/// One frame's share of bakes, timed from the first.
struct Allowance {
    cap: usize,
    started: Instant,
    baked: usize,
    /// Whether each bake goes to the graphics driver before the next is
    /// allowed, so the time counted includes the driver's share.
    submits: bool,
}

impl Allowance {
    /// An allowance that counts only the time spent drawing bakes.
    fn new(cap: usize) -> Self {
        Self {
            cap,
            started: Instant::now(),
            baked: 0,
            submits: false,
        }
    }

    /// An allowance that also counts handing each bake to the driver.
    fn submitting(cap: usize) -> Self {
        Self {
            submits: true,
            ..Self::new(cap)
        }
    }

    /// Narrows what is left of the allowance to the ring's share.
    fn narrow_to_ring(&mut self) {
        self.cap = self.cap.min(RING_BAKES_PER_FRAME);
    }

    /// Whether one more bake fits, counting it if it does.
    fn take(&mut self) -> bool {
        let fits = may_bake(self.baked, self.cap, self.started.elapsed());
        if fits {
            self.baked += 1;
        }
        fits
    }
}

/// A rectangle of chunks, `lo` to `hi` inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Block {
    lo: (i32, i32),
    hi: (i32, i32),
}

impl Block {
    /// The smallest block holding every one of `chunks`.
    fn around(chunks: impl IntoIterator<Item = (i32, i32)>) -> Option<Self> {
        chunks
            .into_iter()
            .fold(None, |block: Option<Self>, (x, y)| {
                Some(block.map_or(
                    Self {
                        lo: (x, y),
                        hi: (x, y),
                    },
                    |block| Self {
                        lo: (block.lo.0.min(x), block.lo.1.min(y)),
                        hi: (block.hi.0.max(x), block.hi.1.max(y)),
                    },
                ))
            })
    }

    fn holds(self, (x, y): (i32, i32)) -> bool {
        (self.lo.0..=self.hi.0).contains(&x) && (self.lo.1..=self.hi.1).contains(&y)
    }
}

struct Chunk {
    /// `None` when nothing in the layer reaches the chunk.
    target: Option<RenderTarget>,
    /// The frame that last drew it.
    used: u64,
}

/// A set of chunks on screen.
struct ChunkGrid {
    keys: Vec<ChunkKey>,
    /// Logical pixels a chunk covers on screen.
    side: f32,
}

/// How a frame draws its ground from the cache: the chunks on show, any
/// fresh ones and the whole-map image behind them, and the chunks on show that
/// draw straight to the screen until they bake.
struct Showing {
    chunks: ChunkGrid,
    /// Fresh chunks for where the zoom will land, once they are all ready.
    fresh: Option<ChunkGrid>,
    fresh_on_top: bool,
    /// Whether the whole-map image fills in what the chunks do not cover.
    overview: bool,
    /// Chunks of `chunks` not baked yet, which draw straight to the screen in
    /// [`Self::straight`]'s blocks.
    unbaked: Vec<ChunkKey>,
}

impl Showing {
    fn settled(keys: Vec<ChunkKey>, unbaked: Vec<ChunkKey>) -> Self {
        Self {
            chunks: ChunkGrid { keys, side: CHUNK },
            fresh: None,
            fresh_on_top: false,
            overview: false,
            unbaked,
        }
    }

    /// The blocks of `layer` that draw straight to the screen: one per row of
    /// its unbaked chunks, so a row and a column left by a diagonal pan draw
    /// as themselves and not the whole view around them.
    fn straight(&self, layer: Layer) -> Vec<Block> {
        let unbaked: Vec<(i32, i32)> = self
            .unbaked
            .iter()
            .filter(|key| key.0 == layer)
            .map(|&(_, x, y)| (x, y))
            .collect();
        let rows: std::collections::BTreeSet<i32> = unbaked.iter().map(|&(_, y)| y).collect();
        rows.into_iter()
            .filter_map(|row| Block::around(unbaked.iter().copied().filter(|&(_, y)| y == row)))
            .collect()
    }
}

/// The whole map baked small, one image per layer, for ground a zoom out reveals
/// before fresh chunks are ready.
struct Overview {
    dpi: f32,
    floor: RenderTarget,
    raised: RenderTarget,
}

/// The shaders the cache bakes and composites with. They live as long as the
/// sprites: macroquad deletes a material's pipeline as soon as it drops, even
/// under draws still queued for the frame.
pub(crate) struct GroundBlend {
    /// Draws the passes into a chunk as premultiplied color.
    bake: Material,
    /// Draws a chunk onto the frame.
    composite: Material,
    /// Draws the passes straight to the screen as macroquad's own sprite
    /// shader would, inside the logical rectangle `Clip` alone.
    clipped: Material,
}

/// The baked ground, kept by the presentation for its match. Created empty;
/// the first settled frame makes its textures, so headless sessions never
/// touch the GPU.
#[derive(Default)]
pub(crate) struct GroundCache {
    /// The zoom the chunks hold, and the display scale their textures fit.
    scale: Option<(f32, f32)>,
    chunks: BTreeMap<ChunkKey, Chunk>,
    /// Textures of dropped chunks, reused by later bakes at the same display
    /// scale.
    spare: Vec<RenderTarget>,
    frame: u64,
    /// How this frame draws its ground from the cache; `None` draws all of it
    /// straight to the screen.
    showing: Option<Showing>,
    /// Fresh chunks baking behind the ones on show, for the zoom in `next_zoom`.
    next: BTreeMap<ChunkKey, Chunk>,
    next_zoom: Option<f32>,
    /// Whether `next` holds all it needs.
    next_ready: bool,
    /// The zoom a glide was headed for last frame. While it keeps changing,
    /// fresh chunks would be stale before they finish.
    last_target: Option<f32>,
    /// Where world `(0, 0)` landed on the last settled frame, to tell which
    /// way a pan heads.
    last_origin: Option<Vec2>,
    /// Whether `chunks` sample smoothly, for stretching. Held still at their
    /// own zoom they sample exactly, which stays sharp at fractional DPI.
    smooth: bool,
    overview: Option<Box<Overview>>,
}

impl GroundCache {
    /// Whether any baked texture is held.
    pub(crate) fn holds_textures(&self) -> bool {
        !self.chunks.is_empty()
            || !self.next.is_empty()
            || !self.spare.is_empty()
            || self.overview.is_some()
    }

    /// Readies the chunks this frame shows, baking what is missing within the
    /// frame's allowance; the rest draws straight to the screen. A frame whose
    /// chunks are all baked spends what is left of it on the ring around them,
    /// where a pan reaches next. While the zoom moves, or has landed past the
    /// chunks, those stretch to fit while fresh ones bake. Before any chunks
    /// exist, the frame draws its ground straight to the screen.
    pub(super) fn prepare(
        &mut self,
        ground: &Ground<'_>,
        view: &GroundView,
        camera: &crate::camera::Camera,
        sprites: &Sprites,
    ) {
        let dpi = screen_dpi_scale();
        let viewport = camera.viewport();
        self.showing = None;
        let last_origin = self.last_origin.take();
        if self.overview.as_ref().is_none_or(|map| map.dpi != dpi) {
            self.overview = Some(Box::new(bake_overview(ground, sprites, dpi)));
        }
        let moving = camera.zooming();
        let same_dpi = self.scale.is_some_and(|(_, baked)| baked == dpi);
        if moving && !same_dpi {
            return;
        }
        if same_dpi && (moving || self.scale != Some((view.zoom, dpi))) {
            self.showing = Some(self.show_between(ground, view, camera, sprites, dpi));
            return;
        }
        self.last_target = None;
        self.recycle_next();
        self.set_smooth(false);
        if self.scale != Some((view.zoom, dpi)) {
            self.spare.clear();
            self.chunks.clear();
            self.scale = Some((view.zoom, dpi));
        }
        self.frame += 1;
        let wanted = chunks_of_view(ground.map, view, viewport, CHUNK);
        let ring = chunks_around_view(ground.map, view, viewport, CHUNK);
        let mut missing: Vec<ChunkKey> = wanted
            .iter()
            .copied()
            .filter(|key| !self.chunks.contains_key(key))
            .collect();
        let mut allowance = Allowance::submitting(BAKES_PER_FRAME);
        let baked = self.bake(
            ground,
            sprites,
            (view.zoom, dpi),
            FilterMode::Nearest,
            &missing,
            &mut allowance,
        );
        let unbaked = missing.split_off(baked.len());
        self.chunks.extend(baked);
        if unbaked.is_empty() {
            allowance.narrow_to_ring();
            let mut ahead: Vec<ChunkKey> = ring
                .iter()
                .copied()
                .filter(|key| !self.chunks.contains_key(key))
                .collect();
            let heading = last_origin.map_or(Vec2::ZERO, |last| last - view.origin);
            ahead_first(&mut ahead, view, viewport, heading);
            let baked = self.bake(
                ground,
                sprites,
                (view.zoom, dpi),
                FilterMode::Nearest,
                &ahead,
                &mut allowance,
            );
            self.chunks.extend(baked);
        }
        self.last_origin = Some(view.origin);
        self.stamp(wanted.iter().chain(&ring));
        self.retire_beyond(keep(wanted.len(), ring.len()));
        // Enough to bake a whole fresh view behind the one on show.
        self.spare.truncate(wanted.len());
        self.showing = Some(Showing::settled(wanted, unbaked));
    }

    /// Marks `keys` drawn this frame, or as good as.
    fn stamp<'k>(&mut self, keys: impl Iterator<Item = &'k ChunkKey>) {
        for key in keys {
            if let Some(chunk) = self.chunks.get_mut(key) {
                chunk.used = self.frame;
            }
        }
    }

    /// Retires the least recently used chunks past `keep`, keeping their
    /// textures for later bakes.
    fn retire_beyond(&mut self, keep: usize) {
        if self.chunks.len() <= keep {
            return;
        }
        for key in stalest(&self.chunks, self.chunks.len() - keep) {
            if let Some(target) = self.chunks.remove(&key).and_then(|chunk| chunk.target) {
                self.spare.push(target);
            }
        }
    }

    /// What a frame shows while the zoom moves, or has landed past the chunks,
    /// baking ahead for where it will land.
    fn show_between(
        &mut self,
        ground: &Ground<'_>,
        view: &GroundView,
        camera: &crate::camera::Camera,
        sprites: &Sprites,
        dpi: f32,
    ) -> Showing {
        let viewport = camera.viewport();
        let moving = camera.zooming();
        let landing = GroundView::landing(camera);
        let held = !moving || self.last_target == Some(landing.zoom);
        self.last_target = moving.then_some(landing.zoom);
        // A target on the move leaves ready chunks behind, yet they are still
        // closer to the view than the ones on show.
        if !held
            && self.next_ready
            && let Some(zoom) = self.next_zoom
        {
            self.promote_next(zoom, dpi);
        }
        self.set_smooth(true);
        let mut fresh = None;
        if self.scale.is_some_and(|(zoom, _)| zoom == landing.zoom) {
            self.recycle_next();
        } else if held && let Some(keys) = self.bake_next(ground, &landing, viewport, sprites, dpi)
        {
            if !moving {
                self.promote_next(view.zoom, dpi);
                return Showing::settled(keys, Vec::new());
            }
            fresh = Some(ChunkGrid {
                keys,
                side: CHUNK * view.zoom / landing.zoom,
            });
        }
        let chunks = self.on_hand(ground.map, view, viewport);
        let fresh_on_top = fresh
            .as_ref()
            .is_some_and(|grid| fresh_goes_on_top(chunks.side, grid.side));
        Showing {
            chunks,
            fresh,
            fresh_on_top,
            overview: true,
            unbaked: Vec::new(),
        }
    }

    /// The chunks on hand that `view` shows, stretched to fit it.
    fn on_hand(&self, map: &Map, view: &GroundView, viewport: Vec2) -> ChunkGrid {
        let baked = self.scale.map_or(view.zoom, |(zoom, _)| zoom);
        let side = CHUNK * view.zoom / baked;
        let keys = chunks_of_view(map, view, viewport, side)
            .into_iter()
            .filter(|key| self.chunks.contains_key(key))
            .collect();
        ChunkGrid { keys, side }
    }

    /// Bakes this frame's share of the fresh chunks for `view`, and returns the
    /// ones it shows once they are all ready.
    fn bake_next(
        &mut self,
        ground: &Ground<'_>,
        view: &GroundView,
        viewport: Vec2,
        sprites: &Sprites,
        dpi: f32,
    ) -> Option<Vec<ChunkKey>> {
        if self.next_zoom != Some(view.zoom) {
            self.recycle_next();
            self.next_zoom = Some(view.zoom);
        }
        self.frame += 1;
        let wanted = chunks_of_view(ground.map, view, viewport, CHUNK);
        let missing: Vec<ChunkKey> = wanted
            .iter()
            .copied()
            .filter(|key| !self.next.contains_key(key))
            .collect();
        let baked = self.bake(
            ground,
            sprites,
            (view.zoom, dpi),
            FilterMode::Linear,
            &missing,
            &mut Allowance::new(FRESH_BAKES_PER_FRAME),
        );
        self.next_ready = baked.len() == missing.len();
        self.next.extend(baked);
        self.next_ready.then_some(wanted)
    }

    /// Puts the fresh chunks on show and frees the ones they replace.
    fn promote_next(&mut self, zoom: f32, dpi: f32) {
        let retired = std::mem::replace(&mut self.chunks, std::mem::take(&mut self.next));
        self.spare
            .extend(retired.into_values().filter_map(|chunk| chunk.target));
        self.scale = Some((zoom, dpi));
        self.next_zoom = None;
        self.next_ready = false;
        // Baked to stretch; they now hold still at their own zoom.
        self.smooth = true;
        self.set_smooth(false);
    }

    /// Abandons any fresh chunks, keeping their textures for later bakes.
    fn recycle_next(&mut self) {
        self.next_zoom = None;
        self.next_ready = false;
        self.spare.extend(
            std::mem::take(&mut self.next)
                .into_values()
                .filter_map(|chunk| chunk.target),
        );
    }

    fn set_smooth(&mut self, smooth: bool) {
        if self.smooth == smooth {
            return;
        }
        self.smooth = smooth;
        let filter = if smooth {
            FilterMode::Linear
        } else {
            FilterMode::Nearest
        };
        for target in self
            .chunks
            .values()
            .filter_map(|chunk| chunk.target.as_ref())
        {
            target.texture.set_filter(filter);
        }
    }

    /// Draws `layer` for this frame: from the images [`Self::prepare`] readied,
    /// otherwise straight to the screen.
    pub(super) fn draw(
        &self,
        layer: Layer,
        ground: &Ground<'_>,
        view: &GroundView,
        sprites: &Sprites,
    ) {
        let Some(showing) = &self.showing else {
            layer.draw(ground, view, sprites, &mut Flush::never());
            return;
        };
        let straight = showing.straight(layer);
        let drawn_straight =
            |key: &ChunkKey| straight.iter().any(|block| block.holds((key.1, key.2)));
        let shown = |key: &&ChunkKey| key.0 == layer && !drawn_straight(key);
        gl_use_material(&sprites.ground_blend().composite);
        // Top of the stack first, each image clipped to what is still bare.
        let mut covered = Vec::new();
        let chunks = Some((&showing.chunks, &self.chunks));
        let fresh = showing.fresh.as_ref().map(|grid| (grid, &self.next));
        let stack = if showing.fresh_on_top {
            [fresh, chunks]
        } else {
            [chunks, fresh]
        };
        for (grid, held) in stack.into_iter().flatten() {
            let mut rects = Vec::with_capacity(grid.keys.len());
            for key in grid.keys.iter().filter(shown) {
                let whole = chunk_on_screen(view, (key.1, key.2), grid.side);
                if let Some(target) = held.get(key).and_then(|chunk| chunk.target.as_ref()) {
                    for part in uncovered_parts(whole, &covered) {
                        draw_chunk_part(target, whole, part);
                    }
                }
                rects.push(whole);
            }
            covered.extend(rects);
        }
        if showing.overview
            && let Some(overview) = &self.overview
        {
            let (lo, hi) = layer.extent(ground.map);
            let whole = (view.to_screen(lo), view.to_screen(hi));
            let target = match layer {
                Layer::Floor => &overview.floor,
                Layer::Raised => &overview.raised,
            };
            for part in uncovered_parts(whole, &covered) {
                draw_chunk_part(target, whole, part);
            }
        }
        gl_use_default_material();
        if straight.is_empty() {
            return;
        }
        if showing
            .chunks
            .keys
            .iter()
            .filter(|key| key.0 == layer)
            .all(drawn_straight)
        {
            layer.draw(ground, view, sprites, &mut Flush::never());
            return;
        }
        // Baked chunks show around each block, so it draws inside its own edges
        // alone, as a bake of its chunks would.
        let clipped = &sprites.ground_blend().clipped;
        gl_use_material(clipped);
        for block in straight {
            let (lo, _) = chunk_on_screen(view, block.lo, CHUNK);
            let (_, hi) = chunk_on_screen(view, block.hi, CHUNK);
            clipped.set_uniform("Clip", vec4(lo.x, lo.y, hi.x, hi.y));
            layer.draw(ground, &view.block(block), sprites, &mut Flush::never());
        }
        gl_use_default_material();
    }

    /// Bakes as many of `keys` as `allowance` lets, in order, at `zoom` into
    /// textures of the display scale `dpi`. A chunk with nothing to draw takes
    /// none of the allowance.
    fn bake(
        &mut self,
        ground: &Ground<'_>,
        sprites: &Sprites,
        (zoom, dpi): (f32, f32),
        filter: FilterMode,
        keys: &[ChunkKey],
        allowance: &mut Allowance,
    ) -> Vec<(ChunkKey, Chunk)> {
        if keys.is_empty() {
            return Vec::new();
        }
        let side = numeric::to_u32((CHUNK * dpi).ceil());
        let mut baked = Vec::with_capacity(keys.len());
        push_camera_state();
        gl_use_material(&sprites.ground_blend().bake);
        for &(layer, x, y) in keys {
            let view = GroundView::chunk(zoom, (x, y));
            let empty = layer == Layer::Raised && raised_is_empty(ground.map, &view);
            if !empty && !allowance.take() {
                break;
            }
            let target = if empty {
                None
            } else {
                let target = self
                    .spare
                    .pop()
                    .unwrap_or_else(|| render_target(side, side));
                target.texture.set_filter(filter);
                set_camera(&Camera2D {
                    target: Vec2::splat(CHUNK * 0.5),
                    zoom: Vec2::splat(2.0 / CHUNK),
                    render_target: Some(target.clone()),
                    ..Default::default()
                });
                clear_background(BLANK);
                layer.draw(ground, &view, sprites, &mut Flush::never());
                if allowance.submits {
                    // The next bake's camera would hand these draws over
                    // anyway; doing it now puts the driver's time on the
                    // clock before the allowance is asked again.
                    set_default_camera();
                }
                Some(target)
            };
            baked.push((
                (layer, x, y),
                Chunk {
                    target,
                    used: self.frame,
                },
            ));
        }
        gl_use_default_material();
        pop_camera_state();
        baked
    }
}

/// Bakes the whole map once, at the widest zoom a view can reach.
fn bake_overview(ground: &Ground<'_>, sprites: &Sprites, dpi: f32) -> Overview {
    push_camera_state();
    gl_use_material(&sprites.ground_blend().bake);
    let [floor, raised] = [Layer::Floor, Layer::Raised].map(|layer| {
        let (lo, hi) = layer.extent(ground.map);
        let zoom = crate::camera::ZOOM_MIN;
        let size = (hi - lo) * zoom;
        let target = render_target(
            numeric::to_u32((size.x * dpi).ceil()),
            numeric::to_u32((size.y * dpi).ceil()),
        );
        target.texture.set_filter(FilterMode::Linear);
        let camera = Camera2D {
            target: size * 0.5,
            zoom: vec2(2.0 / size.x, 2.0 / size.y),
            render_target: Some(target.clone()),
            ..Default::default()
        };
        set_camera(&camera);
        clear_background(BLANK);
        let view = GroundView {
            zoom,
            origin: -lo * zoom,
            lo,
            hi,
        };
        // Setting the camera again submits what is queued.
        let submit = || set_camera(&camera);
        layer.draw(ground, &view, sprites, &mut Flush::in_pieces(&submit));
        target
    });
    gl_use_default_material();
    pop_camera_state();
    Overview { dpi, floor, raised }
}

/// Draws the `part` of a chunk that lands on `whole`. A mesh, not a sized draw:
/// its corners are exactly the shared edges, where a position plus a size can
/// miss by a rounding error.
fn draw_chunk_part(target: &RenderTarget, whole: (Vec2, Vec2), part: (Vec2, Vec2)) {
    let span = whole.1 - whole.0;
    let vertex = |x: f32, y: f32| {
        let uv = (vec2(x, y) - whole.0) / span;
        Vertex::new(x, y, 0.0, uv.x, uv.y, WHITE)
    };
    let (lo, hi) = part;
    draw_mesh(&Mesh {
        vertices: vec![
            vertex(lo.x, lo.y),
            vertex(hi.x, lo.y),
            vertex(hi.x, hi.y),
            vertex(lo.x, hi.y),
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
        texture: Some(target.texture.clone()),
    });
}

/// macroquad's sprite vertex stage in Metal, for the bake and composite
/// shaders.
const METAL_SPRITE: &str = r"struct Uniforms { float4x4 Projection; float4x4 Model; float4 _Time; };
struct Varyings { float4 position [[position]]; float2 uv; float4 color; };
vertex Varyings vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
    Varyings out;
    out.position = u.Projection * u.Model * float4(v.position, 1.0);
    out.uv = v.texcoord;
    out.color = v.color0 / 255.0;
    return out;
}
";

impl GroundBlend {
    pub(crate) fn load() -> anyhow::Result<Self> {
        use anyhow::Context;
        use macroquad::miniquad::{BlendFactor, BlendState, BlendValue, Equation, PipelineParams};
        // macroquad's own sprite shader, which every pass draws with on screen.
        const VERTEX: &str = r"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
varying lowp vec2 uv;
varying lowp vec4 color;
uniform mat4 Model;
uniform mat4 Projection;
void main(){ gl_Position=Projection*Model*vec4(position,1.0); color=color0/255.0; uv=texcoord; }
";
        let premultiplied = || MaterialParams {
            pipeline_params: PipelineParams {
                color_blend: Some(BlendState::new(
                    Equation::Add,
                    BlendFactor::One,
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
            ..Default::default()
        };
        let bake_metal = format!(
            "{}{METAL_SPRITE}{}",
            crate::shader::METAL_VERTEX,
            r"fragment float4 fragmentShader(Varyings in [[stage_in]], texture2d<float> tex [[texture(0)]], sampler smp [[sampler(0)]]) {
    float4 pixel = in.color * tex.sample(smp, in.uv);
    return float4(pixel.rgb * pixel.a, pixel.a);
}
"
        );
        let bake = load_material(
            crate::shader::source(
                VERTEX,
                r"#version 100
precision mediump float;
varying lowp vec2 uv;
varying lowp vec4 color;
uniform sampler2D Texture;
void main(){ vec4 pixel=color*texture2D(Texture,uv); gl_FragColor=vec4(pixel.rgb*pixel.a,pixel.a); }
",
                &bake_metal,
            ),
            premultiplied(),
        )
        .context("loading the terrain bake shader")?;
        let composite_metal = format!(
            "{}{METAL_SPRITE}{}",
            crate::shader::METAL_VERTEX,
            r"fragment float4 fragmentShader(Varyings in [[stage_in]], texture2d<float> tex [[texture(0)]], sampler smp [[sampler(0)]]) {
    return in.color * tex.sample(smp, in.uv);
}
"
        );
        let composite = load_material(
            crate::shader::source(
                VERTEX,
                r"#version 100
precision mediump float;
varying lowp vec2 uv;
varying lowp vec4 color;
uniform sampler2D Texture;
void main(){ gl_FragColor=color*texture2D(Texture,uv); }
",
                &composite_metal,
            ),
            premultiplied(),
        )
        .context("loading the terrain composite shader")?;
        // A clipped fragment is one whose center lies outside `Clip`, which is
        // how a chunk's own mesh decides which pixels are its.
        let clipped_metal = format!(
            "{}{}",
            crate::shader::METAL_VERTEX,
            r"struct Uniforms { float4x4 Projection; float4x4 Model; float4 _Time; float4 Clip; };
struct Varyings { float4 position [[position]]; float2 uv; float4 color; float2 at; };
vertex Varyings vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
    Varyings out;
    float4 world = u.Model * float4(v.position, 1.0);
    out.position = u.Projection * world;
    out.uv = v.texcoord;
    out.color = v.color0 / 255.0;
    out.at = world.xy;
    return out;
}
fragment float4 fragmentShader(Varyings in [[stage_in]], constant Uniforms& u [[buffer(0)]], texture2d<float> tex [[texture(0)]], sampler smp [[sampler(0)]]) {
    if (in.at.x < u.Clip.x || in.at.y < u.Clip.y || in.at.x >= u.Clip.z || in.at.y >= u.Clip.w) {
        discard_fragment();
    }
    return in.color * tex.sample(smp, in.uv);
}
"
        );
        let clipped = load_material(
            crate::shader::source(
                r"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
varying lowp vec2 uv;
varying lowp vec4 color;
varying highp vec2 at;
uniform mat4 Model;
uniform mat4 Projection;
void main(){ vec4 world=Model*vec4(position,1.0); gl_Position=Projection*world; color=color0/255.0; uv=texcoord; at=world.xy; }
",
                r"#version 100
precision mediump float;
varying lowp vec2 uv;
varying lowp vec4 color;
varying highp vec2 at;
uniform highp vec4 Clip;
uniform sampler2D Texture;
void main(){ if(at.x<Clip.x||at.y<Clip.y||at.x>=Clip.z||at.y>=Clip.w) discard; gl_FragColor=color*texture2D(Texture,uv); }
",
                &clipped_metal,
            ),
            MaterialParams {
                pipeline_params: PipelineParams {
                    color_blend: Some(BlendState::new(
                        Equation::Add,
                        BlendFactor::Value(BlendValue::SourceAlpha),
                        BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                    )),
                    ..Default::default()
                },
                uniforms: vec![UniformDesc::new("Clip", UniformType::Float4)],
                ..Default::default()
            },
        )
        .context("loading the clipped terrain shader")?;
        Ok(Self {
            bake,
            composite,
            clipped,
        })
    }
}

#[cfg(test)]
mod tests;
