//! The damage section: the goal (DPS or volley), what the search may use and whether it looks
//! at abyssal modules on contracts on the left; the sets it found in the middle, from the
//! strongest down to what less damage saves; and the picked one on the right with the fit's
//! firepower and what goes on and comes off. Abyssal modules come from `MutaMarket` and the
//! prices of everything else from the market, both fetched before the search runs.

mod controls;
mod detail;
mod results;

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui_kit::component::{
    ActiveTheme, h_flex,
    input::{InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Task, WeakEntity, Window, div, px,
};

use super::tank::controls_column;
use super::{Efa, Layout, Shared, Stat, Target, divider};
use crate::{
    data::Slot,
    engine::{CalcOptions, Stats},
    fit::Fit,
    mutamarket::{self, Listing},
    prices::Prices,
    ui::stats,
    wizard::{
        self, Budget, Change, Progress,
        damage::{Choices, Found, Goal, Numbers, Outcome, Problem},
    },
};
use detail::Line;

/// Sets the search lists.
const RESULTS: usize = 6;
/// The controls column in a wide window.
const CONTROLS_W: f32 = 250.;
/// The picked set's column: the main window's stats pane with its padding.
const DETAIL_W: f32 = stats::PANE_WIDTH + 16.;

/// How the results are ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Goal,
    Price,
}

/// What a search waits for before it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiting {
    Contracts,
    Prices,
}

/// A running search. Dropping it calls the search off.
struct Search {
    progress: Arc<Progress>,
    _task: Task<()>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// The last search: what it was for and what it found.
struct Searched {
    choices: Choices,
    problem: Problem,
    found: Found,
}

/// The section's room on the fit: how many damage modules and rigs come off, and how many
/// positions the search fills.
#[derive(Debug, Clone, Copy, Default)]
struct RoomCounts {
    modules_off: usize,
    rigs_off: usize,
    slots: usize,
    rigs: usize,
}

/// A picked set: its change, the fit with it made and its stats, and its module lines.
struct Picked {
    change: Change,
    numbers: Numbers,
    fit: Fit,
    stats: Stats,
    lines: Vec<Line>,
}

pub(in crate::ui) struct DamageSection {
    shared: Rc<Shared>,
    pub(super) focus: FocusHandle,
    prices: Rc<Prices>,
    choices: Choices,
    room: RoomCounts,
    /// The fit's numbers now.
    now: Numbers,
    /// Abyssal modules on contracts, as `MutaMarket` last listed them.
    listings: Vec<Listing>,
    search: Option<Search>,
    /// What is being fetched ahead of the search of this generation.
    fetching: Option<(u64, Waiting)>,
    /// Tells a finished search from one that was called off or replaced.
    generation: u64,
    searched: Option<Searched>,
    /// Index into the found sets.
    selected: Option<usize>,
    after: Option<Picked>,
    /// Why the last search found nothing.
    note: Option<SharedString>,
    /// What went wrong asking for contracts; the search ran without them.
    market_note: Option<SharedString>,
    sort: Sort,
    target: Target,
    budget_each: Entity<InputState>,
    budget_total: Entity<InputState>,
    /// The CPU and powergrid the search may use: empty for the ship's, "Ignore" or an amount.
    limit_cpu: Entity<InputState>,
    limit_power: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl DamageSection {
    pub(super) fn new(
        shared: Rc<Shared>,
        choices: Choices,
        prices: Rc<Prices>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = |amount: Option<u64>, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder("Any");
                if let Some(isk) = amount {
                    state.set_value(Budget::label(Some(isk)), window, cx);
                }
                state
            })
        };
        let budget_each = input(choices.budget.each, window, cx);
        let budget_total = input(choices.budget.total, window, cx);
        let limit = |limit: crate::wizard::Limit, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder("Ship's");
                if limit != crate::wizard::Limit::Ship {
                    state.set_value(limit.label(), window, cx);
                }
                state
            })
        };
        let limit_cpu = limit(choices.limits.cpu, window, cx);
        let limit_power = limit(choices.limits.powergrid, window, cx);
        // Typing a limit sets it; text that is not one leaves it as it was.
        let on_limit = |cx: &mut Context<Self>,
                        field: &Entity<InputState>,
                        set: fn(&mut Choices, crate::wizard::Limit)| {
            cx.subscribe(
                field,
                move |this: &mut Self, input, event: &InputEvent, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let text = input.read(cx).value().to_string();
                    if let Some(limit) = crate::wizard::Limit::parse(&text) {
                        this.change(cx, |c| set(c, limit));
                    }
                },
            )
        };
        // Typing a budget sets it; text that is not an amount leaves it as it was.
        let on_type = |cx: &mut Context<Self>,
                       field: &Entity<InputState>,
                       set: fn(&mut Choices, Option<u64>)| {
            cx.subscribe(
                field,
                move |this: &mut Self, input, event: &InputEvent, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let text = input.read(cx).value().to_string();
                    let amount = if text.trim().is_empty() {
                        None
                    } else {
                        match Budget::parse(&text) {
                            Some(isk) => Some(isk),
                            None => return,
                        }
                    };
                    this.change(cx, |c| set(c, amount));
                },
            )
        };
        let subscriptions = vec![
            on_type(cx, &budget_each, |c, v| c.budget.each = v),
            on_type(cx, &budget_total, |c, v| c.budget.total = v),
            on_limit(cx, &limit_cpu, |c, v| c.limits.cpu = v),
            on_limit(cx, &limit_power, |c, v| c.limits.powergrid = v),
        ];
        let mut section = Self {
            shared,
            focus: cx.focus_handle(),
            prices,
            choices,
            room: RoomCounts::default(),
            now: Numbers::default(),
            listings: Vec::new(),
            search: None,
            fetching: None,
            generation: 0,
            searched: None,
            selected: None,
            after: None,
            note: None,
            market_note: None,
            sort: Sort::Goal,
            target: Target::Same,
            budget_each,
            budget_total,
            limit_cpu,
            limit_power,
            _subscriptions: subscriptions,
        };
        section.measure();
        section
    }

    /// Where the section stands, for the section list.
    pub(super) fn summary(&self) -> SharedString {
        let goal = self.choices.goal.label().to_lowercase();
        match self.selected {
            Some(i) => format!("{goal}, #{} picked", i + 1).into(),
            None => goal.into(),
        }
    }

    /// The fit's damage now, for the header.
    pub(super) fn stats(&self) -> Vec<Stat> {
        let n = &self.now;
        vec![
            Stat {
                label: "DPS".into(),
                value: format!("{:.0}", n.dps).into(),
                tip: "Weapons and drones together, now".into(),
            },
            Stat {
                label: "Volley".into(),
                value: format!("{:.0}", n.volley).into(),
                tip: "Damage of one volley of everything, now".into(),
            },
        ]
    }

    /// Work out the room the choices leave and the fit's numbers.
    fn measure(&mut self) {
        let shared = &self.shared;
        let room = shared.setup().damage_room(&shared.fit, &self.choices);
        let rigs_off = room.removed.iter().filter(|r| r.0 == Slot::Rig).count();
        self.room = RoomCounts {
            modules_off: room.removed.len() - rigs_off,
            rigs_off,
            slots: room.positions.len(),
            rigs: room.rig_positions.len(),
        };
        self.now = Numbers::now(&shared.loaded.engine, &shared.pilot, &shared.fit);
    }

    fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Choices)) {
        let before = self.choices;
        f(&mut self.choices);
        if self.choices == before {
            return;
        }
        // Sets found for DPS are not the ones to show under volley: search again right away
        // when there were results.
        let goal = self.choices.goal != before.goal;
        let had_results = self.searched.is_some();
        if goal {
            self.searched = None;
            self.selected = None;
            self.after = None;
            self.note = None;
            self.search = None;
            self.stop_fetching();
            self.sort = Sort::Goal;
        }
        if self.choices.refit != before.refit {
            self.measure();
        }
        if goal && had_results {
            self.find_best(cx);
        }
        cx.notify();
    }

    /// The choices changed since the results were found.
    fn stale(&self) -> bool {
        self.searched
            .as_ref()
            .is_some_and(|s| s.choices != self.choices)
    }

    fn busy(&self) -> bool {
        self.search.is_some() || self.fetching.is_some()
    }

    fn outcomes(&self) -> &[Outcome] {
        self.searched
            .as_ref()
            .map_or(&[], |s| s.found.outcomes.as_slice())
    }

    /// The found sets' indices in the order the sort asks for.
    fn order(&self) -> Vec<usize> {
        let outcomes = self.outcomes();
        let mut order: Vec<usize> = (0..outcomes.len()).collect();
        if self.sort == Sort::Price {
            order.sort_by(|&a, &b| outcomes[a].price.total_cmp(&outcomes[b].price));
        }
        order
    }

    fn problem_for(&self, choices: &Choices) -> Problem {
        let shared = &self.shared;
        shared.setup().damage_problem(
            &shared.loaded.engine,
            &shared.pilot,
            &shared.fit,
            choices,
            &self.prices,
            &self.listings,
        )
    }

    fn find_best(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        if self.room.slots + self.room.rigs == 0 {
            self.note = Some(
                "No free low slots or rigs. Set Slots to Refit to redo the fitted damage modules."
                    .into(),
            );
            cx.notify();
            return;
        }
        // The next fit starts from what was searched with.
        let choices = self.choices;
        self.shared
            .remember(cx, move |s| s.settings.wizard.damage = choices);
        self.note = None;
        self.market_note = None;
        self.generation += 1;
        if self.choices.abyssals {
            self.fetch_listings(cx);
        } else {
            self.fetch_prices(cx);
        }
        cx.notify();
    }

    /// Ask `MutaMarket` what is on contracts, then go on to the prices.
    fn fetch_listings(&mut self, cx: &mut Context<Self>) {
        let shared = &self.shared;
        let network = shared
            .hub
            .read(cx)
            .saved
            .settings
            .preferences
            .network
            .clone();
        if !network.enabled {
            self.listings.clear();
            self.market_note = Some(
                "The network is off in Preferences > Network, so no abyssal modules were looked up."
                    .into(),
            );
            self.fetch_prices(cx);
            return;
        }
        let types = shared.setup().damage_abyssals(
            &shared.loaded.engine,
            &shared.pilot,
            &shared.fit,
            &self.choices,
        );
        // What one module may cost at most, so the site only sends what the budget allows.
        let budget = self.choices.budget;
        let max = budget.each.into_iter().chain(budget.total).min();
        let generation = self.generation;
        self.fetching = Some((generation, Waiting::Contracts));
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let fetched = cx
                .background_spawn(async move {
                    let http = network.proxy.client()?;
                    let mut all = Vec::new();
                    for abyssal in types {
                        all.extend(mutamarket::fetch(&http, abyssal, max)?);
                    }
                    Ok::<_, String>(all)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if s.fetching != Some((generation, Waiting::Contracts)) {
                    return;
                }
                match fetched {
                    Ok(listings) => s.listings = listings,
                    Err(error) => {
                        s.listings.clear();
                        s.market_note = Some(
                            format!(
                                "MutaMarket did not answer, so this is without abyssal modules. \
                                 ({error})"
                            )
                            .into(),
                        );
                    }
                }
                s.fetch_prices(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Fetch the prices of every market module and rig the search may try, then search.
    fn fetch_prices(&mut self, cx: &mut Context<Self>) {
        // Without a budget, so what has no price yet is asked for too.
        let open = Choices {
            budget: Budget::default(),
            ..self.choices
        };
        let types = self.problem_for(&open).types();
        // The window the wizard came from fetches prices; without it, search with what there is.
        if self.shared.efa.upgrade().is_none() || types.is_empty() {
            self.fetching = None;
            self.run_search(cx);
            return;
        }
        let generation = self.generation;
        self.fetching = Some((generation, Waiting::Prices));
        let section = cx.weak_entity();
        Efa::app_update(&self.shared.efa, cx, move |g, cx| {
            g.with_prices_for(types, cx, move |g, cx| {
                let prices = Rc::clone(&g.prices);
                // The section may be the one asking, so it is updated once this is over.
                cx.defer(move |cx| {
                    let _ = section.update(cx, |s, cx| {
                        if s.fetching == Some((generation, Waiting::Prices)) {
                            s.fetching = None;
                            s.prices = prices;
                            s.run_search(cx);
                        }
                    });
                });
            });
        });
    }

    /// The search itself, once contracts and prices are in.
    fn run_search(&mut self, cx: &mut Context<Self>) {
        if self.search.is_some() {
            return;
        }
        let problem = self.problem_for(&self.choices);
        if problem.is_empty() {
            self.note = Some(
                "No damage module or rig the search may use does anything for this fit's \
                 weapons and drones. Try other kinds of module, or a looser budget."
                    .into(),
            );
            cx.notify();
            return;
        }
        let choices = self.choices;
        self.generation += 1;
        let generation = self.generation;
        let engine = Arc::clone(&self.shared.loaded.engine);
        let progress = Arc::new(Progress::default());
        let shared = Arc::clone(&progress);
        let task = cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let work = cx.background_spawn(async move {
                let found = wizard::damage::optimise(&engine, &problem, &shared, RESULTS);
                (problem, found)
            });
            // Redraw the progress bar while the search runs.
            let ticker = {
                let this = this.clone();
                cx.spawn(async move |cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(100))
                            .await;
                        let running = this.update(cx, |s, cx| {
                            cx.notify();
                            s.search.is_some() && s.generation == generation
                        });
                        if !matches!(running, Ok(true)) {
                            break;
                        }
                    }
                })
            };
            let (problem, found) = work.await;
            drop(ticker);
            let _ = this.update(cx, |s, cx| {
                s.finish(generation, choices, problem, found, cx);
            });
        });
        self.search = Some(Search {
            progress,
            _task: task,
        });
        cx.notify();
    }

    /// Stop waiting for contracts or prices: the answer, when it comes, starts no search.
    fn stop_fetching(&mut self) {
        if self.fetching.take().is_some() {
            self.generation += 1;
        }
    }

    fn cancel_search(&mut self, cx: &mut Context<Self>) {
        let fetching = self.fetching.is_some();
        self.stop_fetching();
        if self.search.take().is_some() || fetching {
            cx.notify();
        }
    }

    fn finish(
        &mut self,
        generation: u64,
        choices: Choices,
        problem: Problem,
        found: Found,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation || self.search.is_none() {
            return;
        }
        self.search = None;
        if found.outcomes.is_empty() {
            self.note = Some(
                "Nothing fits in the CPU, powergrid, calibration and budget. Try other kinds of \
                 module, or a looser budget."
                    .into(),
            );
            cx.notify();
            return;
        }
        self.note = None;
        self.searched = Some(Searched {
            choices,
            problem,
            found,
        });
        self.select(0, cx);
    }

    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(searched) = &self.searched else {
            return;
        };
        let Some(outcome) = searched.found.outcomes.get(i) else {
            return;
        };
        let shared = &self.shared;
        let change = outcome.change(&searched.problem, &shared.loaded.catalog);
        let mut fit = shared.fit.clone();
        wizard::apply(&mut fit, &change);
        let stats = shared
            .loaded
            .engine
            .compute_for(&fit, &shared.pilot, CalcOptions::default());
        let lines = self.lines(&searched.problem, outcome);
        self.selected = Some(i);
        self.after = Some(Picked {
            change,
            numbers: outcome.numbers,
            fit,
            stats,
            lines,
        });
        cx.notify();
    }

    /// Pick the result before or after the picked one, in the order shown.
    fn step_selection(&mut self, back: bool, cx: &mut Context<Self>) {
        let order = self.order();
        if order.is_empty() {
            return;
        }
        let at = self
            .selected
            .and_then(|s| order.iter().position(|&i| i == s));
        let next = match (at, back) {
            (None, _) => 0,
            (Some(at), true) => at.saturating_sub(1),
            (Some(at), false) => (at + 1).min(order.len() - 1),
        };
        self.select(order[next], cx);
    }

    /// Whether a picked set can go on: there is one, and the fit is still there.
    fn can_apply(&self) -> bool {
        self.after.is_some() && self.target != Target::Gone
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_apply() {
            return;
        }
        let Some(Picked { change, .. }) = self.after.take() else {
            return;
        };
        self.search = None;
        let choices = self.choices;
        self.shared
            .remember(cx, move |s| s.settings.wizard.damage = choices);
        self.shared.apply(change, window, cx);
    }

    /// How the fit stands, from the window.
    pub(super) fn set_target(&mut self, target: Target, cx: &mut Context<Self>) {
        self.target = target;
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys typed into a text field are the field's, not the section's shortcuts.
        if !self.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        if keystroke.modifiers.alt || keystroke.modifiers.control {
            return;
        }
        match keystroke.key.as_str() {
            "enter" if self.can_apply() => self.apply(window, cx),
            "up" => self.step_selection(true, cx),
            "down" => self.step_selection(false, cx),
            "f" => self.find_best(cx),
            "a" => self.change(cx, |c| c.abyssals = !c.abyssals),
            "escape" if self.busy() => self.cancel_search(cx),
            key => match key.parse::<usize>() {
                Ok(n) if n >= 1 => {
                    if let Some(&i) = self.order().get(n - 1) {
                        self.select(i, cx);
                    }
                }
                _ => return,
            },
        }
        cx.stop_propagation();
    }

    /// Give the keyboard back to the section after a click on a control.
    fn refocus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }
}

/// A goal's number in a results column.
fn goal_number(value: f64) -> String {
    format!("{value:.0}")
}

/// A goal's column title.
fn goal_unit(goal: Goal) -> &'static str {
    match goal {
        Goal::Dps => "DPS",
        Goal::Volley => "Volley",
    }
}

impl Render for DamageSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = Layout::of(window);
        let controls = self.controls(cx);
        let search = self.search_block(cx);
        let results = self.results(cx);
        let detail = self.detail(layout == Layout::Wide, cx);
        let theme = cx.theme();
        let scroll = |id: &'static str| v_flex().id(id).h_full().min_h_0().overflow_y_scroll();
        let side = theme.sidebar;
        let body: AnyElement = match layout {
            Layout::Wide => h_flex()
                .size_full()
                .items_start()
                .child(controls_column(controls, search, CONTROLS_W, side, cx))
                .child(scroll("wizard-results").flex_1().min_w_0().child(results))
                .child(
                    scroll("wizard-detail")
                        .w(px(DETAIL_W))
                        .flex_none()
                        .p_2()
                        .bg(side)
                        .border_l_1()
                        .border_color(theme.border)
                        .child(detail),
                )
                .into_any_element(),
            Layout::Split => h_flex()
                .size_full()
                .items_start()
                .child(controls_column(
                    controls,
                    search,
                    CONTROLS_W - 20.,
                    side,
                    cx,
                ))
                .child(
                    scroll("wizard-results")
                        .flex_1()
                        .min_w_0()
                        .pb_2()
                        .gap_2()
                        .child(results)
                        .child(divider(cx))
                        .child(div().px_2().child(detail)),
                )
                .into_any_element(),
            Layout::Narrow => scroll("wizard-all")
                .size_full()
                .py_1()
                .gap_2()
                .child(div().px_2().child(controls.child(search)))
                .child(divider(cx))
                .child(results)
                .child(divider(cx))
                .child(div().px_2().child(detail))
                .into_any_element(),
        };
        v_flex()
            .track_focus(&self.focus)
            .key_context("FittingWizard")
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.key(event, window, cx);
            }))
            .size_full()
            .child(div().flex_1().min_h_0().child(body))
            .child(self.footer(cx))
    }
}
