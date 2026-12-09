use super::*;

#[test]
fn clipping_counts_characters_not_bytes() {
    assert_eq!(clip_chars("short", 8), "short");
    assert_eq!(clip_chars("cupréous", 7), "cupr...");
}

#[test]
fn eliding_keeps_the_longest_prefix_that_fits() {
    let measure = |text: &str| text.chars().count() as f32 * 10.0;
    assert_eq!(
        elide_to_width("Long Causeway", 130.0, &measure),
        "Long Causeway"
    );
    assert_eq!(
        elide_to_width("Long Causeway", 100.0, &measure),
        "Long Ca..."
    );
    assert_eq!(
        elide_to_width("Long Causeway", 30.0, &measure),
        "",
        "below four characters nothing reads"
    );
}

#[test]
fn every_building_name_has_a_plural() {
    let plurals: Vec<String> = [
        aftermine_sim::BuildingKind::Foundry,
        aftermine_sim::BuildingKind::Array,
        aftermine_sim::BuildingKind::RepairBay,
        aftermine_sim::BuildingKind::Airworks,
        aftermine_sim::BuildingKind::ScuttleCharge,
        aftermine_sim::BuildingKind::Spire,
    ]
    .into_iter()
    .map(|kind| plural_name(&entity_name(kind.name())))
    .collect();
    assert_eq!(
        plurals,
        [
            "Foundries",
            "Arrays",
            "Repair Bays",
            "Airworks",
            "Scuttle Charges",
            "Spires"
        ]
    );
}

#[test]
fn a_sentence_opens_with_a_capital_unless_its_first_word_is_a_name_with_its_own() {
    assert_eq!(sentence_case("no Foundry survived"), "No Foundry survived");
    assert_eq!(
        sentence_case("iCloud storage is full"),
        "iCloud storage is full"
    );
    assert_eq!(sentence_case(""), "");
}

fn width(width: f32) -> TextDimensions {
    TextDimensions {
        width,
        ..TextDimensions::default()
    }
}

#[test]
fn a_size_is_measured_once_per_face_font_size_and_display_scale() {
    let mut cache = Remembered::default();
    let measured = std::cell::Cell::new(0);
    let mut size = |dpi, face, text: &str, font_size, answer| {
        cache
            .size(dpi, face, text, font_size, || {
                measured.set(measured.get() + 1);
                width(answer)
            })
            .width
    };
    assert_eq!(size(2.0, Face::Body, "scrap", 20, 50.0), 50.0);
    assert_eq!(size(2.0, Face::Body, "scrap", 20, 0.0), 50.0, "remembered");
    assert_eq!(measured.get(), 1);
    assert_eq!(size(2.0, Face::Display, "scrap", 20, 60.0), 60.0);
    assert_eq!(size(2.0, Face::Body, "scrap", 24, 70.0), 70.0);
    assert_eq!(measured.get(), 3, "each face and size measures for itself");
    assert_eq!(size(1.0, Face::Body, "scrap", 20, 25.0), 25.0);
    assert_eq!(size(2.0, Face::Body, "scrap", 20, 55.0), 55.0);
    assert_eq!(measured.get(), 5, "a new display scale measures afresh");
}

#[test]
fn a_full_cache_forgets_everything_and_measures_again() {
    let mut cache = Remembered::default();
    for n in 0..REMEMBERED {
        cache.size(1.0, Face::Body, &n.to_string(), 20, || width(1.0));
    }
    let remeasured = std::cell::Cell::new(false);
    cache.size(1.0, Face::Body, "0", 20, || {
        remeasured.set(true);
        width(1.0)
    });
    assert!(remeasured.get());
    assert_eq!(cache.count, 1);
}
