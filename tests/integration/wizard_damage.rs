//! The fitting wizard's damage section against the real data. Skipped when no dump is present.

use efa::{
    data::{Catalog, Slot, TypeId},
    engine::Engine,
    fit::Fit,
    item_data::ItemData,
    mutamarket::Listing,
    prices::Prices,
    wizard::{
        Budget, Facts, Progress, Setup,
        damage::{self, Choices, Found, Numbers, Problem},
    },
};

type All = (&'static Catalog, &'static Engine, &'static ItemData);

fn setup() -> Option<All> {
    let (catalog, engine) = crate::common::setup()?;
    Some((catalog, engine, crate::common::item_data(catalog)))
}

fn fit(catalog: &Catalog, eft: &str) -> Fit {
    let (mut fit, unknown) = Fit::from_eft(catalog, eft).expect("the fit reads");
    assert!(unknown.is_empty(), "{unknown:?}");
    for d in &mut fit.drones {
        d.active = d.count;
    }
    fit
}

const VEXOR: &str = "[Vexor, drones]\n\n\nHobgoblin II x5\n";
const OMEN: &str = "[Omen, lasers]\n\nFocused Medium Pulse Laser II, Imperial Navy Multifrequency M\n\
    Focused Medium Pulse Laser II, Imperial Navy Multifrequency M\n\
    Focused Medium Pulse Laser II, Imperial Navy Multifrequency M\n";

fn search(
    (catalog, engine, data): All,
    fit: &Fit,
    choices: &Choices,
    prices: &Prices,
    listings: &[Listing],
) -> (Problem, Found) {
    let facts = Facts::gather(engine, data, catalog, fit, engine.all5()).expect("a ship");
    let problem = Setup::new(catalog, data, &facts).damage_problem(
        engine,
        engine.all5(),
        fit,
        choices,
        prices,
        listings,
    );
    let found = damage::optimise(engine, &problem, &Progress::default(), 5);
    (problem, found)
}

fn names(catalog: &Catalog, problem: &Problem, outcome: &damage::Outcome) -> Vec<String> {
    let change = outcome.change(problem, catalog);
    change
        .placements
        .iter()
        .map(|(_, _, m)| catalog.name(m.type_id))
        .collect()
}

/// The section's choices with tech two modules only, as most of these tests were written for;
/// the section itself starts with every kind.
fn t2() -> Choices {
    Choices {
        search_tiers: efa::wizard::SearchTiers::default(),
        ..Choices::default()
    }
}

#[test]
fn a_drone_boat_gets_drone_damage_amplifiers() {
    let Some(all) = setup() else { return };
    let (catalog, engine, _) = all;
    let fit = fit(catalog, VEXOR);
    let now = Numbers::now(engine, engine.all5(), &fit);
    assert!(now.dps > 0.0);
    let (problem, found) = search(all, &fit, &t2(), &Prices::default(), &[]);
    let best = found.outcomes.first().expect("a set");
    assert!(
        best.numbers.dps > now.dps * 1.5,
        "{} {}",
        best.numbers.dps,
        now.dps
    );
    let names = names(catalog, &problem, best);
    // Every low slot, nothing for guns the fit does not have, and no rig does anything.
    assert_eq!(names, vec!["Drone Damage Amplifier II"; 5]);
}

#[test]
fn lasers_get_heat_sinks_and_energy_rigs() {
    let Some(all) = setup() else { return };
    let (catalog, _, _) = all;
    let fit = fit(catalog, OMEN);
    let (problem, found) = search(all, &fit, &t2(), &Prices::default(), &[]);
    let best = found.outcomes.first().expect("a set");
    let names = names(catalog, &problem, best);
    assert!(
        names.iter().filter(|n| *n == "Heat Sink II").count() >= 3,
        "{names:?}"
    );
    assert!(
        names.iter().any(|n| n.starts_with("Medium Energy ")),
        "{names:?}"
    );
    assert!(
        names
            .iter()
            .all(|n| n == "Heat Sink II" || n.starts_with("Medium Energy ")),
        "{names:?}"
    );
    assert!(!best.numbers.cpu.is_over() && !best.numbers.calibration.is_over());
}

#[test]
fn only_the_free_slots_without_refit() {
    let Some(all) = setup() else { return };
    let (catalog, _, _) = all;
    let mut fit = fit(catalog, VEXOR);
    let dda = catalog.find("Drone Damage Amplifier I").unwrap().id;
    fit.add(catalog, dda);
    let keep = Choices {
        refit: false,
        ..t2()
    };
    let (problem, found) = search(all, &fit, &keep, &Prices::default(), &[]);
    assert_eq!(problem.removed, vec![]);
    assert_eq!(found.outcomes[0].picks.len(), 4);
    let (problem, found) = search(all, &fit, &t2(), &Prices::default(), &[]);
    assert_eq!(problem.removed, vec![(Slot::Low, 0)]);
    assert_eq!(found.outcomes[0].picks.len(), 5);
}

/// A drone damage amplifier off a contract, rolled as far up as its mutaplasmid goes.
fn abyssal(catalog: &Catalog, item_id: i64, price: f64) -> Listing {
    let base: TypeId = catalog.find("Drone Damage Amplifier II").unwrap().id;
    let mutas = &catalog.mutaplasmids;
    let mutaplasmid = *mutas.for_base(base).first().expect("a mutaplasmid");
    let damage = mutas
        .attr_by_name("droneDamageBonus")
        .expect("the attribute");
    let limits = mutas.limits(mutaplasmid, base, damage).expect("it rolls");
    Listing {
        item_id,
        type_id: mutas.result(mutaplasmid, base).unwrap(),
        base,
        mutaplasmid,
        attrs: vec![(damage, limits.high())],
        contract: item_id,
        price,
    }
}

#[test]
fn abyssals_on_contract_go_in_once_each_within_the_budget() {
    let Some(all) = setup() else { return };
    let (catalog, _, _) = all;
    let fit = fit(catalog, VEXOR);
    let listings = [
        abyssal(catalog, 1, 100e6),
        abyssal(catalog, 2, 200e6),
        // Past what one module may cost.
        abyssal(catalog, 3, 5e9),
    ];
    let choices = Choices {
        abyssals: true,
        budget: Budget {
            each: Some(1_000_000_000),
            total: None,
        },
        ..t2()
    };
    let prices = Prices::fixed([(catalog.find("Drone Damage Amplifier II").unwrap().id, 1e6)]);
    let (plain, found_plain) = search(all, &fit, &choices, &prices, &[]);
    let (problem, found) = search(all, &fit, &choices, &prices, &listings);
    assert_eq!(problem.abyssals_seen, 3);
    assert_eq!(
        problem
            .candidates
            .iter()
            .filter(|c| c.offer.is_some())
            .count(),
        2
    );
    let best = &found.outcomes[0];
    assert!(best.has_abyssal(&problem));
    assert!(best.numbers.dps > found_plain.outcomes[0].numbers.dps);
    assert!(!found_plain.outcomes[0].has_abyssal(&plain));
    let items: Vec<i64> = best
        .picks
        .iter()
        .filter_map(|&c| problem.candidates[c].offer.map(|o| o.item_id))
        .collect();
    assert_eq!(items, vec![1, 2]);
    assert_eq!(best.price, 303e6);
    // Without the switch the listings are left alone.
    let off = Choices {
        abyssals: false,
        ..choices
    };
    let (problem, _) = search(all, &fit, &off, &prices, &listings);
    assert!(problem.candidates.iter().all(|c| c.offer.is_none()));
}

/// A module off a contract: `base` rolled to these shares of each attribute's range, 0 the
/// low end and 1 the high one.
fn rolled(
    catalog: &Catalog,
    base: &str,
    item_id: i64,
    price: f64,
    shares: &[(&str, f64)],
) -> Listing {
    let base: TypeId = catalog.find(base).unwrap().id;
    let mutas = &catalog.mutaplasmids;
    let mutaplasmid = *mutas.for_base(base).first().expect("a mutaplasmid");
    let attrs = shares
        .iter()
        .map(|&(name, share)| {
            let attr = mutas.attr_by_name(name).expect(name);
            let limits = mutas.limits(mutaplasmid, base, attr).expect("it rolls");
            (attr, limits.low() + share * (limits.high() - limits.low()))
        })
        .collect();
    Listing {
        item_id,
        type_id: mutas.result(mutaplasmid, base).unwrap(),
        base,
        mutaplasmid,
        attrs,
        contract: item_id,
        price,
    }
}

/// Every set of the problem's candidates and rigs there is, scored: the best score.
fn brute_force(engine: &Engine, problem: &Problem) -> f64 {
    fn sets(n: usize, most: usize, once: &dyn Fn(usize) -> bool) -> Vec<Vec<usize>> {
        let mut all = vec![Vec::new()];
        let mut grow = vec![Vec::new()];
        for _ in 0..most {
            let mut next = Vec::new();
            for set in &grow {
                let from = set.last().copied().unwrap_or(0);
                for i in from..n {
                    if once(i) && set.last() == Some(&i) {
                        continue;
                    }
                    let mut bigger: Vec<usize> = set.clone();
                    bigger.push(i);
                    next.push(bigger);
                }
            }
            all.extend(next.iter().cloned());
            grow = next;
        }
        all
    }
    let mut bench = engine.damage_bench(&problem.fit, &problem.pilot).unwrap();
    let modules = sets(problem.candidates.len(), problem.positions.len(), &|c| {
        problem.candidates[c].offer.is_some()
    });
    let rigs = sets(problem.rigs.len(), problem.rig_positions.len(), &|_| false);
    let mut best = 0.0f64;
    for m in &modules {
        for r in &rigs {
            if let Some(o) = damage::score(&mut bench, problem, m, r) {
                best = best.max(o.score);
            }
        }
    }
    best
}

/// Heat sinks off contracts with made-up rolls: damage, rate of fire, CPU and price all over
/// the place, so no one is the best in everything.
fn heat_sinks(catalog: &Catalog) -> Vec<Listing> {
    let rolls = [
        (0.95, 0.10, 0.9, 900e6),
        (0.20, 0.95, 0.2, 700e6),
        (0.70, 0.60, 0.1, 400e6),
        (0.60, 0.70, 1.0, 150e6),
        (0.85, 0.30, 0.5, 300e6),
        (0.40, 0.45, 0.6, 20e6),
        (0.90, 0.85, 0.3, 2500e6),
    ];
    rolls
        .iter()
        .zip(1i64..)
        .map(|(&(damage, rof, cpu, price), item_id)| {
            rolled(
                catalog,
                "Heat Sink II",
                item_id,
                price,
                // A lower rate of fire multiplier and less CPU are the better rolls.
                &[
                    ("damageMultiplier", damage),
                    ("speedMultiplier", 1.0 - rof),
                    ("cpu", cpu),
                ],
            )
        })
        .collect()
}

#[test]
fn the_best_set_is_the_best_of_all_there_are() {
    let Some(all) = setup() else { return };
    let (catalog, engine, _) = all;
    let fit = fit(catalog, OMEN);
    let listings = heat_sinks(catalog);
    let prices = Prices::fixed(catalog.types.values().map(|t| (t.id, 2e6)));
    for total in [
        None,
        Some(3_000_000_000),
        Some(1_200_000_000),
        Some(400_000_000),
        Some(30_000_000),
    ] {
        let choices = Choices {
            abyssals: true,
            budget: Budget { each: None, total },
            ..t2()
        };
        let (problem, found) = search(all, &fit, &choices, &prices, &listings);
        let best = brute_force(engine, &problem);
        assert!(found.proven, "{total:?}");
        let got = found.outcomes[0].score;
        assert!(
            (got - best).abs() <= 1e-9 * best,
            "{total:?}: {got} against {best}"
        );
    }
}

#[test]
fn the_formula_finds_what_the_engine_does() {
    let Some(all) = setup() else { return };
    let (catalog, engine, _) = all;
    let fit = fit(catalog, OMEN);
    let listings = heat_sinks(catalog);
    let prices = Prices::fixed(catalog.types.values().map(|t| (t.id, 2e6)));
    for total in [
        None,
        Some(3_000_000_000),
        Some(1_200_000_000),
        Some(400_000_000),
        Some(30_000_000),
    ] {
        let choices = Choices {
            abyssals: true,
            budget: Budget { each: None, total },
            ..t2()
        };
        let (problem, _) = search(all, &fit, &choices, &prices, &listings);
        let best = brute_force(engine, &problem);
        let (found, proven) =
            damage::prove_by_formula(engine, &problem, 0.0).expect("the formula holds for lasers");
        assert!(proven, "{total:?}");
        let got = found.expect("a set").score;
        assert!(
            (got - best).abs() <= 1e-9 * best,
            "{total:?}: {got} against {best}"
        );
    }
}
