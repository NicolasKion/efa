//! The subsystem picker's rows against the real data.

use efa::{
    fit::Fit,
    icons::Icon,
    subsystems::{self, Layout},
};

use crate::common;

#[test]
fn a_strategic_cruiser_picks_one_of_three_per_slot() {
    let Some(catalog) = common::catalog() else {
        return;
    };
    let data = common::item_data(catalog);
    for ship in ["Legion", "Tengu", "Proteus", "Loki"] {
        let ship = catalog.find(ship).expect("the ship exists").id;
        let rows = subsystems::rows(catalog, Some(data), ship);
        let labels: Vec<_> = rows.iter().map(|r| r.label).collect();
        assert_eq!(labels, ["Core", "Defensive", "Offensive", "Propulsion"]);
        for row in &rows {
            assert_eq!(row.choices.len(), 3, "{}", row.label);
            // Every subsystem gives slots and has an icon of its own, not the subsystem's.
            for choice in &row.choices {
                assert_ne!(choice.layout, Layout::default(), "{}", choice.name);
                assert_ne!(
                    choice.icon,
                    Icon::Type(choice.id),
                    "{} has no icon",
                    choice.name
                );
            }
        }
    }
    let rifter = catalog.find("Rifter").expect("the ship exists").id;
    assert!(subsystems::rows(catalog, Some(data), rifter).is_empty());
}

#[test]
fn a_subsystem_shows_its_slots_and_what_it_adds() {
    let Some(catalog) = common::catalog() else {
        return;
    };
    let data = common::item_data(catalog);
    let legion = catalog.find("Legion").expect("the ship exists").id;
    let rows = subsystems::rows(catalog, Some(data), legion);
    let plating = rows[1]
        .choices
        .iter()
        .find(|c| c.name == "Augmented Plating")
        .expect("the Legion has it");
    assert_eq!(
        plating.layout,
        Layout {
            mid: 1,
            low: 3,
            ..Layout::default()
        }
    );
    let figures: Vec<_> = plating
        .quick
        .iter()
        .map(|q| (q.icon, q.text.as_str()))
        .collect();
    assert_eq!(
        figures,
        [
            (Icon::Id(294), "1"),
            (Icon::Id(295), "3"),
            (Icon::Id(1383), "+1500"),
            (Icon::Id(1390), "+10"),
        ]
    );
}

#[test]
fn fitting_a_subsystem_replaces_the_one_in_its_slot() {
    let Some(catalog) = common::catalog() else {
        return;
    };
    let id = |name: &str| catalog.find(name).expect("the item exists").id;
    let mut fit = Fit::default();
    fit.add(catalog, id("Legion"));
    let plating = id("Legion Defensive - Augmented Plating");
    let injector = id("Legion Defensive - Nanobot Injector");
    let core = id("Legion Core - Dissolution Sequencer");
    assert!(fit.set_subsystem(catalog, plating));
    assert!(fit.set_subsystem(catalog, core));
    assert!(!fit.set_subsystem(catalog, plating));
    assert!(fit.set_subsystem(catalog, injector));
    assert_eq!(fit.subsystems, [injector, core]);
    assert!(!fit.set_subsystem(catalog, id("Damage Control II")));
}
