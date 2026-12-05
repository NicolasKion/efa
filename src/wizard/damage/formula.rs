//! The proof by formula, for when going through every set with the engine takes too long.
//!
//! A damage module's attributes each go into a chain of bonuses with the game's stacking
//! penalty, and the fit's damage is a constant plus a constant times those chains' products.
//! That is cheap to work out, so every set can be gone through in the time the engine scores
//! a few thousand. The formula is not taken on trust: for each choice of rigs the engine
//! scores a spread of sets first, the constants are fitted to those, and the formula is only
//! used when it then gives the engine's number for every one of them. The sets it finds best
//! are scored by the engine again before one is shown.
//!
//! It covers one kind of module at a time, whose bonuses all help. Anything else is left to
//! the engine's own proof.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use super::{Numbers, Outcome, Problem, SLOT, State, evaluate, exact, threads};
use crate::{
    data::{Slot, TypeId},
    dogma::attr,
    engine::DamageBench,
    fit::Module,
    wizard::Progress,
};

/// Sets the formula goes through before the proof is given up.
const MAX_NODES: u64 = 20_000_000_000;

/// How far the formula may be off the engine's number, as a share of it, to be used.
const TOLERANCE: f64 = 1e-9;

/// Sets the engine scores to fit the formula's constants and check it.
const SAMPLES: usize = 48;

/// Sets a thread remembers, the best last: should the engine turn the best down, the next is
/// there.
const KEPT: usize = 8;

/// Bonuses in one chain at most; the penalty leaves nothing of those past the first few.
const CHAIN: usize = 24;

/// The stacking penalty on the bonus at `rank`, the strongest at 0.
fn penalty(rank: usize) -> f64 {
    let x = rank as f64 / 2.67;
    (-x * x).exp()
}

/// How strong a bonus is: how far its multiplier is from 1.
fn strength(value: f64) -> f64 {
    (value - 1.0).abs()
}

/// The product of a chain whose bonuses are already in order, the strongest first, with `more`
/// bonuses, in order too, merged in.
fn chain_sorted(penalties: &[f64; CHAIN], values: &[f64], more: &[f64]) -> f64 {
    let (mut i, mut j, mut product) = (0, 0, 1.0);
    for penalty in penalties {
        let value = match (values.get(i), more.get(j)) {
            (Some(&a), Some(&b)) if strength(a) >= strength(b) => {
                i += 1;
                a
            }
            (_, Some(&b)) => {
                j += 1;
                b
            }
            (Some(&a), None) => {
                i += 1;
                a
            }
            (None, None) => break,
        };
        product *= 1.0 + (value - 1.0) * penalty;
    }
    product
}

/// A chain's product: the bonuses, as multipliers, the strongest penalised the least.
fn chain(values: &[f64]) -> f64 {
    let mut sorted = [1.0; CHAIN];
    let n = values.len().min(CHAIN);
    sorted[..n].copy_from_slice(&values[..n]);
    sorted[..n].sort_unstable_by(|a, b| (b - 1.0).abs().total_cmp(&(a - 1.0).abs()));
    sorted[..n]
        .iter()
        .enumerate()
        .map(|(rank, v)| 1.0 + (v - 1.0) * penalty(rank))
        .product()
}

/// An attribute's value as the multiplier it is: 1.1 as it stands, 20 as a percentage.
fn multiplier(value: f64) -> f64 {
    if (0.2..5.0).contains(&value) {
        value
    } else {
        1.0 + value / 100.0
    }
}

/// A candidate as the formula sees it.
struct Item {
    candidate: usize,
    /// Its multiplier in each chain.
    values: Vec<f64>,
    price: f64,
    cpu: f64,
    power: f64,
    /// An abyssal module, of which there is one.
    unique: bool,
}

/// The formula for one choice of rigs: the damage is `base + scale * product`, the product
/// that of each chain to its power, 1 for a chain that multiplies the damage, -1 for one that
/// divides it and 0 for one that does not touch it.
struct Model<'a> {
    problem: &'a Problem,
    items: Vec<Item>,
    /// The bonuses each chain has before any candidate: fitted modules of the kind and rigs.
    ambient: Vec<Vec<f64>>,
    powers: Vec<i32>,
    base: f64,
    scale: f64,
    depth: usize,
    /// What the candidates may cost and use together.
    budget: f64,
    cpu: f64,
    power: f64,
    /// For each chain and each place in `items`: the strongest bonuses from there on, as many
    /// as there are slots.
    tops: Vec<Vec<Vec<f64>>>,
    /// For each chain: the places in `items`, the strongest bonus in that chain first.
    by_strength: Vec<Vec<usize>>,
    penalties: [f64; CHAIN],
    best: AtomicU64,
    nodes: AtomicU64,
    gave_up: AtomicBool,
    progress: &'a Progress,
}

/// A set as the search walks it.
#[derive(Default)]
struct Walk {
    picks: Vec<usize>,
    /// Each chain's bonuses, the ambient ones among them, the strongest first.
    chains: Vec<Vec<f64>>,
    /// Where in its chain each pick's bonus went, to take it out again.
    spots: Vec<Vec<usize>>,
    /// Room to work a bound out in, kept from set to set.
    scratch: Vec<f64>,
    cheapest: Vec<f64>,
    price: f64,
    cpu: f64,
    power: f64,
    nodes: u64,
    /// The best sets seen, as (product, places in `items`), the best last.
    kept: Vec<(f64, Vec<usize>)>,
}

/// A set better than `incumbent` when there is one, and whether the best is proven. None when
/// the formula does not describe the problem, or the engine does not bear it out.
pub(super) fn prove(
    bench: &DamageBench,
    problem: &Problem,
    progress: &Progress,
    incumbent: f64,
) -> Option<(Option<Outcome>, bool)> {
    let candidates = &problem.candidates;
    let first = candidates.first()?;
    let depth = problem.module_depth();
    if depth == 0 || candidates.iter().any(|c| c.family != first.family) {
        return None;
    }
    let attrs: Vec<i32> = first
        .values
        .iter()
        .map(|v| v.0)
        .filter(|&a| a != attr::CPU && a != attr::POWER)
        .collect();
    if attrs.is_empty() || attrs.len() > 3 {
        return None;
    }
    let value = |values: &[(i32, f64)], a: i32| {
        values
            .iter()
            .find(|v| v.0 == a && v.1 != 0.0)
            .map(|v| multiplier(v.1))
    };
    // No set needs a candidate that others beat in everything, the price with a budget.
    let budget = problem.max_total.is_some();
    let keep = exact::needed(problem, depth, &|c| {
        let mut dims: Vec<f64> = candidates[c].merits.iter().map(|m| m.1).collect();
        if budget {
            dims.push(-candidates[c].price.unwrap_or(0.0));
        }
        dims
    });
    let items = |order: &dyn Fn(&Item) -> f64| -> Option<Vec<Item>> {
        let mut items: Vec<Item> = (0..candidates.len())
            .filter(|&c| keep[c])
            .map(|c| {
                let candidate = &candidates[c];
                Some(Item {
                    candidate: c,
                    values: attrs
                        .iter()
                        .map(|&a| value(&candidate.values, a))
                        .collect::<Option<_>>()?,
                    price: candidate.price.unwrap_or(0.0),
                    cpu: candidate.cpu,
                    power: candidate.power,
                    unique: candidate.offer.is_some(),
                })
            })
            .collect::<Option<_>>()?;
        items.sort_by(|a, b| order(b).total_cmp(&order(a)));
        Some(items)
    };
    let fitted: Vec<Vec<f64>> = attrs
        .iter()
        .map(|&a| {
            problem
                .ambient
                .iter()
                .filter(|m| m.family.is_none_or(|f| f == first.family))
                .filter_map(|m| value(&m.values, a))
                .collect()
        })
        .collect();

    let mut best: Option<Outcome> = None;
    let mut score = incumbent;
    let mut proven = true;
    let mut bench = bench.clone();
    for rigs in rig_sets(problem) {
        if progress.cancelled() {
            return Some((best, false));
        }
        let rig_types: Vec<TypeId> = rigs.iter().map(|&r| problem.rigs[r].type_id).collect();
        let bare = bench.probe(&[], &rig_types);
        let rig_price: f64 = rigs.iter().filter_map(|&r| problem.rigs[r].price).sum();
        let left = problem
            .max_total
            .map_or(f64::INFINITY, |max| max - rig_price);
        // Rigs that do not fit, or cost too much, take no modules either.
        if bare.calibration.is_over() || left < 0.0 {
            continue;
        }
        let mut ambient = fitted.clone();
        for (chain, &a) in ambient.iter_mut().zip(&attrs) {
            chain.extend(
                rigs.iter()
                    .filter_map(|&r| value(&problem.rigs[r].values, a)),
            );
        }
        let room = |r: crate::engine::Resource| r.output.map_or(f64::INFINITY, |o| o - r.used);
        let mut model = Model {
            problem,
            items: items(&|i| problem.candidates[i.candidate].alone)?,
            ambient,
            powers: vec![0; attrs.len()],
            base: 0.0,
            scale: 1.0,
            depth,
            budget: left,
            cpu: room(bare.cpu),
            power: room(bare.powergrid),
            tops: Vec::new(),
            by_strength: Vec::new(),
            penalties: std::array::from_fn(penalty),
            best: AtomicU64::new(0),
            nodes: AtomicU64::new(0),
            gave_up: AtomicBool::new(false),
            progress,
        };
        model.calibrate(&mut bench, &rig_types)?;
        // Nothing with these rigs beats the best so far unless its product gets past this.
        let floor = (score - model.base) / model.scale;
        model.best = AtomicU64::new(floor.max(0.0).to_bits());
        model.tops = model.suffix_tops();
        model.by_strength = (0..attrs.len())
            .map(|k| {
                let mut places: Vec<usize> = (0..model.items.len()).collect();
                places.sort_by(|&a, &b| {
                    strength(model.items[b].values[k])
                        .total_cmp(&strength(model.items[a].values[k]))
                });
                places
            })
            .collect();
        let kept = model.search();
        proven &= !model.gave_up.load(Ordering::Relaxed);
        // The engine has the last word on what the formula found.
        for (_, picks) in kept.into_iter().rev() {
            let state = State {
                picks: picks.iter().map(|&p| model.items[p].candidate).collect(),
                rigs: rigs.clone(),
            };
            if let Ok(outcome) = evaluate(&mut bench, problem, &state, false) {
                if outcome.score > score {
                    score = outcome.score;
                    best = Some(outcome);
                }
                break;
            }
        }
    }
    Some((best, proven && !progress.cancelled()))
}

/// Every choice of rigs for the free rig slots, none included, each once.
fn rig_sets(problem: &Problem) -> Vec<Vec<usize>> {
    let mut all = vec![Vec::new()];
    let mut grow: Vec<Vec<usize>> = vec![Vec::new()];
    for _ in 0..problem.rig_depth() {
        let mut next = Vec::new();
        for set in &grow {
            for r in set.last().copied().unwrap_or(0)..problem.rigs.len() {
                let mut bigger = set.clone();
                bigger.push(r);
                next.push(bigger);
            }
        }
        all.extend(next.iter().cloned());
        grow = next;
    }
    all
}

impl Model<'_> {
    /// The chains' product for a set's bonuses, which already hold the ambient ones.
    fn product(&self, chains: &[Vec<f64>]) -> f64 {
        chains
            .iter()
            .zip(&self.powers)
            .map(|(values, &power)| chain(values).powi(power))
            .product()
    }

    /// Fit the powers and constants to the engine's numbers for a spread of sets, and check
    /// that the formula then gives every one of them, and that CPU and powergrid add up. None
    /// when it does not.
    fn calibrate(&mut self, bench: &mut DamageBench, rigs: &[TypeId]) -> Option<()> {
        let problem = self.problem;
        let n = self.items.len();
        if n == 0 {
            return None;
        }
        let empty = bench.probe(&[], rigs);
        // Sets of every size, picked evenly through the candidates with a stride that visits
        // them all, the empty set and the strongest ones among them.
        let mut samples: Vec<Vec<usize>> = vec![Vec::new()];
        let mut at = 0usize;
        while samples.len() < SAMPLES {
            let size = 1 + samples.len() % self.depth;
            let mut set: Vec<usize> = Vec::new();
            for _ in 0..size {
                at = (at + 7919) % n.max(1);
                if !(self.items[at].unique && set.contains(&at)) {
                    set.push(at);
                }
            }
            samples.push(set);
        }
        samples.push((0..n.min(self.depth)).collect());
        let mut seen: Vec<(Vec<Vec<f64>>, f64)> = Vec::new();
        for set in &samples {
            let placed: Vec<(Slot, usize, &Module)> = set
                .iter()
                .zip(&problem.positions)
                .map(|(&i, &p)| (SLOT, p, &problem.candidates[self.items[i].candidate].module))
                .collect();
            let probe = bench.probe(&placed, rigs);
            let size = placed.len();
            let sum =
                |f: fn(&Item) -> f64| set[..size].iter().map(|&i| f(&self.items[i])).sum::<f64>();
            let close =
                |model: f64, engine: f64| (model - engine).abs() <= 1e-6 * (1.0 + engine.abs());
            if !close(empty.cpu.used + sum(|i| i.cpu), probe.cpu.used)
                || !close(
                    empty.powergrid.used + sum(|i| i.power),
                    probe.powergrid.used,
                )
            {
                return None;
            }
            let mut chains = self.ambient.clone();
            for &i in &set[..size] {
                for (chain, &v) in chains.iter_mut().zip(&self.items[i].values) {
                    chain.push(v);
                }
            }
            seen.push((chains, Numbers::of(&probe).value(problem.goal)));
        }
        let largest = seen.iter().map(|s| s.1.abs()).fold(0.0, f64::max);
        let mut fitted: Option<(f64, Vec<i32>, f64, f64)> = None;
        // Every way to give each chain a power of -1, 0 or 1.
        let mut tries: Vec<Vec<i32>> = vec![Vec::new()];
        for _ in 0..self.powers.len() {
            tries = tries
                .into_iter()
                .flat_map(|t| [-1, 0, 1].map(|p| [t.as_slice(), &[p]].concat()))
                .collect();
        }
        for powers in tries {
            self.powers.clone_from(&powers);
            let xs: Vec<f64> = seen.iter().map(|s| self.product(&s.0)).collect();
            let count = xs.len() as f64;
            let (mean_x, mean_y) = (
                xs.iter().sum::<f64>() / count,
                seen.iter().map(|s| s.1).sum::<f64>() / count,
            );
            let spread: f64 = xs.iter().map(|x| (x - mean_x).powi(2)).sum();
            if spread <= 0.0 {
                continue;
            }
            let scale = xs
                .iter()
                .zip(&seen)
                .map(|(x, s)| (x - mean_x) * (s.1 - mean_y))
                .sum::<f64>()
                / spread;
            let base = mean_y - scale * mean_x;
            let off = xs
                .iter()
                .zip(&seen)
                .map(|(x, s)| (base + scale * x - s.1).abs())
                .fold(0.0, f64::max);
            if scale > 0.0 && fitted.as_ref().is_none_or(|f| off < f.0) {
                fitted = Some((off, powers, base, scale));
            }
        }
        let (off, powers, base, scale) = fitted?;
        if off > TOLERANCE * largest {
            return None;
        }
        // A bonus has to help for the search's bound to hold: more than 1 in a chain that
        // multiplies the damage, less in one that divides it.
        for (k, &power) in powers.iter().enumerate() {
            let helps = |v: f64| match power {
                1 => v >= 1.0,
                -1 => v <= 1.0,
                _ => true,
            };
            let all = self.items.iter().map(|i| i.values[k]);
            if !all.chain(self.ambient[k].iter().copied()).all(helps) {
                return None;
            }
        }
        self.powers = powers;
        self.base = base;
        self.scale = scale;
        // The strongest by the formula first, so the bound falls off fast.
        let solo: Vec<f64> = self
            .items
            .iter()
            .map(|item| {
                let mut chains = self.ambient.clone();
                for (chain, &v) in chains.iter_mut().zip(&item.values) {
                    chain.push(v);
                }
                self.product(&chains)
            })
            .collect();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| solo[b].total_cmp(&solo[a]));
        let mut items: Vec<Option<Item>> = std::mem::take(&mut self.items)
            .into_iter()
            .map(Some)
            .collect();
        self.items = order.into_iter().filter_map(|i| items[i].take()).collect();
        Some(())
    }

    /// For each chain and place: the strongest bonuses of the candidates from that place on.
    fn suffix_tops(&self) -> Vec<Vec<Vec<f64>>> {
        (0..self.powers.len())
            .map(|k| {
                let mut top: Vec<f64> = Vec::new();
                let mut tops = vec![Vec::new(); self.items.len() + 1];
                for (p, item) in self.items.iter().enumerate().rev() {
                    let copies = if item.unique { 1 } else { self.depth };
                    for _ in 0..copies {
                        top.push(item.values[k]);
                    }
                    top.sort_unstable_by(|a, b| (b - 1.0).abs().total_cmp(&(a - 1.0).abs()));
                    top.truncate(self.depth);
                    tops[p].clone_from(&top);
                }
                tops
            })
            .collect()
    }

    fn best(&self) -> f64 {
        f64::from_bits(self.best.load(Ordering::Relaxed))
    }

    fn stopped(&self) -> bool {
        self.gave_up.load(Ordering::Relaxed) || self.progress.cancelled()
    }

    /// Go through every set, spread over a few threads; the best few by the formula.
    fn search(&self) -> Vec<(f64, Vec<usize>)> {
        // A thread takes the sets that start with one pair of candidates at a time.
        let n = self.items.len();
        let mut tasks: Vec<(usize, Option<usize>)> = Vec::new();
        for a in 0..n {
            tasks.push((a, None));
            if self.depth > 1 {
                let from = if self.items[a].unique { a + 1 } else { a };
                tasks.extend((from..n).map(|b| (a, Some(b))));
            }
        }
        let progress = self.progress;
        progress.done.store(0, Ordering::Relaxed);
        progress.total.store(tasks.len().max(1), Ordering::Relaxed);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let kept: Mutex<Vec<(f64, Vec<usize>)>> = Mutex::new(Vec::new());
        let threads = threads();
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let (tasks, next, kept) = (&tasks, &next, &kept);
                scope.spawn(move || {
                    let mut chains = self.ambient.clone();
                    for chain in &mut chains {
                        chain.sort_by(|a, b| strength(*b).total_cmp(&strength(*a)));
                    }
                    let mut walk = Walk {
                        spots: vec![Vec::new(); chains.len()],
                        chains,
                        ..Walk::default()
                    };
                    while let Some(&(a, b)) = tasks.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if self.stopped() {
                            break;
                        }
                        if self.push(&mut walk, a) {
                            match b {
                                // The set of one, by itself.
                                None => self.score(&mut walk),
                                Some(b) => {
                                    if self.push(&mut walk, b) {
                                        self.visit(&mut walk, b);
                                        self.pop(&mut walk);
                                    }
                                }
                            }
                            self.pop(&mut walk);
                        }
                        progress.done.fetch_add(1, Ordering::Relaxed);
                    }
                    self.nodes.fetch_add(walk.nodes, Ordering::Relaxed);
                    if let Ok(mut kept) = kept.lock() {
                        kept.extend(walk.kept);
                    }
                });
            }
        });
        let mut kept = kept.into_inner().unwrap_or_default();
        kept.sort_by(|a, b| a.0.total_cmp(&b.0));
        let from = kept.len().saturating_sub(KEPT);
        kept.split_off(from)
    }

    /// Add the candidate at `place` to the set; false, and nothing added, when the set would
    /// then cost or use too much.
    fn push(&self, walk: &mut Walk, place: usize) -> bool {
        let item = &self.items[place];
        if walk.price + item.price > self.budget
            || walk.cpu + item.cpu > self.cpu + 1e-9
            || walk.power + item.power > self.power + 1e-9
        {
            return false;
        }
        walk.picks.push(place);
        walk.price += item.price;
        walk.cpu += item.cpu;
        walk.power += item.power;
        for ((chain, spots), &v) in walk
            .chains
            .iter_mut()
            .zip(&mut walk.spots)
            .zip(&item.values)
        {
            let at = chain.partition_point(|&other| strength(other) >= strength(v));
            chain.insert(at, v);
            spots.push(at);
        }
        true
    }

    fn pop(&self, walk: &mut Walk) {
        if let Some(place) = walk.picks.pop() {
            let item = &self.items[place];
            walk.price -= item.price;
            walk.cpu -= item.cpu;
            walk.power -= item.power;
            for (chain, spots) in walk.chains.iter_mut().zip(&mut walk.spots) {
                if let Some(at) = spots.pop() {
                    chain.remove(at);
                }
            }
        }
    }

    /// The product for the walk's set with `more` bonuses, the strongest first, on top in
    /// every chain: `more` holds `each` for the first chain, then `each` for the next.
    fn product_with(&self, walk: &Walk, more: &[f64], each: usize) -> f64 {
        let mut product = 1.0;
        for (k, (values, &power)) in walk.chains.iter().zip(&self.powers).enumerate() {
            if power == 0 {
                continue;
            }
            let extra = more.get(k * each..(k + 1) * each).unwrap_or(&[]);
            // Unused room in `more` is marked with 1, which is no bonus and sorts last.
            let used = extra.iter().take_while(|&&v| strength(v) > 0.0).count();
            let chain = chain_sorted(&self.penalties, values, &extra[..used]);
            if power > 0 {
                product *= chain;
            } else {
                product /= chain;
            }
        }
        product
    }

    /// Work out the set and keep it when it beats the best so far.
    fn score(&self, walk: &mut Walk) {
        walk.nodes += 1;
        if walk.nodes >= 1 << 20 {
            if self.nodes.fetch_add(walk.nodes, Ordering::Relaxed) > MAX_NODES {
                self.gave_up.store(true, Ordering::Relaxed);
            }
            walk.nodes = 0;
        }
        let product = self.product_with(walk, &[], 0);
        if product > self.best() {
            self.best.fetch_max(product.to_bits(), Ordering::Relaxed);
            walk.kept.push((product, walk.picks.clone()));
            if walk.kept.len() > KEPT {
                walk.kept.remove(0);
            }
        }
    }

    /// Score the set and every set that grows out of it by candidates from `last` on, unless
    /// none of those can beat the best: not even with the strongest bonuses still to come in
    /// every chain at once, nor, on a budget, with the strongest the money left could buy.
    fn visit(&self, walk: &mut Walk, last: usize) {
        self.score(walk);
        let left = self.depth - walk.picks.len();
        if left == 0 || self.stopped() {
            return;
        }
        let from = if self.items[last].unique {
            last + 1
        } else {
            last
        };
        let mut more = std::mem::take(&mut walk.scratch);
        more.clear();
        for tops in &self.tops {
            let top = &tops[from];
            more.extend((0..left).map(|i| top.get(i).copied().unwrap_or(1.0)));
        }
        let mut bound = self.product_with(walk, &more, left);
        if bound > self.best() && self.budget.is_finite() {
            more.clear();
            let money = self.budget - walk.price;
            for k in 0..self.tops.len() {
                self.affordable(walk, k, from, left, money, &mut more);
            }
            bound = self.product_with(walk, &more, left);
        }
        walk.scratch = more;
        if bound <= self.best() {
            return;
        }
        for place in from..self.items.len() {
            if self.push(walk, place) {
                self.visit(walk, place);
                self.pop(walk);
            }
        }
    }

    /// For chain `k`, the bonus no set that `money` buys can beat at each of `slots` ranks,
    /// from the candidates at `from` on, added to `out` with 1 where there is none. At rank n
    /// it is the first bonus down the chain by which n of the candidates seen cost no more
    /// than the money together: the best the money buys, then the best that two can both be,
    /// and so on.
    fn affordable(
        &self,
        walk: &mut Walk,
        k: usize,
        from: usize,
        slots: usize,
        money: f64,
        out: &mut Vec<f64>,
    ) {
        let cheapest = &mut walk.cheapest;
        cheapest.clear();
        let mut found = 0;
        for &place in &self.by_strength[k] {
            let item = &self.items[place];
            if place < from || item.price > money {
                continue;
            }
            let copies = if item.unique { 1 } else { slots };
            for _ in 0..copies {
                let at = cheapest.partition_point(|&p| p <= item.price);
                if at >= slots {
                    break;
                }
                cheapest.insert(at, item.price);
                cheapest.truncate(slots);
            }
            while found < slots
                && cheapest.len() > found
                && cheapest[..=found].iter().sum::<f64>() <= money
            {
                out.push(item.values[k]);
                found += 1;
            }
            if found == slots {
                break;
            }
        }
        out.extend(std::iter::repeat_n(1.0, slots - found));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chain_penalises_all_but_the_strongest_bonus() {
        assert!((chain(&[1.1]) - 1.1).abs() < 1e-12);
        // The stronger bonus in full whichever comes first, the weaker at 86.9%.
        let two = 1.2 * (1.0 + 0.1 * penalty(1));
        assert!((chain(&[1.1, 1.2]) - two).abs() < 1e-12);
        assert!((chain(&[1.2, 1.1]) - two).abs() < 1e-12);
        assert!((penalty(1) - 0.869_119_980_800_397_4).abs() < 1e-12);
        // Bonuses that shorten a cycle, the same way.
        let fast = 0.85 * (1.0 - 0.1 * penalty(1));
        assert!((chain(&[0.9, 0.85]) - fast).abs() < 1e-12);
        assert!((chain(&[]) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn values_read_as_multipliers() {
        assert!((multiplier(1.1) - 1.1).abs() < 1e-12);
        assert!((multiplier(0.9) - 0.9).abs() < 1e-12);
        assert!((multiplier(20.0) - 1.2).abs() < 1e-12);
    }
}
