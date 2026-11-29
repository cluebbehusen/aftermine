use super::*;

#[test]
fn the_widest_blast_is_a_shell_s() {
    let blast = widest_blast();
    assert!(blast > Fx::ZERO);
    assert!(
        UnitKind::ALL
            .iter()
            .flat_map(|kind| kind.stats().weapons)
            .filter(|weapon| weapon.projectile.is_some())
            .all(|weapon| weapon.splash.is_none_or(|splash| splash <= blast))
    );
}

#[test]
fn a_kind_reaches_a_domain_only_with_a_weapon_that_hits_it() {
    assert!(range_against(UnitKind::Lancer, Domain::Air).is_none());
    let (slot, range) = range_against(UnitKind::Lancer, Domain::Ground).unwrap();
    assert_eq!(slot, 0);
    assert_eq!(range, UnitKind::Lancer.stats().weapons[0].range);
}

#[test]
fn every_marching_and_fighting_phase_has_a_way_back_after_a_step_aside() {
    // Members of a raid on its way or at its strike, of a strike on its way
    // and of an attack withdrawing all step out of a shell and go back as
    // their phase goes.
    let target =
        serde_json::json!({"owner": 1, "building": "fabricator", "anchor": {"x": 22, "y": 10}});
    let mission = |id: u64, task: &str, phase: &str, unit: u32| {
        serde_json::json!({
            "id": id,
            "task": {"task": task, "target": target, "phase": phase},
            "since": 0,
            "units": [unit],
            "goal": {"x": 12, "y": 6},
        })
    };
    let missions: crate::missions::Missions = serde_json::from_value(serde_json::json!({
        "next": 4,
        "list": [
            mission(0, "raid", "travel", 1),
            mission(1, "raid", "strike", 2),
            mission(2, "strike", "travel", 3),
            mission(3, "attack", "withdraw", 4),
        ],
        "waiting": null,
    }))
    .unwrap();
    let state = aftermine_sim::Scenario::skirmish().build().unwrap();
    let observation = ObservationData::fog_honest(&state, aftermine_sim::PlayerId(0));
    let ledger = crate::decision::Ledger::new(aftermine_sim::PlayerId(0), 0, 10);
    let duties = missions.duties(&observation, BotDifficulty::Prime, &ledger);
    let goal = TilePos::new(12, 6);
    let back = |unit: u32| {
        duties
            .iter()
            .find(|member| member.unit == aftermine_sim::UnitId(unit))
            .map(|member| match member.duty {
                Duty::March(back) | Duty::Fight { back, .. } => back,
            })
    };
    assert_eq!(back(1), Some(Back::Hunt(goal)));
    assert_eq!(back(2), Some(Back::Hunt(goal)));
    assert_eq!(back(3), Some(Back::Run(goal)));
    assert_eq!(back(4), Some(Back::Run(goal)));
}
