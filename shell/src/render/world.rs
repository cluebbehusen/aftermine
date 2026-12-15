//! Ground layers: terrain tiles, the fog veil over them, and battle scars.

use super::ground::{Flush, Ground, GroundView};
use super::*;
use crate::numeric;
use crate::numeric::Fit;
use chassis::grid::as_index;

/// Share of a tile's width over which the veil fades into lighter ground.
const FOG_FEATHER: f32 = 0.45;

/// Fog of war from the local player's perspective: unexplored is void,
/// explored-but-unseen is dimmed.
pub(super) fn draw_fog(game: &crate::game::Scene<'_>, view: &GroundView, sprites: &Sprites) {
    game.presentation
        .fog_veil
        .borrow_mut()
        .draw(game, view, sprites.fog_shade());
}

/// Fog textures the veil writes in turn, so it never rewrites one the GPU
/// may still be drawing an earlier frame from.
const FIELDS: usize = 3;

/// A tile's eight neighbors as `(row, col)` in its 3×3 neighborhood, in the
/// order of their bits in a texel's masks.
const NEIGHBORS: [(usize, usize); 8] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (1, 0),
    (1, 2),
    (2, 0),
    (2, 1),
    (2, 2),
];

/// What a scan of the fog read: fog changes only with a tick, and only the
/// viewer's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Scanned {
    tick: aftermine_sim::Tick,
    viewer: aftermine_sim::PlayerId,
    /// The tiles scanned, `[lo, hi)`.
    lo: TilePos,
    hi: TilePos,
}

/// The fog veil's working memory, owned by a presentation. The fog of the
/// tiles in view goes into a texture, a texel a tile, whenever the tick,
/// viewer or tiles in view change, and a shader draws the whole veil from
/// it, cover and feather, in one quad over the view. Only the map and the
/// boundary fog's margin can hold anything but unexplored ground, so the
/// texture spans them and a ring past them that stays unexplored; the
/// shader veils everything beyond as unexplored too.
#[derive(Default)]
pub(crate) struct FogVeil {
    scanned: Option<Scanned>,
    /// The fog of the scanned tiles and a ring around them, row by row.
    states: Vec<Fog>,
    /// The scanned tiles' texels, row by row.
    texels: Vec<u8>,
    fields: Vec<Texture2D>,
    /// The field holding the latest scan.
    shown: usize,
}

impl FogVeil {
    /// Drops the scan, for a world replaced at a tick it may have scanned.
    pub(crate) fn forget(&mut self) {
        self.scanned = None;
    }

    /// Whether any fog texture is held.
    pub(crate) fn holds_textures(&self) -> bool {
        !self.fields.is_empty()
    }

    fn draw(&mut self, game: &crate::game::Scene<'_>, view: &GroundView, shade: &FogShade) {
        let map = game.state.map();
        let (origin, size) = field_span(map);
        let fits = |field: &Texture2D| field.size() == vec2(f32::from(size.0), f32::from(size.1));
        if self.fields.len() != FIELDS || !self.fields.iter().all(fits) {
            let unexplored = texel(&[[Fog::Unexplored; 3]; 3]);
            let bytes = unexplored.repeat(usize::from(size.0) * usize::from(size.1));
            self.fields = (0..FIELDS)
                .map(|_| {
                    let field = Texture2D::from_rgba8(size.0, size.1, &bytes);
                    field.set_filter(FilterMode::Nearest);
                    field
                })
                .collect();
            self.scanned = None;
        }
        let (lo, hi) = scan_tiles(view, map);
        let scanned = Scanned {
            tick: game.state.current_tick(),
            viewer: game.presentation.human,
            lo,
            hi,
        };
        if self.scan(scanned, |tile| tile_fog(game, tile)) {
            self.shown = (self.shown + 1) % FIELDS;
            let image = Image {
                bytes: std::mem::take(&mut self.texels),
                width: (hi.x - lo.x).fit(),
                height: (hi.y - lo.y).fit(),
            };
            self.fields[self.shown].update_part(
                &image,
                lo.x - origin.x,
                lo.y - origin.y,
                hi.x - lo.x,
                hi.y - lo.y,
            );
            self.texels = image.bytes;
        }
        shade.draw(view, &self.fields[self.shown], origin, size);
    }

    /// Reads the fog over `scanned`'s tiles into texels unless they are what
    /// the last scan read; whether there are new texels to upload.
    fn scan(&mut self, scanned: Scanned, fog: impl Fn(TilePos) -> Fog) -> bool {
        if self.scanned == Some(scanned) {
            return false;
        }
        self.scanned = Some(scanned);
        let Scanned { lo, hi, .. } = scanned;
        if lo.x >= hi.x || lo.y >= hi.y {
            return false;
        }
        // One extra ring so every scanned tile sees all eight neighbors.
        let stride = as_index(hi.x - lo.x + 2);
        self.states.clear();
        for y in lo.y - 1..=hi.y {
            for x in lo.x - 1..=hi.x {
                self.states.push(fog(TilePos::new(x, y)));
            }
        }
        let states = &self.states;
        let at = |x: i32, y: i32| states[as_index(y - lo.y + 1) * stride + as_index(x - lo.x + 1)];
        self.texels.clear();
        for y in lo.y..hi.y {
            for x in lo.x..hi.x {
                let neighborhood: [[Fog; 3]; 3] = std::array::from_fn(|row| {
                    std::array::from_fn(|col| {
                        at(x + col.fit::<i32>() - 1, y + row.fit::<i32>() - 1)
                    })
                });
                self.texels.extend(texel(&neighborhood));
            }
        }
        true
    }
}

/// The tile of a fog texture's first texel, and the texture's size in
/// tiles: the map, the boundary fog's margin, and a ring past it.
fn field_span(map: &aftermine_sim::map::Map) -> (TilePos, (u16, u16)) {
    let reach = crate::boundary_fog::PAD + 1;
    (
        TilePos::new(-reach, -reach),
        (
            (map.width() + 2 * reach).fit(),
            (map.height() + 2 * reach).fit(),
        ),
    )
}

/// A tile's texel: its own fog in red, and which of its eight neighbors are
/// at least explored in green and unexplored in blue, a bit each in
/// [`NEIGHBORS`] order.
fn texel(neighborhood: &[[Fog; 3]; 3]) -> [u8; 4] {
    let mask = |floor: Fog| {
        NEIGHBORS
            .iter()
            .enumerate()
            .filter(|&(_, &(row, col))| neighborhood[row][col] >= floor)
            .fold(0_u8, |mask, (bit, _)| mask | 1 << bit)
    };
    [
        neighborhood[1][1].code(),
        mask(Fog::Explored),
        mask(Fog::Unexplored),
        u8::MAX,
    ]
}

/// The shader that draws the fog veil from a fog texture.
pub(crate) struct FogShade(Material);

impl FogShade {
    pub(crate) fn load() -> anyhow::Result<Self> {
        use anyhow::Context;
        use macroquad::miniquad::{BlendFactor, BlendState, BlendValue, Equation, PipelineParams};
        let feather = format!("{FOG_FEATHER:?}");
        let fragment = FOG_FRAGMENT.replace("FEATHER_WIDTH", &feather);
        let metal = format!(
            "{}{}",
            crate::shader::METAL_VERTEX,
            FOG_METAL.replace("FEATHER_WIDTH", &feather)
        );
        load_material(
            crate::shader::source(FOG_VERTEX, &fragment, &metal),
            MaterialParams {
                // Widest first, so Metal's uniform block needs no padding.
                uniforms: vec![
                    UniformDesc::new("Field", UniformType::Float4),
                    UniformDesc::new("Shade", UniformType::Float4),
                    UniformDesc::new("Origin", UniformType::Float2),
                    UniformDesc::new("Zoom", UniformType::Float1),
                ],
                pipeline_params: PipelineParams {
                    color_blend: Some(BlendState::new(
                        Equation::Add,
                        BlendFactor::One,
                        BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                    )),
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .map(Self)
        .context("loading the fog shader")
    }

    /// Veils the whole of `view` from `field`, whose first texel is tile
    /// `origin` and which spans `size` tiles.
    fn draw(&self, view: &GroundView, field: &Texture2D, origin: TilePos, size: (u16, u16)) {
        let (near, far) = veil_rect(view);
        self.0.set_uniform("Origin", view.to_screen(Vec2::ZERO));
        self.0.set_uniform("Zoom", view.zoom());
        self.0.set_uniform(
            "Field",
            vec4(
                origin.x as f32,
                origin.y as f32,
                f32::from(size.0),
                f32::from(size.1),
            ),
        );
        self.0.set_uniform(
            "Shade",
            vec4(
                FOG_UNEXPLORED.r,
                FOG_UNEXPLORED.g,
                FOG_UNEXPLORED.b,
                FOG_EXPLORED.a,
            ),
        );
        gl_use_material(&self.0);
        // The field goes in as the draw's own texture, which a draw call
        // keeps, where a material's textures are read when the batch draws.
        draw_texture_ex(
            field,
            near.x,
            near.y,
            WHITE,
            DrawTextureParams {
                dest_size: Some(far - near),
                ..Default::default()
            },
        );
        gl_use_default_material();
    }
}

/// The screen rect the veil's quad covers: all of `view`, with a pixel to
/// spare on every side.
fn veil_rect(view: &GroundView) -> (Vec2, Vec2) {
    let (lo, hi) = view.world_rect();
    (
        view.to_screen(lo).floor() - Vec2::ONE,
        view.to_screen(hi).ceil() + Vec2::ONE,
    )
}

const FOG_VERTEX: &str = r"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
uniform mat4 Model;
uniform mat4 Projection;
varying highp vec2 at;
void main() { vec4 world = Model * vec4(position, 1.0); at = world.xy; gl_Position = Projection * world; }
";

/// The veil over each logical pixel `at`. A tile's edges are its corners'
/// screen positions floored to whole pixels, as the ground's are, and its
/// alpha is the larger of its own fog's and the occlusion its fogged
/// neighbors cast: an even blend of their reach at least explored and at
/// unexplored, weighted by the explored alpha. The tests in
/// `world/tests.rs` hold the same arithmetic on the CPU.
const FOG_FRAGMENT: &str = r"#version 100
precision highp float;
varying highp vec2 at;
uniform sampler2D Texture;
uniform vec2 Origin;
uniform float Zoom;
uniform vec4 Field;
uniform vec4 Shade;
const float FEATHER = FEATHER_WIDTH;

float edge(float line, float origin) { return floor(line * Zoom + origin); }

vec3 tile(float p, float origin) {
    float t = floor((p - origin) / Zoom);
    if (p < edge(t, origin)) { t -= 1.0; } else if (p >= edge(t + 1.0, origin)) { t += 1.0; }
    return vec3(t, edge(t, origin), edge(t + 1.0, origin));
}

float bit(float mask, float place) { return mod(floor(mask / place), 2.0); }

float fade(vec2 gap) { return clamp(1.0 - length(gap) / FEATHER, 0.0, 1.0); }

float corner(vec2 gap) { return min(length(max(vec2(FEATHER) - gap, 0.0)) / FEATHER, 1.0); }

float reach(float own, float mask, vec2 near) {
    vec2 far = 1.0 - near;
    float top = bit(mask, 2.0);
    float left = bit(mask, 8.0);
    float right = bit(mask, 16.0);
    float bottom = bit(mask, 64.0);
    float r = own;
    r = max(r, bit(mask, 1.0) * fade(near));
    r = max(r, top * fade(vec2(0.0, near.y)));
    r = max(r, bit(mask, 4.0) * fade(vec2(far.x, near.y)));
    r = max(r, left * fade(vec2(near.x, 0.0)));
    r = max(r, right * fade(vec2(far.x, 0.0)));
    r = max(r, bit(mask, 32.0) * fade(vec2(near.x, far.y)));
    r = max(r, bottom * fade(vec2(0.0, far.y)));
    r = max(r, bit(mask, 128.0) * fade(far));
    r = max(r, left * top * corner(near));
    r = max(r, right * top * corner(vec2(far.x, near.y)));
    r = max(r, left * bottom * corner(vec2(near.x, far.y)));
    r = max(r, right * bottom * corner(far));
    return r;
}

void main() {
    vec3 x = tile(at.x, Origin.x);
    vec3 y = tile(at.y, Origin.y);
    vec2 cell = vec2(x.x, y.x) - Field.xy;
    float alpha = 1.0;
    if (cell.x >= 0.0 && cell.y >= 0.0 && cell.x < Field.z && cell.y < Field.w) {
        vec4 texel = floor(texture2D(Texture, (cell + 0.5) / Field.zw) * 255.0 + 0.5);
        float explored = Shade.a;
        if (texel.r < 0.5 && texel.g < 0.5) {
            alpha = 0.0;
        } else if (texel.r > 0.5 && texel.r < 1.5 && texel.b < 0.5) {
            alpha = explored;
        } else if (texel.r < 1.5) {
            vec2 near = vec2((at.x - x.y) / (x.z - x.y), (at.y - y.y) / (y.z - y.y));
            float occlusion = explored * reach(texel.r, texel.g, near)
                + (1.0 - explored) * reach(0.0, texel.b, near);
            alpha = max(texel.r * explored, occlusion);
        }
    }
    gl_FragColor = vec4(Shade.rgb * alpha, alpha);
}
";

/// [`FOG_FRAGMENT`] in Metal.
const FOG_METAL: &str = r"struct Uniforms { float4x4 Projection; float4x4 Model; float4 _Time; float4 Field; float4 Shade; float2 Origin; float Zoom; };
struct Varyings { float4 position [[position]]; float2 at; };
constant float FEATHER = FEATHER_WIDTH;

vertex Varyings vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {
    Varyings out;
    float4 world = u.Model * float4(v.position, 1.0);
    out.at = world.xy;
    out.position = u.Projection * world;
    return out;
}

float edge(float line, float origin, float zoom) { return floor(line * zoom + origin); }

float3 tile(float p, float origin, float zoom) {
    float t = floor((p - origin) / zoom);
    if (p < edge(t, origin, zoom)) { t -= 1.0; } else if (p >= edge(t + 1.0, origin, zoom)) { t += 1.0; }
    return float3(t, edge(t, origin, zoom), edge(t + 1.0, origin, zoom));
}

float bit(float mask, float place) { float shifted = floor(mask / place); return shifted - 2.0 * floor(shifted / 2.0); }

float fade(float2 gap) { return clamp(1.0 - length(gap) / FEATHER, 0.0, 1.0); }

float corner(float2 gap) { return min(length(max(float2(FEATHER) - gap, float2(0.0))) / FEATHER, 1.0); }

float reach(float own, float mask, float2 near) {
    float2 far = 1.0 - near;
    float top = bit(mask, 2.0);
    float left = bit(mask, 8.0);
    float right = bit(mask, 16.0);
    float bottom = bit(mask, 64.0);
    float r = own;
    r = max(r, bit(mask, 1.0) * fade(near));
    r = max(r, top * fade(float2(0.0, near.y)));
    r = max(r, bit(mask, 4.0) * fade(float2(far.x, near.y)));
    r = max(r, left * fade(float2(near.x, 0.0)));
    r = max(r, right * fade(float2(far.x, 0.0)));
    r = max(r, bit(mask, 32.0) * fade(float2(near.x, far.y)));
    r = max(r, bottom * fade(float2(0.0, far.y)));
    r = max(r, bit(mask, 128.0) * fade(far));
    r = max(r, left * top * corner(near));
    r = max(r, right * top * corner(float2(far.x, near.y)));
    r = max(r, left * bottom * corner(float2(near.x, far.y)));
    r = max(r, right * bottom * corner(far));
    return r;
}

fragment float4 fragmentShader(Varyings in [[stage_in]], constant Uniforms& u [[buffer(0)]], texture2d<float> tex [[texture(0)]], sampler smp [[sampler(0)]]) {
    float3 x = tile(in.at.x, u.Origin.x, u.Zoom);
    float3 y = tile(in.at.y, u.Origin.y, u.Zoom);
    float2 cell = float2(x.x, y.x) - u.Field.xy;
    float alpha = 1.0;
    if (cell.x >= 0.0 && cell.y >= 0.0 && cell.x < u.Field.z && cell.y < u.Field.w) {
        float4 texel = floor(tex.sample(smp, (cell + 0.5) / u.Field.zw) * 255.0 + 0.5);
        float explored = u.Shade.a;
        if (texel.r < 0.5 && texel.g < 0.5) {
            alpha = 0.0;
        } else if (texel.r > 0.5 && texel.r < 1.5 && texel.b < 0.5) {
            alpha = explored;
        } else if (texel.r < 1.5) {
            float2 near = float2((in.at.x - x.y) / (x.z - x.y), (in.at.y - y.y) / (y.z - y.y));
            float occlusion = explored * reach(texel.r, texel.g, near)
                + (1.0 - explored) * reach(0.0, texel.b, near);
            alpha = max(texel.r * explored, occlusion);
        }
    }
    return float4(u.Shade.rgb * alpha, alpha);
}
";

/// The tiles of `view` a scan reads, `[lo, hi)`: those on `map` or in the
/// boundary fog's margin, where any fog but unexplored can lie.
fn scan_tiles(view: &GroundView, map: &aftermine_sim::map::Map) -> (TilePos, TilePos) {
    let (min, max) = view_tiles(view);
    let reach = crate::boundary_fog::PAD;
    (
        TilePos::new(min.x.max(-reach), min.y.max(-reach)),
        TilePos::new(
            max.x.min(map.width() + reach),
            max.y.min(map.height() + reach),
        ),
    )
}

/// The tiles `view` covers, `[min, max)`, on the map or off it, and a tile
/// more past the far edges: the veil floors its edges to whole pixels, so a
/// last tile ending a rounding error short of the screen's edge would leave
/// that edge's pixels bare.
fn view_tiles(view: &GroundView) -> (TilePos, TilePos) {
    let (lo, hi) = view.world_rect();
    (
        numeric::tile_at(lo),
        TilePos::new(
            numeric::to_i32(hi.x.ceil()) + 1,
            numeric::to_i32(hi.y.ceil()) + 1,
        ),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fog {
    Visible,
    Explored,
    Unexplored,
}

impl Fog {
    /// The fog's code in a texel's red channel.
    fn code(self) -> u8 {
        match self {
            Fog::Visible => 0,
            Fog::Explored => 1,
            Fog::Unexplored => 2,
        }
    }
}

fn tile_fog(game: &crate::game::Scene<'_>, tile: TilePos) -> Fog {
    let (explored, visible) = if game.state.map().tile(tile).is_some() {
        (
            game.my_vision().explored(tile),
            game.my_vision().visible(tile),
        )
    } else {
        (
            game.presentation.boundary_fog.explored(tile),
            game.presentation.boundary_fog.visible(tile),
        )
    };
    if !explored {
        Fog::Unexplored
    } else if !visible {
        Fog::Explored
    } else {
        Fog::Visible
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThemePropPlacement {
    variant: usize,
    quarter_turns: u8,
}

impl ThemePropPlacement {
    /// Theme marks are flat surface marks, so they turn freely.
    fn rotation(self) -> f32 {
        f32::from(self.quarter_turns) * std::f32::consts::FRAC_PI_2
    }
}

const GROUND_BLOCKER_FOOTPRINTS: [(i32, i32); 9] = [
    (2, 2),
    (2, 1),
    (3, 2),
    (2, 2),
    (3, 2),
    (3, 2),
    (3, 1),
    (2, 2),
    (2, 2),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ObstaclePlacement {
    anchor: TilePos,
    footprint: (i32, i32),
    /// Index into the ground-blocker library.
    variant: usize,
}

fn placement_for_group(
    group: TilePos,
    mut rock: impl FnMut(TilePos) -> bool,
) -> Option<ObstaclePlacement> {
    let hash = super::environment::hash(group.x, group.y, 0x5155_4152);
    // Rock is slabs; about one 3x2 cell in six resolves into an abandoned
    // machine footprint instead.
    if !hash.is_multiple_of(3) || !(hash / 3).is_multiple_of(2) {
        return None;
    }
    let start = hash as usize / 11 % GROUND_BLOCKER_FOOTPRINTS.len();
    for step in 0..GROUND_BLOCKER_FOOTPRINTS.len() {
        let variant = (start + step) % GROUND_BLOCKER_FOOTPRINTS.len();
        let footprint = GROUND_BLOCKER_FOOTPRINTS[variant];
        let x_slack = 3 - footprint.0;
        let y_slack = 2 - footprint.1;
        let anchor = TilePos::new(
            group.x
                + ((hash / 37 + step.fit::<u32>()) % (x_slack.cast_unsigned() + 1)).cast_signed(),
            group.y
                + ((hash / 71 + step.fit::<u32>()) % (y_slack.cast_unsigned() + 1)).cast_signed(),
        );
        let fits =
            (0..footprint.1).all(|dy| (0..footprint.0).all(|dx| rock(anchor.offset(dx, dy))));
        if fits {
            return Some(ObstaclePlacement {
                anchor,
                footprint,
                variant,
            });
        }
    }
    None
}

/// The map's industrial blockers. They stand only on rock inside the
/// boundary's edge ring, which the boundary draws over.
pub(super) struct Blockers {
    placements: Vec<ObstaclePlacement>,
    width: i32,
    /// Map tiles a blocker stands on, row-major, so no slab does.
    covered: Vec<bool>,
}

impl Blockers {
    pub(super) fn build(map: &aftermine_sim::map::Map, rows: &[String]) -> Self {
        let ring = super::environment::boundary_ring(rows);
        let (width, height) = (map.width(), map.height());
        let mut placements = Vec::new();
        let mut covered = vec![false; as_index((width * height).max(0))];
        for y in (0..height).step_by(2) {
            for x in (0..width).step_by(3) {
                let Some(placement) = placement_for_group(TilePos::new(x, y), |pos| {
                    !ring(pos)
                        && map
                            .tile(pos)
                            .is_some_and(|tile| tile.terrain == aftermine_sim::map::Terrain::Rock)
                }) else {
                    continue;
                };
                for dy in 0..placement.footprint.1 {
                    for dx in 0..placement.footprint.0 {
                        let pos = placement.anchor.offset(dx, dy);
                        covered[as_index(pos.y * width + pos.x)] = true;
                    }
                }
                placements.push(placement);
            }
        }
        Self {
            placements,
            width,
            covered,
        }
    }

    /// Whether a blocker stands on this tile.
    pub(super) fn covers(&self, pos: TilePos) -> bool {
        (0..self.width).contains(&pos.x)
            && pos.y >= 0
            && self
                .covered
                .get(as_index(pos.y * self.width + pos.x))
                .copied()
                .unwrap_or(false)
    }
}

/// The blockers in view, over the tiles and under the slabs.
pub(super) fn draw_blockers(
    view: &GroundView,
    sprites: &Sprites,
    blockers: &Blockers,
    grade: super::grade::Grade,
    flush: &mut Flush,
) {
    let zoom = view.zoom();
    let (lo, hi) = view.world_rect();
    let min = numeric::tile_at(lo);
    let max = TilePos::new(numeric::to_i32(hi.x.ceil()), numeric::to_i32(hi.y.ceil()));
    for placement in &blockers.placements {
        let (anchor, (width, height)) = (placement.anchor, placement.footprint);
        if anchor.x + width <= min.x
            || anchor.y + height <= min.y
            || anchor.x >= max.x
            || anchor.y >= max.y
        {
            continue;
        }
        let source = sprites.ground_blocker(placement.variant);
        let screen = view.to_screen(vec2(anchor.x as f32, anchor.y as f32));
        sprites.draw(
            screen.x.floor(),
            screen.y.floor(),
            grade.rock(),
            DrawTextureParams {
                dest_size: Some(vec2(width as f32 * zoom + 1.0, height as f32 * zoom + 1.0)),
                source: Some(source),
                ..Default::default()
            },
        );
        flush.tile();
    }
}

/// Sparse dressing picked from a coordinate and its 180-degree partner.
/// Both halves therefore choose the same art; the far half records a half-turn
/// so rotatable surface marks preserve the shipped maps' visual symmetry.
fn symmetric_theme_prop(
    theme: Option<aftermine_sim::scenario::Theme>,
    pos: TilePos,
    width: i32,
    height: i32,
) -> Option<ThemePropPlacement> {
    let salt = super::grade::prop_salt(theme?);
    if width <= 0 || height <= 0 {
        return None;
    }
    let mirror = TilePos::new(width - 1 - pos.x, height - 1 - pos.y);
    // A directional one-tile mark cannot be its own 180-degree partner.
    if pos == mirror {
        return None;
    }
    let (canonical, mirrored) = if (pos.y, pos.x) <= (mirror.y, mirror.x) {
        (pos, false)
    } else {
        (mirror, true)
    };
    // Dimensions keep two differently sized maps from laying down the same
    // visible stamp.
    let hash = super::environment::word_hash(&[
        salt,
        canonical.x.cast_unsigned(),
        canonical.y.cast_unsigned(),
        width.cast_unsigned(),
        height.cast_unsigned(),
    ]);
    // One residue in eleven gives open ground enough history to establish a
    // map identity without turning every tile into visual noise. Residue five
    // keeps even the smallest shipped arenas above the density floor.
    if hash % 11 != 5 {
        return None;
    }
    let variant = (hash / 11 % 13) as usize;
    let base_turns = (hash / (11 * 13) % 4) as u8;
    Some(ThemePropPlacement {
        variant,
        quarter_turns: if mirrored {
            (base_turns + 2) % 4
        } else {
            base_turns
        },
    })
}

/// The theme mark a placement draws, if any. Only a theme's first three marks
/// are flat, low-contrast ground; the rest would pull the eye from units.
fn quiet_mark(placement: ThemePropPlacement) -> Option<usize> {
    (placement.variant < QUIET_MARKS).then_some(placement.variant)
}

const QUIET_MARKS: usize = 3;

fn authored_tile(rows: &[String], pos: TilePos) -> Option<u8> {
    if pos.x < 0 || pos.y < 0 {
        return None;
    }
    rows.get(as_index(pos.y))?
        .as_bytes()
        .get(as_index(pos.x))
        .copied()
}

/// Props only paint authored plain-ground tiles. A 3x3 terrain patch keeps
/// rock edges and one-tile passes visually clean; salvage counts as eventual
/// open ground so an unseen node cannot change the dressing on its explored
/// neighbor. A wider digit scan leaves the starting base apron quiet.
/// Consulting authored marks rather than live scrap/wreck state also keeps
/// the dressing stable for the entire match.
fn safe_theme_prop_tile(rows: &[String], pos: TilePos) -> bool {
    if authored_tile(rows, pos) != Some(b'.') {
        return false;
    }
    for dy in -1..=1 {
        for dx in -1..=1 {
            if !matches!(
                authored_tile(rows, pos.offset(dx, dy)),
                Some(b'.' | b's' | b'S')
            ) {
                return false;
            }
        }
    }
    for dy in -4..=4 {
        for dx in -4..=4 {
            if authored_tile(rows, pos.offset(dx, dy)).is_some_and(|c| c.is_ascii_digit()) {
                return false;
            }
        }
    }
    true
}

fn symmetric_safe_theme_prop_tile(rows: &[String], pos: TilePos) -> bool {
    let height = rows.len().fit::<i32>();
    let width = rows
        .first()
        .map_or(0, std::string::String::len)
        .fit::<i32>();
    let mirror = TilePos::new(width - 1 - pos.x, height - 1 - pos.y);
    safe_theme_prop_tile(rows, pos) && safe_theme_prop_tile(rows, mirror)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct QuarryDressing {
    variant: usize,
    rotation: f32,
    offset: Vec2,
    scale: f32,
}

fn quarry_dressing(pos: TilePos, width: i32, height: i32, seed: u64) -> Option<QuarryDressing> {
    let mirror = TilePos::new(width - 1 - pos.x, height - 1 - pos.y);
    if width <= 0 || height <= 0 || pos == mirror {
        return None;
    }
    let mirrored = (pos.y, pos.x) > (mirror.y, mirror.x);
    let canonical = if mirrored { mirror } else { pos };
    let salt = (seed & 0xFFFF_FFFF) as u32
        ^ (seed >> 32) as u32
        ^ width.cast_unsigned().rotate_left(9)
        ^ height.cast_unsigned().rotate_left(19);
    let mut token = super::environment::hash(canonical.x, canonical.y, salt);
    token ^= token >> 16;
    token = token.wrapping_mul(0x7feb_352d);
    token ^= token >> 15;
    token = token.wrapping_mul(0x846c_a68b);
    token ^= token >> 16;
    if !token.is_multiple_of(19) {
        return None;
    }
    let direction = if mirrored { -1.0 } else { 1.0 };
    Some(QuarryDressing {
        variant: (token / 19 % 12) as usize,
        rotation: (((token >> 12) % 4) as f32 + if mirrored { 2.0 } else { 0.0 })
            * std::f32::consts::FRAC_PI_2,
        offset: vec2(
            ((token >> 17) % 17) as f32 - 8.0,
            ((token >> 22) % 17) as f32 - 8.0,
        ) * (direction / 64.0),
        scale: 0.72 + ((token >> 27) % 8) as f32 * 0.035,
    })
}

/// A tile in view and the square it covers.
struct TileSpot<'a> {
    pos: TilePos,
    tile: &'a aftermine_sim::map::Tile,
    /// The tile's top-left corner, unsnapped.
    screen: Vec2,
    /// The tile's size between snapped corners.
    size: Vec2,
    /// The linear hash that steps ground shades in diagonal waves.
    wave: usize,
}

fn for_each_tile<'a>(
    map: &'a aftermine_sim::map::Map,
    view: &GroundView,
    mut draw: impl FnMut(TileSpot<'a>),
) {
    let (min, max) = view.tiles(map);
    for y in min.y..max.y {
        for x in min.x..max.x {
            let pos = TilePos::new(x, y);
            let Some(tile) = map.tile(pos) else {
                continue;
            };
            let screen = view.to_screen(vec2(x as f32, y as f32));
            let next = view.to_screen(vec2((x + 1) as f32, (y + 1) as f32));
            draw(TileSpot {
                pos,
                tile,
                screen,
                size: next.floor() - screen.floor(),
                wave: x
                    .wrapping_mul(31)
                    .wrapping_add(y.wrapping_mul(17))
                    .cast_unsigned() as usize,
            });
        }
    }
}

/// How a tile's ground sprite is tinted, and the white wash that brightens
/// it past what a tint can: a tiered map shades each tile by its level.
fn ground_paint<'a>(ground: &Ground<'a>) -> impl Fn(&TileSpot<'_>) -> (Color, f32) + use<'a> {
    let base = ground.grade.tint();
    let levels = ground.layout.levels.as_ref();
    move |spot| match levels.and_then(|levels| levels.tile_paint(spot.pos, spot.wave % 6)) {
        Some((f, wash)) => (Color::new(base.r * f, base.g * f, base.b * f, base.a), wash),
        None => (base, 0.0),
    }
}

/// Draws the floor one layer at a time: ground, the level washes, grit and
/// dressing, then the level steps. Each layer crosses the whole view before
/// the next starts, because a fill between two atlas sprites splits
/// macroquad's batch, and macroquad keeps a buffer for every draw a frame has
/// ever needed: drawn tile by tile, a zoomed-out tiered map took fourteen
/// thousand draws and exhausted an iPad's memory.
pub(super) fn draw_floor(
    ground: &Ground<'_>,
    view: &GroundView,
    sprites: &Sprites,
    flush: &mut Flush,
) {
    let zoom = view.zoom();
    let size = zoom.ceil() + 1.0; // slight overlap kills seam hairlines
    let theme = ground.scenario.meta.as_ref().and_then(|meta| meta.theme);
    let map = ground.map;
    let (map_width, map_height) = (map.width(), map.height());
    // Quarry props vary by map, not by anything in play.
    let quarry_salt = chassis::hash::fnv1a(ground.scenario.name.as_bytes());
    let levels = ground.layout.levels.as_ref();
    let paint = ground_paint(ground);
    for_each_tile(map, view, |spot| {
        flush.tile();
        sprites.draw(
            spot.screen.x.floor(),
            spot.screen.y.floor(),
            paint(&spot).0,
            DrawTextureParams {
                dest_size: Some(spot.size),
                source: Some(sprites.ground(spot.wave % 6)),
                ..Default::default()
            },
        );
    });
    if let Some(wash) = ground.grade.floor_wash() {
        let corner = view.to_screen(Vec2::ZERO).floor();
        let far = view
            .to_screen(vec2(map_width as f32, map_height as f32))
            .floor();
        draw_rectangle(corner.x, corner.y, far.x - corner.x, far.y - corner.y, wash);
    }
    if levels.is_some() {
        for_each_tile(map, view, |spot| {
            flush.tile();
            let wash = paint(&spot).1;
            if wash > 0.0 {
                draw_rectangle(
                    spot.screen.x.floor(),
                    spot.screen.y.floor(),
                    spot.size.x,
                    spot.size.y,
                    Color::new(1.0, 1.0, 1.0, wash),
                );
            }
        });
    }
    for_each_tile(map, view, |spot| {
        flush.tile();
        let (x, y) = (spot.pos.x, spot.pos.y);
        let tile = spot.tile;
        let tint = paint(&spot).0;
        // Grit and cracks use a mixed hash so no shade repeats one texture;
        // FNV's low bits track coordinate parity, so read its high bits.
        let detail = (super::environment::hash(x, y, 0x4752_4e44) >> 16) as usize;
        let orientation = detail / sprites.ground_detail_count();
        sprites.draw(
            spot.screen.x.floor(),
            spot.screen.y.floor(),
            tint,
            DrawTextureParams {
                dest_size: Some(spot.size),
                source: Some(sprites.ground_detail(detail)),
                flip_x: orientation & 1 == 1,
                flip_y: orientation & 2 == 2,
                ..Default::default()
            },
        );
        // Ground dressing stays under resources, entities, and the fog
        // veil. Static sprites use no wall clock, so reduced-motion mode
        // needs no alternate path.
        let pos = spot.pos;
        // A ramp's ruts and walls are its dressing.
        let dressed = tile.terrain == aftermine_sim::map::Terrain::Ground && !map.is_ramp(pos);
        let prop_candidate = if tile.cosmetic == 1 || !dressed {
            None
        } else {
            symmetric_theme_prop(theme, pos, map_width, map_height)
        };
        let placement = quarry_dressing(pos, map_width, map_height, quarry_salt).filter(|_| {
            tile.cosmetic != 1
                && dressed
                && symmetric_safe_theme_prop_tile(&ground.scenario.map, pos)
        });
        let dressing = if let Some(placement) = placement {
            Some((
                sprites.quarry_dressing(placement.variant),
                placement.rotation,
                tint,
            ))
        } else if tile.cosmetic == 1 {
            Some((sprites.wreck_decal(), 0.0, tint))
        } else if let Some(placement) = prop_candidate {
            quiet_mark(placement)
                .filter(|_| symmetric_safe_theme_prop_tile(&ground.scenario.map, pos))
                .and_then(|variant| sprites.theme_prop(theme?, variant))
                .map(|source| (source, placement.rotation(), WHITE))
        } else {
            None
        };
        if let Some((source, rotation, dressing_tint)) = dressing {
            let (offset, scale) = placement.map_or((Vec2::ZERO, 1.0), |p| (p.offset, p.scale));
            let origin = spot.screen + (Vec2::splat((1.0 - scale) * 0.5) + offset) * zoom;
            sprites.draw(
                origin.x.floor(),
                origin.y.floor(),
                dressing_tint,
                DrawTextureParams {
                    dest_size: Some(vec2(size * scale, size * scale)),
                    source: Some(source),
                    rotation,
                    ..Default::default()
                },
            );
        }
        // Rocks cast a soft skirt onto neighboring ground. Each skirt fills
        // its tile exactly: neighbouring skirts drawn in the same layer would
        // otherwise overlap and leave a brighter seam. A quarter turn spins
        // the quad about its centre, so it is drawn with its sides swapped.
        if tile.terrain == aftermine_sim::map::Terrain::Ground {
            for (dx, dy, quarter_turns) in [(0, -1, 0u8), (1, 0, 1), (0, 1, 2), (-1, 0, 3)] {
                let rocky = map
                    .tile(pos.offset(dx, dy))
                    .is_some_and(|t| t.terrain == aftermine_sim::map::Terrain::Rock);
                if !rocky {
                    continue;
                }
                let corner = spot.screen.floor();
                let dest = if quarter_turns % 2 == 1 {
                    vec2(spot.size.y, spot.size.x)
                } else {
                    spot.size
                };
                let origin = corner + (spot.size - dest) * 0.5;
                sprites.draw(
                    origin.x,
                    origin.y,
                    tint,
                    DrawTextureParams {
                        dest_size: Some(dest),
                        source: Some(sprites.rock_skirt()),
                        rotation: f32::from(quarter_turns) * std::f32::consts::FRAC_PI_2,
                        ..Default::default()
                    },
                );
            }
        }
    });
    // A tiered map's steps and ramps lie over the ground, under salvage and
    // frames.
    if let Some(levels) = levels {
        for_each_tile(map, view, |spot| {
            flush.tile();
            levels.draw_tile(view, spot.pos, ground.grade);
        });
    }
}

/// Scrap nodes and wrecks on the floor in view. Scrap draws at its live
/// amount only in sight; unseen ground shows what the player remembers
/// (frozen, like ghosts).
pub(super) fn draw_salvage(
    game: &crate::game::Scene<'_>,
    ground: &Ground<'_>,
    view: &GroundView,
    sprites: &Sprites,
) {
    // Exact and smooth, unlike the baked ground: salvage draws live, so rounding
    // would make each piece step against the rest as the zoom moves.
    let size = view.zoom() + 1.0;
    let paint = ground_paint(ground);
    for_each_tile(ground.map, view, |spot| {
        let (pos, tile) = (spot.pos, spot.tile);
        let seen_now = game.sees_tile(pos);
        let scrap = if seen_now {
            tile.scrap
        } else {
            game.my_vision().remembered_scrap(pos)
        };
        // Wrecks follow the same sight rule; a live node or rock outranks the
        // junk visually.
        let wreck = if seen_now {
            tile.wreck
        } else {
            game.my_vision().remembered_wreck(pos)
        };
        let (overlay, flip) = match (tile.terrain, scrap) {
            // Rock slabs, peak terraces, and pit drops are drawn by their own
            // passes after the tiles. A cliff tile shows the ground at its
            // foot, and the levels pass draws its face.
            (
                aftermine_sim::map::Terrain::Rock
                | aftermine_sim::map::Terrain::Peak
                | aftermine_sim::map::Terrain::Pit
                | aftermine_sim::map::Terrain::Cliff,
                _,
            ) => (None, false),
            (aftermine_sim::map::Terrain::Ground, 0) if wreck > 0 => (
                Some(sprites.wreck_pile_holding(wreck, spot.wave / 5)),
                spot.wave % 5 < 2,
            ),
            (aftermine_sim::map::Terrain::Ground, 0) => (None, false),
            (aftermine_sim::map::Terrain::Ground, s) => {
                (Some(sprites.scrap(s, RULES.scrap_node_amount)), false)
            }
        };
        let Some(source) = overlay else {
            return;
        };
        // Stamp what is on show; fade what is only remembered. The map stays
        // bounded: only tiles carrying salvage enter it.
        let fade = super::resource_memory_opacity(game, pos);
        let tint = paint(&spot).0;
        let tint = if fade < 1.0 {
            Color::new(tint.r, tint.g, tint.b, tint.a * fade)
        } else {
            tint
        };
        // A wreck pile's canvas is wider than its tile, and stays centered on it.
        let drawn = size * source.w / 64.0;
        let inset = (size - drawn) * 0.5;
        sprites.draw(
            spot.screen.x + inset,
            spot.screen.y + inset,
            tint,
            DrawTextureParams {
                dest_size: Some(vec2(drawn, drawn)),
                source: Some(source),
                flip_x: flip,
                ..Default::default()
            },
        );
    });
}

/// Unclaimed derelict Extractor frames, drawn as part of the map: a
/// collapsed 2x2 machine bed that says "rebuild here". A standing
/// building on the anchor covers its frame; unexplored ground hides it
/// like any other terrain fact.
pub(super) fn draw_extractor_frames(
    game: &crate::game::Scene<'_>,
    view: &GroundView,
    sprites: &Sprites,
) {
    let zoom = view.zoom();
    for &frame in game.state.map().extractor_frames() {
        if !crate::strategic_markers::extractor_frame_visible(game, frame) {
            continue;
        }
        let screen = view.to_screen(vec2(frame.x as f32, frame.y as f32));
        sprites.draw(
            screen.x,
            screen.y,
            WHITE,
            DrawTextureParams {
                dest_size: Some(vec2(zoom * 2.0 + 1.0, zoom * 2.0 + 1.0)),
                source: Some(sprites.extractor_frame()),
                ..Default::default()
            },
        );
    }
}

/// Battle scars: scorch decals where buildings died and warheads burst,
/// fading over 20 s.
pub(crate) fn draw_scorches(game: &crate::game::Scene<'_>, sprites: &Sprites) {
    let zoom = game.presentation.camera.zoom;
    for (at, age, width) in &game.presentation.scorches {
        let alpha = (1.0 - age / 20.0).clamp(0.0, 1.0) * 0.85;
        let size = zoom * width;
        let screen = game.presentation.camera.to_screen(*at);
        sprites.draw(
            screen.x - size * 0.5,
            screen.y - size * 0.5,
            Color::new(1.0, 1.0, 1.0, alpha),
            DrawTextureParams {
                dest_size: Some(vec2(size, size)),
                source: Some(sprites.scorch()),
                ..Default::default()
            },
        );
    }
}

#[cfg(test)]
mod tests;
