//! The damage section: fills the low slots with damage modules and the rig slots with damage
//! rigs for the weapons and drones the fit has, scores each set with the engine and keeps the
//! best. The rest of the fit stays as it is.
//!
//! Besides the market's modules it can try abyssal ones that are for sale on contracts right
//! now ([`crate::mutamarket`]): each is one module with its own rolls and its own price.
//!
//! It searches in stages like the tank section: each stage adds one module or rig to the best
//! few sets of the stage before, and sets that do not fit the CPU, powergrid, calibration or
//! budget are dropped.

mod exact;
mod formula;

use std::{
    collections::{HashMap, HashSet},
    ops::AddAssign,
    sync::atomic::Ordering,
};

use serde::{Deserialize, Serialize};

use super::{Budget, Change, Progress, SearchTiers, Setup};
use crate::{
    data::{Catalog, Slot, TypeId},
    engine::{DamageBench, DamageProbe, Engine, Pilot, Resource},
    fit::{Fit, Module},
    mutamarket::Listing,
    prices::Prices,
};

/// The damage modules, by their T1 names. All go in low slots.
const FAMILIES: [&str; 7] = [
    "Heat Sink I",
    "Gyrostabilizer I",
    "Magnetic Field Stabilizer I",
    "Ballistic Control System I",
    "Drone Damage Amplifier I",
    "Entropic Radiation Sink I",
    "Vorton Tuning System I",
];

/// The damage rigs, by their T1 names without the size. Which of them do anything for the fit
/// is found by trying them.
const RIGS: [&str; 9] = [
    "Energy Burst Aerator I",
    "Energy Collision Accelerator I",
    "Hybrid Burst Aerator I",
    "Hybrid Collision Accelerator I",
    "Projectile Burst Aerator I",
    "Projectile Collision Accelerator I",
    "Warhead Calefaction Catalyst I",
    "Bay Loading Accelerator I",
    "Sentry Damage Augmentor I",
];

/// The rack damage modules go in.
const SLOT: Slot = Slot::Low;

/// Sets kept from one stage to grow in the next.
const BEAM: usize = 20;

/// Threads a search spreads over: all the machine has but one, which stays free for the rest.
fn threads() -> usize {
    std::thread::available_parallelism()
        .map_or(2, std::num::NonZero::get)
        .saturating_sub(1)
        .max(1)
}

/// What the damage is tuned for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Goal {
    #[default]
    Dps,
    Volley,
}

impl Goal {
    pub const ALL: [Self; 2] = [Self::Dps, Self::Volley];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dps => "Max DPS",
            Self::Volley => "Max volley",
        }
    }
}

/// What the user picks on the damage section, remembered for the next fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub goal: Goal,
    /// Which variations of each module the search tries.
    pub search_tiers: SearchTiers,
    pub budget: Budget,
    /// Take off the fitted damage modules and search their slots too, rather than only the
    /// free ones.
    pub refit: bool,
    /// Try abyssal modules that are on contracts, from `MutaMarket`.
    pub abyssals: bool,
    /// The CPU and powergrid the sets may use.
    pub limits: crate::wizard::Limits,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            goal: Goal::default(),
            // Every kind: the most damage is asked for, and the budget is what holds it back.
            search_tiers: SearchTiers::everything(),
            budget: Budget::default(),
            refit: true,
            abyssals: false,
            limits: crate::wizard::Limits::default(),
        }
    }
}

/// Where an abyssal candidate is for sale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Offer {
    pub item_id: i64,
    pub contract: i64,
}

/// A module the search can fit.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// The T1 module of its kind.
    pub family: TypeId,
    pub module: Module,
    /// The market's price, or what the contract asks.
    pub price: Option<f64>,
    /// The contract an abyssal one is on; there is one of each of those.
    pub offer: Option<Offer>,
    /// What mutaplasmids roll on its kind, as (attribute, merit) with the higher merit the
    /// better, CPU and powergrid among them. Empty for a kind no mutaplasmid takes.
    pub merits: Vec<(i32, f64)>,
    /// Those attributes as they stand, for the kinds of module it is one of.
    pub values: Vec<(i32, f64)>,
    /// The goal's number with only this on.
    pub alone: f64,
    /// The CPU and powergrid it takes on this fit.
    pub cpu: f64,
    pub power: f64,
}

impl Candidate {
    /// What tells this candidate from the others: its type, and its item for an abyssal one.
    fn key(&self) -> (TypeId, i64) {
        (self.module.type_id, self.offer.map_or(0, |o| o.item_id))
    }

    /// Whether this is at least as good as `other`, of its kind, in everything that is rolled
    /// and costs no more, so that no set is worse off with this in the other's place.
    fn covers(&self, other: &Self) -> bool {
        !self.merits.is_empty()
            && self.merits.len() == other.merits.len()
            && self
                .merits
                .iter()
                .zip(&other.merits)
                .all(|(a, b)| a.1 >= b.1)
            && self
                .price
                .zip(other.price)
                .is_some_and(|(mine, theirs)| mine <= theirs)
    }
}

/// A rig the search can fit.
#[derive(Debug, Clone)]
pub struct RigCandidate {
    /// The T1 rig of its kind.
    pub family: TypeId,
    pub type_id: TypeId,
    pub price: Option<f64>,
    /// Its bonuses in the attributes damage modules roll, as they stand.
    pub values: Vec<(i32, f64)>,
}

/// A fitted module or rig the search leaves on, with its bonuses in the attributes damage
/// modules roll: they stack with what the search adds.
#[derive(Debug, Clone)]
pub struct Ambient {
    /// The kind of damage module it is; None for a rig.
    pub family: Option<TypeId>,
    pub values: Vec<(i32, f64)>,
}

/// One search, with everything it needs, so it can run off the UI thread.
#[derive(Debug, Clone)]
pub struct Problem {
    /// The fit without the damage modules being redone.
    pub fit: Fit,
    pub pilot: Pilot,
    pub goal: Goal,
    /// Free low slots, once the fitted damage modules are off.
    pub positions: Vec<usize>,
    /// Free rig positions, the same way.
    pub rig_positions: Vec<usize>,
    /// The fitted damage modules and rigs the search takes off.
    pub removed: Vec<(Slot, usize)>,
    pub candidates: Vec<Candidate>,
    pub rigs: Vec<RigCandidate>,
    /// The most the modules may cost together, in ISK.
    pub max_total: Option<f64>,
    /// Abyssal modules on contracts the search was given, before any were sorted out.
    pub abyssals_seen: usize,
    /// What is fitted of damage modules and rigs and stays on.
    pub ambient: Vec<Ambient>,
    /// The CPU and powergrid the sets may use.
    pub limits: crate::wizard::Limits,
}

impl Problem {
    pub fn is_empty(&self) -> bool {
        self.module_depth() + self.rig_depth() == 0
    }

    /// How many modules a set takes at most.
    fn module_depth(&self) -> usize {
        if self.candidates.is_empty() {
            0
        } else {
            self.positions.len()
        }
    }

    fn rig_depth(&self) -> usize {
        if self.rigs.is_empty() {
            0
        } else {
            self.rig_positions.len()
        }
    }

    /// Every market type the search may try, for fetching their prices first.
    pub fn types(&self) -> HashSet<TypeId> {
        self.candidates
            .iter()
            .filter(|c| c.offer.is_none())
            .map(|c| c.module.type_id)
            .chain(self.rigs.iter().map(|r| r.type_id))
            .collect()
    }
}

/// What damage modules have to work with on the fit.
#[derive(Debug, Clone)]
pub struct Room {
    /// The fit with the damage modules being redone taken off.
    pub fit: Fit,
    pub removed: Vec<(Slot, usize)>,
    pub positions: Vec<usize>,
    pub rig_positions: Vec<usize>,
}

/// A fit's damage and fitting room.
#[derive(Debug, Clone, Copy, Default)]
pub struct Numbers {
    pub dps: f64,
    pub volley: f64,
    pub cpu: Resource,
    pub powergrid: Resource,
    pub calibration: Resource,
}

impl Numbers {
    pub fn of(probe: &DamageProbe) -> Self {
        Self {
            dps: probe.dps,
            volley: probe.volley,
            cpu: probe.cpu,
            powergrid: probe.powergrid,
            calibration: probe.calibration,
        }
    }

    /// The numbers of `fit` as it is.
    pub fn now(engine: &Engine, pilot: &Pilot, fit: &Fit) -> Self {
        engine
            .damage_bench(fit, pilot)
            .map_or_else(Self::default, |mut bench| Self::of(&bench.probe(&[], &[])))
    }

    /// The number a goal ranks sets by.
    pub fn value(&self, goal: Goal) -> f64 {
        match goal {
            Goal::Dps => self.dps,
            Goal::Volley => self.volley,
        }
    }
}

/// A set of damage modules and rigs the search found, with its numbers.
#[derive(Debug, Clone)]
pub struct Outcome {
    /// Indices into the problem's candidates, one per module.
    pub picks: Vec<usize>,
    /// Indices into the problem's rigs, one per rig.
    pub rigs: Vec<usize>,
    pub score: f64,
    pub numbers: Numbers,
    /// What the modules cost, as far as their prices are known.
    pub price: f64,
    /// Whether every module had a price.
    pub priced: bool,
}

impl Outcome {
    /// What fitting this set does to the fit the problem was made from.
    pub fn change(&self, problem: &Problem, catalog: &Catalog) -> Change {
        let modules = self
            .picks
            .iter()
            .zip(&problem.positions)
            .map(|(&c, &at)| (SLOT, at, problem.candidates[c].module.clone()));
        let rigs = self
            .rigs
            .iter()
            .zip(&problem.rig_positions)
            .map(|(&r, &at)| (Slot::Rig, at, Module::new(catalog, problem.rigs[r].type_id)));
        Change {
            removed: problem.removed.clone(),
            placements: modules.chain(rigs).collect(),
        }
    }

    /// Whether the set has a module off a contract.
    pub fn has_abyssal(&self, problem: &Problem) -> bool {
        self.picks
            .iter()
            .any(|&c| problem.candidates[c].offer.is_some())
    }
}

/// Sets a search dropped, by what they ran out of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rejected {
    pub cpu: usize,
    pub powergrid: usize,
    pub calibration: usize,
    pub budget: usize,
}

impl AddAssign for Rejected {
    fn add_assign(&mut self, other: Self) {
        self.cpu += other.cpu;
        self.powergrid += other.powergrid;
        self.calibration += other.calibration;
        self.budget += other.budget;
    }
}

impl Rejected {
    fn of(probe: &DamageProbe) -> Self {
        Self {
            cpu: usize::from(probe.cpu.is_over()),
            powergrid: usize::from(probe.powergrid.is_over()),
            calibration: usize::from(probe.calibration.is_over()),
            budget: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// What held the most sets back, in words.
    pub fn limit(&self) -> Option<&'static str> {
        [
            (self.cpu, "CPU"),
            (self.powergrid, "powergrid"),
            (self.calibration, "calibration"),
            (self.budget, "the budget"),
        ]
        .into_iter()
        .filter(|&(n, _)| n > 0)
        .max_by_key(|&(n, _)| n)
        .map(|(_, word)| word)
    }
}

/// What a search found, best first.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub outcomes: Vec<Outcome>,
    pub rejected: Rejected,
    /// Whether the first set is proven the best there is for the problem: every other set was
    /// scored or ruled out. False when that took too long.
    pub proven: bool,
    /// The proof went through the sets by the stacking formula, which the engine bore out on
    /// this fit, rather than by the engine alone.
    pub by_formula: bool,
}

impl Setup<'_> {
    /// The damage modules' T1 types the catalog has.
    fn damage_families(&self) -> Vec<TypeId> {
        FAMILIES.iter().filter_map(|name| self.base(name)).collect()
    }

    /// The damage rigs' T1 types for this hull's size.
    fn damage_rigs(&self) -> Vec<TypeId> {
        let size = self.facts.size.label();
        RIGS.iter()
            .filter_map(|name| self.base(&format!("{size} {name}")))
            .collect()
    }

    /// The attributes mutaplasmids roll on a kind of module, sorted.
    fn rolled_attrs(&self, family: TypeId) -> Vec<i32> {
        let mutas = &self.catalog.mutaplasmids;
        let mut attrs: Vec<i32> = self
            .catalog
            .variations_of(family)
            .iter()
            .copied()
            .chain([family])
            .flat_map(|base| mutas.for_base(base))
            .filter_map(|&m| mutas.get(m))
            .flat_map(|m| m.ranges.iter().map(|&(a, _)| a))
            .collect();
        attrs.sort_unstable();
        attrs.dedup();
        attrs
    }

    /// A module's values in `attrs`, turned so that higher is better.
    fn merits(&self, module: &Module, attrs: &[i32]) -> Vec<(i32, f64)> {
        let mutas = &self.catalog.mutaplasmids;
        let rolled = module.mutation.as_ref();
        let base = rolled.map_or(module.type_id, |m| m.base);
        attrs
            .iter()
            .map(|&a| {
                let value = rolled
                    .and_then(|m| m.attrs.get(&a).copied())
                    .unwrap_or_else(|| self.attr(base, a));
                let up = mutas.attrs.get(&a).is_none_or(|m| m.high_is_good);
                (a, if up { value } else { -value })
            })
            .collect()
    }

    /// A module's values in `attrs` as they stand.
    fn values(&self, module: &Module, attrs: &[i32]) -> Vec<(i32, f64)> {
        let rolled = module.mutation.as_ref();
        let base = rolled.map_or(module.type_id, |m| m.base);
        attrs
            .iter()
            .map(|&a| {
                let value = rolled
                    .and_then(|m| m.attrs.get(&a).copied())
                    .unwrap_or_else(|| self.attr(base, a));
                (a, value)
            })
            .collect()
    }

    /// The T1 damage module a fitted module is a variation of, abyssal ones by what they were
    /// made from.
    fn damage_family(&self, module: &Module, families: &[TypeId]) -> Option<TypeId> {
        let id = module.mutation.as_ref().map_or(module.type_id, |m| m.base);
        families
            .iter()
            .copied()
            .find(|&f| f == id || self.catalog.variations_of(f).contains(&id))
    }

    /// The room damage modules have on `fit`: the fit with the fitted ones taken off when they
    /// are being redone, and the low slots that leaves free.
    pub fn damage_room(&self, fit: &Fit, choices: &Choices) -> Room {
        let families = self.damage_families();
        let rig_families = self.damage_rigs();
        let mut next = fit.clone();
        let mut removed = Vec::new();
        if choices.refit {
            for (i, at) in next.rigs.iter_mut().enumerate() {
                if at.is_some_and(|rig| {
                    rig_families
                        .iter()
                        .any(|&f| f == rig || self.catalog.variations_of(f).contains(&rig))
                }) {
                    *at = None;
                    removed.push((Slot::Rig, i));
                }
            }
            for (i, at) in next.rack_mut(SLOT).iter_mut().enumerate() {
                if at
                    .as_ref()
                    .is_some_and(|m| self.damage_family(m, &families).is_some())
                {
                    *at = None;
                    removed.push((SLOT, i));
                }
            }
        }
        let positions = (0..self.facts.total(SLOT))
            .filter(|&i| next.rack(SLOT).get(i).is_none_or(Option::is_none))
            .collect();
        let rig_positions = (0..self.facts.total(Slot::Rig))
            .filter(|&i| next.rigs.get(i).is_none_or(Option::is_none))
            .collect();
        Room {
            fit: next,
            removed,
            positions,
            rig_positions,
        }
    }

    /// The kinds of damage module that raise the goal's number on this fit, by T1 type.
    fn useful_families(&self, bench: &mut DamageBench, room: &Room, goal: Goal) -> Vec<TypeId> {
        let Some(&at) = room.positions.first() else {
            return Vec::new();
        };
        let bare = Numbers::of(&bench.probe(&[], &[])).value(goal);
        self.damage_families()
            .into_iter()
            .filter(|&family| {
                let module = Module::new(self.catalog, self.usual(family));
                let with = Numbers::of(&bench.probe(&[(SLOT, at, &module)], &[])).value(goal);
                raises(with, bare)
            })
            .collect()
    }

    /// The kinds of damage rig that raise the goal's number on this fit, by T1 type.
    fn useful_rigs(&self, bench: &mut DamageBench, room: &Room, goal: Goal) -> Vec<TypeId> {
        if room.rig_positions.is_empty() {
            return Vec::new();
        }
        let bare = Numbers::of(&bench.probe(&[], &[])).value(goal);
        self.damage_rigs()
            .into_iter()
            .filter(|&rig| raises(Numbers::of(&bench.probe(&[], &[rig])).value(goal), bare))
            .collect()
    }

    /// The abyssal types worth asking `MutaMarket` for: what the mutaplasmids make of the damage
    /// modules that do something on this fit.
    pub fn damage_abyssals(
        &self,
        engine: &Engine,
        pilot: &Pilot,
        fit: &Fit,
        choices: &Choices,
    ) -> Vec<TypeId> {
        let room = self.damage_room(fit, choices);
        let Some(mut bench) = engine.damage_bench(&room.fit, pilot) else {
            return Vec::new();
        };
        let mutas = &self.catalog.mutaplasmids;
        let mut types: Vec<TypeId> = self
            .useful_families(&mut bench, &room, choices.goal)
            .into_iter()
            .flat_map(|family| self.catalog.variations_of(family).to_vec())
            .flat_map(|base| {
                mutas
                    .for_base(base)
                    .iter()
                    .filter_map(move |&m| mutas.result(m, base))
            })
            .collect();
        types.sort_unstable();
        types.dedup();
        types
    }

    /// The search for the choices on `fit`, with the abyssal modules `listings` offers. Its
    /// candidates are empty when no damage module does anything for the fit.
    pub fn damage_problem(
        &self,
        engine: &Engine,
        pilot: &Pilot,
        fit: &Fit,
        choices: &Choices,
        prices: &Prices,
        listings: &[Listing],
    ) -> Problem {
        let room = self.damage_room(fit, choices);
        let mut problem = Problem {
            fit: room.fit.clone(),
            pilot: pilot.clone(),
            goal: choices.goal,
            positions: room.positions.clone(),
            rig_positions: room.rig_positions.clone(),
            removed: room.removed.clone(),
            candidates: Vec::new(),
            rigs: Vec::new(),
            max_total: choices.budget.total.map(|t| t as f64),
            abyssals_seen: listings.len(),
            ambient: Vec::new(),
            limits: choices.limits,
        };
        let Some(mut bench) = engine
            .damage_bench(&room.fit, pilot)
            .map(|bench| bench.limited(choices.limits))
        else {
            return problem;
        };
        let max_total = problem.max_total;
        let within = |price: Option<f64>| {
            choices.budget.allows(price)
                && price.is_none_or(|p| max_total.is_none_or(|max| p <= max))
        };
        for family in self.useful_rigs(&mut bench, &room, choices.goal) {
            for type_id in self.search_variations(family, true, choices.search_tiers) {
                let price = prices.get(type_id);
                if within(price) {
                    problem.rigs.push(RigCandidate {
                        family,
                        type_id,
                        price,
                        values: Vec::new(),
                    });
                }
            }
        }
        let Some(&at) = room.positions.first() else {
            return problem;
        };
        let families = self.useful_families(&mut bench, &room, choices.goal);

        let rolled: HashMap<TypeId, Vec<i32>> = families
            .iter()
            .map(|&f| (f, self.rolled_attrs(f)))
            .collect();
        // What stays on and stacks with what the search adds, for the proof by formula.
        let mut stacking: Vec<i32> = rolled.values().flatten().copied().collect();
        stacking.sort_unstable();
        stacking.dedup();
        let all_families = self.damage_families();
        let bonuses = |id: TypeId| -> Vec<(i32, f64)> {
            stacking.iter().map(|&a| (a, self.attr(id, a))).collect()
        };
        for rig in &mut problem.rigs {
            rig.values = bonuses(rig.type_id);
        }
        for module in room.fit.rack(SLOT).iter().flatten() {
            if let Some(family) = self.damage_family(module, &all_families) {
                problem.ambient.push(Ambient {
                    family: Some(family),
                    values: self.values(module, &stacking),
                });
            }
        }
        for rig in room.fit.rigs.iter().flatten() {
            problem.ambient.push(Ambient {
                family: None,
                values: bonuses(*rig),
            });
        }
        let mut candidates: Vec<Candidate> = Vec::new();
        for &family in &families {
            for id in self.search_variations(family, false, choices.search_tiers) {
                let price = prices.get(id);
                if within(price) {
                    let module = Module::new(self.catalog, id);
                    candidates.push(Candidate {
                        family,
                        merits: self.merits(&module, &rolled[&family]),
                        values: self.values(&module, &rolled[&family]),
                        module,
                        price,
                        offer: None,
                        alone: 0.0,
                        cpu: 0.0,
                        power: 0.0,
                    });
                }
            }
        }
        let market = candidates.len();
        if choices.abyssals {
            let mut seen = HashSet::new();
            for listing in listings {
                let Some(module) = listing.module(self.catalog) else {
                    continue;
                };
                let Some(family) = self.damage_family(&module, &families) else {
                    continue;
                };
                if !within(Some(listing.price)) || !seen.insert(listing.item_id) {
                    continue;
                }
                candidates.push(Candidate {
                    family,
                    merits: self.merits(&module, &rolled[&family]),
                    values: self.values(&module, &rolled[&family]),
                    alone: 0.0,
                    cpu: 0.0,
                    power: 0.0,
                    module,
                    price: Some(listing.price),
                    offer: Some(Offer {
                        item_id: listing.item_id,
                        contract: listing.contract,
                    }),
                });
            }
        }

        // What each does alone: an abyssal one that does not fit by itself never will, and
        // the proof goes through the strongest first.
        let bare = bench.probe(&[], &[]);
        let mut fits = Vec::with_capacity(candidates.len());
        for c in &mut candidates {
            let probe = bench.probe(&[(SLOT, at, &c.module)], &[]);
            c.alone = Numbers::of(&probe).value(choices.goal);
            c.cpu = probe.cpu.used - bare.cpu.used;
            c.power = probe.powergrid.used - bare.powergrid.used;
            fits.push(probe.fits() || !bare.fits());
        }
        let keep = worth_trying(&candidates, &fits, market, room.positions.len());
        problem.candidates = candidates
            .into_iter()
            .zip(keep)
            .filter_map(|(c, keep)| keep.then_some(c))
            .collect();
        problem
    }
}

/// Whether a number went up by more than rounding.
fn raises(with: f64, bare: f64) -> bool {
    with > bare * (1.0 + 1e-9) + 1e-9
}

/// Which candidates the search tries: every market module, and the abyssal ones that fit and
/// that no set needs. A market module of its kind that is as good in everything rolled and as
/// cheap rules an abyssal one out, since there are as many of those as slots; so do as many
/// abyssal ones as there are slots. Nothing else is left out, so the best set is still there.
fn worth_trying(candidates: &[Candidate], fits: &[bool], market: usize, slots: usize) -> Vec<bool> {
    (0..candidates.len())
        .map(|i| {
            if i < market {
                return true;
            }
            let c = &candidates[i];
            let same = |j: &usize| candidates[*j].family == c.family;
            let beaten_by_market = (0..market).filter(same).any(|j| candidates[j].covers(c));
            let better = (market..candidates.len())
                .filter(same)
                .filter(|&j| {
                    j != i && candidates[j].covers(c) && (!c.covers(&candidates[j]) || j < i)
                })
                .count();
            fits[i] && !beaten_by_market && better < slots
        })
        .collect()
}

/// A set being tried: candidate and rig indices, sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct State {
    picks: Vec<usize>,
    rigs: Vec<usize>,
}

/// The best sets for the problem, best first, at most `keep` of them. Empty when nothing fits
/// or the search was called off.
pub fn optimise(engine: &Engine, problem: &Problem, progress: &Progress, keep: usize) -> Found {
    let Some(bench) = engine
        .damage_bench(&problem.fit, &problem.pilot)
        .map(|bench| bench.limited(problem.limits))
    else {
        return Found::default();
    };
    let depth = problem.module_depth();
    let rig_depth = problem.rig_depth();
    progress.total.store(
        ((depth + rig_depth) * BEAM * (problem.candidates.len() + problem.rigs.len()) + 1).max(1),
        Ordering::Relaxed,
    );
    let cheapest = |prices: &mut dyn Iterator<Item = Option<f64>>| {
        let least = prices.flatten().fold(f64::INFINITY, f64::min);
        if least.is_finite() { least } else { 0.0 }
    };
    let cheapest_module = cheapest(&mut problem.candidates.iter().map(|c| c.price));
    let cheapest_rig = cheapest(&mut problem.rigs.iter().map(|r| r.price));
    // What filling the slots still free costs at least, so a set on a budget keeps that much
    // back rather than spending it all on its first modules.
    let reserve = |state: &State| {
        depth.saturating_sub(state.picks.len()) as f64 * cheapest_module
            + rig_depth.saturating_sub(state.rigs.len()) as f64 * cheapest_rig
    };
    let best_first = |a: &Outcome, b: &Outcome| {
        b.score
            .total_cmp(&a.score)
            .then(a.price.total_cmp(&b.price))
    };

    // A copy of the bench for each thread, made once and used for every stage.
    let mut benches = vec![bench.clone(); threads()];
    let mut seen: HashSet<State> = HashSet::new();
    let mut all: Vec<Outcome> = Vec::new();
    let mut rejected = Rejected::default();
    let mut beam: Vec<State> = vec![State::default()];
    // Each stage adds a module or a rig, so rigs compete with modules for the budget.
    for _ in 0..depth + rig_depth {
        // A stage's sets are all one bigger than the last stage's, so none comes up again.
        seen.clear();
        let mut next = Vec::new();
        for state in &beam {
            let mut grow = |grown: State| {
                if seen.insert(grown.clone()) {
                    next.push(grown);
                }
            };
            if state.picks.len() < depth {
                for (c, candidate) in problem.candidates.iter().enumerate() {
                    // There is one of each abyssal module.
                    if candidate.offer.is_some() && state.picks.contains(&c) {
                        continue;
                    }
                    let mut picks = state.picks.clone();
                    picks.push(c);
                    picks.sort_unstable();
                    grow(State {
                        picks,
                        rigs: state.rigs.clone(),
                    });
                }
            }
            if state.rigs.len() < rig_depth {
                for r in 0..problem.rigs.len() {
                    let mut rigs = state.rigs.clone();
                    rigs.push(r);
                    rigs.sort_unstable();
                    grow(State {
                        picks: state.picks.clone(),
                        rigs,
                    });
                }
            }
        }
        if next.is_empty() || progress.cancelled() {
            break;
        }
        let (mut scored, dropped) = evaluate_all(&mut benches, problem, &next, progress);
        rejected += dropped;
        if scored.is_empty() {
            break;
        }
        scored.sort_by(best_first);
        let state = |o: &Outcome| State {
            picks: o.picks.clone(),
            rigs: o.rigs.clone(),
        };
        // Sets that leave room in the budget to fill their free slots come first.
        if let Some(max) = problem.max_total {
            let (room, rest): (Vec<_>, Vec<_>) = scored
                .into_iter()
                .partition(|o| o.price + reserve(&state(o)) <= max);
            scored = room.into_iter().chain(rest).collect();
        }
        // Half the beam goes to the strongest sets and half to the ones that are the strongest
        // for their price, so the cheap sets get grown too and not only the dearest.
        let mut grown: Vec<usize> = (0..scored.len().min(BEAM / 2)).collect();
        for i in spread(&frontier(&scored), BEAM / 2)
            .into_iter()
            .chain(0..scored.len())
        {
            if grown.len() >= BEAM {
                break;
            }
            if !grown.contains(&i) {
                grown.push(i);
            }
        }
        beam = grown.into_iter().map(|i| state(&scored[i])).collect();
        // Only the sets of the last stage that found any are shown, so the stage before goes.
        all = scored;
    }
    if progress.cancelled() {
        return Found::default();
    }
    progress
        .done
        .store(progress.total.load(Ordering::Relaxed), Ordering::Relaxed);

    all.sort_by(best_first);
    // Different picks can be the same set: two market modules of one type.
    let mut shown = HashSet::new();
    all.retain(|o| {
        let mut keys: Vec<_> = o
            .picks
            .iter()
            .map(|&c| problem.candidates[c].key())
            .chain(o.rigs.iter().map(|&r| (problem.rigs[r].type_id, -1)))
            .collect();
        keys.sort_unstable();
        shown.insert(keys)
    });
    // Only the sets that fill the most slots, and of those the strongest at each price: the
    // best there is, then what a little less damage saves. Any room left goes to the next
    // strongest.
    let size = |o: &Outcome| o.picks.len() + o.rigs.len();
    let most = all.iter().map(size).max().unwrap_or(0);
    all.retain(|o| size(o) == most);
    let mut order = spread(&frontier(&all), keep);
    for i in 0..all.len() {
        if order.len() >= keep {
            break;
        }
        if !order.contains(&i) {
            order.push(i);
        }
    }
    order.sort_unstable();
    let mut outcomes: Vec<Outcome> = order.into_iter().map(|i| all[i].clone()).collect();
    // The staged search can miss the best set; go through all of them to be sure: by the
    // stacking formula when the engine bears it out on this fit, which is quick, and else
    // with the engine itself.
    let mut score = outcomes.first().map_or(0.0, |o| o.score);
    let mut better = None;
    let mut proven = false;
    let mut by_formula = false;
    if let Some((found, done)) = formula::prove(&bench, problem, progress, score) {
        if let Some(found) = found {
            score = found.score;
            better = Some(found);
        }
        proven = done;
        by_formula = done;
    }
    if !proven && !progress.cancelled() {
        let (found, done) = exact::prove(&bench, problem, progress, score);
        if found.is_some() {
            better = found;
        }
        proven = done;
    }
    if progress.cancelled() {
        return Found::default();
    }
    if let Some(best) = better {
        outcomes.insert(0, best);
        outcomes.truncate(keep.max(1));
    }
    Found {
        outcomes,
        rejected,
        proven,
        by_formula,
    }
}

/// The best set by the stacking formula alone, as the search falls back on it: a set better
/// than `incumbent` when there is one and whether the best is proven, None when the formula
/// does not describe the problem.
pub fn prove_by_formula(
    engine: &Engine,
    problem: &Problem,
    incumbent: f64,
) -> Option<(Option<Outcome>, bool)> {
    let bench = engine
        .damage_bench(&problem.fit, &problem.pilot)?
        .limited(problem.limits);
    formula::prove(&bench, problem, &Progress::default(), incumbent)
}

/// The set of these candidates and rigs, by index, scored on a bench of the problem's fit; None
/// when it does not fit the CPU, powergrid, calibration or budget.
pub fn score(
    bench: &mut DamageBench,
    problem: &Problem,
    picks: &[usize],
    rigs: &[usize],
) -> Option<Outcome> {
    let state = State {
        picks: picks.to_vec(),
        rigs: rigs.to_vec(),
    };
    evaluate(bench, problem, &state, false).ok()
}

/// The sets nothing beats on both damage and price, strongest first, as indices into `sets`,
/// which is sorted best first.
fn frontier(sets: &[Outcome]) -> Vec<usize> {
    let mut cheapest = f64::INFINITY;
    let mut found = Vec::new();
    for (i, set) in sets.iter().enumerate() {
        if set.price < cheapest {
            cheapest = set.price;
            found.push(i);
        }
    }
    found
}

/// At most `n` of `items`, evenly spread, the first and the last among them.
fn spread(items: &[usize], n: usize) -> Vec<usize> {
    if items.len() <= n || n < 2 {
        return items.iter().copied().take(n).collect();
    }
    (0..n)
        .map(|i| items[i * (items.len() - 1) / (n - 1)])
        .collect()
}

/// Score the sets, spread over a few threads; those that do not fit are left out and counted.
fn evaluate_all(
    benches: &mut [DamageBench],
    problem: &Problem,
    sets: &[State],
    progress: &Progress,
) -> (Vec<Outcome>, Rejected) {
    let chunk = sets.len().div_ceil(benches.len().max(1)).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = sets
            .chunks(chunk)
            .zip(benches.iter_mut())
            .map(|(chunk, bench)| {
                scope.spawn(move || {
                    let mut scored = Vec::new();
                    let mut rejected = Rejected::default();
                    for state in chunk {
                        if progress.cancelled() {
                            break;
                        }
                        match evaluate(bench, problem, state, false) {
                            Ok(outcome) => scored.push(outcome),
                            Err(dropped) => rejected += dropped,
                        }
                        progress.done.fetch_add(1, Ordering::Relaxed);
                    }
                    (scored, rejected)
                })
            })
            .collect();
        let mut scored = Vec::new();
        let mut rejected = Rejected::default();
        for (chunk, dropped) in handles.into_iter().filter_map(|h| h.join().ok()) {
            scored.extend(chunk);
            rejected += dropped;
        }
        (scored, rejected)
    })
}

/// Fit the set and score it; what it ran out of when it does not fit.
/// `relaxed` lets a set that is over on CPU or powergrid through, for the proof's first pass.
fn evaluate(
    bench: &mut DamageBench,
    problem: &Problem,
    state: &State,
    relaxed: bool,
) -> Result<Outcome, Rejected> {
    let modules: Vec<&Candidate> = state
        .picks
        .iter()
        .map(|&c| &problem.candidates[c])
        .collect();
    let rigs: Vec<&RigCandidate> = state.rigs.iter().map(|&r| &problem.rigs[r]).collect();
    let mut priced = true;
    let price: f64 = modules
        .iter()
        .map(|c| c.price)
        .chain(rigs.iter().map(|r| r.price))
        .map(|price| {
            price.unwrap_or_else(|| {
                priced = false;
                0.0
            })
        })
        .sum();
    // The budget first: it needs no engine.
    if problem.max_total.is_some_and(|max| price > max) {
        return Err(Rejected {
            budget: 1,
            ..Rejected::default()
        });
    }
    let placed: Vec<(Slot, usize, &Module)> = modules
        .iter()
        .zip(&problem.positions)
        .map(|(c, &at)| (SLOT, at, &c.module))
        .collect();
    let rig_types: Vec<TypeId> = rigs.iter().map(|r| r.type_id).collect();
    let probe = bench.probe(&placed, &rig_types);
    let mut rejected = Rejected::of(&probe);
    if relaxed {
        rejected.cpu = 0;
        rejected.powergrid = 0;
    }
    if !rejected.is_empty() {
        return Err(rejected);
    }
    let numbers = Numbers::of(&probe);
    Ok(Outcome {
        picks: state.picks.clone(),
        rigs: state.rigs.clone(),
        score: numbers.value(problem.goal),
        numbers,
        price,
        priced,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A candidate with one damage attribute and its CPU use.
    fn candidate(item: Option<i64>, damage: f64, cpu: f64, price: f64) -> Candidate {
        Candidate {
            family: 1,
            module: Module {
                type_id: if item.is_some() { 20 } else { 10 },
                state: crate::fit::ModuleState::Online,
                charge: None,
                spool: None,
                mutation: None,
                rah: None,
            },
            price: Some(price),
            offer: item.map(|item_id| Offer {
                item_id,
                contract: 1,
            }),
            merits: vec![(50, -cpu), (64, damage)],
            values: vec![(50, cpu), (64, damage)],
            alone: damage,
            cpu,
            power: 0.0,
        }
    }

    #[test]
    fn abyssals_no_set_needs_are_sorted_out() {
        let candidates = vec![
            // The market module.
            candidate(None, 100.0, 30.0, 1e6),
            // Stronger than the market one, at a price.
            candidate(Some(1), 110.0, 30.0, 5e8),
            // Weaker, hungrier and dearer than the market one.
            candidate(Some(2), 99.0, 31.0, 2e6),
            // Cheaper than the first abyssal but weaker: a trade, so it stays.
            candidate(Some(3), 105.0, 30.0, 1e8),
            // Worse than two abyssals in everything, with two slots to fill.
            candidate(Some(4), 104.0, 32.0, 6e8),
            // Does not fit even alone.
            candidate(Some(5), 120.0, 90.0, 1e6),
        ];
        let fits = [true, true, true, true, true, false];
        assert_eq!(
            worth_trying(&candidates, &fits, 1, 2),
            [true, true, false, true, false, false]
        );
        // With three slots the fourth could still be the third module.
        assert!(worth_trying(&candidates, &fits, 1, 3)[4]);
    }

    #[test]
    fn the_strongest_set_at_each_price() {
        let set = |score: f64, price: f64| Outcome {
            picks: Vec::new(),
            rigs: Vec::new(),
            score,
            numbers: Numbers::default(),
            price,
            priced: true,
        };
        // Best first: the second costs more than the first for less, the fourth as much as
        // the third.
        let sets = [
            set(10.0, 5.0),
            set(9.0, 6.0),
            set(8.0, 3.0),
            set(7.0, 3.0),
            set(6.0, 1.0),
        ];
        assert_eq!(frontier(&sets), [0, 2, 4]);
        assert_eq!(spread(&[0, 2, 4, 6, 8], 3), [0, 4, 8]);
        assert_eq!(spread(&[0, 2], 3), [0, 2]);
    }
}
