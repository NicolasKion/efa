//! The fitting view from the keyboard: a row the keys are on, moved with J/K or the arrows,
//! and single keys for what is done to modules most: state, heat, charge, variation, remove.
//! Enter lists everything the row offers in the universal search, each with its key.
//!
//! No key here needs a bracket or a slash, which sit behind `AltGr` on many keyboards.

use gpui_kit::{ClickEvent, Context, KeyDownEvent, Window};

use super::{Row, fitting_rows};
use crate::{
    data::{Catalog, Slot, TypeId},
    engine::FitItem,
    fit::ModuleState,
    market::charges::{ChargeMenu, compatible_charges, structure_charges},
    ui::{Action, Efa, RowRef, Scope, item_stats::StatsOf},
};

/// Which variation of a module, or which charge, a key asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// The one after the current, or before it.
    Step {
        forward: bool,
    },
    /// The last of the list, or the first.
    Edge {
        last: bool,
    },
    Type(TypeId),
}

/// What a key in the fitting view, or an entry of a row's action list, does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKey {
    /// One row down or up. With `extend` the selection grows to it.
    Move {
        forward: bool,
        extend: bool,
    },
    /// To the last row or the first.
    Edge {
        last: bool,
        extend: bool,
    },
    /// To the first row of the next rack or the one before.
    Rack {
        forward: bool,
    },
    /// Move the module a position down or up its rack.
    Carry {
        forward: bool,
    },
    /// The state click: the next state.
    State,
    /// Offline, or back online from it.
    Offline,
    Overheat,
    /// Swap for another variation, ordered by meta level.
    Variation(Pick),
    /// Another kind of charge: the next damage type of a missile, the next range of a
    /// turret's ammo, keeping the grade where the other kind has it.
    ChargeKind {
        forward: bool,
    },
    /// The same kind of charge a grade up or down, as from tech one to faction.
    ChargeGrade {
        forward: bool,
    },
    /// The charge with the most damage.
    ChargeMostDamage,
    /// Load this charge, or none.
    Charge(Option<TypeId>),
    Remove,
    /// Select every module of the row's type.
    Similar,
    /// Fill the rack with copies of the row.
    Fill,
    /// List everything the row offers.
    Actions,
    Info,
    SelectAll,
    Clear,
}

impl RowKey {
    /// The key `event` is in the fitting view, if any.
    pub fn of(event: &KeyDownEvent) -> Option<Self> {
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        if m.platform || m.function {
            return None;
        }
        // A capital letter is the letter with Shift, however the platform reports it.
        let shift = m.shift
            || (keystroke.key.chars().count() == 1
                && keystroke.key.chars().all(char::is_uppercase));
        let key = keystroke.key.to_lowercase();
        if m.control {
            return (key == "a" && !m.alt && !shift).then_some(Self::SelectAll);
        }
        if m.alt {
            // Alt alone moves the keys between panes.
            if !shift {
                return None;
            }
            return match key.as_str() {
                "j" | "down" => Some(Self::Carry { forward: true }),
                "k" | "up" => Some(Self::Carry { forward: false }),
                _ => None,
            };
        }
        Some(match key.as_str() {
            "j" | "down" => Self::Move {
                forward: true,
                extend: shift,
            },
            "k" | "up" => Self::Move {
                forward: false,
                extend: shift,
            },
            "g" => Self::Edge {
                last: shift,
                extend: false,
            },
            "home" => Self::Edge {
                last: false,
                extend: shift,
            },
            "end" => Self::Edge {
                last: true,
                extend: shift,
            },
            "tab" | "pagedown" if !shift => Self::Rack { forward: true },
            "tab" | "pageup" => Self::Rack { forward: false },
            "space" | " " => Self::State,
            "o" => Self::Offline,
            "t" => Self::Overheat,
            "l" | "right" if shift => Self::Variation(Pick::Edge { last: true }),
            "l" | "right" | "+" | "=" => Self::Variation(Pick::Step { forward: true }),
            "h" | "left" if shift => Self::Variation(Pick::Edge { last: false }),
            "h" | "left" | "-" => Self::Variation(Pick::Step { forward: false }),
            "n" if shift => Self::ChargeGrade { forward: true },
            "p" if shift => Self::ChargeGrade { forward: false },
            "n" => Self::ChargeKind { forward: true },
            "p" => Self::ChargeKind { forward: false },
            "d" => Self::ChargeMostDamage,
            "u" => Self::Charge(None),
            "x" | "delete" | "backspace" => Self::Remove,
            "a" => Self::Similar,
            "f" => Self::Fill,
            "enter" | "m" => Self::Actions,
            "i" => Self::Info,
            "escape" => Self::Clear,
            _ => return None,
        })
    }

    /// The key as the action list shows it, for what has one worth showing.
    pub const fn hint(self) -> Option<&'static str> {
        Some(match self {
            Self::State => "Space",
            Self::Offline => "O",
            Self::Overheat => "T",
            Self::Variation(Pick::Step { forward: true }) => "L",
            Self::Variation(Pick::Step { forward: false }) => "H",
            Self::Variation(Pick::Edge { last: true }) => "Shift+L",
            Self::Variation(Pick::Edge { last: false }) => "Shift+H",
            Self::ChargeKind { forward: true } => "N",
            Self::ChargeKind { forward: false } => "P",
            Self::ChargeGrade { forward: true } => "Shift+N",
            Self::ChargeGrade { forward: false } => "Shift+P",
            Self::ChargeMostDamage => "D",
            Self::Charge(None) => "U",
            Self::Remove => "X",
            Self::Similar => "A",
            Self::Fill => "F",
            Self::Info => "I",
            Self::Carry { forward: true } => "Alt+Shift+J",
            Self::Carry { forward: false } => "Alt+Shift+K",
            _ => return None,
        })
    }
}

/// The charges a module takes, kind by kind, each kind from its lowest grade to its highest:
/// a turret's by range from long to short, a launcher's by damage type. Anything else has
/// one charge per kind.
pub fn charge_kinds(catalog: &Catalog, module: TypeId) -> Vec<Vec<TypeId>> {
    let Some(t) = catalog.get(module) else {
        return Vec::new();
    };
    let charges = compatible_charges(catalog, module);
    match structure_charges(catalog, t, &charges) {
        ChargeMenu::Turret(families) => families,
        ChargeMenu::Missile(by_type) => by_type.into_iter().map(|(_, c)| c).collect(),
        ChargeMenu::Flat(list) => list.into_iter().map(|c| vec![c]).collect(),
    }
}

/// The charge `key` asks for on a module holding `loaded`. None when there is none that way.
fn charge_for(
    catalog: &Catalog,
    kinds: &[Vec<TypeId>],
    loaded: Option<TypeId>,
    key: RowKey,
) -> Option<TypeId> {
    let at = loaded.and_then(|charge| {
        kinds
            .iter()
            .enumerate()
            .find_map(|(k, kind)| Some((k, kind.iter().position(|&c| c == charge)?)))
    });
    match key {
        RowKey::ChargeKind { forward } => {
            let (kind, grade) = match at {
                Some((k, grade)) => (step(k, forward, kinds.len())?, grade),
                None if forward => (0, 0),
                None => (kinds.len().checked_sub(1)?, 0),
            };
            let kind = kinds.get(kind)?;
            kind.get(grade).or(kind.last()).copied()
        }
        RowKey::ChargeGrade { forward } => {
            let (k, grade) = at?;
            kinds[k].get(step(grade, forward, kinds[k].len())?).copied()
        }
        RowKey::ChargeMostDamage => {
            let damage = |c: TypeId| catalog.get(c).map_or(0.0, |t| t.damage.iter().sum::<f64>());
            let mut best: Option<(TypeId, f64)> = None;
            for &charge in kinds.iter().flatten() {
                let dealt = damage(charge);
                if dealt > best.map_or(0.0, |(_, most)| most) {
                    best = Some((charge, dealt));
                }
            }
            best.map(|(charge, _)| charge)
        }
        _ => None,
    }
}

/// The position after `at` or before it in a list of `len`. None past either end.
fn step(at: usize, forward: bool, len: usize) -> Option<usize> {
    let to = if forward {
        at.checked_add(1)?
    } else {
        at.checked_sub(1)?
    };
    (to < len).then_some(to)
}

/// The rack a row is in.
const fn rack_of(row: RowRef) -> Slot {
    match row {
        RowRef::Module(slot, _) => slot,
        RowRef::Rig(_) => Slot::Rig,
        RowRef::Subsystem(_) => Slot::Subsystem,
    }
}

/// Where the keys can be: on a fitted row or on an empty slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    Item(RowRef),
    Empty(Slot, usize),
}

impl Spot {
    const fn rack(self) -> Slot {
        match self {
            Self::Item(row) => rack_of(row),
            Self::Empty(slot, _) => slot,
        }
    }

    fn is(self, row: Row) -> bool {
        match row {
            Row::Item(item) => self == Self::Item(item),
            Row::Empty(slot, pos) => self == Self::Empty(slot, pos),
            _ => false,
        }
    }
}

impl Efa {
    /// The row the keys are on, when it still holds something.
    pub(in crate::ui) fn key_row(&self) -> Option<RowRef> {
        let row = self.selection.cursor()?;
        self.row_type(row).map(|_| row)
    }

    /// Every place the keys can be, top to bottom.
    fn spots(&self) -> Vec<Spot> {
        let (Some(fit), Some(stats)) = (self.fit(), self.stats.as_ref()) else {
            return Vec::new();
        };
        fitting_rows(fit, stats, self.rack_style())
            .into_iter()
            .filter_map(|row| match row {
                Row::Item(item) => Some(Spot::Item(item)),
                Row::Empty(slot, pos) => Some(Spot::Empty(slot, pos)),
                _ => None,
            })
            .collect()
    }

    /// Where the keys are: the row they are on, or the empty slot they were moved to while
    /// nothing is selected.
    pub(in crate::ui) fn key_spot(&self) -> Option<Spot> {
        if let Some(row) = self.key_row() {
            return Some(Spot::Item(row));
        }
        let (rack, pos) = self.empty_spot.filter(|_| self.selection.is_empty())?;
        let empty = Spot::Empty(rack, pos);
        self.spots().contains(&empty).then_some(empty)
    }

    /// Put the keys on the module just placed at a rack position, if it is there.
    pub(in crate::ui) fn keys_onto(&mut self, slot: Slot, pos: usize, cx: &mut Context<Self>) {
        let row = match slot {
            Slot::Rig => RowRef::Rig(pos),
            Slot::Subsystem => return,
            Slot::High | Slot::Mid | Slot::Low | Slot::Service => RowRef::Module(slot, pos),
        };
        if self.row_type(row).is_some() {
            self.key_spot_to(Some(Spot::Item(row)), false, cx);
        }
    }

    /// A key pressed in the fitting view, or in the window with nothing else focused.
    pub(in crate::ui) fn fitting_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = RowKey::of(event) else { return };
        if self.fit().is_none_or(|fit| fit.ship.is_none()) {
            return;
        }
        self.row_key(key, window, cx);
        cx.stop_propagation();
    }

    /// Do what a key, or the entry of a row's action list standing for it, asks.
    pub(in crate::ui) fn row_key(
        &mut self,
        key: RowKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match key {
            RowKey::Move { forward, extend } => {
                let spots = self.spots();
                let to = match self
                    .key_spot()
                    .and_then(|s| spots.iter().position(|&o| o == s))
                {
                    Some(at) => step(at, forward, spots.len()).unwrap_or(at),
                    None if forward => 0,
                    None => spots.len().saturating_sub(1),
                };
                self.key_spot_to(spots.get(to).copied(), extend, cx);
            }
            RowKey::Edge { last, extend } => {
                let spots = self.spots();
                let to = if last { spots.last() } else { spots.first() };
                self.key_spot_to(to.copied(), extend, cx);
            }
            RowKey::Rack { forward } => {
                let to = self.rack_start(forward);
                self.key_spot_to(to, false, cx);
            }
            RowKey::SelectAll => {
                self.selection.select_all(self.row_order());
                cx.notify();
            }
            RowKey::Clear => {
                self.selection.clear();
                self.empty_spot = None;
                cx.notify();
            }
            RowKey::Remove => {
                if self.selection.is_empty() {
                    return;
                }
                let rows = self.selection.take();
                let spots = self.spots();
                let at = rows
                    .iter()
                    .filter_map(|&r| spots.iter().position(|&s| s == Spot::Item(r)))
                    .min();
                self.apply(Action::Remove(rows), cx);
                // The keys stay where the first removed row was, now an empty slot.
                let spots = self.spots();
                let next = at.and_then(|at| spots.get(at).or(spots.last())).copied();
                self.key_spot_to(next, false, cx);
            }
            _ => match self.key_spot() {
                Some(Spot::Item(row)) => self.row_key_on(row, key, window, cx),
                Some(Spot::Empty(slot, pos)) if key == RowKey::Actions => {
                    self.open_slot_search(slot, pos, window, cx);
                }
                _ => {}
            },
        }
    }

    /// The keys that act on the row they are on.
    fn row_key_on(
        &mut self,
        row: RowRef,
        key: RowKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(loaded) = self.loaded() else { return };
        let catalog = &loaded.catalog;
        let Some(type_id) = self.row_type(row) else {
            return;
        };
        let module = match row {
            RowRef::Module(slot, i) => self
                .fit()
                .and_then(|fit| fit.rack(slot).get(i)?.as_ref())
                .map(|m| (m.state, m.charge)),
            RowRef::Rig(_) | RowRef::Subsystem(_) => None,
        };
        match (key, row) {
            (RowKey::State | RowKey::Offline, RowRef::Module(slot, i)) => {
                let offline = key == RowKey::Offline
                    && module.is_some_and(|(state, _)| state != ModuleState::Offline);
                let others = self.targets(row, Scope::Selection);
                self.apply(
                    Action::CycleState {
                        main: (slot, i),
                        others,
                        offline,
                    },
                    cx,
                );
            }
            (RowKey::State | RowKey::Offline, RowRef::Rig(i)) => {
                let others = self
                    .targets(row, Scope::Selection)
                    .into_iter()
                    .filter_map(|r| match r {
                        RowRef::Rig(j) => Some(j),
                        _ => None,
                    })
                    .collect();
                self.apply(Action::ToggleRigs(i, others), cx);
            }
            (RowKey::Overheat, RowRef::Module(slot, i)) => {
                if catalog.get(type_id).is_some_and(|t| t.overloadable) {
                    let others = self.targets(row, Scope::Selection);
                    self.apply(
                        Action::ToggleOverheat {
                            main: (slot, i),
                            others,
                        },
                        cx,
                    );
                }
            }
            (RowKey::Variation(pick), _) => {
                let variations = catalog.variations_of(type_id);
                let to = match pick {
                    Pick::Type(id) => Some(id),
                    Pick::Edge { last: true } => variations.last().copied(),
                    Pick::Edge { last: false } => variations.first().copied(),
                    Pick::Step { forward } => variations
                        .iter()
                        .position(|&v| v == type_id)
                        .and_then(|at| step(at, forward, variations.len()))
                        .map(|to| variations[to]),
                };
                if let Some(to) = to.filter(|&to| to != type_id) {
                    let rows = self.targets(row, Scope::Selection);
                    self.apply(Action::SwapType(rows, to), cx);
                }
            }
            (
                RowKey::ChargeKind { .. } | RowKey::ChargeGrade { .. } | RowKey::ChargeMostDamage,
                RowRef::Module(..),
            ) => {
                let kinds = charge_kinds(catalog, type_id);
                let loaded_charge = module.and_then(|(_, charge)| charge);
                if let Some(charge) = charge_for(catalog, &kinds, loaded_charge, key)
                    && Some(charge) != loaded_charge
                {
                    self.load_charge(row, Some(charge), cx);
                }
            }
            (RowKey::Charge(charge), RowRef::Module(..)) => {
                if module.is_some_and(|(_, loaded)| loaded != charge) {
                    self.load_charge(row, charge, cx);
                }
            }
            (RowKey::Similar, _) => {
                let rows = self.targets(row, Scope::Similar);
                self.selection.select_all(rows);
                cx.notify();
            }
            (RowKey::Fill, _) => {
                let action = match row {
                    RowRef::Module(slot, i) => Action::FillClone(slot, i),
                    RowRef::Rig(_) => Action::FitCopies(Slot::Rig, type_id, None),
                    RowRef::Subsystem(_) => return,
                };
                self.apply(action, cx);
            }
            (RowKey::Carry { forward }, RowRef::Module(..) | RowRef::Rig(_)) => {
                let (RowRef::Module(_, i) | RowRef::Rig(i) | RowRef::Subsystem(i)) = row;
                let slot = rack_of(row);
                let positions = self
                    .stats
                    .as_ref()
                    .and_then(|stats| stats.slots(slot).total)
                    .unwrap_or(0) as usize;
                let Some(j) = step(i, forward, positions) else {
                    return;
                };
                let to = match row {
                    RowRef::Module(slot, _) => RowRef::Module(slot, j),
                    _ => RowRef::Rig(j),
                };
                self.apply(Action::Swap(row, to), cx);
                self.key_spot_to(Some(Spot::Item(to)), false, cx);
            }
            (RowKey::Info, _) => {
                let item = match row {
                    RowRef::Module(slot, i) => FitItem::Module(slot, i),
                    RowRef::Rig(i) => FitItem::Rig(i),
                    RowRef::Subsystem(i) => FitItem::Subsystem(i),
                };
                self.show_stats(StatsOf::Fitted(item), &ClickEvent::default(), window, cx);
            }
            (RowKey::Actions, _) => self.open_row_actions(row, window, cx),
            _ => {}
        }
    }

    /// Load a charge into the row's modules, or into every module of its type when the
    /// "Change charge in all modules of the same type" preference says so, as the menu does.
    fn load_charge(&mut self, row: RowRef, charge: Option<TypeId>, cx: &mut Context<Self>) {
        let scope = if self.saved.settings.preferences.general.ammo_change_all {
            Scope::Similar
        } else {
            Scope::Selection
        };
        let rows = self.targets(row, scope);
        self.apply(Action::SetCharge(rows, charge), cx);
    }

    /// The first place of the rack after the one the keys are in, or of the one before it.
    fn rack_start(&self, forward: bool) -> Option<Spot> {
        let spots = self.spots();
        let Some(spot) = self.key_spot() else {
            return if forward { spots.first() } else { spots.last() }.copied();
        };
        let mut starts: Vec<Spot> = Vec::new();
        for &s in &spots {
            if starts.last().is_none_or(|&last| last.rack() != s.rack()) {
                starts.push(s);
            }
        }
        let at = starts.iter().position(|&s| s.rack() == spot.rack())?;
        let to = step(at, forward, starts.len()).unwrap_or(at);
        starts.get(to).copied()
    }

    /// Put the keys on `spot` and scroll it into view. A row becomes the selection, or with
    /// `extend` its far end; an empty slot leaves nothing selected.
    fn key_spot_to(&mut self, spot: Option<Spot>, extend: bool, cx: &mut Context<Self>) {
        let Some(spot) = spot else {
            cx.notify();
            return;
        };
        match spot {
            Spot::Item(row) => {
                let order = self.row_order();
                self.selection.move_to(row, extend, &order);
                self.empty_spot = None;
            }
            Spot::Empty(rack, pos) => {
                self.selection.clear();
                self.empty_spot = Some((rack, pos));
            }
        }
        if let (Some(fit), Some(stats)) = (self.fit(), self.stats.as_ref())
            && let Some(n) = fitting_rows(fit, stats, self.rack_style())
                .iter()
                .position(|&row| spot.is(row))
        {
            self.fitting_scroll.scroll_to_item(n);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Keystroke;

    fn key(text: &'static str) -> Option<RowKey> {
        RowKey::of(&KeyDownEvent {
            keystroke: Keystroke::parse(text).unwrap(),
            is_held: false,
            prefer_character_input: false,
        })
    }

    #[test]
    fn letters_and_arrows_mean_the_same() {
        assert_eq!(key("j"), key("down"));
        assert_eq!(key("shift-k"), key("shift-up"));
        assert_eq!(
            key("l"),
            Some(RowKey::Variation(Pick::Step { forward: true }))
        );
        assert_eq!(
            key("shift-h"),
            Some(RowKey::Variation(Pick::Edge { last: false }))
        );
        assert_eq!(key("alt-shift-j"), Some(RowKey::Carry { forward: true }));
        assert_eq!(key("alt-j"), None);
        assert_eq!(key("ctrl-a"), Some(RowKey::SelectAll));
        assert_eq!(key("ctrl-j"), None);
    }

    #[test]
    fn charges_step_by_kind_and_by_grade() {
        let catalog = Catalog::default();
        // Two kinds of three grades and one of a single grade.
        let kinds = vec![vec![1, 2, 3], vec![4, 5, 6], vec![7]];
        let pick = |loaded, key| charge_for(&catalog, &kinds, loaded, key);
        let kind = |forward| RowKey::ChargeKind { forward };
        let grade = |forward| RowKey::ChargeGrade { forward };
        assert_eq!(pick(None, kind(true)), Some(1));
        assert_eq!(pick(None, kind(false)), Some(7));
        // The grade is kept where the next kind has it.
        assert_eq!(pick(Some(2), kind(true)), Some(5));
        assert_eq!(pick(Some(6), kind(true)), Some(7));
        assert_eq!(pick(Some(7), kind(true)), None);
        assert_eq!(pick(Some(5), kind(false)), Some(2));
        assert_eq!(pick(Some(2), grade(true)), Some(3));
        assert_eq!(pick(Some(3), grade(true)), None);
        assert_eq!(pick(Some(4), grade(false)), None);
        assert_eq!(pick(None, grade(true)), None);
    }
}
