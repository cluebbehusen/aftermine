use super::*;

fn vertex(x: f32, y: f32, u: f32, v: f32) -> Vertex {
    Vertex {
        position: vec3(x, y, 0.0),
        uv: vec2(u, v),
        color: [255; 4],
        normal: Vec4::ZERO,
    }
}

/// A sprite quad as macroquad records one: corners clockwise from the top
/// left, drawn as two triangles.
fn quad(page: usize, at: Vec2, size: f32, uv: (Vec2, Vec2)) -> Run {
    let (lo, hi) = uv;
    Run {
        page: Some(page),
        vertices: vec![
            vertex(at.x, at.y, lo.x, lo.y),
            vertex(at.x + size, at.y, hi.x, lo.y),
            vertex(at.x + size, at.y + size, hi.x, hi.y),
            vertex(at.x, at.y + size, lo.x, hi.y),
        ],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

fn source(x0: u32, y0: u32, x1: u32, y1: u32) -> Source {
    Source {
        page: 0,
        x0,
        y0,
        x1,
        y1,
    }
}

/// A clear page `side` texels square, opaque where `opaque` says.
fn page(side: u16, opaque: impl Fn(u32, u32) -> bool) -> Image {
    let mut bytes = vec![0; usize::from(side) * usize::from(side) * 4];
    for y in 0..u32::from(side) {
        for x in 0..u32::from(side) {
            if opaque(x, y) {
                let at = ((y * u32::from(side) + x) * 4).fit::<usize>();
                bytes[at..at + 4].copy_from_slice(&[200, 100, 50, 128]);
            }
        }
    }
    Image {
        bytes,
        width: side,
        height: side,
    }
}

#[test]
fn a_sprite_quad_becomes_two_triangles_of_its_rectangle_and_a_fill_stays_one() {
    let sprite = quad(0, Vec2::ZERO, 64.0, (Vec2::ZERO, Vec2::splat(0.5)));
    let fill = Run {
        page: None,
        vertices: vec![
            vertex(0.0, 0.0, 0.0, 0.0),
            vertex(8.0, 0.0, 0.0, 0.0),
            vertex(0.0, 8.0, 0.0, 0.0),
        ],
        indices: vec![0, 1, 2],
    };
    let out = triangles(vec![sprite, fill], &[Vec2::splat(16.0)], &mut Some);
    let sources: Vec<_> = out.iter().map(|t| t.source).collect();
    assert_eq!(
        sources,
        [Some(source(0, 0, 8, 8)), Some(source(0, 0, 8, 8)), None]
    );
}

#[test]
fn a_quad_with_nothing_to_show_is_dropped() {
    let sprite = quad(0, Vec2::ZERO, 64.0, (Vec2::ZERO, Vec2::splat(0.5)));
    let out = triangles(vec![sprite], &[Vec2::splat(16.0)], &mut |_| None);
    assert!(out.is_empty());
}

#[test]
fn a_trimmed_quad_keeps_its_art_where_it_was() {
    // Eight pixels a texel: texel 2 starts at pixel 16.
    let sprite = quad(0, Vec2::ZERO, 64.0, (Vec2::ZERO, Vec2::splat(0.5)));
    let corners = [0, 1, 2, 3].map(|k| sprite.vertices[k]);
    let kept = shrink(
        corners,
        source(0, 0, 8, 8),
        source(2, 2, 6, 6),
        Vec2::splat(16.0),
    );
    let positions = kept.map(|v| v.position.truncate());
    assert_eq!(
        positions,
        [
            vec2(16.0, 16.0),
            vec2(48.0, 16.0),
            vec2(48.0, 48.0),
            vec2(16.0, 48.0)
        ]
    );
    assert_eq!(kept[0].uv, vec2(2.0, 2.0) / 16.0);
    assert_eq!(kept[2].uv, vec2(6.0, 6.0) / 16.0);
}

#[test]
fn the_opaque_part_is_none_when_clear_and_keeps_a_texel_of_fade() {
    let rect = source(0, 0, 8, 8);
    assert_eq!(opaque_part(rect, &[page(8, |_, _| false)]), None);
    let one = page(8, |x, y| (x, y) == (3, 4));
    assert_eq!(opaque_part(rect, &[one]), Some(source(2, 3, 5, 6)));
    let corner = page(8, |x, y| (x, y) == (0, 0));
    assert_eq!(opaque_part(rect, &[corner]), Some(source(0, 0, 2, 2)));
}

fn sampling(source: Source) -> Triangle {
    Triangle {
        vertices: [vertex(0.0, 0.0, 0.0, 0.0); 3],
        source: Some(source),
    }
}

#[test]
fn packed_entries_never_overlap_and_their_gutters_repeat_their_edges() {
    let pages = [page(16, |x, _| x < 8)];
    let a = source(0, 0, 8, 8);
    let b = source(6, 2, 10, 12);
    let (atlas, slots, white) = pack([sampling(a), sampling(b)].iter(), &pages).expect("packs");
    assert_eq!(u32::from(atlas.width), ATLAS_WIDTH);
    assert!(atlas.height.is_power_of_two());
    let boxed = |slot: Slot, w: u32, h: u32| {
        (
            slot.x - GUTTER,
            slot.y - GUTTER,
            slot.x + w + GUTTER,
            slot.y + h + GUTTER,
        )
    };
    let boxes = [
        boxed(white, WHITE, WHITE),
        boxed(slots[&a], 8, 8),
        boxed(slots[&b], 4, 10),
    ];
    for (i, p) in boxes.iter().enumerate() {
        for q in &boxes[i + 1..] {
            let apart = p.2 <= q.0 || q.2 <= p.0 || p.3 <= q.1 || q.3 <= p.1;
            assert!(apart, "{p:?} overlaps {q:?}");
        }
    }
    let texel = |x: u32, y: u32| {
        let at = ((y * ATLAS_WIDTH + x) * 4).fit::<usize>();
        atlas.bytes[at..at + 4].to_vec()
    };
    let slot = slots[&b];
    // Premultiplied: 200 at alpha 128.
    assert_eq!(texel(slot.x, slot.y), [100, 50, 25, 128]);
    assert_eq!(texel(slot.x - GUTTER, slot.y), texel(slot.x, slot.y));
    assert_eq!(
        texel(slot.x + 3, slot.y + 9 + GUTTER),
        texel(slot.x + 3, slot.y + 9)
    );
}

#[test]
fn a_sprite_wider_than_the_atlas_is_an_error() {
    let pages = [page(16, |_, _| true)];
    let wide = Source {
        page: 0,
        x0: 0,
        y0: 0,
        x1: ATLAS_WIDTH,
        y1: 1,
    };
    assert!(pack([sampling(wide)].iter(), &pages).is_err());
}

#[test]
fn every_sprite_fits_the_ground_atlas() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/sprites/atlas.json");
    let rects: HashMap<String, [f32; 4]> =
        serde_json::from_str(&std::fs::read_to_string(path).expect("atlas manifest"))
            .expect("parses");
    let widest = rects.values().map(|rect| rect[2]).fold(0.0, f32::max);
    assert!(
        widest + 2.0 * GUTTER as f32 <= ATLAS_WIDTH as f32,
        "{widest}"
    );
}

#[test]
fn meshes_split_before_their_indices_run_out_and_carry_their_entry() {
    let one = source(0, 0, 4, 4);
    let slots = HashMap::from([(one, Slot { x: 20, y: 4 })]);
    let white = Slot { x: 4, y: 4 };
    let atlas = vec2(1024.0, 64.0);
    let count = MESH_VERTICES / 3 + 10;
    let triangles: Vec<_> = (0..count)
        .map(|i| Triangle {
            vertices: [vertex(64.0, 128.0, 0.0, 0.0); 3],
            source: (i % 2 == 0).then_some(one),
        })
        .collect();
    let parts = meshes(&triangles, &slots, white, atlas, &[Vec2::splat(16.0)]);
    assert_eq!(parts.len(), 2);
    assert!(
        parts
            .iter()
            .all(|part| part.vertices.len() <= MESH_VERTICES)
    );
    let total: usize = parts.iter().map(|part| part.vertices.len()).sum();
    assert_eq!(total, count * 3);
    let first = parts[0].vertices[0];
    assert_eq!(first.position, vec3(1.0, 2.0, 0.0));
    assert_eq!(
        first.normal,
        vec4(20.0 / 1024.0, 4.0 / 64.0, 24.0 / 1024.0, 8.0 / 64.0)
    );
    let fill = parts[0].vertices[3];
    assert_eq!(
        fill.normal,
        vec4(4.0 / 1024.0, 4.0 / 64.0, 12.0 / 1024.0, 12.0 / 64.0)
    );
}

#[test]
fn the_ground_moves_under_one_unrounded_transform() {
    let view = GroundView {
        zoom: 23.7,
        origin: vec2(-401.37, 88.61),
        lo: Vec2::ZERO,
        hi: Vec2::ONE,
    };
    let model = model(&view);
    for world in [vec2(0.0, 0.0), vec2(3.25, 7.5), vec2(61.0, 40.0)] {
        let drawn = model.transform_point3(world.extend(0.0)).truncate();
        assert!((drawn - view.to_screen(world)).length() < 1e-3, "{world}");
    }
}
