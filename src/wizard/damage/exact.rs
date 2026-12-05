//! The proof that the best set is the best. The staged search grows only the most promising
//! sets, so it can miss one; this goes through every set there is, and each is either scored
//! or ruled out by a bound the engine works out, so nothing better is left unseen.
//!
//! The bound for a set that still has slots free is the engine's number for that set with, on
//! top, more modules than fit: for every attribute a kind of module rolls, the best the free
//! slots and the money left could hold at each rank, and every rig as often as there are rig
//! slots. It rests on two things that hold for damage modules and rigs: one more never lowers
//! the damage, and neither does one that is better in an attribute. No completion of the set
//! can then do better than the bound, so a bound that does not beat the best set found rules
//! all of them out.
//!
//! Most abyssal modules cannot be in the best set: one that others beat in everything that
//! counts is never needed. What counts is the damage attributes, the price when there is a
//! budget for the lot, and CPU and powergrid when the fit is short of them. So the proof first
//! leaves CPU and powergrid out, which leaves few modules to go through; when no set that is
//! over on them beats the best one that fits, they did not matter and the proof stands. Only
//! otherwise does it go again with them counted.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};

use super::{Outcome, Problem, SLOT, State, evaluate, threads};
use crate::{
    data::{Slot, TypeId},
    dogma::attr,
    engine::DamageBench,
    fit::Module,
    wizard::Progress,
};

/// Sets and bounds the engine works out before the proof is given up, which leaves the best
/// set found unproven.
const MAX_PROBES: usize = 3_000_000;

/// How many modules or rigs deep the sets are that the threads share out among themselves.
const SPLIT: usize = 2;

/// A set as the proof walks them: positions in the order of candidates, never going back, then
/// rig indices the same way, so each set comes up once.
#[derive(Debug, Clone, Default)]
struct Node {
    picks: Vec<usize>,
    rigs: Vec<usize>,
}

struct Proof<'a> {
    problem: &'a Problem,
    /// Whether CPU and powergrid count; see the module's notes.
    fitting: bool,
    depth: usize,
    rig_depth: usize,
    /// Candidate indices, the strongest alone first.
    order: Vec<usize>,
    /// Where each candidate is in `order`.
    place: Vec<usize>,
    /// For each attribute of each kind that moves the damage: its candidates, the best in that
    /// attribute first.
    chains: Vec<Vec<usize>>,
    /// Candidates of kinds whose attributes are not known, which a bound takes whole.
    loose: Vec<usize>,
    /// Where modules past the slots go on the bench.
    spare: usize,
    best_score: AtomicU64,
    best: Mutex<Option<Outcome>>,
    probes: AtomicUsize,
    gave_up: AtomicBool,
    /// With CPU and powergrid left out: a set that is over on them beat the best that fits,
    /// so they do matter and this pass proves nothing.
    blocked: AtomicBool,
    progress: &'a Progress,
}

fn is_fitting(attribute: i32) -> bool {
    attribute == attr::CPU || attribute == attr::POWER
}

/// A set better than `incumbent` when there is one, and whether the best is proven: false when
/// the proof was called off or ran past [`MAX_PROBES`].
pub(super) fn prove(
    bench: &DamageBench,
    problem: &Problem,
    progress: &Progress,
    incumbent: f64,
) -> (Option<Outcome>, bool) {
    let mut best = None;
    let mut score = incumbent;
    for fitting in [false, true] {
        let proof = Proof::new(problem, progress, score, fitting);
        proof.run(bench);
        let stopped = proof.gave_up.load(Ordering::Relaxed) || progress.cancelled();
        let blocked = proof.blocked.load(Ordering::Relaxed);
        if let Some(found) = proof.best.into_inner().unwrap_or(None) {
            score = found.score;
            best = Some(found);
        }
        if stopped {
            return (best, false);
        }
        if !blocked {
            break;
        }
    }
    (best, true)
}

/// Which candidates a best set can need, going by `dims`, each the higher the better: not one
/// that a market module of its kind matches or beats in all of them, since there are as many
/// of those as slots, and not one that as many abyssal ones as there are slots do.
pub(super) fn needed(
    problem: &Problem,
    slots: usize,
    dims: &dyn Fn(usize) -> Vec<f64>,
) -> Vec<bool> {
    let candidates = &problem.candidates;
    let all: Vec<Vec<f64>> = (0..candidates.len()).map(dims).collect();
    (0..candidates.len())
        .map(|i| {
            let covers = |j: usize| {
                j != i
                    && candidates[j].family == candidates[i].family
                    && all[j].len() == all[i].len()
                    && all[j].iter().zip(&all[i]).all(|(a, b)| a >= b)
                    && (all[j] != all[i] || j < i)
            };
            let mut abyssals = 0;
            for j in (0..candidates.len()).filter(|&j| covers(j)) {
                if candidates[j].offer.is_none() {
                    return false;
                }
                abyssals += 1;
            }
            abyssals < slots
        })
        .collect()
}

impl<'a> Proof<'a> {
    /// A proof over the candidates a best set can need. Without `fitting`, CPU and powergrid
    /// neither count against a module nor rule a set out.
    fn new(problem: &'a Problem, progress: &'a Progress, incumbent: f64, fitting: bool) -> Self {
        let candidates = &problem.candidates;
        let depth = problem.module_depth();
        let budget = problem.max_total.is_some();
        let keep = needed(problem, depth, &|c| {
            let candidate = &candidates[c];
            let mut dims: Vec<f64> = candidate
                .merits
                .iter()
                .filter(|m| fitting || !is_fitting(m.0))
                .map(|m| m.1)
                .collect();
            // A kind whose attributes are not known is kept whole.
            if dims.is_empty() {
                dims.push(c as f64);
            }
            if budget {
                dims.push(-candidate.price.unwrap_or(0.0));
            }
            dims
        });
        let mut order: Vec<usize> = (0..candidates.len()).filter(|&c| keep[c]).collect();
        order.sort_by(|&a, &b| candidates[b].alone.total_cmp(&candidates[a].alone));
        let mut place = vec![usize::MAX; candidates.len()];
        for (at, &c) in order.iter().enumerate() {
            place[c] = at;
        }
        let mut families: Vec<TypeId> = order.iter().map(|&c| candidates[c].family).collect();
        families.sort_unstable();
        families.dedup();
        let mut chains = Vec::new();
        let mut loose = Vec::new();
        for family in families {
            let members: Vec<usize> = order
                .iter()
                .copied()
                .filter(|&c| candidates[c].family == family)
                .collect();
            let attrs: Vec<i32> = candidates[members[0]]
                .merits
                .iter()
                .map(|&(a, _)| a)
                .filter(|&a| !is_fitting(a))
                .collect();
            if attrs.is_empty() {
                loose.extend(members);
                continue;
            }
            for a in attrs {
                let merit = |c: usize| {
                    candidates[c]
                        .merits
                        .iter()
                        .find(|m| m.0 == a)
                        .map_or(f64::NEG_INFINITY, |m| m.1)
                };
                let mut chain = members.clone();
                chain.sort_by(|&x, &y| merit(y).total_cmp(&merit(x)));
                chains.push(chain);
            }
        }
        Self {
            problem,
            fitting,
            depth,
            rig_depth: problem.rig_depth(),
            order,
            place,
            chains,
            loose,
            spare: problem
                .fit
                .rack(SLOT)
                .len()
                .max(problem.positions.iter().max().map_or(0, |&p| p + 1)),
            best_score: AtomicU64::new(incumbent.max(0.0).to_bits()),
            best: Mutex::new(None),
            probes: AtomicUsize::new(0),
            gave_up: AtomicBool::new(false),
            blocked: AtomicBool::new(false),
            progress,
        }
    }

    /// Go through every set, spread over a few threads.
    fn run(&self, bench: &DamageBench) {
        // The sets a couple of modules deep, each the root of what one thread goes through.
        let mut tasks = Vec::new();
        self.visit(&mut bench.clone(), &mut Node::default(), Some(&mut tasks));
        let progress = self.progress;
        progress.done.store(0, Ordering::Relaxed);
        progress.total.store(tasks.len().max(1), Ordering::Relaxed);
        let next = AtomicUsize::new(0);
        let threads = threads();
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let mut bench = bench.clone();
                let (tasks, next) = (&tasks, &next);
                scope.spawn(move || {
                    while let Some(task) = tasks.get(next.fetch_add(1, Ordering::Relaxed)) {
                        self.visit(&mut bench, &mut task.clone(), None);
                        progress.done.fetch_add(1, Ordering::Relaxed);
                    }
                });
            }
        });
    }

    fn best_score(&self) -> f64 {
        f64::from_bits(self.best_score.load(Ordering::Relaxed))
    }

    fn stopped(&self) -> bool {
        self.gave_up.load(Ordering::Relaxed)
            || self.blocked.load(Ordering::Relaxed)
            || self.progress.cancelled()
    }

    /// Count one use of the engine, giving up past the limit.
    fn probed(&self) {
        if self.probes.fetch_add(1, Ordering::Relaxed) >= MAX_PROBES {
            self.gave_up.store(true, Ordering::Relaxed);
        }
    }

    fn state(&self, node: &Node) -> State {
        State {
            picks: node.picks.iter().map(|&p| self.order[p]).collect(),
            rigs: node.rigs.clone(),
        }
    }

    /// Score `node` and every set that grows out of it, unless a bound rules them out. With
    /// `tasks`, sets [`SPLIT`] deep are left there for the threads instead.
    fn visit(&self, bench: &mut DamageBench, node: &mut Node, mut tasks: Option<&mut Vec<Node>>) {
        if self.stopped() {
            return;
        }
        let size = node.picks.len() + node.rigs.len();
        if size == SPLIT
            && let Some(tasks) = tasks.as_deref_mut()
        {
            tasks.push(node.clone());
            return;
        }
        let mut price = 0.0;
        if size > 0 {
            self.probed();
            // A set that does not fit or costs too much is not helped by more on top.
            let Ok(outcome) = evaluate(bench, self.problem, &self.state(node), !self.fitting)
            else {
                return;
            };
            price = outcome.price;
            let numbers = &outcome.numbers;
            if !numbers.cpu.is_over() && !numbers.powergrid.is_over() {
                self.offer(outcome);
            } else if outcome.score > self.best_score() * (1.0 + 1e-9) {
                self.blocked.store(true, Ordering::Relaxed);
                return;
            }
        }
        // Rigs come after the modules, so a set with a rig takes no more modules.
        let modules_left = if node.rigs.is_empty() {
            self.depth - node.picks.len()
        } else {
            0
        };
        let rigs_left = self.rig_depth - node.rigs.len();
        if modules_left + rigs_left == 0 {
            return;
        }
        self.probed();
        let bound = self.bound(bench, node, modules_left, rigs_left, price);
        if bound <= self.best_score() * (1.0 + 1e-9) {
            return;
        }
        if modules_left > 0 {
            let from = node.picks.last().copied().unwrap_or(0);
            for p in from..self.order.len() {
                // There is one of each abyssal module.
                let abyssal = self.problem.candidates[self.order[p]].offer.is_some();
                if abyssal && node.picks.last() == Some(&p) {
                    continue;
                }
                node.picks.push(p);
                self.visit(bench, node, tasks.as_deref_mut());
                node.picks.pop();
            }
        }
        let from = node.rigs.last().copied().unwrap_or(0);
        for r in from..self.problem.rigs.len() {
            node.rigs.push(r);
            self.visit(bench, node, tasks.as_deref_mut());
            node.rigs.pop();
        }
    }

    /// Keep `outcome` when it beats the best so far.
    fn offer(&self, outcome: Outcome) {
        if outcome.score <= self.best_score() {
            return;
        }
        let Ok(mut best) = self.best.lock() else {
            return;
        };
        if outcome.score > self.best_score() {
            self.best_score
                .store(outcome.score.to_bits(), Ordering::Relaxed);
            *best = Some(outcome);
        }
    }

    /// More than any set grown out of `node` can score: the engine's number for `node` with
    /// the best that could go into its free slots stacked on top, attribute by attribute.
    fn bound(
        &self,
        bench: &mut DamageBench,
        node: &Node,
        modules_left: usize,
        rigs_left: usize,
        price: f64,
    ) -> f64 {
        let problem = self.problem;
        let candidates = &problem.candidates;
        let left = problem.max_total.map_or(f64::INFINITY, |max| max - price);
        let from = node.picks.last().copied().unwrap_or(0);
        // What a set grown from here can still take, and how many of it.
        let copies = |c: usize| {
            let p = self.place[c];
            let cost = candidates[c].price.unwrap_or(0.0);
            if p < from || cost > left {
                0
            } else if candidates[c].offer.is_none() {
                modules_left
            } else {
                usize::from(!node.picks.contains(&p))
            }
        };
        let mut extra: Vec<usize> = Vec::new();
        if modules_left > 0 {
            for chain in &self.chains {
                let items = chain.iter().map(|&c| Item {
                    candidate: c,
                    price: candidates[c].price.unwrap_or(0.0),
                    copies: copies(c),
                });
                extra.extend(ranks(items, modules_left, left));
            }
            for &c in &self.loose {
                extra.extend(std::iter::repeat_n(c, copies(c)));
            }
        }
        let placed: Vec<(Slot, usize, &Module)> = node
            .picks
            .iter()
            .zip(&problem.positions)
            .map(|(&p, &at)| (SLOT, at, &candidates[self.order[p]].module))
            .chain(
                extra
                    .iter()
                    .enumerate()
                    .map(|(i, &c)| (SLOT, self.spare + i, &candidates[c].module)),
            )
            .collect();
        let mut rigs: Vec<TypeId> = node.rigs.iter().map(|&r| problem.rigs[r].type_id).collect();
        let rig_from = node.rigs.last().copied().unwrap_or(0);
        for rig in &problem.rigs[rig_from.min(problem.rigs.len())..] {
            if rigs_left > 0 && rig.price.unwrap_or(0.0) <= left {
                rigs.extend(std::iter::repeat_n(rig.type_id, rigs_left));
            }
        }
        let probe = bench.probe(&placed, &rigs);
        super::Numbers::of(&probe).value(problem.goal)
    }
}

/// A candidate in one attribute's chain.
struct Item {
    candidate: usize,
    price: f64,
    /// How many of it a set can still take; none leaves it out.
    copies: usize,
}

/// For an attribute's candidates, the best in it first: the candidate at each of `slots`
/// ranks that no set within `budget` can beat at that rank. The best module the budget buys
/// comes first, then the best that two can both be for the budget, and so on: at rank n it is
/// the first candidate down the chain by which n of those seen cost no more than the budget
/// together.
fn ranks(items: impl Iterator<Item = Item>, slots: usize, budget: f64) -> Vec<usize> {
    let mut found = Vec::with_capacity(slots);
    // The cheapest seen so far, cheapest first, as many as there are slots.
    let mut cheapest: Vec<f64> = Vec::with_capacity(slots + 1);
    for item in items {
        for _ in 0..item.copies.min(slots) {
            let at = cheapest.partition_point(|&p| p <= item.price);
            if at >= slots {
                break;
            }
            cheapest.insert(at, item.price);
            cheapest.truncate(slots);
        }
        while found.len() < slots
            && cheapest.len() > found.len()
            && cheapest[..=found.len()].iter().sum::<f64>() <= budget
        {
            found.push(item.candidate);
        }
        if found.len() == slots {
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(candidate: usize, price: f64, copies: usize) -> Item {
        Item {
            candidate,
            price,
            copies,
        }
    }

    #[test]
    fn ranks_take_the_best_the_budget_buys() {
        // Best first: an abyssal at 900, one at 400, the market module at 10 as often as
        // wanted, and a weaker abyssal at 5.
        let chain = || {
            [
                item(0, 900.0, 1),
                item(1, 400.0, 1),
                item(2, 10.0, 3),
                item(3, 5.0, 1),
            ]
            .into_iter()
        };
        // No budget: down the chain, the market module as often as it takes.
        assert_eq!(ranks(chain(), 3, f64::INFINITY), [0, 1, 2]);
        assert_eq!(ranks(chain(), 4, f64::INFINITY), [0, 1, 2, 2]);
        // 1000 buys the best alone, but not the two best together at 1300, so the second rank
        // is the market module.
        assert_eq!(ranks(chain(), 3, 1000.0), [0, 2, 2]);
        assert_eq!(ranks(chain(), 3, 1300.0), [0, 1, 2]);
        // 500 does not buy the best.
        assert_eq!(ranks(chain(), 3, 500.0), [1, 2, 2]);
        // What a set already has is left out.
        let used = [item(0, 900.0, 0), item(1, 400.0, 1), item(2, 10.0, 0)];
        assert_eq!(ranks(used.into_iter(), 2, f64::INFINITY), [1]);
        assert_eq!(ranks(chain(), 2, 1.0), Vec::<usize>::new());
    }
}
