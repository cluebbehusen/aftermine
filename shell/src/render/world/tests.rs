use super::*;
use aftermine_sim::scenario::Theme;
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn quarry_dressing_is_stable_varied_and_preserves_mirrored_placement() {
    let mut variants = std::collections::BTreeSet::new();
    let mut changed_seed = 0;
    let mut repeated_offset = 0;
    let mut count = 0;
    for y in 5..65 {
        for x in 5..90 {
            let pos = TilePos::new(x, y);
            let placement = quarry_dressing(pos, 100, 80, 719);
            assert_eq!(placement, quarry_dressing(pos, 100, 80, 719));
            changed_seed += usize::from(placement != quarry_dressing(pos, 100, 80, 720));
            let Some(a) = placement else { continue };
            let b = quarry_dressing(TilePos::new(99 - x, 79 - y), 100, 80, 719).unwrap();
            assert_eq!(a.variant, b.variant);
            assert_eq!(a.scale, b.scale);
            assert_eq!(a.offset, -b.offset);
            assert!(((a.rotation - b.rotation).abs() - std::f32::consts::PI).abs() < 1e-5);
            assert!(a.offset.abs().max_element() <= 0.125);
            assert!(a.scale >= 0.72 && a.scale <= 0.965 + f32::EPSILON);
            variants.insert(a.variant);
            repeated_offset +=
                usize::from(quarry_dressing(pos.offset(23, 0), 100, 80, 719) == Some(a));
            count += 1;
        }
    }
    assert_eq!(variants.len(), 12);
    assert!((150..400).contains(&count));
    assert!(changed_seed > count);
    assert_eq!(repeated_offset, 0);
}

const FOG_STATES: [Fog; 3] = [Fog::Visible, Fog::Explored, Fog::Unexplored];

/// The veil's alpha over ground of `fog` alone.
fn alpha(fog: Fog) -> f32 {
    match fog {
        Fog::Visible => 0.0,
        Fog::Explored => FOG_EXPLORED.a,
        Fog::Unexplored => 1.0,
    }
}

/// Veil alpha layered over a known tile's own cover at tile-local
/// `(u, v)`. `neighborhood[row][col]` holds fog states with this tile at
/// the center.
///
/// The veil blends a fade toward hidden ground with a fade toward
/// unexplored ground. Neither depends on the drawing tile's own state, so
/// neighbors agree along every shared edge, including where visible,
/// explored, and unexplored ground meet.
fn fog_feather_alpha(neighborhood: &[[Fog; 3]; 3], u: f32, v: f32) -> f32 {
    let current = alpha(neighborhood[1][1]);
    if current >= 1.0 {
        return 0.0;
    }
    let explored = alpha(Fog::Explored);
    let occlusion = explored * fog_reach(neighborhood, u, v, Fog::Explored)
        + (1.0 - explored) * fog_reach(neighborhood, u, v, Fog::Unexplored);
    ((occlusion - current) / (1.0 - current)).max(0.0)
}

/// How strongly tiles at least as fogged as `floor` reach tile-local
/// `(u, v)`: fully on such a tile, fading with distance from one, and
/// rounded off where two such sides meet so the corner does not jut.
fn fog_reach(neighborhood: &[[Fog; 3]; 3], u: f32, v: f32, floor: Fog) -> f32 {
    let fogged = |row: usize, col: usize| neighborhood[row][col] >= floor;
    let gap = |index: usize, offset: f32| match index {
        0 => offset,
        1 => 0.0,
        _ => 1.0 - offset,
    };
    let mut reach = 0.0_f32;
    for row in 0..3 {
        for col in 0..3 {
            if fogged(row, col) {
                let distance = gap(col, u).hypot(gap(row, v));
                reach = reach.max((1.0 - distance / FOG_FEATHER).clamp(0.0, 1.0));
            }
        }
    }
    for (row, col) in [(0, 0), (0, 2), (2, 0), (2, 2)] {
        if fogged(1, col) && fogged(row, 1) {
            let inset = (FOG_FEATHER - gap(col, u))
                .max(0.0)
                .hypot((FOG_FEATHER - gap(row, v)).max(0.0));
            reach = reach.max((inset / FOG_FEATHER).min(1.0));
        }
    }
    reach
}

fn fog_composite(neighborhood: &[[Fog; 3]; 3], u: f32, v: f32) -> f32 {
    let current = alpha(neighborhood[1][1]);
    current + (1.0 - current) * fog_feather_alpha(neighborhood, u, v)
}

#[test]
fn fog_feather_fades_linearly_into_a_darker_side() {
    for (index, &light) in FOG_STATES.iter().enumerate() {
        for &dark in &FOG_STATES[index + 1..] {
            let mut neighborhood = [[light; 3]; 3];
            neighborhood[1][2] = dark;
            for step in 0..=20 {
                let u = step as f32 / 20.0;
                let fade = (1.0 - (1.0 - u) / FOG_FEATHER).max(0.0);
                let expected = alpha(light) + (alpha(dark) - alpha(light)) * fade;
                let occlusion = fog_composite(&neighborhood, u, 0.5);
                assert!(
                    (occlusion - expected).abs() < 1e-5,
                    "{light:?} {dark:?} {u}"
                );
            }
        }
    }
}

#[test]
fn fog_feather_meets_across_tile_edges_without_overdarkening() {
    let transpose = |n: [[Fog; 3]; 3]| -> [[Fog; 3]; 3] {
        std::array::from_fn(|row| std::array::from_fn(|col| n[col][row]))
    };
    for index in 0..3_usize.pow(9) {
        let left: [[Fog; 3]; 3] = std::array::from_fn(|row| {
            std::array::from_fn(|col| {
                FOG_STATES[index / 3_usize.pow(row.fit::<u32>() * 3 + col.fit::<u32>()) % 3]
            })
        });
        // The right tile's far column is a full tile from the shared edge.
        let right: [[Fog; 3]; 3] = std::array::from_fn(|row| {
            std::array::from_fn(|col| left[row].get(col + 1).copied().unwrap_or(Fog::Visible))
        });
        let (top, bottom) = (transpose(left), transpose(right));
        for step in 0..=20 {
            let t = step as f32 / 20.0;
            let seam = fog_composite(&left, 1.0, t) - fog_composite(&right, 0.0, t);
            assert!(seam.abs() < 1e-5, "{left:?} at {t}");
            let seam = fog_composite(&top, t, 1.0) - fog_composite(&bottom, t, 0.0);
            assert!(seam.abs() < 1e-5, "{left:?} at {t}");
        }
        let darkest = left.iter().flatten().max().copied().unwrap_or(Fog::Visible);
        for (u, v) in (0..=10).flat_map(|u| (0..=10).map(move |v| (u, v))) {
            let occlusion = fog_composite(&left, u as f32 / 10.0, v as f32 / 10.0);
            assert!(occlusion <= alpha(darkest) + 1e-5, "{left:?} at {u}, {v}");
        }
    }
}

const THEMES: [Theme; 6] = [
    Theme::RustedYard,
    Theme::ColdCircuitry,
    Theme::QuarryDust,
    Theme::Basalt,
    Theme::Slag,
    Theme::Verdigris,
];

#[test]
fn theme_prop_selection_is_a_180_degree_pair() {
    for theme in THEMES {
        for height in [31, 32] {
            for width in [47, 48] {
                for y in 0..height {
                    for x in 0..width {
                        let pos = TilePos::new(x, y);
                        let mirror = TilePos::new(width - 1 - x, height - 1 - y);
                        let a = symmetric_theme_prop(Some(theme), pos, width, height);
                        let b = symmetric_theme_prop(Some(theme), mirror, width, height);
                        assert_eq!(a.map(|p| p.variant), b.map(|p| p.variant));
                        if pos != mirror
                            && let (Some(a), Some(b)) = (a, b)
                        {
                            assert_eq!((a.quarter_turns + 2) % 4, b.quarter_turns);
                        }
                    }
                }
            }
        }
    }
    assert_eq!(symmetric_theme_prop(None, TilePos::new(4, 4), 9, 9), None);
    assert_eq!(
        symmetric_theme_prop(Some(Theme::Basalt), TilePos::new(4, 4), 9, 9),
        None
    );
}

#[test]
fn theme_marks_turn_by_their_quarter_turns() {
    for quarter_turns in 0..4 {
        for variant in 0..3 {
            let placement = ThemePropPlacement {
                variant,
                quarter_turns,
            };
            assert_eq!(
                placement.rotation(),
                f32::from(quarter_turns) * std::f32::consts::FRAC_PI_2
            );
        }
    }
}

#[test]
fn safe_prop_tiles_are_open_and_clear_of_semantic_map_marks() {
    let rows: Vec<String> = [
        "#################",
        "#1..............#",
        "#...............#",
        "#...............#",
        "#...............#",
        "#...............#",
        "#...............#",
        "#...........#...#",
        "#...............#",
        "#...............#",
        "#.......s.......#",
        "#...............#",
        "#...............#",
        "#........,......#",
        "#...............#",
        "#...............#",
        "#################",
    ]
    .map(str::to_string)
    .to_vec();
    assert!(safe_theme_prop_tile(&rows, TilePos::new(7, 7)));
    assert!(!safe_theme_prop_tile(&rows, TilePos::new(1, 1)));
    assert!(!safe_theme_prop_tile(&rows, TilePos::new(4, 4)));
    assert!(!safe_theme_prop_tile(&rows, TilePos::new(12, 7)));
    assert!(!safe_theme_prop_tile(&rows, TilePos::new(11, 7)));
    assert!(!safe_theme_prop_tile(&rows, TilePos::new(8, 10)));
    assert!(
        safe_theme_prop_tile(&rows, TilePos::new(7, 9)),
        "hidden salvage must not suppress a neighboring prop"
    );
    assert!(!safe_theme_prop_tile(&rows, TilePos::new(9, 13)));
}

#[test]
fn every_shipped_map_gets_symmetric_safe_theme_dressing() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios");
    let mut paths: Vec<_> = std::fs::read_dir(&root)
        .unwrap_or_else(|err| panic!("reading {}: {err}", root.display()))
        .map(|entry| entry.expect("scenario directory entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    let mut seen_themes = BTreeSet::new();
    let mut variants_by_theme = BTreeMap::<String, BTreeSet<usize>>::new();
    let mut all_variants = BTreeSet::new();
    let mut total_safe = 0;
    let mut total_props = 0;
    for path in paths {
        let scenario = aftermine_sim::Scenario::load(&path)
            .unwrap_or_else(|err| panic!("loading {}: {err}", path.display()));
        let theme = scenario.meta.as_ref().and_then(|meta| meta.theme);
        assert!(theme.is_some(), "{} names no theme", path.display());
        seen_themes.insert(format!("{theme:?}"));
        let height = scenario.map.len().fit::<i32>();
        let width = scenario.map.first().expect("map row").len().fit::<i32>();
        let mut count = 0;
        let mut safe_count = 0;
        let mut variants = BTreeSet::new();
        for y in 0..height {
            for x in 0..width {
                let pos = TilePos::new(x, y);
                let mirror = TilePos::new(width - 1 - x, height - 1 - y);
                assert_eq!(
                    symmetric_safe_theme_prop_tile(&scenario.map, pos),
                    symmetric_safe_theme_prop_tile(&scenario.map, mirror),
                    "{} safe dressing mask is not symmetric at ({x}, {y})",
                    path.display()
                );
                if !symmetric_safe_theme_prop_tile(&scenario.map, pos) {
                    continue;
                }
                safe_count += 1;
                let Some(prop) = symmetric_theme_prop(theme, pos, width, height) else {
                    continue;
                };
                count += 1;
                variants.insert(prop.variant);
                assert_eq!(authored_tile(&scenario.map, pos), Some(b'.'));
                let partner =
                    symmetric_theme_prop(theme, mirror, width, height).expect("symmetric partner");
                assert_eq!(prop.variant, partner.variant);
                if pos != mirror {
                    assert_eq!((prop.quarter_turns + 2) % 4, partner.quarter_turns);
                }
            }
        }
        assert!(
            count * 20 >= safe_count,
            "{} dresses fewer than one in twenty safe tiles ({count}/{safe_count})",
            path.display()
        );
        assert!(
            count * 5 <= safe_count,
            "{} dresses more than one in five safe tiles ({count}/{safe_count})",
            path.display()
        );
        assert!(
            variants.len() >= 3,
            "{} only uses theme-prop variants {variants:?}",
            path.display()
        );
        if safe_count >= 400 {
            assert!(
                variants.len() >= 8,
                "{} has room for, but uses too little of the environment library: {variants:?}",
                path.display()
            );
        }
        variants_by_theme
            .entry(format!("{theme:?}"))
            .or_default()
            .extend(variants.iter().copied());
        all_variants.extend(variants);
        total_safe += safe_count;
        total_props += count;
    }
    assert!(
        total_props * 14 >= total_safe && total_props * 8 <= total_safe,
        "shipped maps should average roughly one prop per eleven safe tiles: \
             {total_props}/{total_safe}"
    );
    assert_eq!(
        seen_themes,
        THEMES
            .map(|theme| format!("{:?}", Some(theme)))
            .into_iter()
            .collect()
    );
    for theme in THEMES {
        let variants = variants_by_theme.get(&format!("{:?}", Some(theme)));
        assert!(
            variants.is_some_and(|variants| variants.len() >= 8),
            "{theme:?} exercises too little of the shared environment library: {variants:?}"
        );
    }
    assert_eq!(
        all_variants,
        (0..13).collect(),
        "the shipped map set does not exercise the complete environment library"
    );
}

#[test]
fn obstacle_groups_never_cover_non_rock_or_overlap_neighbor_groups() {
    let rows = [
        ".........",
        ".#######.",
        ".#######.",
        ".#######.",
        ".#######.",
        ".........",
    ];
    let is_rock = |pos: TilePos| {
        pos.x >= 0
            && pos.y >= 0
            && rows
                .get(as_index(pos.y))
                .and_then(|row| row.as_bytes().get(as_index(pos.x)))
                == Some(&b'#')
    };
    let mut covered = BTreeSet::new();
    for y in (0..rows.len().fit::<i32>()).step_by(2) {
        for x in (0..rows[0].len().fit::<i32>()).step_by(3) {
            let Some(placement) = placement_for_group(TilePos::new(x, y), is_rock) else {
                continue;
            };
            for dy in 0..placement.footprint.1 {
                for dx in 0..placement.footprint.0 {
                    let pos = placement.anchor.offset(dx, dy);
                    assert!(is_rock(pos));
                    assert!(covered.insert((pos.x, pos.y)), "overlap at {pos:?}");
                }
            }
        }
    }
}

#[test]
fn shipped_maps_exercise_every_industrial_blocker() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scenarios");
    let mut paths: Vec<_> = std::fs::read_dir(&root)
        .expect("scenario directory")
        .map(|entry| entry.expect("scenario entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    paths.sort();
    let mut industrial = BTreeSet::new();
    for path in paths {
        let scenario = aftermine_sim::Scenario::load(&path)
            .unwrap_or_else(|error| panic!("loading {}: {error}", path.display()));
        let (map, _) = scenario
            .parse_map_and_anchors()
            .expect("shipped rows parse");
        // Blockers keep off the edge ring, which the boundary draws over.
        let ring = super::super::environment::boundary_ring(&scenario.map);
        for placement in Blockers::build(&map, &scenario.map).placements {
            for dy in 0..placement.footprint.1 {
                for dx in 0..placement.footprint.0 {
                    assert!(!ring(placement.anchor.offset(dx, dy)), "{}", path.display());
                }
            }
            industrial.insert(placement.variant);
        }
    }
    assert_eq!(industrial, (0..GROUND_BLOCKER_FOOTPRINTS.len()).collect());
}

/// A 6×5 map whose fog varies tile by tile, with explored and visible
/// ground in its boundary margin too; everything past the margin is
/// unexplored, as the boundary fog leaves it.
fn patchy_fog(tile: TilePos) -> Fog {
    let pad = crate::boundary_fog::PAD;
    if !(-pad..6 + pad).contains(&tile.x) || !(-pad..5 + pad).contains(&tile.y) {
        return Fog::Unexplored;
    }
    FOG_STATES[(tile.x * 7 + tile.y * 3)
        .rem_euclid(5)
        .min(2)
        .fit::<usize>()]
}

fn scanned(tick: u64, lo: TilePos, hi: TilePos) -> Scanned {
    Scanned {
        tick,
        viewer: aftermine_sim::PlayerId(0),
        lo,
        hi,
    }
}

#[test]
fn a_scan_reads_the_fog_once_per_tick_viewer_and_tiles() {
    let reads = std::cell::Cell::new(0);
    let fog = |tile| {
        reads.set(reads.get() + 1);
        patchy_fog(tile)
    };
    let (lo, hi) = (TilePos::new(-2, -2), TilePos::new(8, 7));
    let mut veil = FogVeil::default();
    assert!(veil.scan(scanned(10, lo, hi), fog));
    assert!(reads.get() > 0);
    reads.set(0);
    assert!(!veil.scan(scanned(10, lo, hi), fog));
    assert_eq!(reads.get(), 0, "an unchanged scan reads nothing");
    for again in [
        scanned(11, lo, hi),
        Scanned {
            viewer: aftermine_sim::PlayerId(1),
            ..scanned(11, lo, hi)
        },
        scanned(11, lo, TilePos::new(9, 7)),
    ] {
        assert!(veil.scan(again, fog), "{again:?} scans again");
        assert!(reads.get() > 0);
        reads.set(0);
    }
    veil.forget();
    assert!(veil.scan(scanned(11, lo, TilePos::new(9, 7)), fog));
    assert!(reads.get() > 0, "a forgotten scan reads again");
}

/// Each of the 3⁹ neighborhoods, with a tile at its center.
fn every_neighborhood() -> impl Iterator<Item = [[Fog; 3]; 3]> {
    (0..3_usize.pow(9)).map(|pattern| {
        // Cell `row * 3 + col` holds the pattern's base-3 digit of that place.
        std::array::from_fn(|row| {
            std::array::from_fn(|col| {
                let place = (0..row * 3 + col).fold(1, |place, _| place * 3);
                FOG_STATES[pattern / place % 3]
            })
        })
    })
}

#[test]
fn a_scan_writes_each_tile_its_texel_in_view_order() {
    let pad = crate::boundary_fog::PAD;
    for (lo, hi) in [
        (TilePos::new(-pad, -pad), TilePos::new(6 + pad, 5 + pad)),
        (TilePos::new(2, 1), TilePos::new(4, 3)),
    ] {
        let mut veil = FogVeil::default();
        assert!(veil.scan(scanned(1, lo, hi), patchy_fog));
        let mut expected = Vec::new();
        for y in lo.y..hi.y {
            for x in lo.x..hi.x {
                let neighborhood: [[Fog; 3]; 3] = std::array::from_fn(|row| {
                    std::array::from_fn(|col| {
                        patchy_fog(TilePos::new(
                            x + col.fit::<i32>() - 1,
                            y + row.fit::<i32>() - 1,
                        ))
                    })
                });
                expected.extend(texel(&neighborhood));
            }
        }
        assert_eq!(veil.texels, expected);
    }
}

#[test]
fn a_texel_holds_its_tile_and_which_neighbors_are_fogged() {
    for neighborhood in every_neighborhood() {
        let [own, at_least, hidden, opaque] = texel(&neighborhood);
        assert_eq!(own, neighborhood[1][1].code());
        assert_eq!(opaque, u8::MAX);
        for (bit, &(row, col)) in NEIGHBORS.iter().enumerate() {
            let fog = neighborhood[row][col];
            assert_eq!(at_least >> bit & 1 == 1, fog >= Fog::Explored);
            assert_eq!(hidden >> bit & 1 == 1, fog == Fog::Unexplored);
        }
    }
}

// The fog shader's arithmetic, line for line, so the tests can hold it to
// the veil's definition above.

fn bit(mask: f32, place: f32) -> f32 {
    (mask / place).floor() % 2.0
}

fn fade(gap: Vec2) -> f32 {
    (1.0 - gap.length() / FOG_FEATHER).clamp(0.0, 1.0)
}

fn corner(gap: Vec2) -> f32 {
    ((Vec2::splat(FOG_FEATHER) - gap).max(Vec2::ZERO).length() / FOG_FEATHER).min(1.0)
}

fn shader_reach(own: f32, mask: f32, near: Vec2) -> f32 {
    let far = Vec2::ONE - near;
    let top = bit(mask, 2.0);
    let left = bit(mask, 8.0);
    let right = bit(mask, 16.0);
    let bottom = bit(mask, 64.0);
    let mut r = own;
    r = r.max(bit(mask, 1.0) * fade(near));
    r = r.max(top * fade(vec2(0.0, near.y)));
    r = r.max(bit(mask, 4.0) * fade(vec2(far.x, near.y)));
    r = r.max(left * fade(vec2(near.x, 0.0)));
    r = r.max(right * fade(vec2(far.x, 0.0)));
    r = r.max(bit(mask, 32.0) * fade(vec2(near.x, far.y)));
    r = r.max(bottom * fade(vec2(0.0, far.y)));
    r = r.max(bit(mask, 128.0) * fade(far));
    r = r.max(left * top * corner(near));
    r = r.max(right * top * corner(vec2(far.x, near.y)));
    r = r.max(left * bottom * corner(vec2(near.x, far.y)));
    r.max(right * bottom * corner(far))
}

fn shader_alpha(texel: [u8; 4], near: Vec2) -> f32 {
    let [own, at_least, hidden, _] = texel.map(f32::from);
    let explored = FOG_EXPLORED.a;
    if own < 0.5 && at_least < 0.5 {
        0.0
    } else if own > 0.5 && own < 1.5 && hidden < 0.5 {
        explored
    } else if own < 1.5 {
        let occlusion = explored * shader_reach(own, at_least, near)
            + (1.0 - explored) * shader_reach(0.0, hidden, near);
        (own * explored).max(occlusion)
    } else {
        1.0
    }
}

#[test]
fn the_shader_veils_every_neighborhood_as_cover_and_feather_did() {
    let steps = 12;
    for neighborhood in every_neighborhood() {
        let texel = texel(&neighborhood);
        for row in 0..=steps {
            for col in 0..=steps {
                let (u, v) = (col as f32 / steps as f32, row as f32 / steps as f32);
                let expected = fog_composite(&neighborhood, u, v);
                let drawn = shader_alpha(texel, vec2(u, v));
                assert!(
                    (drawn - expected).abs() < 1e-5,
                    "{neighborhood:?} at ({u}, {v}): {drawn} against {expected}"
                );
            }
        }
    }
}

/// The shader's tile lookup: the tile whose floored edges hold `p`, with
/// those edges.
fn tile_of(p: f32, origin: f32, zoom: f32) -> (f32, f32, f32) {
    let edge = |line: f32| (line * zoom + origin).floor();
    let mut t = ((p - origin) / zoom).floor();
    if p < edge(t) {
        t -= 1.0;
    } else if p >= edge(t + 1.0) {
        t += 1.0;
    }
    (t, edge(t), edge(t + 1.0))
}

/// The views a far-corner camera shows while gliding out and in, and when
/// a blast jolts it at the widest zoom.
fn far_corner_views(width: usize, height: usize, viewport: Vec2) -> Vec<GroundView> {
    use crate::camera::Camera;
    let far = vec2(width as f32, height as f32);
    let mut camera = Camera::new(far, width.fit(), height.fit(), viewport);
    let mut views = vec![GroundView::live(&camera)];
    let glide = |camera: &mut Camera, notches: f32, views: &mut Vec<GroundView>| {
        camera.pan(far);
        camera.zoom_at(viewport * 0.5, notches);
        while camera.zooming() {
            camera.update(1.0 / 60.0);
            views.push(GroundView::live(camera));
        }
    };
    for _ in 0..10 {
        glide(&mut camera, -1.0, &mut views);
    }
    // A blast's jolt at the widest zoom moves the view more than a tile.
    camera.kick(9.0);
    for _ in 0..30 {
        camera.update(1.0 / 60.0);
        views.push(GroundView::live(&camera));
    }
    for _ in 0..6 {
        glide(&mut camera, 1.0, &mut views);
    }
    views
}

#[test]
fn every_pixel_falls_in_the_tile_whose_floored_edges_hold_it() {
    let viewport = vec2(1920.0, 1080.0);
    for view in far_corner_views(120, 72, viewport) {
        let origin = view.to_screen(Vec2::ZERO);
        let zoom = view.zoom();
        for (axis, span) in [(0, viewport.x), (1, viewport.y)] {
            let origin = origin[axis];
            // Pixel centers at a display scale of two.
            for half in 0..numeric::to_i32(span * 4.0) {
                let p = half as f32 * 0.5 + 0.25;
                let (t, lo, hi) = tile_of(p, origin, zoom);
                let floored = |line: f32| {
                    let mut corner = Vec2::ZERO;
                    corner[axis] = line;
                    view.to_screen(corner).floor()[axis]
                };
                assert!(lo <= p && p < hi, "{p} outside tile {t}'s [{lo}, {hi})");
                assert_eq!((lo, hi), (floored(t), floored(t + 1.0)));
            }
        }
    }
}

#[test]
fn the_veil_covers_every_screen_edge_in_the_far_corner() {
    let viewport = vec2(1920.0, 1080.0);
    for (width, height) in [(120, 72), (100, 100)] {
        for view in far_corner_views(width, height, viewport) {
            let (near, far) = veil_rect(&view);
            assert!(
                near.cmple(Vec2::ZERO).all() && far.cmpge(viewport).all(),
                "{width}x{height} at zoom {}: the veil spans {near} to {far}",
                view.zoom()
            );
        }
    }
}
