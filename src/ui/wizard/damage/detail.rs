//! The picked set: what it changes, the fit with it in the stats sections, its modules, and the
//! footer that fits it.

use std::rc::Rc;

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon as UiIcon, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Div, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, relative,
};

use super::{DamageSection, Picked, goal_number};
use crate::ui::wizard::Target;
use crate::{
    data::{Slot, TypeId},
    fit::mutation::Roll,
    icons::Icon,
    ui::{
        columns,
        stats::{self, SectionKind},
        tooltips,
        widgets::{self, TipExt, empty_state},
    },
    wizard::damage::{Goal, Outcome, Problem},
};

/// What a module line in a preview is to the fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Added,
    Kept,
    Removed,
}

/// One line of the picked set's module list.
#[derive(Debug, Clone)]
pub(super) struct Line {
    rack: Slot,
    mark: Mark,
    type_id: TypeId,
    name: String,
    count: usize,
    /// What one costs: the market's price, or the contract's.
    price: Option<f64>,
    /// An abyssal module off a contract.
    abyssal: Option<Abyssal>,
}

/// What a preview shows of an abyssal module off a contract.
#[derive(Debug, Clone)]
pub(super) struct Abyssal {
    /// The game's ID of the item, which `MutaMarket` knows it by.
    item_id: i64,
    base: TypeId,
    mutaplasmid: TypeId,
    rolls: Vec<Roll>,
}

impl DamageSection {
    /// The racks a set touches as lines: what goes on, what stays and what comes off. Each
    /// abyssal module off a contract has a line of its own.
    pub(super) fn lines(&self, problem: &Problem, outcome: &Outcome) -> Vec<Line> {
        let shared = &self.shared;
        let catalog = &shared.loaded.catalog;
        let fit = &shared.fit;
        let removed = |rack: Slot, at: usize| problem.removed.contains(&(rack, at));
        let mut lines: Vec<Line> = Vec::new();
        let add = |lines: &mut Vec<Line>, rack: Slot, mark: Mark, id: TypeId| match lines
            .iter_mut()
            .find(|l| l.rack == rack && l.mark == mark && l.type_id == id && l.abyssal.is_none())
        {
            Some(line) => line.count += 1,
            None => lines.push(Line {
                rack,
                mark,
                type_id: id,
                name: catalog.name(id),
                count: 1,
                price: self.prices.get(id),
                abyssal: None,
            }),
        };
        for &c in &outcome.picks {
            let candidate = &problem.candidates[c];
            let id = candidate.module.type_id;
            match (&candidate.offer, &candidate.module.mutation) {
                (Some(offer), Some(mutation)) => lines.push(Line {
                    rack: Slot::Low,
                    mark: Mark::Added,
                    type_id: id,
                    name: mutation.full_name(catalog, id),
                    count: 1,
                    price: candidate.price,
                    abyssal: Some(Abyssal {
                        item_id: offer.item_id,
                        base: mutation.base,
                        mutaplasmid: mutation.mutaplasmid,
                        rolls: mutation.rolls(catalog),
                    }),
                }),
                _ => add(&mut lines, Slot::Low, Mark::Added, id),
            }
        }
        for (at, module) in fit.rack(Slot::Low).iter().enumerate() {
            if let Some(module) = module {
                let mark = if removed(Slot::Low, at) {
                    Mark::Removed
                } else {
                    Mark::Kept
                };
                add(&mut lines, Slot::Low, mark, module.type_id);
            }
        }
        for &r in &outcome.rigs {
            add(&mut lines, Slot::Rig, Mark::Added, problem.rigs[r].type_id);
        }
        for (at, rig) in fit.rigs.iter().enumerate() {
            if let Some(rig) = *rig {
                let mark = if removed(Slot::Rig, at) {
                    Mark::Removed
                } else {
                    Mark::Kept
                };
                add(&mut lines, Slot::Rig, mark, rig);
            }
        }
        net(&lines)
    }

    /// The picked set: what it changes against the fit as it is, then the fit with it in the
    /// main window's firepower and resources sections, then its modules: under them in a
    /// `column`, else beside them.
    pub(super) fn detail(&self, column: bool, cx: &App) -> Div {
        let (Some(picked), Some(i)) = (&self.after, self.selected) else {
            return empty_state(
                AssetIcon::MousePointerClick,
                "No set picked",
                "Pick a result to see the fit with it.",
                cx,
            );
        };
        let shared = &self.shared;
        let pane = stats::Pane::plain(
            &shared.loaded,
            &picked.stats,
            &picked.fit,
            shared.palette,
            &self.prices,
        );
        let sections = stats::render_sections(
            &pane,
            &[SectionKind::Firepower, SectionKind::Resources],
            None,
            cx,
        );
        let stats = v_flex()
            .gap_2()
            .text_size(px(stats::TEXT_SIZE))
            .child(self.changes(i, picked, cx))
            .children(sections);
        let modules = self.module_list(picked, cx);
        if column {
            v_flex().gap_2().child(stats).child(modules)
        } else {
            h_flex()
                .items_start()
                .flex_wrap()
                .gap_x_4()
                .gap_y_2()
                .child(stats.w(px(stats::PANE_WIDTH)).flex_none())
                .child(modules.flex_1().min_w(px(stats::PANE_WIDTH)))
        }
    }

    /// The picked set's numbers against the fit's now, in a line under its name.
    fn changes(&self, i: usize, picked: &Picked, cx: &App) -> Div {
        let theme = cx.theme();
        let palette = self.shared.palette;
        let rank = self.order().iter().position(|&o| o == i).unwrap_or(i) + 1;
        let (now, after) = (&self.now, &picked.numbers);
        let item = |goal: Goal, label: &'static str| {
            let (before, value) = (now.value(goal), after.value(goal));
            let change = value - before;
            let color = if change.abs() < 0.5 {
                theme.muted_foreground
            } else if change > 0.0 {
                widgets::color(palette.green)
            } else {
                widgets::color(palette.red)
            };
            let percent = if before > 0.0 {
                format!(" ({:+.0}%)", change / before * 100.0)
            } else {
                String::new()
            };
            let tip = SharedString::from(format!(
                "{label}: {} now, {} with this set",
                goal_number(before),
                goal_number(value)
            ));
            h_flex()
                .id(SharedString::from(format!("wizard-damage-change-{goal:?}")))
                .gap_1()
                .child(div().text_color(theme.muted_foreground).child(label))
                .child(
                    div()
                        .text_color(color)
                        .child(format!("{change:+.0}{percent}")),
                )
                .tip(tip)
        };
        let price = self
            .outcomes()
            .get(i)
            .map_or_default(|o| (o.price, o.priced));
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_1()
                    .child(widgets::section_title(format!("Set {rank}")))
                    .child(div().flex_1())
                    .when(price.0 > 0.0, |d| {
                        d.child(format!(
                            "{}{} ISK",
                            if price.1 { "" } else { "~" },
                            widgets::short(price.0)
                        ))
                    }),
            )
            .child(
                h_flex()
                    .pl_1()
                    .flex_wrap()
                    .gap_x_3()
                    .child(item(Goal::Dps, "DPS"))
                    .child(item(Goal::Volley, "Volley")),
            )
    }

    /// The low slots and rigs under the fitting view's rack labels.
    fn module_list(&self, picked: &Picked, cx: &App) -> Div {
        let shared = &self.shared;
        let mut out = v_flex();
        for rack in [Slot::Low, Slot::Rig] {
            let lines: Vec<&Line> = picked.lines.iter().filter(|l| l.rack == rack).collect();
            if lines.is_empty() {
                continue;
            }
            let total = u32::try_from(shared.facts.total(rack)).unwrap_or(u32::MAX);
            out = out
                .child(widgets::band(
                    h_flex()
                        .h(px(widgets::ROW_H))
                        .px_1()
                        .gap_1()
                        .mt_2()
                        .child(widgets::rack_band_label(&shared.loaded, rack, total, cx)),
                    cx,
                ))
                .children(
                    lines
                        .into_iter()
                        .enumerate()
                        .map(|(k, line)| self.module_line(k, line, cx)),
                );
        }
        out
    }

    /// An abyssal module the way the game's own window shows one: the mutaplasmid, the item it
    /// was made from, and each rolled attribute with its icon, its value and how far that is
    /// from the unmutated one, over a bar that grows green to the right towards the best roll
    /// or red to the left towards the worst.
    fn abyssal_card(&self, abyssal: &Abyssal, cx: &App) -> Div {
        let theme = cx.theme();
        let palette = self.shared.palette;
        let loaded = &self.shared.loaded;
        let data = &self.shared.data;
        let catalog = &loaded.catalog;
        let panel = |icon: Option<Icon>| {
            h_flex()
                .gap_2()
                .px_1p5()
                .py_1()
                .bg(theme.secondary)
                .child(match icon {
                    Some(icon) => {
                        widgets::icon_box(catalog, &loaded.icons, icon, 20.).into_any_element()
                    }
                    None => div().size(px(20.)).flex_none().into_any_element(),
                })
        };
        let made_of = [abyssal.mutaplasmid, abyssal.base]
            .map(|id| panel(Some(Icon::Type(id))).child(div().truncate().child(catalog.name(id))));
        let rows = abyssal.rolls.iter().map(|roll| {
            let info = data.attr(roll.attr);
            let unit = info.and_then(|a| data.unit(a));
            let (value, moved, suffix) = shown(unit, roll.value, roll.base);
            let shade = match roll.better() {
                Some(true) => widgets::color(palette.green),
                Some(false) => widgets::color(palette.red),
                None => theme.muted_foreground,
            };
            let name = info
                .and_then(|a| a.display_name.clone())
                .unwrap_or_else(|| roll.name.clone());
            let fraction = roll.fraction() as f32;
            // The bar under the row: from its middle to the right for a better roll, to the
            // left for a worse one.
            let half = |on: bool, right: bool| {
                let part = div().h_full().bg(shade).w(relative(if on {
                    fraction.abs().max(0.02)
                } else {
                    0.0
                }));
                h_flex()
                    .flex_1()
                    .h_full()
                    .when(!right, Styled::flex_row_reverse)
                    .child(part)
            };
            v_flex()
                .bg(theme.secondary)
                .child(
                    panel(info.and_then(|a| a.icon).map(Icon::Id))
                        .bg(gpui_kit::transparent_black())
                        .child(
                            v_flex()
                                .min_w_0()
                                .child(div().truncate().child(name))
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .child(format!("{}{suffix}", number(value)))
                                        .child(div().text_color(shade).child(format!(
                                            "({}{}{suffix})",
                                            if moved >= 0.0 { "+" } else { "" },
                                            number(moved)
                                        ))),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .h(px(3.))
                        .child(half(fraction < 0.0, false))
                        .child(half(fraction > 0.0, true)),
                )
        });
        v_flex()
            .ml(px(columns::STATE_W + 8.))
            .mr_1()
            .mb_1p5()
            .gap(px(2.))
            .text_xs()
            .children(made_of)
            .children(rows)
    }

    /// A module the set puts on, keeps or takes off, as a row of the fitting view. An abyssal
    /// one opens on `MutaMarket` when clicked.
    fn module_line(&self, k: usize, line: &Line, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let palette = self.shared.palette;
        let loaded = &self.shared.loaded;
        let (icon, color, tag) = match line.mark {
            Mark::Added => (IconName::Plus, widgets::color(palette.green), "on"),
            Mark::Kept => (IconName::Check, theme.muted_foreground, "kept"),
            Mark::Removed => (IconName::Minus, widgets::color(palette.red), "off"),
        };
        let (id, price, n) = (line.type_id, line.price, line.count);
        let row = widgets::list_row(
            SharedString::from(format!("wizard-damage-line-{:?}-{k}", line.rack)),
            false,
            cx,
        )
        .child(
            div()
                .w(px(columns::STATE_W))
                .flex_none()
                .flex()
                .items_center()
                .child(UiIcon::new(icon).size(px(15.)).text_color(color)),
        )
        .child(widgets::icon_box(
            &loaded.catalog,
            &loaded.icons,
            Icon::Type(id),
            22.,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(line.mark == Mark::Removed, |d| {
                    d.line_through().text_color(theme.muted_foreground)
                })
                .child(if n > 1 {
                    format!("{n}x {}", line.name)
                } else {
                    line.name.clone()
                }),
        )
        .when(line.abyssal.is_some(), |d| {
            d.child(
                UiIcon::new(AssetIcon::ExternalLink)
                    .xsmall()
                    .text_color(theme.muted_foreground),
            )
        })
        .child(div().flex_none().text_color(theme.muted_foreground).child(
            match (line.mark, price) {
                (Mark::Added, Some(p)) => widgets::short(p * n as f64),
                _ => tag.to_owned(),
            },
        ));
        if let Some(abyssal) = &line.abyssal {
            let url = format!("https://mutamarket.com/modules/{}", abyssal.item_id);
            let row = row
                .cursor_pointer()
                .tip(format!(
                    "On a contract for {} ISK. Click to open it on MutaMarket.",
                    price.map_or_else(|| "?".to_owned(), widgets::short)
                ))
                .on_click(move |_, _, cx| cx.open_url(&url));
            v_flex()
                .child(row)
                .child(self.abyssal_card(abyssal, cx))
                .into_any_element()
        } else {
            let item_tip = Rc::clone(loaded);
            row.tooltip(move |window, cx| tooltips::item_tooltip(&item_tip, id, price, window, cx))
                .into_any_element()
        }
    }

    pub(super) fn footer(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let rank = self
            .selected
            .and_then(|s| self.order().iter().position(|&o| o == s));
        let label = match rank {
            Some(r) if self.after.is_some() => format!("Fit set {}", r + 1),
            _ => "Fit set".to_owned(),
        };
        h_flex()
            .flex_none()
            .justify_end()
            .gap_2()
            .px_2()
            .py_1()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .child(
                Button::new("wizard-damage-apply")
                    .small()
                    .primary()
                    .tab_stop(false)
                    .icon(IconName::Check)
                    .label(label)
                    .tooltip(if self.target == Target::Gone {
                        "The fit was deleted"
                    } else if self.after.is_some() {
                        "Enter: fit this set on the fit, as one undo step"
                    } else {
                        "Find sets and pick one first"
                    })
                    .disabled(!self.can_apply())
                    .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx))),
            )
    }
}

/// The lines with what comes off and goes back on counted as staying.
fn net(lines: &[Line]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for line in lines {
        let opposite = match line.mark {
            Mark::Added => Mark::Removed,
            Mark::Removed => Mark::Added,
            Mark::Kept => Mark::Kept,
        };
        let other = if line.mark == Mark::Kept || line.abyssal.is_some() {
            0
        } else {
            lines
                .iter()
                .find(|l| {
                    l.rack == line.rack
                        && l.type_id == line.type_id
                        && l.mark == opposite
                        && l.abyssal.is_none()
                })
                .map_or(0, |l| l.count)
        };
        let same = line.count.min(other);
        if line.count > same {
            out.push(Line {
                count: line.count - same,
                ..line.clone()
            });
        }
        if line.mark == Mark::Added && same > 0 {
            out.push(Line {
                mark: Mark::Kept,
                count: same,
                ..line.clone()
            });
        }
    }
    out
}

/// A rolled value and how far it is from the unmutated one, both as the game shows the
/// attribute's unit, with what is written after them: milliseconds in seconds, multipliers as
/// percentages.
fn shown(unit: Option<&crate::item_data::UnitInfo>, value: f64, base: f64) -> (f64, f64, String) {
    let convert: fn(f64) -> f64 = match unit.map(|u| u.name.as_str()) {
        Some("Milliseconds") => |v| v / 1000.0,
        Some("Inverse Absolute Percent" | "Inversed Modifier Percent") => |v| (1.0 - v) * 100.0,
        Some("Modifier Percent") => |v| (v - 1.0) * 100.0,
        Some("Absolute Percent") => |v| v * 100.0,
        _ => |v| v,
    };
    let suffix = unit
        .and_then(|u| u.display_name.as_deref())
        .filter(|s| !s.is_empty())
        .map_or_else(String::new, |s| {
            if s == "%" {
                s.to_owned()
            } else {
                format!(" {s}")
            }
        });
    (convert(value), convert(value) - convert(base), suffix)
}

/// A number with two decimals at most, as the game's attribute lines have them.
fn number(value: f64) -> String {
    let text = format!("{value:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}
