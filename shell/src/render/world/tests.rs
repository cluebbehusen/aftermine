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

fn fog_composite(neighborhood: &[[Fog; 3]; 3], u: f32, v: f32) -> f32 {
    let current = neighborhood[1][1].alpha();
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
                let expected = light.alpha() + (dark.alpha() - light.alpha()) * fade;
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
            assert!(occlusion <= darkest.alpha() + 1e-5, "{left:?} at {u}, {v}");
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

#[test]
fn every_fog_neighborhood_and_step_count_keeps_its_own_feather() {
    let mut keys = BTreeSet::new();
    for pattern in 0..3_usize.pow(9) {
        // Cell `row * 3 + col` holds the pattern's base-3 digit of that place.
        let neighborhood: [[Fog; 3]; 3] = std::array::from_fn(|row| {
            std::array::from_fn(|col| {
                let place = (0..row * 3 + col).fold(1, |place, _| place * 3);
                FOG_STATES[pattern / place % 3]
            })
        });
        for steps in 1..=8 {
            keys.insert(feather_key(&neighborhood, steps));
        }
    }
    assert_eq!(keys.len(), 3_usize.pow(9) * 8);
}

#[test]
fn feather_grid_lines_fall_on_the_band_edges() {
    for steps in 1..=8 {
        let side = 2 * (steps + 1);
        let lines: Vec<f32> = (0..side).map(|index| feather_coord(index, steps)).collect();
        let near = |line: f32, at: f32| (line - at).abs() < 1e-6;
        assert_eq!(lines[0], 0.0);
        assert!(near(lines[steps], FOG_FEATHER));
        assert!(near(lines[steps + 1], 1.0 - FOG_FEATHER));
        assert!(near(lines[side - 1], 1.0));
        assert!(lines.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            feather_alphas(&[[Fog::Explored; 3]; 3], steps).len(),
            side * side
        );
    }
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
    veil.scan(scanned(10, lo, hi), fog);
    assert!(reads.get() > 0);
    reads.set(0);
    veil.scan(scanned(10, lo, hi), fog);
    assert_eq!(reads.get(), 0, "an unchanged scan reads nothing");
    for again in [
        scanned(11, lo, hi),
        Scanned {
            viewer: aftermine_sim::PlayerId(1),
            ..scanned(11, lo, hi)
        },
        scanned(11, lo, TilePos::new(9, 7)),
    ] {
        veil.scan(again, fog);
        assert!(reads.get() > 0, "{again:?} scans again");
        reads.set(0);
    }
    veil.forget();
    veil.scan(scanned(11, lo, TilePos::new(9, 7)), fog);
    assert!(reads.get() > 0, "a forgotten scan reads again");
}

#[test]
fn the_scan_and_the_rest_of_the_view_veil_every_tile_as_its_own_fog_does() {
    let pad = crate::boundary_fog::PAD;
    for (min, max) in [
        (TilePos::new(-30, -25), TilePos::new(40, 33)),
        (TilePos::new(2, 1), TilePos::new(4, 3)),
        (TilePos::new(-40, -40), TilePos::new(-20, -20)),
    ] {
        let lo = TilePos::new(min.x.max(-pad), min.y.max(-pad));
        let hi = TilePos::new(max.x.min(6 + pad), max.y.min(5 + pad));
        let mut veil = FogVeil::default();
        veil.scan(scanned(1, lo, hi), patchy_fog);
        let mut cover = BTreeMap::new();
        for (from, to) in beyond(min, max, veil.scanned) {
            for y in from.y..to.y {
                for x in from.x..to.x {
                    assert!(cover.insert((y, x), Fog::Unexplored).is_none());
                }
            }
        }
        for run in &veil.runs {
            for x in run.from..run.to {
                assert!(cover.insert((run.y, x), run.fog).is_none());
            }
        }
        let mut edges = Vec::new();
        for y in min.y..max.y {
            for x in min.x..max.x {
                let fog = patchy_fog(TilePos::new(x, y));
                assert_eq!(
                    cover.get(&(y, x)).copied(),
                    (fog != Fog::Visible).then_some(fog)
                );
                let neighborhood: [[Fog; 3]; 3] = std::array::from_fn(|row| {
                    std::array::from_fn(|col| {
                        patchy_fog(TilePos::new(
                            x + col.fit::<i32>() - 1,
                            y + row.fit::<i32>() - 1,
                        ))
                    })
                });
                if fog != Fog::Unexplored && neighborhood.iter().flatten().any(|&n| n > fog) {
                    edges.push(Edge {
                        tile: TilePos::new(x, y),
                        neighborhood,
                    });
                }
            }
        }
        assert_eq!(veil.edges, edges, "feathers in view order");
    }
}

#[test]
fn an_unexplored_veil_reaches_every_screen_edge_in_the_far_corner() {
    use crate::camera::Camera;
    let viewport = vec2(1920.0, 1080.0);
    for (width, height) in [(120, 72), (100, 100)] {
        let rows = vec![".".repeat(width); height];
        let map = aftermine_sim::map::Map::parse(&rows).expect("rows parse").0;
        let far = vec2(width as f32, height as f32);
        let mut camera = Camera::new(far, width.fit(), height.fit(), viewport);
        let check = |camera: &Camera| {
            let view = GroundView::live(camera);
            let (lo, hi) = scan_tiles(&view, &map);
            let mut veil = FogVeil::default();
            veil.scan(scanned(1, lo, hi), |_| Fog::Unexplored);
            veil.project(&view);
            let corners = veil.meshes[..veil.filled]
                .iter()
                .flat_map(|mesh| &mesh.vertices)
                .map(|vertex| vec2(vertex.position.x, vertex.position.y));
            let near = corners.clone().fold(Vec2::INFINITY, Vec2::min);
            let reach = corners.fold(Vec2::NEG_INFINITY, Vec2::max);
            assert!(
                near.cmple(Vec2::ZERO).all() && reach.cmpge(viewport).all(),
                "{width}x{height} at zoom {}: the veil spans {near} to {reach}",
                camera.zoom
            );
        };
        let glide = |camera: &mut Camera, notches: f32| {
            camera.pan(far);
            camera.zoom_at(viewport * 0.5, notches);
            while camera.zooming() {
                camera.update(1.0 / 60.0);
                check(camera);
            }
        };
        for _ in 0..10 {
            glide(&mut camera, -1.0);
        }
        // A blast's jolt at the widest zoom moves the view more than a tile.
        camera.kick(9.0);
        for _ in 0..30 {
            camera.update(1.0 / 60.0);
            check(&camera);
        }
        for _ in 0..6 {
            glide(&mut camera, 1.0);
        }
    }
}
