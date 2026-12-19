//! Independent sprite reductions and premultiplied-alpha sampling.
use crate::numeric;
use crate::numeric::Fit;
use anyhow::{Context, Result};
use macroquad::prelude::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
const PAGE: usize = 2048;
const LEVELS: [usize; 4] = [1, 2, 4, 8];
/// The coarsest level's reduction factor, in source pixels per texel.
const COARSEST: u32 = 8;
/// The pages one shader can read: miniquad binds twelve images to a shader and
/// macroquad keeps two of them.
const MAX_PAGES: usize = 10;
type Source = [u32; 4];
#[derive(Debug, Clone, Copy)]
/// Where one level of a sprite is: its page among the shader's pages, and
/// its rectangle there. The packer works in texels; a baked sprite holds the
/// rectangle as a fraction of its page.
struct Region {
    page: usize,
    rect: Rect,
}
/// A sprite's packed levels, holding only its [`packed_area`].
#[derive(Debug, Clone, Copy)]
struct Packed {
    levels: [Region; 4],
    /// The packed area as a fraction of the whole sprite.
    area: Rect,
}
pub(crate) struct EntityLod {
    /// Bound to `material` by id, so they must live as long as it does.
    _pages: Vec<Texture2D>,
    material: Material,
    sprites: HashMap<Source, Packed>,
    bounds: HashMap<Source, Rect>,
    contacts: HashMap<Source, crate::sprite_contact::SpriteContact>,
    mesh: RefCell<Mesh>,
}
fn source_key(rect: Rect) -> Source {
    [
        numeric::to_u32(rect.x),
        numeric::to_u32(rect.y),
        numeric::to_u32(rect.w),
        numeric::to_u32(rect.h),
    ]
}
fn has_stem(name: &str, stem: &str) -> bool {
    name == stem
        || name
            .strip_prefix(stem)
            .is_some_and(|rest| rest.starts_with('_'))
}
/// Units and the accessories drawn with them in the units' pass.
fn unit_stems() -> impl Iterator<Item = &'static str> {
    aftermine_sim::UnitKind::ALL
        .iter()
        .map(|&k| crate::assets::unit_stem(k))
        .chain(["scout_radar"])
}
/// Everything drawn on the map but units: works, their defense mounts and
/// the field.
fn field_stems() -> impl Iterator<Item = &'static str> {
    aftermine_sim::BuildingKind::ALL
        .iter()
        .map(|&k| crate::assets::building_stem(k))
        .chain(
            aftermine_sim::BuildingKind::ALL
                .iter()
                .filter_map(|&k| crate::look::defense(k))
                .map(|defense| defense.mount),
        )
        .chain(["scrap", "wreck_pile", "extractor_frame"])
}
/// Interface sprites drawn well below their art's size: controller icons,
/// which sit inline with text 11 to 18 px tall.
fn interface_stems() -> impl Iterator<Item = &'static str> {
    ["pad"].into_iter()
}
fn is_entity_source(name: &str) -> bool {
    let name = name.strip_prefix("rig_").unwrap_or(name);
    unit_stems()
        .chain(field_stems())
        .chain(interface_stems())
        .any(|stem| has_stem(name, stem))
}
fn entity_sources(manifest: &HashMap<String, [f32; 4]>) -> BTreeSet<Source> {
    manifest
        .iter()
        .filter(|(name, _)| is_entity_source(name))
        .map(|(_, row)| row.map(numeric::to_u32))
        .collect()
}

fn lod_mix(source: Vec2, physical: Vec2) -> (usize, usize, f32) {
    let ratio = (source.x / physical.x.max(1.0)).max(source.y / physical.y.max(1.0));
    let lod = (ratio.log2() - 0.4).clamp(0.0, 3.0);
    (
        numeric::to_usize(lod.floor()),
        numeric::to_usize(lod.ceil()),
        lod.fract(),
    )
}
fn opaque_bounds(image: &Image, source: Source) -> Rect {
    let [x, y, w, h] = source;
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for sy in 0..h {
        for sx in 0..w {
            if image.bytes[(((y + sy) * u32::from(image.width) + x + sx) * 4 + 3) as usize] > 8 {
                left = left.min(sx);
                top = top.min(sy);
                right = right.max(sx + 1);
                bottom = bottom.max(sy + 1);
            }
        }
    }
    if right == 0 {
        return Rect::new(0.0, 0.0, 1.0, 1.0);
    }
    Rect::new(
        left as f32 / w as f32,
        top as f32 / h as f32,
        (right - left) as f32 / w as f32,
        (bottom - top) as f32 / h as f32,
    )
}
/// The part of a sprite its levels pack, relative to its corner: the
/// texels with any alpha, grown by at least one coarsest-level texel and
/// aligned to that level, within the sprite. Every level then samples
/// transparent texels at the area's edge just as the whole sprite would,
/// so drawing the area alone looks the same.
fn packed_area(image: &Image, source: Source) -> Source {
    let [x, y, w, h] = source;
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for sy in 0..h {
        for sx in 0..w {
            if image.bytes[(((y + sy) * u32::from(image.width) + x + sx) * 4 + 3) as usize] > 0 {
                left = left.min(sx);
                top = top.min(sy);
                right = right.max(sx + 1);
                bottom = bottom.max(sy + 1);
            }
        }
    }
    if right == 0 {
        return [0, 0, COARSEST, COARSEST];
    }
    let low = |edge: u32| edge.saturating_sub(COARSEST) / COARSEST * COARSEST;
    let high = |edge: u32, limit: u32| ((edge + COARSEST).div_ceil(COARSEST) * COARSEST).min(limit);
    let (left, top) = (low(left), low(top));
    [left, top, high(right, w) - left, high(bottom, h) - top]
}
fn contact_sources(manifest: &HashMap<String, [f32; 4]>) -> BTreeSet<Source> {
    manifest
        .iter()
        .filter(|(name, _)| {
            (aftermine_sim::UnitKind::ALL.iter().any(|&kind| {
                let stem = crate::assets::unit_stem(kind);
                // Only tinted rows: a stem's untinted extras, such as cargo
                // meters, carry no accent twin and take no contacts.
                [
                    stem.to_owned(),
                    format!("rig_{stem}_hull"),
                    format!("rig_{stem}_body"),
                ]
                .iter()
                .any(|prefix| {
                    name.strip_prefix(prefix.as_str()).is_some_and(|suffix| {
                        (suffix.is_empty() || suffix.starts_with('_'))
                            && manifest.contains_key(&format!("{prefix}_accent{suffix}"))
                    })
                })
            }) || name.starts_with("scrap_")
                || *name == "wreck_pile"
                || aftermine_sim::BuildingKind::ALL.iter().any(|&kind| {
                    name.strip_prefix("rig_")
                        .unwrap_or(name)
                        .strip_prefix(crate::assets::building_stem(kind))
                        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('_'))
                }))
                && !name.contains("_accent")
        })
        .map(|(_, row)| row.map(numeric::to_u32))
        .collect()
}
/// What [`EntityLod`] derives from the atlas on the CPU: the packed levels
/// and every sprite's bounds and contacts.
struct Baked {
    sprites: HashMap<Source, Packed>,
    bounds: HashMap<Source, Rect>,
    contacts: HashMap<Source, crate::sprite_contact::SpriteContact>,
    pages: Vec<Image>,
}

/// The full-size level of a sprite, which stays on its atlas page: the page
/// and the packed area's texels there.
#[derive(Debug, Clone, Copy)]
struct Original {
    page: usize,
    rect: Rect,
}

/// What the reductions need from the atlas, taken one decoded page at a
/// time so the caller never holds more than one: each sprite's bounds,
/// contact and packed area, and its reduced levels ready to pack.
pub(crate) struct Bake {
    page_height: u32,
    contact_sources: BTreeSet<Source>,
    /// Sprites whose page has not been taken yet.
    pending: BTreeSet<Source>,
    bounds: HashMap<Source, Rect>,
    contacts: HashMap<Source, crate::sprite_contact::SpriteContact>,
    areas: BTreeMap<Source, Source>,
    reduced: HashMap<(Source, usize), Image>,
    originals: HashMap<Source, Original>,
    /// Each atlas page's size in texels, as taken.
    page_sizes: BTreeMap<usize, Vec2>,
}

impl Bake {
    /// A bake of the sprites `manifest` names, on pages `page_height` tall.
    pub(crate) fn new(manifest: &HashMap<String, [f32; 4]>, page_height: f32) -> Result<Self> {
        let pending = entity_sources(manifest);
        for key in &pending {
            anyhow::ensure!(
                key[2] >= 8 && key[3] >= 8 && key[2] % 8 == 0 && key[3] % 8 == 0,
                "sprite dimensions must be multiples of eight"
            );
            anyhow::ensure!(
                key[2] as usize + 4 <= PAGE && key[3] as usize + 4 <= PAGE,
                "sprite exceeds texture page"
            );
        }
        Ok(Self {
            page_height: numeric::to_u32(page_height),
            contact_sources: contact_sources(manifest),
            pending,
            bounds: HashMap::new(),
            contacts: HashMap::new(),
            areas: BTreeMap::new(),
            reduced: HashMap::new(),
            originals: HashMap::new(),
            page_sizes: BTreeMap::new(),
        })
    }

    /// Takes what the bake needs from atlas page `page`, `original`.
    pub(crate) fn page(&mut self, page: usize, original: &Image) -> Result<()> {
        let on_page: Vec<Source> = self
            .pending
            .iter()
            .copied()
            .filter(|&key| self.page_of(key) == page)
            .collect();
        self.page_sizes.insert(
            page,
            vec2(f32::from(original.width), f32::from(original.height)),
        );
        for key in on_page {
            self.pending.remove(&key);
            let local = [key[0], key[1] % self.page_height, key[2], key[3]];
            anyhow::ensure!(
                local[0] + local[2] <= u32::from(original.width)
                    && local[1] + local[3] <= u32::from(original.height),
                "sprite exceeds source atlas page"
            );
            self.bounds.insert(key, opaque_bounds(original, local));
            let area = packed_area(original, local);
            self.areas.insert(key, area);
            if self.contact_sources.contains(&key) {
                self.contacts.insert(
                    key,
                    crate::sprite_contact::SpriteContact::capture(original, local),
                );
            }
            let at = [local[0] + area[0], local[1] + area[1], area[2], area[3]];
            // The full size is the original's own texels, read in place.
            self.originals.insert(
                key,
                Original {
                    page,
                    rect: Rect::new(at[0] as f32, at[1] as f32, at[2] as f32, at[3] as f32),
                },
            );
            for (level, &factor) in LEVELS.iter().enumerate().skip(1) {
                self.reduced
                    .insert((key, level), reduce(original, at, factor));
            }
        }
        Ok(())
    }

    fn page_of(&self, key: Source) -> usize {
        (key[1] / self.page_height).fit()
    }

    /// Packs the reduced levels, each dropped as it goes into its page.
    fn finish(self) -> Result<Baked> {
        if let Some(&key) = self.pending.first() {
            anyhow::bail!("sprite on missing atlas page {}", self.page_of(key));
        }
        let Self {
            bounds,
            contacts,
            areas,
            mut reduced,
            originals,
            page_sizes,
            ..
        } = self;
        let (packer, regions) = pack(&areas, |key, _, level| {
            // Every taken sprite reduced all its levels, so none is missing.
            reduced.remove(&(key, level)).unwrap_or_else(Image::empty)
        });
        // The original pages follow the packed ones in the shader's pages.
        let packed_pages = packer.images.len();
        let mut sprites = HashMap::new();
        for (key, original) in &originals {
            let size = page_sizes[&original.page];
            let full = Region {
                page: packed_pages + original.page,
                rect: Rect::new(
                    original.rect.x / size.x,
                    original.rect.y / size.y,
                    original.rect.w / size.x,
                    original.rect.h / size.y,
                ),
            };
            let area = areas[key];
            sprites.insert(
                *key,
                Packed {
                    levels: [full; 4],
                    area: Rect::new(
                        area[0] as f32 / key[2] as f32,
                        area[1] as f32 / key[3] as f32,
                        area[2] as f32 / key[2] as f32,
                        area[3] as f32 / key[3] as f32,
                    ),
                },
            );
        }
        for (key, level, region) in regions {
            if let Some(packed) = sprites.get_mut(&key) {
                packed.levels[level] = Region {
                    page: region.page,
                    rect: Rect::new(
                        region.rect.x / PAGE as f32,
                        region.rect.y / PAGE as f32,
                        region.rect.w / PAGE as f32,
                        region.rect.h / PAGE as f32,
                    ),
                };
            }
        }
        Ok(Baked {
            sprites,
            bounds,
            contacts,
            pages: packer.images,
        })
    }
}

impl EntityLod {
    /// Packs and uploads the reductions `bake` took from the atlas pages,
    /// dropping each packed page once it is on the GPU. The full-size level
    /// reads `originals`, the atlas pages themselves.
    pub(crate) fn load(bake: Bake, originals: &[Texture2D]) -> Result<Self> {
        let Baked {
            sprites,
            bounds,
            contacts,
            pages,
        } = bake.finish()?;
        let packed = pages.len();
        let pages: Vec<_> = pages
            .into_iter()
            .map(|image| {
                let t = Texture2D::from_image(&image);
                t.set_filter(FilterMode::Linear);
                t
            })
            .chain(originals.iter().cloned())
            .collect();
        let material = blend_material(&pages, packed)?;
        Ok(Self {
            _pages: pages,
            material,
            sprites,
            bounds,
            contacts,
            mesh: RefCell::new(Mesh {
                vertices: vec![Vertex::new(0.0, 0.0, 0.0, 0.0, 0.0, WHITE); 4],
                indices: vec![0, 1, 2, 0, 2, 3],
                texture: None,
            }),
        })
    }

    pub(crate) fn contact(
        &self,
        source: Rect,
        from: Vec2,
        aim: Vec2,
        origin: Vec2,
        size: Vec2,
    ) -> Option<Vec2> {
        self.contacts
            .get(&source_key(source))?
            .contact(from, aim, origin, size)
    }
    pub(crate) fn bounds(&self, source: Rect) -> Rect {
        self.bounds
            .get(&source_key(source))
            .copied()
            .unwrap_or(Rect::new(0.0, 0.0, 1.0, 1.0))
    }
    pub(crate) fn draw(&self, position: Vec2, tint: Color, params: &DrawTextureParams) -> bool {
        let (Some(source), Some(dest)) = (params.source, params.dest_size) else {
            return false;
        };
        let Some(packed) = self.sprites.get(&source_key(source)) else {
            return false;
        };
        let (low, high, blend) = lod_mix(vec2(source.w, source.h), dest * screen_dpi_scale());
        let a = packed.levels[low];
        let b = packed.levels[high];
        // Keep the compatible material through intervening ordinary 2D draws.
        // The screen boundary restores the default material; per-sprite resets split batches.
        gl_use_material(&self.material);
        let mut mesh = self.mesh.borrow_mut();
        mesh.vertices.copy_from_slice(&sprite_vertices(
            position,
            tint,
            params,
            packed.area,
            [a, b],
            blend,
        ));
        draw_mesh(&mesh);

        true
    }
}
/// Packs every sprite's reduced levels in [`packing_order`], each made by
/// `image` from the sprite and its packed area, with the region each level
/// takes. The full size stays on the atlas page and is not packed.
fn pack(
    areas: &BTreeMap<Source, Source>,
    mut image: impl FnMut(Source, Source, usize) -> Image,
) -> (Packer, Vec<(Source, usize, Region)>) {
    let mut packer = Packer::new();
    let regions = packing_order(areas)
        .into_iter()
        .map(|(key, level)| {
            let region = packer.insert(&image(key, areas[&key], level));
            (key, level, region)
        })
        .collect();
    (packer, regions)
}

/// Tallest first, so small sprites cannot waste tall rows.
fn packing_order(areas: &BTreeMap<Source, Source>) -> Vec<(Source, usize)> {
    let mut entries: Vec<_> = areas
        .iter()
        .flat_map(|(&key, &area)| (1..LEVELS.len()).map(move |level| (key, area, level)))
        .collect();
    entries.sort_by_key(|&(key, area, level)| {
        let factor = LEVELS[level].fit::<u32>();
        (
            std::cmp::Reverse(area[3] / factor),
            std::cmp::Reverse(area[2] / factor),
            key,
            level,
        )
    });
    entries
        .into_iter()
        .map(|(key, _, level)| (key, level))
        .collect()
}

/// The quad drawing `area`, a fraction of the whole sprite, sampled from
/// the two packed levels `[a, b]` that hold it.
fn sprite_vertices(
    position: Vec2,
    tint: Color,
    params: &DrawTextureParams,
    area: Rect,
    [a, b]: [Region; 2],
    blend: f32,
) -> [Vertex; 4] {
    let pages = sampled_pages(a.page, b.page);
    let mut origin = position;
    let mut size = params.dest_size.unwrap();
    if params.flip_x {
        origin.x += size.x;
        size.x = -size.x;
    }
    if params.flip_y {
        origin.y += size.y;
        size.y = -size.y;
    }
    let pivot = params.pivot.unwrap_or(origin + size * 0.5);
    let turn = Vec2::from_angle(params.rotation);
    [
        vec2(0.0, 0.0),
        vec2(1.0, 0.0),
        vec2(1.0, 1.0),
        vec2(0.0, 1.0),
    ]
    .map(|corner| {
        let offset = origin + (area.point() + corner * area.size()) * size - pivot;
        let pos = pivot + turn.rotate(offset);
        let uv = a.rect.point() + corner * a.rect.size();
        let reduced = b.rect.point() + corner * b.rect.size();
        let mut vertex = Vertex::new(pos.x, pos.y, 0.0, uv.x, uv.y, tint);
        // Macroquad reserves normal for user data; ordinary 2D draws leave it zero.
        vertex.normal = vec4(reduced.x, reduced.y, blend, pages);
        vertex
    })
}

/// The two pages a sprite samples, as one vertex field. Ordinary 2D draws leave
/// that field zero, which is how the shader tells them from sprites.
fn sampled_pages(full: usize, reduced: usize) -> f32 {
    (1 + full + reduced * MAX_PAGES) as f32
}

fn page_name(page: usize) -> String {
    format!("Page{page}")
}

fn sprite_vertex_shader() -> String {
    format!(
        r"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;
attribute vec4 normal;
uniform mat4 Model;
uniform mat4 Projection;
varying highp vec2 uv;
varying lowp vec4 color;
varying highp vec4 sampling;
varying highp vec2 pages;
void main(){{
    gl_Position=Projection*Model*vec4(position,1.0);
    uv=texcoord;
    color=color0/255.0;
    sampling=normal;
    pages=vec2(mod(normal.w-1.0,{MAX_PAGES}.0),floor((normal.w-1.0)/{MAX_PAGES}.0));
}}
"
    )
}

fn sprite_fragment_shader(pages: &[Option<Vec2>]) -> String {
    let samplers = (0..pages.len())
        .map(|page| format!("uniform sampler2D {};\n", page_name(page)))
        .collect::<Vec<_>>()
        .concat();
    let choices = pages
        .iter()
        .enumerate()
        .map(|(page, size)| match size {
            None => format!(
                "    if (index<{page}.5) return texture2D({},at);\n",
                page_name(page)
            ),
            Some(size) => format!(
                "    if (index<{page}.5) return filtered({},at,vec2({:.1},{:.1}));\n",
                page_name(page),
                size.x,
                size.y
            ),
        })
        .collect::<Vec<_>>()
        .concat();
    format!(
        r"#version 100
precision highp float;
varying highp vec2 uv;
varying lowp vec4 color;
varying highp vec4 sampling;
varying highp vec2 pages;
uniform sampler2D Texture;
{samplers}vec4 premultiplied(vec4 p){{
    return vec4(p.rgb*p.a,p.a);
}}
vec4 filtered(sampler2D page,vec2 at,vec2 size){{
    vec2 texel=at*size-0.5;
    vec2 base=floor(texel);
    vec2 f=texel-base;
    vec2 a=(base+0.5)/size;
    vec2 step=1.0/size;
    vec4 top=mix(premultiplied(texture2D(page,a)),premultiplied(texture2D(page,a+vec2(step.x,0.0))),f.x);
    vec4 bottom=mix(premultiplied(texture2D(page,a+vec2(0.0,step.y))),premultiplied(texture2D(page,a+step)),f.x);
    return mix(top,bottom,f.y);
}}
vec4 page(float index,vec2 at){{
{choices}    return vec4(0.0);
}}
void main(){{
    vec4 pixel;
    if (sampling.w > 0.5) {{
        pixel=page(pages.x,uv);
        if (sampling.z>0.0) pixel=mix(pixel,page(pages.y,sampling.xy),sampling.z);
    }} else {{
        pixel=texture2D(Texture,uv);
        pixel.rgb*=pixel.a;
    }}
    gl_FragColor=vec4(pixel.rgb*color.rgb*color.a,pixel.a*color.a);
}}
"
    )
}

/// The sprite shader in Metal, over `pages` page textures. Material textures
/// bind from 2, after the draw's own texture.
fn sprite_metal_shader(pages: &[Option<Vec2>]) -> String {
    let textures = (0..pages.len())
        .map(|page| {
            format!(
                ",\n    texture2d<float> {name} [[texture({slot})]], sampler {name}Sampler [[sampler({slot})]]",
                name = page_name(page),
                slot = page + 2
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let choose = |into: &str, index: &str, at: &str| {
        pages
            .iter()
            .enumerate()
            .map(|(page, size)| {
                let read = match size {
                    None => format!("{name}.sample({name}Sampler, {at})", name = page_name(page)),
                    Some(size) => format!(
                        "filtered({name}, {name}Sampler, {at}, float2({:.1}, {:.1}))",
                        size.x,
                        size.y,
                        name = page_name(page)
                    ),
                };
                format!(
                    "    {}if ({index} < {page}.5) {{ {into} = {read}; }}\n",
                    if page == 0 { "" } else { "else " },
                )
            })
            .collect::<Vec<_>>()
            .concat()
    };
    let full = choose("full", "in.pages.x", "in.uv");
    let reduced = choose("reduced", "in.pages.y", "in.sampling.xy");
    format!(
        r"{header}struct Uniforms {{ float4x4 Projection; float4x4 Model; float4 _Time; }};
struct Varyings {{ float4 position [[position]]; float2 uv; float4 color; float4 sampling; float2 pages; }};
vertex Varyings vertexShader(Vertex v [[stage_in]], constant Uniforms& u [[buffer(0)]]) {{
    Varyings out;
    out.position = u.Projection * u.Model * float4(v.position, 1.0);
    out.uv = v.texcoord;
    out.color = v.color0 / 255.0;
    out.sampling = v.normal;
    float packed = v.normal.w - 1.0;
    out.pages = float2(packed - {MAX_PAGES}.0 * floor(packed / {MAX_PAGES}.0), floor(packed / {MAX_PAGES}.0));
    return out;
}}
float4 premultiplied(float4 p) {{ return float4(p.rgb * p.a, p.a); }}
float4 filtered(texture2d<float> page, sampler pageSampler, float2 at, float2 size) {{
    float2 texel = at * size - 0.5;
    float2 base = floor(texel);
    float2 f = texel - base;
    float2 a = (base + 0.5) / size;
    float2 step = 1.0 / size;
    float4 top = mix(premultiplied(page.sample(pageSampler, a)), premultiplied(page.sample(pageSampler, a + float2(step.x, 0.0))), f.x);
    float4 bottom = mix(premultiplied(page.sample(pageSampler, a + float2(0.0, step.y))), premultiplied(page.sample(pageSampler, a + step)), f.x);
    return mix(top, bottom, f.y);
}}
fragment float4 fragmentShader(Varyings in [[stage_in]],
    texture2d<float> Texture [[texture(0)]], sampler TextureSampler [[sampler(0)]]{textures}) {{
    float4 pixel;
    if (in.sampling.w > 0.5) {{
        float4 full = float4(0.0);
        float4 reduced = float4(0.0);
{full}        if (in.sampling.z > 0.0) {{
    {reduced}        }}
        pixel = mix(full, reduced, in.sampling.z);
    }} else {{
        pixel = Texture.sample(TextureSampler, in.uv);
        pixel.rgb *= pixel.a;
    }}
    return float4(pixel.rgb * in.color.rgb * in.color.a, pixel.a * in.color.a);
}}
",
        header = crate::shader::METAL_VERTEX
    )
}

/// One material over every page: the `packed` reduction pages, which the GPU
/// filters, then the atlas pages, which the shader filters itself because
/// they stay sharp for every other draw. Sprites pick their pages by vertex
/// and draw with macroquad's white texture, so neither a page change nor an
/// ordinary 2D draw between two sprites ends a batch.
fn blend_material(pages: &[Texture2D], packed: usize) -> Result<Material> {
    use macroquad::miniquad::{BlendFactor, BlendState, BlendValue, Equation, PipelineParams};
    anyhow::ensure!(pages.len() <= MAX_PAGES, "too many sprite pages");
    let filtering: Vec<Option<Vec2>> = pages
        .iter()
        .enumerate()
        .map(|(page, texture)| (page >= packed).then(|| texture.size()))
        .collect();
    let material = load_material(
        crate::shader::source(
            &sprite_vertex_shader(),
            &sprite_fragment_shader(&filtering),
            &sprite_metal_shader(&filtering),
        ),
        MaterialParams {
            pipeline_params: PipelineParams {
                color_blend: Some(BlendState::new(
                    Equation::Add,
                    BlendFactor::One,
                    BlendFactor::OneMinusValue(BlendValue::SourceAlpha),
                )),
                ..Default::default()
            },
            uniforms: vec![],
            textures: (0..pages.len()).map(page_name).collect(),
        },
    )
    .context("loading sprite reduction shader")?;
    for (page, texture) in pages.iter().enumerate() {
        material.set_texture(&page_name(page), texture.clone());
    }
    Ok(material)
}

struct Packer {
    images: Vec<Image>,
    x: usize,
    y: usize,
    row_height: usize,
}

impl Packer {
    fn new() -> Self {
        Self {
            images: vec![Image::gen_image_color(
                PAGE.fit::<u16>(),
                PAGE.fit::<u16>(),
                BLANK,
            )],
            x: 2,
            y: 2,
            row_height: 0,
        }
    }

    fn new_page(&mut self) {
        self.images.push(Image::gen_image_color(
            PAGE.fit::<u16>(),
            PAGE.fit::<u16>(),
            BLANK,
        ));
        self.x = 2;
        self.y = 2;
        self.row_height = 0;
    }

    fn insert(&mut self, image: &Image) -> Region {
        let (width, height) = (image.width as usize, image.height as usize);
        if self.x + width + 2 > PAGE {
            self.x = 2;
            self.y += self.row_height + 4;
            self.row_height = 0;
        }
        if self.y + height + 2 > PAGE {
            self.new_page();
        }
        let page = self.images.len() - 1;
        let output = &mut self.images[page];
        // Extrude each reduced sprite independently, including corners.
        for dy in -1..=height.fit::<isize>() {
            for dx in -1..=width.fit::<isize>() {
                let sx = dx.clamp(0, width.fit::<isize>() - 1).fit::<usize>();
                let sy = dy.clamp(0, height.fit::<isize>() - 1).fit::<usize>();
                let src = (sy * width + sx) * 4;
                let dst = ((self.y.fit::<isize>() + dy).fit::<usize>() * PAGE
                    + (self.x.fit::<isize>() + dx).fit::<usize>())
                    * 4;
                output.bytes[dst..dst + 4].copy_from_slice(&image.bytes[src..src + 4]);
            }
        }
        let region = Region {
            page,
            rect: Rect::new(self.x as f32, self.y as f32, width as f32, height as f32),
        };
        self.x += width + 4;
        self.row_height = self.row_height.max(height);
        region
    }
}

fn reduce(image: &Image, source: Source, factor: usize) -> Image {
    let [x, y, w, h] = source.map(|v| v as usize);
    let mut result =
        Image::gen_image_color((w / factor).fit::<u16>(), (h / factor).fit::<u16>(), BLANK);
    for oy in 0..h / factor {
        for ox in 0..w / factor {
            let mut sum = [0_u32; 4];
            for sy in y + oy * factor..y + (oy + 1) * factor {
                for sx in x + ox * factor..x + (ox + 1) * factor {
                    let pixel = &image.bytes[(sy * image.width as usize + sx) * 4..][..4];
                    for channel in 0..3 {
                        sum[channel] += u32::from(pixel[channel]) * u32::from(pixel[3]);
                    }
                    sum[3] += u32::from(pixel[3]);
                }
            }
            let dst = &mut result.bytes[(oy * (w / factor) + ox) * 4..][..4];
            for channel in 0..3 {
                dst[channel] = (sum[channel] / (factor * factor * 255).fit::<u32>()).fit::<u8>();
            }
            dst[3] = (sum[3] / (factor * factor).fit::<u32>()).fit::<u8>();
        }
    }
    result
}

#[cfg(test)]
mod tests;
