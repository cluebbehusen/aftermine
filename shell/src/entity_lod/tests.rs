use super::*;
#[test]
fn live_body_frames_have_cached_production_contact_sources() {
    let manifest: HashMap<String, [f32; 4]> =
        serde_json::from_str(include_str!("../../../assets/sprites/atlas.json")).unwrap();
    let sources = contact_sources(&manifest);
    let loaded_sources = entity_sources(&manifest);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/sprites");
    let bytes = std::fs::read(root.join("atlas.png")).unwrap();
    let first = Image::from_file_with_format(&bytes, Some(ImageFormat::Png)).unwrap();
    let page_height = u32::from(first.height);
    let mut pages = vec![first];
    // Every idle building body and rig base too: a hit on one lands on its art.
    for name in [
        "rig_harvester_body_cargo5",
        "rig_excavator_body",
        "rig_scuttler_body_move2",
        "rig_buzzard_hull_move2",
        "bombard_action2",
        "maw",
        "rig_spire_foundation",
        "rig_lattice_base",
    ]
    .into_iter()
    .chain(
        aftermine_sim::BuildingKind::ALL
            .iter()
            .map(|&kind| crate::assets::building_stem(kind)),
    ) {
        let key = manifest[name].map(numeric::to_u32);
        assert!(sources.contains(&key), "uncached live body frame: {name}");
        assert!(
            loaded_sources.contains(&key),
            "body frame omitted from load: {name}"
        );
        let page = (key[1] / page_height) as usize;
        while pages.len() <= page {
            let bytes = std::fs::read(root.join(format!("atlas_{}.png", pages.len()))).unwrap();
            pages.push(Image::from_file_with_format(&bytes, Some(ImageFormat::Png)).unwrap());
        }
        let mask = crate::sprite_contact::SpriteContact::capture(
            &pages[page],
            [key[0], key[1] % page_height, key[2], key[3]],
        );
        assert!(
            mask.contact(vec2(0.0, -2.0), Vec2::ZERO, Vec2::splat(-0.5), Vec2::ONE)
                .is_some(),
            "empty body mask: {name}"
        );
    }
}

/// The production atlas pages and their height.
fn atlas_pages() -> (Vec<Image>, u32) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/sprites");
    let mut pages = Vec::new();
    for index in 0.. {
        let name = if index == 0 {
            "atlas.png".to_owned()
        } else {
            format!("atlas_{index}.png")
        };
        let Ok(bytes) = std::fs::read(root.join(name)) else {
            break;
        };
        pages.push(Image::from_file_with_format(&bytes, Some(ImageFormat::Png)).unwrap());
    }
    let height = u32::from(pages[0].height);
    (pages, height)
}

/// Packs every production entity sprite's levels as loading does, with
/// the region each level takes.
fn pack_production() -> (Packer, Vec<(Source, usize, Region)>, usize) {
    let manifest: HashMap<String, [f32; 4]> =
        serde_json::from_str(include_str!("../../../assets/sprites/atlas.json")).unwrap();
    let (pages, height) = atlas_pages();
    let areas: BTreeMap<_, _> = entity_sources(&manifest)
        .into_iter()
        .map(|key| {
            let local = [key[0], key[1] % height, key[2], key[3]];
            (key, packed_area(&pages[(key[1] / height) as usize], local))
        })
        .collect();
    let (packer, regions) = pack(&areas, |_, area, level| {
        let factor = LEVELS[level].fit::<u32>();
        Image::gen_image_color(
            (area[2] / factor).fit::<u16>(),
            (area[3] / factor).fit::<u16>(),
            WHITE,
        )
    });
    assert_eq!(regions.len(), areas.len() * (LEVELS.len() - 1));
    (packer, regions, pages.len())
}

#[test]
fn production_mips_fit_one_shader_without_discarding_levels() {
    let (packer, regions, atlas_pages) = pack_production();
    for (_, _, region) in regions {
        assert!(region.rect.right() < PAGE as f32);
        assert!(region.rect.bottom() < PAGE as f32);
    }
    let pages = packer.images.len() + atlas_pages;
    assert!(
        pages <= MAX_PAGES,
        "{pages} mip and atlas pages exceed the {MAX_PAGES} one shader can read"
    );
}

#[test]
fn a_sprite_names_its_pages_in_a_field_ordinary_draws_leave_zero() {
    for full in 0..MAX_PAGES {
        for reduced in 0..MAX_PAGES {
            let code = sampled_pages(full, reduced);
            assert!(code > 0.5, "{full} {reduced} reads as an ordinary draw");
            // As the vertex shader unpacks it.
            let decoded = [
                (code - 1.0).rem_euclid(MAX_PAGES as f32),
                ((code - 1.0) / MAX_PAGES as f32).floor(),
            ];
            assert_eq!(decoded, [full as f32, reduced as f32]);
        }
    }
    let shader = sprite_vertex_shader();
    assert!(shader.contains(&format!("mod(normal.w-1.0,{MAX_PAGES}.0)")));
    assert!(shader.contains(&format!("floor((normal.w-1.0)/{MAX_PAGES}.0)")));
}

#[test]
fn the_fragment_shader_reads_every_page_and_no_other() {
    let shader = sprite_fragment_shader(&[None; 3]);
    for page in 0..3 {
        assert!(shader.contains(&format!("uniform sampler2D Page{page};")));
        assert!(shader.contains(&format!(
            "if (index<{page}.5) return texture2D(Page{page},at);"
        )));
    }
    assert!(!shader.contains("Page3"));
}

/// A region on page `page` at texels `rect` of a packed page.
fn on_page(page: usize, rect: Rect) -> Region {
    let side = PAGE as f32;
    Region {
        page,
        rect: Rect::new(rect.x / side, rect.y / side, rect.w / side, rect.h / side),
    }
}

/// A region on the first page.
fn region(rect: Rect) -> Region {
    on_page(0, rect)
}

#[test]
fn mip_vertex_data_preserves_flip_pivot_rotation_and_tint() {
    let params = DrawTextureParams {
        dest_size: Some(vec2(40.0, 20.0)),
        flip_x: true,
        flip_y: true,
        pivot: Some(vec2(10.0, 20.0)),
        rotation: std::f32::consts::FRAC_PI_2,
        ..Default::default()
    };
    let a = Rect::new(128.0, 256.0, 64.0, 32.0);
    let b = Rect::new(64.0, 512.0, 32.0, 16.0);
    let tint = Color::new(0.3, 0.6, 0.9, 0.4);
    let whole = Rect::new(0.0, 0.0, 1.0, 1.0);
    let vertices = sprite_vertices(
        vec2(10.0, 20.0),
        tint,
        &params,
        whole,
        [region(a), on_page(3, b)],
        0.6,
    );
    for (vertex, expected) in vertices.iter().zip([
        vec2(-10.0, 60.0),
        vec2(-10.0, 20.0),
        vec2(10.0, 20.0),
        vec2(10.0, 60.0),
    ]) {
        assert!(vertex.position.truncate().distance(expected) < 0.0001);
        assert_eq!(vertex.color, <[u8; 4]>::from(tint));
        assert_eq!(vertex.normal.z, 0.6);
        assert_eq!(vertex.normal.w, sampled_pages(0, 3));
    }
    assert_eq!(vertices[0].uv, vec2(128.0, 256.0) / PAGE as f32);
    assert_eq!(vertices[2].uv, vec2(192.0, 288.0) / PAGE as f32);
    assert_eq!(
        vertices[0].normal.truncate().truncate(),
        vec2(64.0, 512.0) / PAGE as f32
    );
    assert_eq!(
        vertices[2].normal.truncate().truncate(),
        vec2(96.0, 528.0) / PAGE as f32
    );
}

#[test]
fn mip_quad_rotates_about_the_destination_center_by_default() {
    let params = DrawTextureParams {
        dest_size: Some(vec2(40.0, 20.0)),
        rotation: std::f32::consts::PI,
        ..Default::default()
    };
    let source = region(Rect::new(0.0, 0.0, 64.0, 64.0));
    let whole = Rect::new(0.0, 0.0, 1.0, 1.0);
    let vertices = sprite_vertices(
        vec2(10.0, 20.0),
        WHITE,
        &params,
        whole,
        [source, source],
        0.0,
    );
    assert!(vertices[0].position.truncate().distance(vec2(50.0, 40.0)) < 0.0001);
    assert!(vertices[2].position.truncate().distance(vec2(10.0, 20.0)) < 0.0001);
}

#[test]
fn reduction_keeps_color_premultiplied_through_transparent_edges() {
    let image = Image {
        width: 2,
        height: 2,
        bytes: vec![255, 80, 10, 255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0],
    };
    assert_eq!(reduce(&image, [0, 0, 2, 2], 2).bytes, [63, 20, 2, 63]);
    let full = reduce(&image, [0, 0, 2, 2], 1);
    assert_eq!(&full.bytes[4..8], &[0, 0, 0, 0]);
}
#[test]
fn physical_size_and_both_axes_select_detail_biased_levels() {
    let (a, b, blend) = lod_mix(vec2(128.0, 128.0), vec2(32.0, 32.0));
    assert_eq!((a, b), (1, 2));
    assert!((blend - 0.6).abs() < 0.0001);
    assert_eq!(lod_mix(vec2(128.0, 64.0), vec2(128.0, 16.0)), (a, b, blend),);
    let (a, b, blend) = lod_mix(vec2(128.0, 128.0), vec2(64.0, 64.0));
    assert_eq!((a, b), (0, 1));
    assert!((blend - 0.6).abs() < 0.0001);
    assert_eq!(lod_mix(vec2(128.0, 128.0), vec2(256.0, 256.0)), (0, 0, 0.0));
}
#[test]
fn levels_change_continuously_at_every_boundary() {
    for width in 8000..129_000 {
        let weights = |w| {
            let (a, b, t) = lod_mix(vec2(128.0, 128.0), vec2(w, w));
            let mut out = [0.0; 4];
            out[a] += 1.0 - t;
            out[b] += t;
            out
        };
        let a = weights(width as f32 / 1000.0);
        let b = weights((width + 1) as f32 / 1000.0);
        for (a, b) in a.into_iter().zip(b) {
            assert!((a - b).abs() < 0.001);
        }
    }
}
#[test]
fn building_layers_and_resources_enter_the_bank_but_terrain_does_not() {
    for key in [
        "foundry",
        "flak_turret",
        "flak_mount_accent",
        "rig_array_t1_rotor",
        "repair_bay",
        "scuttle_charge_accent",
        "scrap_full",
        "wreck_pile",
        "harvester_cargo0",
        "pad_a",
        "pad_dpad_up_down",
    ] {
        assert!(is_entity_source(key), "{key}");
    }
    for key in ["ground_0", "rock_slab_0_0", "scorch", "icon_build"] {
        assert!(!is_entity_source(key));
    }
}
#[test]
fn packed_borders_do_not_import_adjacent_sprites() {
    let mut packer = Packer::new();
    let red = packer.insert(&Image::gen_image_color(2, 2, RED));
    packer.insert(&Image::gen_image_color(2, 2, BLUE));
    for y in numeric::to_u32(red.rect.y) - 1..=numeric::to_u32(red.rect.y) + 2 {
        for x in numeric::to_u32(red.rect.x) - 1..=numeric::to_u32(red.rect.x) + 2 {
            assert_eq!(
                packer.images[red.page].get_pixel(x, y),
                packer.images[red.page].get_pixel(2, 2)
            );
        }
    }
    packer.x = PAGE - 2;
    packer.y = PAGE - 2;
    assert_eq!(packer.insert(&Image::gen_image_color(2, 2, GREEN)).page, 1);
}

/// A 64-pixel sprite whose only painted texels span `x0..x1`, `y0..y1`.
fn painted(x0: u32, x1: u32, y0: u32, y1: u32) -> Image {
    let mut image = Image::gen_image_color(64, 64, BLANK);
    for y in y0..y1 {
        for x in x0..x1 {
            image.set_pixel(x, y, Color::new(0.8, 0.4, 0.2, 0.5));
        }
    }
    image
}

#[test]
fn a_packed_area_keeps_a_transparent_coarse_texel_around_the_paint_within_the_sprite() {
    assert_eq!(
        packed_area(&painted(20, 30, 33, 40), [0, 0, 64, 64]),
        [8, 24, 32, 24]
    );
    // Paint at the sprite's edge keeps that edge, as the whole sprite does.
    assert_eq!(
        packed_area(&painted(0, 5, 60, 64), [0, 0, 64, 64]),
        [0, 48, 16, 16]
    );
    assert_eq!(
        packed_area(&painted(0, 0, 0, 0), [0, 0, 64, 64]),
        [0, 0, 8, 8]
    );
    // Any alpha counts, however faint.
    let mut faint = painted(0, 0, 0, 0);
    faint.set_pixel(40, 9, Color::from_rgba(255, 255, 255, 1));
    assert_eq!(packed_area(&faint, [0, 0, 64, 64]), [32, 0, 24, 24]);
}

#[test]
fn every_level_of_a_packed_area_matches_that_part_of_the_whole_sprite() {
    let image = painted(20, 30, 33, 40);
    let area = packed_area(&image, [0, 0, 64, 64]);
    for factor in LEVELS {
        let whole = reduce(&image, [0, 0, 64, 64], factor);
        let part = reduce(&image, area, factor);
        let f = factor.fit::<u32>();
        for y in 0..u32::from(part.height) {
            for x in 0..u32::from(part.width) {
                assert_eq!(
                    part.get_pixel(x, y),
                    whole.get_pixel(area[0] / f + x, area[1] / f + y)
                );
            }
        }
        // The area's edge texels are transparent at every level, so linear
        // sampling there blends with nothing, as it does in the whole sprite.
        let (w, h) = (u32::from(part.width), u32::from(part.height));
        for x in 0..w {
            assert_eq!(part.get_pixel(x, 0).a, 0.0);
            assert_eq!(part.get_pixel(x, h - 1).a, 0.0);
        }
        for y in 0..h {
            assert_eq!(part.get_pixel(0, y).a, 0.0);
            assert_eq!(part.get_pixel(w - 1, y).a, 0.0);
        }
    }
}

#[test]
fn a_packed_area_draws_where_it_lies_in_the_whole_flipped_and_turned_sprite() {
    let params = DrawTextureParams {
        dest_size: Some(vec2(40.0, 20.0)),
        flip_x: true,
        rotation: std::f32::consts::PI,
        ..Default::default()
    };
    let packed = region(Rect::new(0.0, 0.0, 16.0, 16.0));
    // The area's left quarter, upper half: flipped, it covers the right
    // quarter; turned a half turn about the whole quad's centre, the left
    // quarter's lower half.
    let area = Rect::new(0.0, 0.0, 0.25, 0.5);
    let vertices = sprite_vertices(
        vec2(10.0, 20.0),
        WHITE,
        &params,
        area,
        [packed, packed],
        0.0,
    );
    for (vertex, expected) in vertices.iter().zip([
        vec2(10.0, 40.0),
        vec2(20.0, 40.0),
        vec2(20.0, 30.0),
        vec2(10.0, 30.0),
    ]) {
        assert!(
            vertex.position.truncate().distance(expected) < 0.0001,
            "{vertex:?} {expected}"
        );
    }
}

#[test]
fn the_bank_derives_from_the_pages_it_is_handed() {
    let manifest = HashMap::from([("foundry".to_owned(), [0.0, 64.0, 64.0, 64.0])]);
    let pages = [
        Image::gen_image_color(64, 64, BLANK),
        painted(16, 48, 8, 24),
    ];
    let baked = bake_all(&manifest, &pages, 64.0).unwrap();
    let bounds = baked.bounds[&[0, 64, 64, 64]];
    assert_eq!(
        [bounds.x, bounds.y, bounds.w, bounds.h],
        [0.25, 0.125, 0.5, 0.25]
    );
    assert!(baked.contacts.contains_key(&[0, 64, 64, 64]));
    assert!(bake_all(&manifest, &pages[..1], 64.0).is_err());
}

/// Bakes from every page in `pages`, handed over one at a time as the
/// sprites load them.
fn bake_all(
    manifest: &HashMap<String, [f32; 4]>,
    pages: &[Image],
    page_height: f32,
) -> Result<Baked> {
    let mut bake = Bake::new(manifest, page_height)?;
    for (page, image) in pages.iter().enumerate() {
        bake.page(page, image)?;
    }
    bake.finish()
}

#[test]
fn pages_handed_over_in_any_order_bake_the_same_levels() {
    let manifest = HashMap::from([
        ("foundry".to_owned(), [0.0, 64.0, 64.0, 64.0]),
        ("foundry_built".to_owned(), [0.0, 0.0, 32.0, 32.0]),
    ]);
    let pages = [painted(4, 4, 16, 16), painted(16, 48, 8, 24)];
    let forward = bake_all(&manifest, &pages, 64.0).unwrap();
    let mut bake = Bake::new(&manifest, 64.0).unwrap();
    bake.page(1, &pages[1]).unwrap();
    bake.page(0, &pages[0]).unwrap();
    let backward = bake.finish().unwrap();
    let bytes = |baked: &Baked| {
        baked
            .pages
            .iter()
            .map(|page| page.bytes.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(bytes(&forward), bytes(&backward));
    assert_eq!(forward.sprites.len(), backward.sprites.len());
}

#[test]
fn the_metal_shader_binds_every_page_after_the_draw_texture_and_reads_each() {
    let shader = sprite_metal_shader(&[None; 3]);
    for page in 0..3 {
        let slot = page + 2;
        assert!(shader.contains(&format!(
            "texture2d<float> Page{page} [[texture({slot})]], sampler Page{page}Sampler [[sampler({slot})]]"
        )));
        assert!(shader.contains(&format!(
            "if (in.pages.x < {page}.5) {{ full = Page{page}.sample(Page{page}Sampler, in.uv); }}"
        )));
        assert!(shader.contains(&format!(
            "if (in.pages.y < {page}.5) {{ reduced = Page{page}.sample(Page{page}Sampler, in.sampling.xy); }}"
        )));
    }
    assert!(!shader.contains("Page3"));
    assert!(shader.contains(&format!(
        "packed - {MAX_PAGES}.0 * floor(packed / {MAX_PAGES}.0)"
    )));
}

#[test]
fn the_full_size_level_reads_the_sprite_on_its_own_atlas_page() {
    let manifest = HashMap::from([("foundry".to_owned(), [0.0, 64.0, 64.0, 64.0])]);
    let pages = [
        Image::gen_image_color(64, 64, BLANK),
        painted(16, 48, 8, 24),
    ];
    let baked = bake_all(&manifest, &pages, 64.0).unwrap();
    let packed = baked.sprites[&[0, 64, 64, 64]];
    let full = packed.levels[0];
    assert_eq!(full.page, baked.pages.len() + 1);
    // The packed area on page 1, as a fraction of that 64-texel page.
    let area = packed.area;
    assert_eq!(
        [full.rect.x, full.rect.y, full.rect.w, full.rect.h],
        [area.x, area.y, area.w, area.h]
    );
    for level in &packed.levels[1..] {
        assert!(level.page < baked.pages.len());
    }
}

#[test]
fn atlas_pages_are_filtered_by_the_shader_and_premultiplied_tap_by_tap() {
    let pages = [None, Some(vec2(4096.0, 3212.0))];
    let fragment = sprite_fragment_shader(&pages);
    assert!(fragment.contains("if (index<0.5) return texture2D(Page0,at);"));
    assert!(fragment.contains("if (index<1.5) return filtered(Page1,at,vec2(4096.0,3212.0));"));
    assert_eq!(fragment.matches("premultiplied(texture2D(page,").count(), 4);
    // At full size both levels are the atlas page, so it is read once.
    assert!(fragment.contains(
        "pixel=page(pages.x,uv);\n        if (sampling.z>0.0) pixel=mix(pixel,page(pages.y,sampling.xy),sampling.z);"
    ));
    let metal = sprite_metal_shader(&pages);
    assert!(metal.contains("full = Page0.sample(Page0Sampler, in.uv);"));
    assert!(metal.contains("full = filtered(Page1, Page1Sampler, in.uv, float2(4096.0, 3212.0));"));
    assert_eq!(
        metal
            .matches("premultiplied(page.sample(pageSampler,")
            .count(),
        4
    );
    let guard = metal.find("if (in.sampling.z > 0.0) {").unwrap();
    let reduced = metal.find("reduced = Page0.sample(").unwrap();
    assert!(guard < reduced);
}
