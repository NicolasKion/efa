//! The damage section's controls column: goal, slots, contracts, module kinds, budgets and the
//! search button.

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::component::{
    ActiveTheme, Icon as UiIcon, IconName, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::Input,
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, div, prelude::FluentBuilder,
};

use super::{DamageSection, Waiting};
use crate::ui::wizard::{field, fieldset, join_and, muted, notice};
use crate::{
    ui::widgets::{self, Segment, TipExt, count, segmented},
    wizard::{Budget, SearchGroup, damage::Goal},
};

impl DamageSection {
    pub(super) fn controls(&self, cx: &mut Context<Self>) -> Div {
        let c = self.choices;
        let goals = Goal::ALL
            .into_iter()
            .map(|goal| {
                Segment::new(goal.label(), goal == c.goal).tip(match goal {
                    Goal::Dps => "The most damage per second, weapons and drones together",
                    Goal::Volley => "The most damage in one volley",
                })
            })
            .collect();
        let search = vec![
            field(
                "Goal",
                segmented(
                    "wizard-damage-goal",
                    goals,
                    cx,
                    |this: &mut Self, i, window, cx| {
                        this.change(cx, |c| c.goal = Goal::ALL[i]);
                        this.refocus(window, cx);
                    },
                ),
                cx,
            )
            .into_any_element(),
            field(
                "Slots",
                segmented(
                    "wizard-damage-slots",
                    vec![
                        Segment::new("Refit", c.refit).tip(
                            "Take off the fitted damage modules and rigs, and search their \
                             slots too",
                        ),
                        Segment::new("Free only", !c.refit)
                            .tip("Keep what is fitted and search only the free slots"),
                    ],
                    cx,
                    |this: &mut Self, i, window, cx| {
                        this.change(cx, |c| c.refit = i == 0);
                        this.refocus(window, cx);
                    },
                ),
                cx,
            )
            .into_any_element(),
        ];
        v_flex()
            .gap_2()
            .child(fieldset("Goal", search, cx))
            .child(fieldset(
                "Modules",
                vec![self.kinds(cx), self.contracts(cx)],
                cx,
            ))
            .child(fieldset(
                "Limits",
                vec![
                    self.budget(false, cx).into_any_element(),
                    self.budget(true, cx).into_any_element(),
                    self.limit(false, cx).into_any_element(),
                    self.limit(true, cx).into_any_element(),
                ],
                cx,
            ))
    }

    /// Whether the search looks at abyssal modules on contracts.
    fn contracts(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        div()
            .id("wizard-damage-abyssals-tip")
            .pt_0p5()
            .child(
                Checkbox::new("wizard-damage-abyssals")
                    .small()
                    .label("Abyssal modules")
                    .checked(self.choices.abyssals)
                    .on_click(move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.change(cx, |c| c.abyssals = !c.abyssals);
                            this.refocus(window, cx);
                        });
                    }),
            )
            .tip(
                "Also try abyssal modules that are for sale on contracts right now, as \
                 MutaMarket lists them: each is one module, at what its contract asks. Set a \
                 budget to keep the officer rolls out. A switches it",
            )
            .into_any_element()
    }

    /// What the search may use, as checkboxes in two columns.
    fn kinds(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.weak_entity();
        let boxes = SearchGroup::ALL.into_iter().map(|g| {
            let this = this.clone();
            Checkbox::new(SharedString::from(format!("wizard-damage-kind-{g:?}")))
                .small()
                .label(g.label())
                .checked(self.choices.search_tiers.has(g))
                .on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.change(cx, |c| c.search_tiers.toggle(g));
                        this.refocus(window, cx);
                    });
                })
        });
        div()
            .grid()
            .grid_cols(2)
            .gap_x_2()
            .gap_y_1()
            .pt_0p5()
            .children(boxes)
            .into_any_element()
    }

    /// One budget on one line: a field in ISK, with the presets in a menu beside it.
    fn budget(&self, total: bool, cx: &mut Context<Self>) -> Div {
        let (field_state, presets, current, title) = if total {
            (
                self.budget_total.clone(),
                Budget::TOTAL,
                self.choices.budget.total,
                "Total ISK",
            )
        } else {
            (
                self.budget_each.clone(),
                Budget::EACH,
                self.choices.budget.each,
                "ISK each",
            )
        };
        let this = cx.weak_entity();
        let input = field_state.clone();
        let menu = Button::new(SharedString::from(format!(
            "wizard-damage-budget-presets-{total}"
        )))
        .ghost()
        .xsmall()
        .tab_stop(false)
        .icon(IconName::ChevronDown)
        .tooltip("Presets")
        .dropdown_menu(move |mut menu, _, _| {
            for preset in presets {
                let (this, field_state) = (this.clone(), field_state.clone());
                menu = menu.item(
                    PopupMenuItem::new(Budget::label(preset))
                        .checked(preset == current)
                        .on_click(move |_, window, cx| {
                            let text = preset.map_or_else(String::new, |p| Budget::label(Some(p)));
                            field_state.update(cx, |f, cx| f.set_value(text, window, cx));
                            let _ = this.update(cx, |this, cx| {
                                this.change(cx, |c| {
                                    if total {
                                        c.budget.total = preset;
                                    } else {
                                        c.budget.each = preset;
                                    }
                                });
                            });
                        }),
                );
            }
            menu
        });
        field(
            title,
            h_flex()
                .gap_0p5()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&input).xsmall().suffix(muted("ISK", cx).pr_1())),
                )
                .child(menu),
            cx,
        )
    }

    /// How much CPU or powergrid the search may use, on one line: empty for what the ship has,
    /// "Ignore" for no limit, or an amount for the whole fit.
    fn limit(&self, power: bool, cx: &mut Context<Self>) -> Div {
        use crate::wizard::Limit;
        let (field_state, current, title, unit) = if power {
            (
                self.limit_power.clone(),
                self.choices.limits.powergrid,
                "Powergrid",
                "MW",
            )
        } else {
            (self.limit_cpu.clone(), self.choices.limits.cpu, "CPU", "tf")
        };
        let this = cx.weak_entity();
        let input = field_state.clone();
        let menu = Button::new(SharedString::from(format!(
            "wizard-damage-limit-presets-{power}"
        )))
        .ghost()
        .xsmall()
        .tab_stop(false)
        .icon(IconName::ChevronDown)
        .tooltip("Ship's or ignore")
        .dropdown_menu(move |mut menu, _, _| {
            for (label, preset) in [("Ship's", Limit::Ship), ("Ignore", Limit::Ignored)] {
                let (this, field_state) = (this.clone(), field_state.clone());
                menu = menu.item(
                    PopupMenuItem::new(label)
                        .checked(preset == current)
                        .on_click(move |_, window, cx| {
                            field_state.update(cx, |f, cx| f.set_value(preset.label(), window, cx));
                            let _ = this.update(cx, |this, cx| {
                                this.change(cx, |c| {
                                    if power {
                                        c.limits.powergrid = preset;
                                    } else {
                                        c.limits.cpu = preset;
                                    }
                                });
                            });
                        }),
                );
            }
            menu
        });
        let suffix = if matches!(current, Limit::Fixed(_)) {
            unit
        } else {
            ""
        };
        field(
            title,
            h_flex()
                .id(SharedString::from(format!("wizard-damage-limit-{power}")))
                .gap_0p5()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&input).xsmall().suffix(muted(suffix, cx).pr_1())),
                )
                .child(menu)
                .tip(
                    "Empty counts what the ship has. \"Ignore\" lets sets through however much \
                     they take. An amount is the most the whole fit may use, whatever the ship has",
                ),
            cx,
        )
    }

    /// The search button, or its progress while it runs, and what it covers.
    pub(super) fn search_block(&self, cx: &mut Context<Self>) -> Div {
        let palette = self.shared.palette;
        let cancel = Button::new("wizard-damage-cancel")
            .xsmall()
            .ghost()
            .tab_stop(false)
            .icon(AssetIcon::X)
            .label("Cancel")
            .tooltip("Escape")
            .on_click(cx.listener(|this, _, window, cx| {
                this.cancel_search(cx);
                this.refocus(window, cx);
            }));
        let theme = cx.theme();
        let mut block = v_flex().gap_1p5();
        if let Some(search) = &self.search {
            let fraction = search.progress.fraction();
            block = block.child(
                v_flex()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                UiIcon::new(AssetIcon::LoaderCircle)
                                    .small()
                                    .text_color(theme.primary),
                            )
                            .child(div().flex_1().child("Searching"))
                            .child(cancel),
                    )
                    .child(
                        widgets::gauge(
                            f64::from(fraction),
                            palette.accent,
                            format!("{:.0}%", fraction * 100.0),
                            0.,
                        )
                        .w_full(),
                    ),
            );
        } else {
            let waiting = self.fetching.map(|f| f.1);
            block = block
                .child(
                    Button::new("wizard-damage-find")
                        .small()
                        .w_full()
                        .tab_stop(false)
                        .loading(waiting.is_some())
                        .icon(AssetIcon::Search)
                        .label(match waiting {
                            Some(Waiting::Contracts) => "Asking MutaMarket",
                            Some(Waiting::Prices) => "Fetching prices",
                            None if self.searched.is_some() => "Search again",
                            None => "Find most damage",
                        })
                        .tooltip("F")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.find_best(cx);
                            this.refocus(window, cx);
                        })),
                )
                .when(waiting.is_some(), |d| d.child(cancel));
        }
        let text = self
            .note
            .clone()
            .unwrap_or_else(|| self.search_text().into());
        let warn = self.note.is_some();
        block.child(if warn {
            notice(AssetIcon::TriangleAlert, palette.yellow, text, cx)
        } else {
            muted(text, cx)
        })
    }

    /// What the search covers, in a sentence.
    fn search_text(&self) -> String {
        let r = self.room;
        let mut room = Vec::new();
        if r.slots > 0 {
            room.push(count(r.slots, "low slot", "low slots"));
        }
        if r.rigs > 0 {
            room.push(count(r.rigs, "rig slot", "rig slots"));
        }
        if room.is_empty() {
            return "No free low slots or rigs.".to_owned();
        }
        let mut off = Vec::new();
        if r.modules_off > 0 {
            off.push(count(r.modules_off, "damage module", "damage modules"));
        }
        if r.rigs_off > 0 {
            off.push(count(r.rigs_off, "damage rig", "damage rigs"));
        }
        let off = if off.is_empty() {
            String::new()
        } else {
            format!(" after taking off {}", join_and(&off))
        };
        format!(
            "Searches {}{off}, for the weapons and drones as they are fitted and loaded.",
            join_and(&room)
        )
    }
}
