//! The ground as geometry built once per match. The ground passes draw both
//! layers once, at the art's own 64 pixels per tile, into recorded geometry
//! instead of the screen. A worker turns that into meshes over a small atlas
//! of the sprites they sample, and the meshes go to the GPU. Every frame then
//! draws them under one transform for the camera: nothing is baked or redrawn
//! as the view pans or zooms, and the whole ground moves as one image, so no
//! piece can step against another.
//!
//! The atlas is cut from the sprite pages with edge-extended gutters and
//! mipmaps. Its shader samples sharp within each art pixel and blends only
//! across art-pixel edges, so the art stays crisp at rest and does not crawl
//! as the view moves. Strokes the passes size by zoom are recorded at the
//! reference zoom, so they scale with the ground like the rest of its art.

use super::{Ground, GroundView, Layer};
use crate::assets::Sprites;
use crate::numeric::{self, Fit};
use anyhow::{Context, Result};
use macroquad::models::{RecordedGeometry, StaticMesh, Vertex};
use macroquad::prelude::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::thread::JoinHandle;

/// Logical pixels per tile the passes record at: the art's own scale, so the
/// rounding the passes do lands on art pixels.
const REFERENCE: f32 = 64.0;
/// Texels of edge extension around each atlas entry, enough for the mip
/// levels a far zoom samples.
const GUTTER: u32 = 4;
/// Width of the ground atlas, in texels.
const ATLAS_WIDTH: u32 = 1024;
/// Side of the white entry untextured fills sample.
const WHITE: u32 = 8;
/// Most vertices one mesh holds. Indices are 16-bit, and a smaller mesh
/// covers fewer rows of the map, so a view skips more of them.
const MESH_VERTICES: usize = 12_000;

/// What one run of a layer's recording drew: its vertices and indices, and
/// the sprite page they sample, `None` for untextured fills.
struct Run {
    page: Option<usize>,
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

/// Both layers as mesh data over their atlas, built off the main thread and
/// ready to upload.
pub(super) struct Built {
    atlas: Image,
    floor: Vec<MeshData>,
    raised: Vec<MeshData>,
}

/// One mesh's vertices, in world units, and its 16-bit indices.
struct MeshData {
    vertices: Vec<Vertex>,
    indices: Vec<u16>,
}

/// A rectangle of a sprite page, in texels, that recorded geometry samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Source {
    page: usize,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

/// Where a source landed in the ground atlas: its texels' top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    x: u32,
    y: u32,
}

/// A recorded triangle: its three vertices and the source it samples, `None`
/// for an untextured fill.
struct Triangle {
    vertices: [Vertex; 3],
    source: Option<Source>,
}

/// Records both layers of `ground` and hands the rest of the build to a
/// worker. Recording draws through macroquad, so it stays on this thread.
pub(super) fn start(ground: &Ground<'_>, sprites: &Sprites) -> Result<JoinHandle<Result<Built>>> {
    let pages = sprites.page_ids();
    let floor = runs(record(Layer::Floor, ground, sprites), &pages)?;
    let raised = runs(record(Layer::Raised, ground, sprites), &pages)?;
    let page_sizes = sprites.page_sizes();
    let page_paths = sprites.page_paths();
    std::thread::Builder::new()
        .name("static-ground".into())
        .spawn(move || build(floor, raised, &page_sizes, &page_paths))
        .context("starting the ground build")
}

/// Everything `layer` draws over its whole extent, recorded at
/// [`REFERENCE`] pixels per tile with world `(0, 0)` at the origin.
fn record(layer: Layer, ground: &Ground<'_>, sprites: &Sprites) -> Vec<RecordedGeometry> {
    let (lo, hi) = layer.extent(ground.map);
    let view = GroundView {
        zoom: REFERENCE,
        origin: Vec2::ZERO,
        lo,
        hi,
    };
    macroquad::models::begin_recording();
    layer.draw(ground, &view, sprites);
    macroquad::models::end_recording()
}

/// The recording with each run's texture named by its sprite page.
fn runs(
    recorded: Vec<RecordedGeometry>,
    pages: &[macroquad::miniquad::TextureId],
) -> Result<Vec<Run>> {
    recorded
        .into_iter()
        .map(|run| {
            let page = match run.texture {
                None => None,
                Some(id) => Some(
                    pages
                        .iter()
                        .position(|&page| page == id)
                        .context("the ground drew a texture that is not a sprite page")?,
                ),
            };
            Ok(Run {
                page,
                vertices: run.vertices,
                indices: run.indices,
            })
        })
        .collect()
}

/// The worker's part: decodes the sprite pages, cuts what the recording
/// samples into an atlas, and lays the triangles out as meshes over it. The
/// decoded pages are dropped once the atlas holds what it needs of them.
fn build(
    floor: Vec<Run>,
    raised: Vec<Run>,
    page_sizes: &[Vec2],
    page_paths: &[PathBuf],
) -> Result<Built> {
    let images = page_paths
        .iter()
        .map(|path| {
            let bytes =
                std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            Image::from_file_with_format(&bytes, None)
                .with_context(|| format!("decoding {}", path.display()))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut opaque = HashMap::new();
    let mut trim = |rect: Source| {
        *opaque
            .entry(rect)
            .or_insert_with(|| opaque_part(rect, &images))
    };
    let floor = triangles(floor, page_sizes, &mut trim);
    let raised = triangles(raised, page_sizes, &mut trim);
    let (atlas, slots, white) = pack(floor.iter().chain(&raised), &images)?;
    let size = vec2(f32::from(atlas.width), f32::from(atlas.height));
    Ok(Built {
        floor: meshes(&floor, &slots, white, size, page_sizes),
        raised: meshes(&raised, &slots, white, size, page_sizes),
        atlas,
    })
}

/// The recorded triangles in order, each with the page rectangle it samples.
/// A sprite's quad shrinks to the part of its rectangle that is not fully
/// transparent, and a quad with nothing to show goes, so the GPU shades no
/// empty texels: many ground sprites are mostly clear.
fn triangles(
    runs: Vec<Run>,
    page_sizes: &[Vec2],
    trim: &mut impl FnMut(Source) -> Option<Source>,
) -> Vec<Triangle> {
    let mut out = Vec::new();
    for run in runs {
        let mut at = 0;
        while at + 3 <= run.indices.len() {
            let ix = &run.indices[at..];
            let quad = ix.len() >= 6 && {
                let b = ix[0];
                ix[..6] == [b, b + 1, b + 2, b, b + 2, b + 3]
            };
            if let (true, Some(page)) = (quad, run.page) {
                let b = ix[0].fit::<usize>();
                let corners = [0, 1, 2, 3].map(|k| run.vertices[b + k]);
                at += 6;
                let size = page_sizes[page];
                let rect = source_of(&corners.map(|v| v.uv * size), page);
                let Some(kept) = trim(rect) else {
                    continue;
                };
                let corners = if kept == rect {
                    corners
                } else {
                    shrink(corners, rect, kept, size)
                };
                for tri in [[0, 1, 2], [0, 2, 3]] {
                    out.push(Triangle {
                        vertices: tri.map(|k| corners[k]),
                        source: Some(kept),
                    });
                }
                continue;
            }
            let vertices = [0, 1, 2].map(|i| run.vertices[ix[i].fit::<usize>()]);
            at += 3;
            let source = run
                .page
                .map(|page| source_of(&vertices.map(|v| v.uv * page_sizes[page]), page));
            out.push(Triangle { vertices, source });
        }
    }
    out
}

/// The page rectangle, in whole texels, that texel coordinates span.
fn source_of(texels: &[Vec2], page: usize) -> Source {
    let lo = texels.iter().fold(Vec2::MAX, |a, &b| a.min(b));
    let hi = texels.iter().fold(Vec2::MIN, |a, &b| a.max(b));
    let x0 = numeric::to_u32(lo.x.round().max(0.0));
    let y0 = numeric::to_u32(lo.y.round().max(0.0));
    Source {
        page,
        x0,
        y0,
        x1: numeric::to_u32(hi.x.round()).max(x0 + 1),
        y1: numeric::to_u32(hi.y.round()).max(y0 + 1),
    }
}

/// The part of `rect` holding any texel that is not fully transparent, grown
/// by a texel so a filtered edge keeps its fade; `None` when every texel is
/// clear.
fn opaque_part(rect: Source, pages: &[Image]) -> Option<Source> {
    let page = &pages[rect.page];
    let width = u32::from(page.width);
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in rect.y0..rect.y1.min(u32::from(page.height)) {
        for x in rect.x0..rect.x1.min(width) {
            if page.bytes[((y * width + x) * 4 + 3).fit::<usize>()] > 0 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    (x0 < x1).then(|| Source {
        page: rect.page,
        x0: x0.saturating_sub(1).max(rect.x0),
        y0: y0.saturating_sub(1).max(rect.y0),
        x1: (x1 + 1).min(rect.x1),
        y1: (y1 + 1).min(rect.y1),
    })
}

/// A sprite quad cut down from `rect` to `kept`: each corner moves to where
/// the quad's own mapping from texels to positions puts the matching corner
/// of `kept`, so the art lands exactly where it did.
fn shrink(corners: [Vertex; 4], rect: Source, kept: Source, page: Vec2) -> [Vertex; 4] {
    let texel = |v: &Vertex| v.uv * page;
    let (t0, t1, t3) = (texel(&corners[0]), texel(&corners[1]), texel(&corners[3]));
    let (p0, p1, p3) = (
        corners[0].position.truncate(),
        corners[1].position.truncate(),
        corners[3].position.truncate(),
    );
    let texels = Mat2::from_cols(t1 - t0, t3 - t0);
    if texels.determinant().abs() < 1e-6 {
        return corners;
    }
    let to_position = Mat2::from_cols(p1 - p0, p3 - p0) * texels.inverse();
    let edge = |t: f32, from: (u32, u32), to: (u32, u32)| {
        if (t - from.0 as f32).abs() <= (t - from.1 as f32).abs() {
            to.0 as f32
        } else {
            to.1 as f32
        }
    };
    corners.map(|v| {
        let t = texel(&v);
        let moved = vec2(
            edge(t.x, (rect.x0, rect.x1), (kept.x0, kept.x1)),
            edge(t.y, (rect.y0, rect.y1), (kept.y0, kept.y1)),
        );
        let position = p0 + to_position * (moved - t0);
        Vertex {
            position: vec3(position.x, position.y, v.position.z),
            uv: moved / page,
            ..v
        }
    })
}

/// Packs every source the triangles sample, and a white entry for fills, into
/// one atlas with edge-extended gutters, premultiplied. Returns the atlas,
/// each source's slot, and the white entry's slot.
fn pack<'a>(
    triangles: impl Iterator<Item = &'a Triangle>,
    pages: &[Image],
) -> Result<(Image, HashMap<Source, Slot>, Slot)> {
    let mut sources: Vec<Source> = triangles.filter_map(|t| t.source).collect();
    sources.sort_by_key(|s| {
        (
            std::cmp::Reverse(s.y1 - s.y0),
            s.page,
            s.y0,
            s.x0,
            s.x1,
            s.y1,
        )
    });
    sources.dedup();
    let (mut x, mut y, mut row) = (0u32, 0u32, 0u32);
    let mut place = |w: u32, h: u32| {
        let (cw, ch) = (w + 2 * GUTTER, h + 2 * GUTTER);
        if x + cw > ATLAS_WIDTH {
            x = 0;
            y += row;
            row = 0;
        }
        let slot = Slot {
            x: x + GUTTER,
            y: y + GUTTER,
        };
        x += cw;
        row = row.max(ch);
        slot
    };
    let white = place(WHITE, WHITE);
    let mut slots = HashMap::new();
    for source in &sources {
        anyhow::ensure!(
            source.x1 - source.x0 + 2 * GUTTER <= ATLAS_WIDTH,
            "ground sprite wider than the ground atlas"
        );
        let slot = place(source.x1 - source.x0, source.y1 - source.y0);
        slots.insert(*source, slot);
    }
    let height = (y + row).next_power_of_two();
    let mut atlas = Image {
        bytes: vec![0; (ATLAS_WIDTH * height * 4).fit()],
        width: ATLAS_WIDTH.fit(),
        height: height.fit(),
    };
    fill(&mut atlas, white, WHITE, WHITE, |_, _| [255, 255, 255, 255]);
    for (source, slot) in &slots {
        let page = &pages[source.page];
        let (w, h) = (source.x1 - source.x0, source.y1 - source.y0);
        fill(&mut atlas, *slot, w, h, |sx, sy| {
            let px = source.x0 + sx;
            let py = source.y0 + sy;
            let at = ((py * u32::from(page.width) + px) * 4).fit::<usize>();
            let [r, g, b, a] = [0, 1, 2, 3].map(|i| u32::from(page.bytes[at + i]));
            let premultiply = |c: u32| ((c * a + 127) / 255).fit::<u8>();
            [premultiply(r), premultiply(g), premultiply(b), a.fit()]
        });
    }
    Ok((atlas, slots, white))
}

/// Writes a `w` × `h` entry at `slot`, reading texel `(x, y)` of it from
/// `texel`, and extends its edges into the gutter around it.
fn fill(atlas: &mut Image, slot: Slot, w: u32, h: u32, texel: impl Fn(u32, u32) -> [u8; 4]) {
    let width = u32::from(atlas.width);
    let g = i64::from(GUTTER);
    for dy in -g..i64::from(h) + g {
        for dx in -g..i64::from(w) + g {
            let sx = dx.clamp(0, i64::from(w) - 1).fit::<u32>();
            let sy = dy.clamp(0, i64::from(h) - 1).fit::<u32>();
            let ax = (i64::from(slot.x) + dx).fit::<u32>();
            let ay = (i64::from(slot.y) + dy).fit::<u32>();
            let at = ((ay * width + ax) * 4).fit::<usize>();
            atlas.bytes[at..at + 4].copy_from_slice(&texel(sx, sy));
        }
    }
}

/// The triangles as meshes in world units, sampling the ground atlas, split
/// where 16-bit indices run out. Each vertex carries the atlas rectangle of
/// its source in `normal`, so sampling never strays outside it.
fn meshes(
    triangles: &[Triangle],
    slots: &HashMap<Source, Slot>,
    white: Slot,
    atlas: Vec2,
    page_sizes: &[Vec2],
) -> Vec<MeshData> {
    let mut parts = Vec::new();
    let mut vertices: Vec<Vertex> = Vec::new();
    let mut indices: Vec<u16> = Vec::new();
    let bounds = |slot: Slot, w: u32, h: u32| {
        vec4(
            slot.x as f32 / atlas.x,
            slot.y as f32 / atlas.y,
            (slot.x + w) as f32 / atlas.x,
            (slot.y + h) as f32 / atlas.y,
        )
    };
    for triangle in triangles {
        if vertices.len() + 3 > MESH_VERTICES {
            parts.push(MeshData {
                vertices: std::mem::take(&mut vertices),
                indices: std::mem::take(&mut indices),
            });
        }
        let (rect, remap): (Vec4, Box<dyn Fn(Vec2) -> Vec2>) = if let Some(source) = triangle.source
        {
            let slot = slots[&source];
            let page = page_sizes[source.page];
            let offset = vec2(
                slot.x as f32 - source.x0 as f32,
                slot.y as f32 - source.y0 as f32,
            );
            (
                bounds(slot, source.x1 - source.x0, source.y1 - source.y0),
                Box::new(move |uv: Vec2| (uv * page + offset) / atlas),
            )
        } else {
            let center = (vec2(white.x as f32, white.y as f32) + WHITE as f32 * 0.5) / atlas;
            (bounds(white, WHITE, WHITE), Box::new(move |_| center))
        };
        for vertex in triangle.vertices {
            indices.push(vertices.len().fit());
            vertices.push(Vertex {
                position: vec3(
                    vertex.position.x / REFERENCE,
                    vertex.position.y / REFERENCE,
                    0.0,
                ),
                uv: remap(vertex.uv),
                color: vertex.color,
                normal: rect,
            });
        }
    }
    if !vertices.is_empty() {
        parts.push(MeshData { vertices, indices });
    }
    parts
}

/// Both ground layers on the GPU, ready to draw under any view.
pub(super) struct StaticGround {
    atlas: Texture2D,
    floor: Vec<Part>,
    raised: Vec<Part>,
}

/// One mesh of a layer and the world rectangle it covers. A layer's meshes
/// follow its draw order, and the passes cross the map row by row, so each
/// covers a band of rows a view can skip whole.
struct Part {
    mesh: StaticMesh,
    lo: Vec2,
    hi: Vec2,
}

impl StaticGround {
    /// Puts a finished build on the GPU.
    pub(super) fn upload(built: Built) -> Self {
        let atlas = Texture2D::from_rgba8_mipmapped(
            built.atlas.width,
            built.atlas.height,
            &built.atlas.bytes,
        );
        let upload = |parts: Vec<MeshData>| {
            parts
                .into_iter()
                .map(|part| {
                    let (lo, hi) =
                        part.vertices
                            .iter()
                            .fold((Vec2::MAX, Vec2::MIN), |(lo, hi), v| {
                                (lo.min(v.position.truncate()), hi.max(v.position.truncate()))
                            });
                    Part {
                        mesh: StaticMesh::new(&part.vertices, &part.indices),
                        lo,
                        hi,
                    }
                })
                .collect()
        };
        Self {
            floor: upload(built.floor),
            raised: upload(built.raised),
            atlas,
        }
    }

    /// Draws `layer` under `view`: the whole layer, one transform, no
    /// rounding of its own.
    pub(super) fn draw(&self, layer: Layer, view: &GroundView, shade: &GroundShade) {
        let parts = match layer {
            Layer::Floor => &self.floor,
            Layer::Raised => &self.raised,
        };
        // Device pixels per art texel: the art holds REFERENCE texels a tile.
        let per_texel = view.zoom * screen_dpi_scale() / REFERENCE;
        let level = (1.0 / per_texel).log2().max(0.0);
        let atlas = self.atlas.size();
        shade
            .material
            .set_uniform("Texel", vec4(per_texel, level, atlas.x, atlas.y));
        gl_use_material(&shade.material);
        let model = model(view);
        for part in parts {
            let apart = part.hi.x < view.lo.x
                || part.lo.x > view.hi.x
                || part.hi.y < view.lo.y
                || part.lo.y > view.hi.y;
            if !apart {
                macroquad::models::draw_static_mesh(&part.mesh, Some(&self.atlas), model);
            }
        }
        gl_use_default_material();
    }
}

/// The one transform the whole ground draws under: world units to the
/// view's logical pixels, unrounded, so no piece moves on its own.
fn model(view: &GroundView) -> Mat4 {
    Mat4::from_translation(vec3(view.origin.x, view.origin.y, 0.0))
        * Mat4::from_scale(vec3(view.zoom, view.zoom, 1.0))
}

/// The shader the ground draws with. It lives as long as the sprites:
/// macroquad deletes a material's pipeline as soon as it drops, even under
/// draws still queued for the frame, and a match's ground drops whenever the
/// match does.
pub(crate) struct GroundShade {
    material: Material,
}

impl GroundShade {
    /// Sharp sampling: nearest within an art pixel, blended across art-pixel
    /// edges over one screen pixel, and plain mipmapped sampling once a
    /// screen pixel spans more than an art pixel; always inside the entry's
    /// own rectangle. The screen's pixels per texel arrive as a uniform from
    /// the zoom, so no fragment works out its own derivatives. `Texel` is
    /// `(pixels per texel, mip level, atlas width, atlas height)`. Metal
    /// samples that mip level; GLSL ES 1.00 can only bias the level the GPU
    /// picks, so OpenGL leaves the choice to the GPU, which picks the same
    /// level from the plain texel coordinates a zoom out samples.
    pub(crate) fn load() -> Result<Self> {
        use macroquad::miniquad::{
            BlendFactor, BlendState, BlendValue, Equation, PipelineParams, UniformDesc, UniformType,
        };
        let vertex = r"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
attribute vec4 normal;
uniform mat4 Model;
uniform mat4 Projection;
varying highp vec2 uv;
varying lowp vec4 color;
varying highp vec4 bounds;
void main(){
    gl_Position=Projection*Model*vec4(position,1.0);
    uv=texcoord;
    color=color0/255.0;
    bounds=normal;
}
";
        let fragment = r"#version 100
precision highp float;
varying highp vec2 uv;
varying lowp vec4 color;
varying highp vec4 bounds;
uniform vec4 Texel;
uniform sampler2D Texture;
void main(){
    vec2 size=Texel.zw;
    vec2 texel=uv*size;
    vec2 centre=floor(texel+0.5);
    vec2 sharp=centre+clamp((texel-centre)*max(Texel.x,1.0),-0.5,0.5)/max(Texel.x,1.0);
    sharp=clamp(sharp,bounds.xy*size+0.5,bounds.zw*size-0.5);
    vec4 pixel=texture2D(Texture,sharp/size);
    gl_FragColor=vec4(pixel.rgb*color.rgb*color.a,pixel.a*color.a);
}
";
        let metal = format!(
            r"{header}struct Uniforms {{ float4x4 Projection; float4x4 Model; float4 _Time; float4 Texel; }};
struct Varyings {{ float4 position [[position]]; float2 uv; float4 color; float4 bounds; }};
vertex Varyings vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {{
    Varyings out;
    out.position = u.Projection * u.Model * float4(v.position, 1.0);
    out.uv = v.texcoord;
    out.color = v.color0 / 255.0;
    out.bounds = v.normal;
    return out;
}}
fragment float4 fragmentShader(Varyings in [[stage_in]], constant Uniforms& u [[buffer(0)]],
    texture2d<float> Texture [[texture(0)]], sampler TextureSampler [[sampler(0)]]) {{
    float2 size = u.Texel.zw;
    float2 texel = in.uv * size;
    float2 centre = floor(texel + 0.5);
    float2 sharp = centre + clamp((texel - centre) * max(u.Texel.x, 1.0), -0.5, 0.5) / max(u.Texel.x, 1.0);
    sharp = clamp(sharp, in.bounds.xy * size + 0.5, in.bounds.zw * size - 0.5);
    float4 pixel = Texture.sample(TextureSampler, sharp / size, level(u.Texel.y));
    return float4(pixel.rgb * in.color.rgb * in.color.a, pixel.a * in.color.a);
}}
",
            header = crate::shader::METAL_VERTEX,
        );
        let material = load_material(
            crate::shader::source(vertex, fragment, &metal),
            MaterialParams {
                pipeline_params: PipelineParams {
                    color_blend: Some(BlendState::new(
                        Equation::Add,
                        BlendFactor::One,
                        BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                    )),
                    ..Default::default()
                },
                uniforms: vec![UniformDesc::new("Texel", UniformType::Float4)],
                textures: vec![],
            },
        )
        .context("loading the ground shader")?;
        Ok(Self { material })
    }
}

#[cfg(test)]
mod tests;
