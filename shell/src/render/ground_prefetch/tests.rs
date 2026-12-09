use super::*;

fn skirmish() -> Scenario {
    Scenario::skirmish()
}

#[test]
fn a_prefetched_layout_is_handed_out_for_its_map_and_kept_for_a_rematch() {
    let mut prefetcher = Prefetcher::default();
    let scenario = skirmish();
    prefetcher.prefetch(&scenario);
    let first = prefetcher.take(&scenario).expect("prefetched layout");
    let mut rematch = scenario.clone();
    rematch.name = "Rematch".into();
    rematch.units.clear();
    let second = prefetcher.take(&rematch).expect("kept layout");
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn another_map_gets_nothing_and_prefetching_the_same_map_again_keeps_the_build() {
    let mut prefetcher = Prefetcher::default();
    let scenario = skirmish();
    assert!(prefetcher.take(&scenario).is_none());
    prefetcher.prefetch(&scenario);
    let first = prefetcher.take(&scenario).expect("prefetched layout");
    prefetcher.prefetch(&scenario);
    assert!(Arc::ptr_eq(&first, &prefetcher.take(&scenario).unwrap()));
    let mut other = scenario.clone();
    other.map[0].push('.');
    assert!(prefetcher.take(&other).is_none());
}
