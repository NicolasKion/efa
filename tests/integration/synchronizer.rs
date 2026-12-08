//! The Cryonic Synchronizer rig against the real data: it raises the overload bonus of Cryonic
//! modules by an amount that grows with each one fitted, up to four. Skipped when no dump is
//! present.

use crate::common::setup;
use efa::{
    data::{Catalog, Slot},
    engine::{Engine, FitItem},
    fit::{Fit, ModuleState},
};

const CRYONIC: [&str; 5] = [
    "Cryonic 10MN Afterburner",
    "Cryonic Stasis Webifier",
    "Cryonic Thermal Shield Hardener",
    "Cryonic Target Painter",
    "Cryonic Sensor Booster",
];

/// The afterburner's speed bonus, its overload bonus to it, and its heat damage.
const SPEED_BONUS: i32 = 20;
const OVERLOAD_SPEED_BONUS: i32 = 1223;
const HEAT_DAMAGE: i32 = 1211;
/// The rig's count of Cryonic modules and the overload bonus it hands them.
const MODULES_FITTED: i32 = 6540;
const RIG_OVERLOAD_BONUS: i32 = 6543;

const AFTERBURNER: FitItem = FitItem::Module(Slot::Mid, 0);

/// A Caracal with `mids` in its mid slots, overloaded, and `rig`.
fn caracal(catalog: &Catalog, mids: &[&str], rig: &str) -> Fit {
    let text = format!("[Caracal, Cryonic]\n\n{}\n\n\n{rig}\n", mids.join("\n"));
    let (mut fit, unknown) = Fit::from_eft(catalog, &text).expect("the fit parses");
    assert!(unknown.is_empty(), "unknown items: {unknown:?}");
    for m in fit.mid.iter_mut().flatten() {
        m.state = ModuleState::Overload;
    }
    fit
}

fn attr(engine: &Engine, fit: &Fit, item: FitItem, id: i32) -> f64 {
    engine
        .inspect(fit, engine.all5(), item)
        .expect("the item is there")
        .attr(id)
        .unwrap_or_else(|| panic!("attribute {id}"))
        .modified
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn the_synchronizer_counts_cryonic_modules_up_to_four() {
    let Some((catalog, engine)) = setup() else {
        return;
    };
    // 7.5% on its own and 3.75% per module, on the afterburner's 70% overload bonus.
    for (fitted, counted) in [(1, 1.0), (2, 2.0), (4, 4.0), (5, 4.0)] {
        let fit = caracal(catalog, &CRYONIC[..fitted], "Medium Cryonic Synchronizer");
        let bonus = 7.5 + 3.75 * counted;
        let rig = |id| attr(engine, &fit, FitItem::Rig(0), id);
        assert!(close(rig(MODULES_FITTED), counted), "{fitted} fitted");
        assert!(close(rig(RIG_OVERLOAD_BONUS), bonus), "{fitted} fitted");
        let overload = attr(engine, &fit, AFTERBURNER, OVERLOAD_SPEED_BONUS);
        assert!(close(overload, 70.0 * (1.0 + bonus / 100.0)), "{overload}");
    }
    // The bonus reaches the ship: an overloaded afterburner is faster with the rig.
    let with = caracal(catalog, &CRYONIC, "Medium Cryonic Synchronizer");
    let without = caracal(catalog, &CRYONIC, "");
    let speed = |fit: &Fit| attr(engine, fit, AFTERBURNER, SPEED_BONUS);
    assert!(close(speed(&with) / speed(&without), 1.8575 / 1.7));
    assert!(close(
        attr(engine, &without, AFTERBURNER, OVERLOAD_SPEED_BONUS),
        70.0
    ));
}

#[test]
fn the_synchronizer_leaves_other_modules_alone() {
    let Some((catalog, engine)) = setup() else {
        return;
    };
    let fit = caracal(
        catalog,
        &["10MN Afterburner II"],
        "Medium Cryonic Synchronizer",
    );
    assert!(close(
        attr(engine, &fit, FitItem::Rig(0), MODULES_FITTED),
        0.0
    ));
    let overload = attr(
        engine,
        &fit,
        FitItem::Module(Slot::Mid, 0),
        OVERLOAD_SPEED_BONUS,
    );
    assert!(close(overload, 50.0), "{overload}");
}

#[test]
fn kattars_synchronizer_also_cuts_heat_damage() {
    let Some((catalog, engine)) = setup() else {
        return;
    };
    let plain = caracal(catalog, &CRYONIC, "Medium Cryonic Synchronizer");
    let kattar = caracal(
        catalog,
        &CRYONIC,
        "Kattar's Modified Medium Cryonic Synchronizer",
    );
    // 12.5% on its own and 5% per module, and 20% less heat damage.
    let overload = attr(engine, &kattar, AFTERBURNER, OVERLOAD_SPEED_BONUS);
    assert!(close(overload, 70.0 * 1.325), "{overload}");
    let heat = |fit: &Fit| attr(engine, fit, AFTERBURNER, HEAT_DAMAGE);
    assert!(close(heat(&kattar) / heat(&plain), 0.8));
}
