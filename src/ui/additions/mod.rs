//! The additions pane under the fit: drones, implants, boosters, cargo and notes, with pyfa's
//! per-tab context menus. Shared pieces live here; each tab has its own module.

mod boosters;
mod cargo;
mod command;
mod drones;
pub(in crate::ui) mod fighters;
mod implants;
mod linked;
mod notes;
mod projected;

pub(super) use cargo::{amount, drop_transfer, goes_to_cargo};
pub(super) use linked::{FitDrag, Link};

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme, IconName, h_flex, menu::PopupMenu, v_flex};
use gpui_kit::{
    App, ClipboardItem, Context, InteractiveElement, IntoElement, KeyDownEvent, Modifiers,
    ParentElement, StatefulInteractiveElement, Styled, WeakEntity, Window, div,
    prelude::FluentBuilder, px,
};

use super::widgets::TipExt;
use super::{
    Action, AddKind, AdditionsTab, Efa, Loaded,
    dialogs::{Prompt, prompt_value},
    item_stats::{StatsOf, stats_entry},
    panes::Pane,
    selection::{ListKey, NavKey, list_key, nav_key},
    stats::format,
    widgets::{entry, icon_label, item_entry, on_efa},
};
use crate::{
    data::{Catalog, ItemType, Kind, TypeId},
    engine::FitItem,
    fit::{Fit, split_count},
    preferences::AdditionsLabels,
    prices::Prices,
};

const ROW_HEIGHT: f32 = 28.;
/// Width of the price cell in the tabs with fixed-width columns.
const PRICE_W: f32 = 64.;

/// pyfa's price column (builtinViewColumns/price.py): the price of `amount` of the item, blank
/// when it has none.
fn price_text(prices: &Prices, type_id: TypeId, amount: u32) -> Option<String> {
    prices
        .get(type_id)
        .filter(|&p| p > 0.0)
        .map(|p| format::currency(p * f64::from(amount)))
}
/// Tallest a long menu grows before it scrolls.
const MENU_MAX_H: f32 = 480.;

impl AddKind {
    /// The word pyfa uses for the tab's items in menu labels.
    fn noun(self) -> &'static str {
        match self {
            Self::Drones => "Drones",
            Self::Implants => "Implants",
            Self::Boosters => "Boosters",
            Self::Cargo => "Cargo Items",
        }
    }

    /// Whether an item can go into this tab.
    fn accepts(self, kind: Kind) -> bool {
        match self {
            Self::Drones => matches!(kind, Kind::Drone),
            Self::Implants => matches!(kind, Kind::Implant),
            Self::Boosters => matches!(kind, Kind::Booster),
            Self::Cargo => true,
        }
    }

    /// The fit's indices of the tab's rows in the order the tab shows them.
    fn order(self, catalog: &Catalog, fit: &Fit) -> Vec<usize> {
        match self {
            Self::Drones => drones::display_order(catalog, &fit.drones),
            Self::Cargo => cargo::display_order(catalog, &fit.cargo),
            Self::Implants => (0..fit.implants.len()).collect(),
            Self::Boosters => (0..fit.boosters.len()).collect(),
        }
    }

    /// Rows of the tab as (type, amount).
    fn rows(self, fit: &Fit) -> Vec<(TypeId, u32)> {
        match self {
            Self::Drones => fit.drones.iter().map(|d| (d.type_id, d.count)).collect(),
            Self::Implants => fit.implants.iter().map(|&t| (t, 1)).collect(),
            Self::Boosters => fit.boosters.iter().map(|b| (b.type_id, 1)).collect(),
            Self::Cargo => fit.cargo.clone(),
        }
    }
}

/// The number in an additions tab's name, as pyfa's "Extra info in Additions panel tab names"
/// picks it: active items, all items, or none. Cargo counts stacks either way, as in pyfa.
fn tab_count(
    fit: &Fit,
    tab: AdditionsTab,
    labels: AdditionsLabels,
    character_implants: &[TypeId],
) -> usize {
    let active = labels == AdditionsLabels::Active;
    match (labels, tab) {
        (AdditionsLabels::None, _) | (_, AdditionsTab::Notes) => 0,
        (_, AdditionsTab::Drones) => fit
            .drones
            .iter()
            .map(|d| if active { d.active } else { d.count } as usize)
            .sum(),
        (_, AdditionsTab::Implants) => fit
            .applied_implants(character_implants)
            .filter(|&(_, on)| on || !active)
            .count(),
        (_, AdditionsTab::Boosters) => fit.boosters.iter().filter(|b| b.active || !active).count(),
        (_, AdditionsTab::Cargo) => fit.cargo.len(),
        (_, AdditionsTab::Fighters) => fit.fighters.iter().filter(|f| f.active || !active).count(),
        (_, AdditionsTab::Projected) => fit.projected.len(),
        (_, AdditionsTab::Command) => {
            fit.command.iter().filter(|c| c.active || !active).count()
                + fit
                    .command_links
                    .iter()
                    .filter(|l| l.active || !active)
                    .count()
        }
    }
}

/// Lines pyfa copies for additions: "Name xN" for stacks, the bare name for single items.
fn export_lines(catalog: &Catalog, kind: AddKind, rows: &[(TypeId, u32)]) -> String {
    rows.iter()
        .map(|&(t, n)| match kind {
            AddKind::Drones | AddKind::Cargo => format!("{} x{n}", catalog.name(t)),
            AddKind::Implants | AddKind::Boosters => catalog.name(t),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Rows of a tab as text for the clipboard; drones bring their mutations along, as in pyfa.
fn copy_text(catalog: &Catalog, fit: &Fit, kind: AddKind, picked: &[usize]) -> String {
    if kind == AddKind::Drones {
        let stacks: Vec<_> = picked
            .iter()
            .filter_map(|&i| fit.drones.get(i).cloned())
            .collect();
        return crate::port::eft::export_drones(catalog, &stacks);
    }
    let rows = kind.rows(fit);
    let picked: Vec<(TypeId, u32)> = picked
        .iter()
        .filter_map(|&r| rows.get(r).copied())
        .collect();
    export_lines(catalog, kind, &picked)
}

/// Items from pasted lines that belong in the tab; anything else is skipped.
fn parse_lines(catalog: &Catalog, kind: AddKind, text: &str) -> Vec<(TypeId, u32)> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('['))
        .filter_map(|line| {
            let (name, count) = split_count(line);
            let t = catalog.find(name)?;
            kind.accepts(t.kind).then_some((t.id, count.unwrap_or(1)))
        })
        .collect()
}

impl Efa {
    pub(super) fn additions(
        &mut self,
        loaded: &Rc<Loaded>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let Some(current) = self.saved.settings.current else {
            return div().into_any_element();
        };
        let fit = &self.saved.fits[current];
        // pyfa greys out the tabs a structure has no use for.
        let structure = fit
            .ship
            .and_then(|s| loaded.catalog.get(s))
            .is_some_and(ItemType::is_structure);
        let enabled = move |tab: AdditionsTab| !(structure && tab.ship_only());
        if !enabled(self.additions_tab) {
            self.additions_tab = AdditionsTab::Fighters;
        }
        // More in the hold than it takes, implants and boosters included when they count.
        let overfull = self
            .stats
            .as_ref()
            .and_then(|s| s.cargo_capacity)
            .is_some_and(|capacity| {
                let used = fit.hold_volume(
                    &loaded.catalog,
                    self.saved.settings.preferences.general.implants_in_cargo,
                );
                used > capacity + 1e-6
            });
        let theme = cx.theme();
        let labels = self.saved.settings.preferences.general.additions_labels;
        let tabs = AdditionsTab::ORDER.map(|tab| {
            (
                tab,
                tab.label(),
                tab_count(fit, tab, labels, self.character_implants()),
            )
        });
        // The tabs scroll sideways when the drawer is too narrow for them all.
        let tab_bar = h_flex()
            .id("additions-tabs")
            .flex_none()
            .overflow_x_scroll()
            .gap_1()
            .p_1()
            .bg(theme.tab_bar)
            .border_t_1()
            .border_b_1()
            .border_color(theme.border)
            .children(tabs.into_iter().map(|(tab, label, count)| {
                let selected = self.additions_tab == tab;
                let on = enabled(tab);
                let text = if tab == AdditionsTab::Notes {
                    if labels == AdditionsLabels::None {
                        label.to_owned()
                    } else {
                        notes::tab_title(fit)
                    }
                } else if count > 0 {
                    format!("{label} ({count})")
                } else {
                    label.to_owned()
                };
                div()
                    .id(label)
                    .flex_none()
                    .whitespace_nowrap()
                    .px_3()
                    .py_0p5()
                    .rounded(px(4.))
                    .when(selected, |t| {
                        t.bg(theme.tab_active)
                            .text_color(theme.tab_active_foreground)
                    })
                    .when(!selected, |t| t.text_color(theme.tab_foreground))
                    .when(!on, |t| t.text_color(theme.muted_foreground).opacity(0.5))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(text)
                    .when(tab == AdditionsTab::Cargo && overfull, |t| {
                        t.child(
                            gpui_kit::component::Icon::new(
                                gpui_kit::component::IconName::TriangleAlert,
                            )
                            .size(px(13.))
                            .text_color(theme.danger),
                        )
                        .tip("The cargo hold is overfull")
                    })
                    .when(on, |t| {
                        // Tabs switch on press, as desktop tab bars do.
                        t.on_mouse_down(
                            gpui_kit::MouseButton::Left,
                            cx.listener(move |this, _: &gpui_kit::MouseDownEvent, _, cx| {
                                this.show_additions_tab(tab);
                                cx.notify();
                            }),
                        )
                    })
            }));

        let content = match self.additions_tab {
            AdditionsTab::Drones => self.drones_tab(loaded, window, cx),
            AdditionsTab::Implants => self.implants_tab(loaded, cx),
            AdditionsTab::Boosters => self.boosters_tab(loaded, cx),
            AdditionsTab::Cargo => self.cargo_tab(loaded, cx),
            AdditionsTab::Notes => self.notes_tab(loaded, cx),
            AdditionsTab::Fighters => self.fighters_tab(loaded, cx),
            AdditionsTab::Projected => self.projected_tab(loaded, cx),
            AdditionsTab::Command => self.command_tab(loaded, cx),
        };
        let keyed =
            self.keys_in == Some(Pane::Additions) && self.additions_tab != AdditionsTab::Notes;
        v_flex()
            .size_full()
            .child(tab_bar)
            .child(content)
            .when(keyed, |pane| {
                pane.child(crate::ui::widgets::key_strip(
                    "J/K move   Space on or off   X remove   H/L tab   Alt+K fitting",
                    cx,
                ))
            })
            .into_any_element()
    }

    /// Bring an additions tab forward. Its selection goes when the tab changes, since it holds
    /// another tab's rows.
    pub(in crate::ui) fn show_additions_tab(&mut self, tab: AdditionsTab) {
        if self.additions_tab != tab {
            self.additions_tab = tab;
            self.additions_selection.clear();
        }
    }

    /// A click on the row shown at place `n`.
    fn select_addition(&mut self, n: usize, modifiers: Modifiers, cx: &mut Context<Self>) {
        self.additions_selection.click_position(n, modifiers);
        cx.notify();
    }

    /// The places of the rows an action on the row shown at place `clicked` applies to.
    fn addition_targets(&self, clicked: usize) -> Vec<usize> {
        self.additions_selection.targets(clicked)
    }

    /// The fit's indices of a tab's rows shown at `places`.
    fn addition_indices(&self, kind: AddKind, places: &[usize]) -> Vec<usize> {
        match (self.loaded(), self.fit()) {
            (Some(loaded), Some(fit)) => {
                let order = kind.order(&loaded.catalog, fit);
                places
                    .iter()
                    .filter_map(|&n| order.get(n).copied())
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// The fit's indices of the rows an action on the row shown at place `clicked` applies to.
    fn kind_targets(&self, kind: AddKind, clicked: usize) -> Vec<usize> {
        self.addition_indices(kind, &self.addition_targets(clicked))
    }

    /// pyfa's list keys (implantView.py, boosterView.py kbEvent): Delete removes the selection
    /// when the rows are `removable` as `kind`, Ctrl+A selects all `len` rows, Escape clears.
    fn additions_key(
        &mut self,
        event: &KeyDownEvent,
        kind: AddKind,
        len: usize,
        removable: bool,
        cx: &mut Context<Self>,
    ) {
        let remove = |g: &mut Self, places: Vec<usize>, cx: &mut Context<Self>| {
            let rows = g.addition_indices(kind, &places);
            g.apply(Action::RemoveAdditions(kind, rows), cx);
        };
        // Space switches the state of the row the keys are on, and the selection with it.
        if nav_key(event) == Some(NavKey::Toggle)
            && let Some(place) = self.additions_selection.cursor()
            && let Some(&i) = self.addition_indices(kind, &[place]).first()
        {
            let others = self.kind_targets(kind, place);
            let action = match kind {
                AddKind::Drones => Some(Action::ToggleDrones(i, others)),
                AddKind::Implants => Some(Action::ToggleImplants(i, others)),
                AddKind::Boosters => Some(Action::ToggleBoosters(i, others)),
                AddKind::Cargo => None,
            };
            if let Some(action) = action {
                self.apply(action, cx);
                cx.stop_propagation();
                return;
            }
        }
        self.list_keys(event, len, removable, remove, cx);
    }

    /// The additions tab after the open one, or before it, and the keys with it.
    fn step_additions_tab(&mut self, forward: bool, cx: &mut Context<Self>) {
        let order = AdditionsTab::ORDER;
        let at = order
            .iter()
            .position(|&t| t == self.additions_tab)
            .unwrap_or(0);
        let to = if forward {
            (at + 1).min(order.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        self.show_additions_tab(order[to]);
        self.pending_focus = Some(Pane::Additions);
        cx.notify();
    }

    /// pyfa's list keys for the open additions tab: Delete hands the selected places to
    /// `remove` when the rows are `removable`, Ctrl+A selects all `len` rows, Escape clears.
    fn list_keys(
        &mut self,
        event: &KeyDownEvent,
        len: usize,
        removable: bool,
        remove: impl FnOnce(&mut Self, Vec<usize>, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        let order: Vec<usize> = (0..len).collect();
        match nav_key(event) {
            Some(NavKey::Go(to, extend)) => {
                self.additions_selection.travel(&order, to, extend);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            Some(NavKey::Left | NavKey::Right) => {
                self.step_additions_tab(nav_key(event) == Some(NavKey::Right), cx);
                cx.stop_propagation();
                return;
            }
            Some(NavKey::Remove) if removable && !self.additions_selection.is_empty() => {
                let places = self.additions_selection.take();
                let at = places.iter().copied().min().unwrap_or(0);
                remove(self, places, cx);
                // The keys stay where the removed rows were.
                if len > 1 {
                    self.additions_selection
                        .move_to(at.min(len - 2), false, &order);
                }
                cx.stop_propagation();
                return;
            }
            _ => {}
        }
        match list_key(event) {
            Some(ListKey::Delete) if removable && !self.additions_selection.is_empty() => {
                let places = self.additions_selection.take();
                remove(self, places, cx);
            }
            Some(ListKey::SelectAll) => {
                self.additions_selection.select_all(0..len);
                cx.notify();
            }
            Some(ListKey::Clear) => {
                self.additions_selection.clear();
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Ask for a value and turn it into an action. Input that does not parse leaves the dialog
    /// open.
    pub(super) fn open_value_dialog<T: std::str::FromStr + 'static>(
        title: &'static str,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        action: impl Fn(T) -> Action + 'static,
    ) {
        let this = cx.weak_entity();
        let prompt = Prompt::new(title).default(initial).width(320.);
        prompt_value(window, cx, prompt, move |value, _, cx| {
            Self::app_update(&this, cx, |g, cx| g.apply(action(value), cx));
        });
    }
}

/// pyfa's droneItem, cargoItem, implantItem and boosterItem menus, then the tab's misc entries.
fn addition_menu(
    menu: PopupMenu,
    this: &WeakEntity<Efa>,
    loaded: &Rc<Loaded>,
    kind: AddKind,
    n: usize,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let catalog = &loaded.catalog;
    let Some((i, (type_id, amount))) = this.upgrade().and_then(|g| {
        let fit = g.read(cx).fit()?;
        let i = *kind.order(catalog, fit).get(n)?;
        Some((i, *kind.rows(fit).get(i)?))
    }) else {
        return menu;
    };
    let Some(t) = catalog.get(type_id) else {
        return menu;
    };
    let category = t.category_label();
    let mutation = (kind == AddKind::Drones)
        .then(|| {
            this.upgrade()
                .and_then(|g| g.read(cx).fit()?.drones.get(i)?.mutation.clone())
        })
        .flatten();
    let targeted = |make: fn(Vec<usize>) -> Action| {
        on_efa(this, move |g, _, _, cx| {
            let targets = g.kind_targets(kind, n);
            g.apply(make(targets), cx);
        })
    };

    let stats_of = match kind {
        AddKind::Drones => StatsOf::Fitted(FitItem::Drone(i)),
        AddKind::Implants => StatsOf::Fitted(FitItem::Implant(type_id)),
        AddKind::Boosters => StatsOf::Fitted(FitItem::Booster(i)),
        AddKind::Cargo => StatsOf::Type(type_id),
    };
    let mut menu = menu.item(stats_entry(this, category, stats_of));
    // A mutated drone has no market group of its own; pyfa jumps to its base drone's.
    let market_type = mutation.as_ref().map_or(type_id, |m| m.base);
    if catalog
        .get(market_type)
        .and_then(|t| t.market_group)
        .is_some_and(|g| catalog.market_groups.contains_key(&g))
    {
        menu = menu.item(
            entry(IconName::Search, format!("{category} Market Group")).on_click(on_efa(
                this,
                move |g, _, window, cx| {
                    g.jump_to_market(market_type, window, cx);
                },
            )),
        );
    }
    let remove_label = match kind {
        AddKind::Drones => "Remove Drone Stack".to_owned(),
        AddKind::Cargo => format!("Remove {category} Stack"),
        AddKind::Implants | AddKind::Boosters => format!("Remove {category}"),
    };
    menu = menu.item(entry(IconName::Delete, remove_label).on_click(match kind {
        AddKind::Drones => targeted(|rows| Action::RemoveAdditions(AddKind::Drones, rows)),
        AddKind::Implants => targeted(|rows| Action::RemoveAdditions(AddKind::Implants, rows)),
        AddKind::Boosters => targeted(|rows| Action::RemoveAdditions(AddKind::Boosters, rows)),
        AddKind::Cargo => targeted(|rows| Action::RemoveAdditions(AddKind::Cargo, rows)),
    }));
    if matches!(kind, AddKind::Drones | AddKind::Cargo) {
        let label = if kind == AddKind::Drones {
            "Change Drone Quantity"
        } else {
            "Change Selection Quantity"
        };
        menu = menu.item(entry(IconName::Settings2, label).on_click(on_efa(
            this,
            move |g, _, window, cx| {
                let targets = g.kind_targets(kind, n);
                Efa::open_value_dialog("New Amount", amount.to_string(), window, cx, move |n| {
                    Action::SetAmount(kind, targets.clone(), n)
                });
            },
        )));
    }
    if kind == AddKind::Drones && amount > 1 {
        menu = menu.item(entry(IconName::Minus, "Split Drone Stack").on_click(on_efa(
            this,
            move |_, _, window, cx| {
                Efa::open_value_dialog(
                    "Split Off",
                    (amount / 2).to_string(),
                    window,
                    cx,
                    move |n| Action::SplitDrones(i, n),
                );
            },
        )));
    }
    let variations = catalog.variations_of(type_id);
    if variations.len() > 1 && super::hub::shown_menus(window, cx).variations {
        let entries: Vec<(TypeId, String)> =
            variations.iter().map(|&v| (v, catalog.name(v))).collect();
        let (this, loaded) = (this.clone(), Rc::clone(loaded));
        menu = menu.submenu_with_element(
            "Variations",
            icon_label(IconName::Replace, "Variations"),
            window,
            cx,
            move |menu, window, _| {
                entries.iter().fold(
                    menu.scrollable(true)
                        .max_h(crate::ui::widgets::menu_max_h(window, MENU_MAX_H)),
                    |menu, &(v, ref name)| {
                        menu.item(
                            item_entry(&loaded, v, name.clone())
                                .checked(v == type_id)
                                .on_click(on_efa(&this, move |g, _, _, cx| {
                                    let targets = g.kind_targets(kind, n);
                                    g.apply(Action::SwapAdditions(kind, targets, v), cx);
                                })),
                        )
                    },
                )
            },
        );
    }
    if kind == AddKind::Drones {
        let target = super::actions::MutaTarget::Drones(i);
        menu = super::mutations::mutation_entries(
            menu,
            this,
            loaded,
            type_id,
            mutation.as_ref(),
            &target,
            window,
            cx,
        );
    }
    if kind == AddKind::Drones
        && let Some(target) = super::characters::stack_target(loaded, market_type)
    {
        menu = super::characters::skills_submenu(menu, this, loaded, target, window, cx);
    }
    if kind == AddKind::Cargo && super::hub::shown_menus(window, cx).cargo_fill {
        menu = menu.item(
            entry(IconName::Inbox, format!("Fill Cargo With {category}")).on_click(on_efa(
                this,
                move |g, _, _, cx| {
                    let Some(loaded) = g.loaded() else { return };
                    let room = g.cargo_room_for(&loaded, type_id);
                    if room > 0 {
                        g.apply(Action::AddCargo(type_id, room), cx);
                    }
                },
            )),
        );
    }
    if kind == AddKind::Cargo {
        menu = super::cargo_presets::menu_entries(menu.separator(), this, window, cx);
    }
    misc_entries(menu.separator(), this, loaded, kind, Some(n), window, cx)
}

/// pyfa's *`ItemMisc` entries: copy the selection or the whole tab, paste into it.
fn misc_entries(
    menu: PopupMenu,
    this: &WeakEntity<Efa>,
    loaded: &Rc<Loaded>,
    kind: AddKind,
    clicked: Option<usize>,
    window: &Window,
    cx: &App,
) -> PopupMenu {
    if !super::hub::shown_menus(window, cx).additions_copy_paste {
        return menu;
    }
    let noun = kind.noun();
    let has_rows = this
        .upgrade()
        .and_then(|g| g.read(cx).fit().map(|f| !kind.rows(f).is_empty()))
        .unwrap_or(false);
    let can_paste = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .is_some_and(|text| !text.trim().is_empty());
    let mut menu = menu;
    if let Some(n) = clicked {
        let loaded = Rc::clone(loaded);
        menu = menu.item(
            entry(IconName::Copy, format!("Copy Selected {noun}")).on_click(on_efa(
                this,
                move |g, _, _, cx| {
                    let picked = g.kind_targets(kind, n);
                    let Some(fit) = g.fit() else { return };
                    let text = copy_text(&loaded.catalog, fit, kind, &picked);
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                },
            )),
        );
    }
    if has_rows {
        let loaded = Rc::clone(loaded);
        menu = menu.item(
            entry(IconName::Copy, format!("Copy All {noun}")).on_click(on_efa(
                this,
                move |g, _, _, cx| {
                    let Some(fit) = g.fit() else { return };
                    let all: Vec<usize> = (0..kind.rows(fit).len()).collect();
                    let text = copy_text(&loaded.catalog, fit, kind, &all);
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                },
            )),
        );
    }
    if can_paste {
        let loaded = Rc::clone(loaded);
        menu = menu.item(
            entry(IconName::FileText, format!("Paste {noun}")).on_click(on_efa(
                this,
                move |g, _, _, cx| {
                    let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                        return;
                    };
                    if kind == AddKind::Drones {
                        let stacks = crate::port::eft::parse_drones(&loaded.catalog, &text);
                        if !stacks.is_empty() {
                            g.apply(Action::AddDroneStacks(stacks), cx);
                        }
                        return;
                    }
                    let items = parse_lines(&loaded.catalog, kind, &text);
                    if !items.is_empty() {
                        g.apply(Action::AddAdditions(kind, items), cx);
                    }
                },
            )),
        );
    }
    menu
}
