//! The subsystem picker over a strategic cruiser's racks: a row per subsystem slot with the
//! subsystems that go into it side by side, each under one icon for what it does. A click fits
//! one in place of the row's other, and hovering shows the fit as it would be with it: the racks
//! and the stats pane are drawn from a copy that has it fitted.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme, h_flex, menu::ContextMenuExt, tooltip::Tooltip, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder,
    px,
};

use crate::{
    data::{Slot, TypeId},
    engine::{CalcOptions, Stats},
    fit::Fit,
    icons::Icon,
    subsystems::{self, Choice, Layout, Quick, Row},
    ui::{
        Action, Efa, Loaded, item_data,
        item_stats::{self, StatsOf, stats_entry},
        widgets::{count, icon_box},
    },
};

/// Room for a row's icon and the name of its subsystem slot.
const LABEL_W: f32 = 92.;
/// Height of a subsystem's card, a little over a fitting row's.
const CARD_H: f32 = 28.;
/// Width of the hover card.
const TIP_W: f32 = 340.;

/// A ship's subsystem rows, as last listed.
pub(in crate::ui) struct Cache {
    ship: TypeId,
    /// Whether the item data was in, which the figures and layouts come from.
    detailed: bool,
    rows: Rc<Vec<Row>>,
}

/// The fit as it would be with the subsystem under the pointer, which the fitting view and
/// the stats pane show while it is there.
pub(in crate::ui) struct Preview {
    id: TypeId,
    pub fit: Fit,
    pub stats: Stats,
}

impl Preview {
    /// The subsystem previewed.
    pub fn id(&self) -> TypeId {
        self.id
    }
}

/// What a card's hover text says.
#[derive(Clone)]
struct Tip {
    id: TypeId,
    /// The subsystem slot it goes into: "Core".
    slot: &'static str,
    /// The slots it gives and what it adds flat out.
    figures: Rc<[Quick]>,
    fitted: bool,
    /// Fitted modules per rack that the layout would have no slot left for.
    cut: Vec<(Slot, usize)>,
}

impl Efa {
    /// The subsystems `ship` takes, by subsystem slot; empty for any other ship. Loads the item
    /// data the first time a ship has some.
    pub(super) fn subsystem_rows(
        &mut self,
        loaded: &Rc<Loaded>,
        ship: TypeId,
        cx: &mut Context<Self>,
    ) -> Rc<Vec<Row>> {
        let cached = self.subsystem_cache.as_ref().filter(|c| c.ship == ship);
        if let Some(cache) = cached
            && (cache.rows.is_empty() || cache.detailed)
        {
            return Rc::clone(&cache.rows);
        }
        let bare = match cached {
            Some(cache) => Rc::clone(&cache.rows),
            None => Rc::new(subsystems::rows(&loaded.catalog, None, ship)),
        };
        // Only ships with subsystems are worth loading the data for.
        let data = if bare.is_empty() {
            None
        } else {
            item_data::hover_data(loaded, cx)
        };
        let rows = match &data {
            Some(data) => Rc::new(subsystems::rows(&loaded.catalog, Some(data), ship)),
            None => bare,
        };
        self.subsystem_cache = Some(Cache {
            ship,
            detailed: data.is_some(),
            rows: Rc::clone(&rows),
        });
        rows
    }

    /// The pointer came onto a subsystem's card or left it: show the fit with it, or the fit
    /// as it is again.
    fn preview_subsystem(&mut self, id: TypeId, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            // Leaving one card may come after entering the next.
            if self.subsystem_preview.as_ref().is_some_and(|p| p.id == id) {
                self.subsystem_preview = None;
                cx.notify();
            }
            return;
        }
        let Some(loaded) = self.loaded() else { return };
        let preview = self.fit().and_then(|fit| {
            let mut fit = fit.clone();
            fit.set_subsystem(&loaded.catalog, id).then_some(fit)
        });
        self.subsystem_preview = preview.map(|fit| {
            let options = CalcOptions {
                factor_reload: self.saved.settings.factor_reload,
                default_spool: Some(self.saved.settings.preferences.engine.default_spool),
            };
            let pilot = self.pilot(&loaded);
            let stats = loaded
                .engine
                .compute_among(&fit, &self.saved.fits, &pilot, options);
            Preview { id, fit, stats }
        });
        cx.notify();
    }

    /// The picker, or nothing for a ship without subsystems. `fit` and `stats` are the fit as
    /// it is, not as previewed.
    pub(super) fn subsystem_picker(
        &self,
        loaded: &Rc<Loaded>,
        rows: &[Row],
        fit: &Fit,
        stats: &Stats,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if rows.is_empty() {
            return None;
        }
        let total =
            |slots: crate::engine::Slots| i32::try_from(slots.total.unwrap_or(0)).unwrap_or(0);
        let before = Layout {
            high: total(stats.high),
            mid: total(stats.mid),
            low: total(stats.low),
            turrets: total(stats.turret),
            launchers: total(stats.launcher),
        };
        let previewed = self.subsystem_preview.as_ref().map(|p| p.id);
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let lines = rows.iter().map(|row| {
            let fitted = row.fitted(&fit.subsystems);
            let out = fitted.map_or_default(|i| row.choices[i].layout);
            let shown = fitted.map_or(row.choices[0].id, |i| row.choices[i].id);
            let cards = row.choices.iter().enumerate().map(|(i, choice)| {
                let after = before.swapped(out, choice.layout);
                let tip = Tip {
                    id: choice.id,
                    slot: row.label,
                    figures: choice.quick.iter().cloned().collect(),
                    fitted: fitted == Some(i),
                    cut: [Slot::High, Slot::Mid, Slot::Low]
                        .into_iter()
                        .filter_map(|slot| {
                            let used = fit.rack(slot).iter().flatten().count();
                            let left = usize::try_from(after.rack(slot)).unwrap_or(0);
                            (used > left).then(|| (slot, used - left))
                        })
                        .collect(),
                };
                // Against the fitted one, which changes nothing itself.
                let change = choice.layout.change_from(out);
                card(
                    loaded,
                    choice,
                    change,
                    tip,
                    previewed == Some(choice.id),
                    cx,
                )
            });
            h_flex()
                .gap_2()
                .child(
                    h_flex()
                        .w(px(LABEL_W))
                        .flex_none()
                        .gap_2()
                        .child(icon_box(
                            &loaded.catalog,
                            &loaded.icons,
                            Icon::Type(shown),
                            20.,
                        ))
                        .child(div().text_xs().text_color(muted).child(row.label)),
                )
                .children(cards)
        });
        Some(
            v_flex()
                .p_2()
                .gap_1p5()
                .border_b_1()
                .border_color(border)
                .children(lines)
                .into_any_element(),
        )
    }
}

/// One subsystem of a row: its icon, its name and the slots and hardpoints fitting it would
/// win and lose against the row's fitted one.
fn card(
    loaded: &Rc<Loaded>,
    choice: &Choice,
    change: Layout,
    tip: Tip,
    previewed: bool,
    cx: &mut Context<Efa>,
) -> AnyElement {
    let theme = cx.theme();
    let fitted = tip.fitted;
    let id = choice.id;
    // What it gives in all, what it adds flat out and its bonuses are in the hover text.
    let (good, bad) = (theme.success, theme.danger);
    let figures = change.figures().map(|(icon, n)| {
        h_flex()
            .flex_none()
            .gap_0p5()
            .text_color(if n > 0 { good } else { bad })
            .child(icon_box(&loaded.catalog, &loaded.icons, icon, 16.))
            .child(format!("{n:+}"))
    });
    let tip_loaded = Rc::clone(loaded);
    let this = cx.weak_entity();
    h_flex()
        .id(SharedString::from(format!("subsystem-{id}")))
        .flex_1()
        .min_w_0()
        .h(px(CARD_H))
        .px_2()
        .gap_2()
        .overflow_hidden()
        .rounded_md()
        .border_1()
        // The fitted one is marked lightly: a tint and a faint edge in the accent color.
        .border_color(if fitted || previewed {
            theme.primary.opacity(0.45)
        } else {
            theme.border
        })
        .when(fitted, |d| d.bg(theme.primary.opacity(0.08)))
        .when(!fitted, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme.table_hover))
        })
        .child(icon_box(&loaded.catalog, &loaded.icons, choice.icon, 16.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(choice.name.clone()),
        )
        // The hover card belongs to the figures: over the name, only the preview shows.
        .child(
            h_flex()
                .id(SharedString::from(format!("subsystem-figures-{id}")))
                .flex_none()
                .h_full()
                .gap_1p5()
                .text_xs()
                .text_color(theme.muted_foreground)
                .children(figures)
                .tooltip(move |window, cx| {
                    let (loaded, tip) = (Rc::clone(&tip_loaded), tip.clone());
                    Tooltip::element(move |_, cx| tip_text(&loaded, &tip, cx)).build(window, cx)
                }),
        )
        .on_hover(cx.listener(move |g, hovered: &bool, _, cx| {
            g.preview_subsystem(id, *hovered, cx);
        }))
        .on_click(cx.listener(move |g, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            window.focus(&g.fitting_focus, cx);
            g.apply(Action::SetSubsystem(id), cx);
        }))
        .context_menu(move |menu, _, _| {
            menu.item(stats_entry(&this, "Subsystem", StatsOf::Type(id)))
        })
        .into_any_element()
}

/// The hover card: what the subsystem is, the slots it gives and what it adds as chips, the
/// modules that would be left without a slot, and its bonuses by section. The slots and stats
/// of the fit with it show in the window while the pointer is there.
fn tip_text(loaded: &Rc<Loaded>, tip: &Tip, cx: &mut App) -> Div {
    let data = item_data::hover_data(loaded, cx);
    let theme = cx.theme();
    let (muted, danger, accent) = (theme.muted_foreground, theme.danger, theme.primary);
    let (chip_bg, border) = (theme.secondary, theme.border);
    let state = if tip.fitted { "fitted" } else { "click to fit" };
    let head = h_flex()
        .gap_2()
        .child(icon_box(
            &loaded.catalog,
            &loaded.icons,
            Icon::Type(tip.id),
            32.,
        ))
        .child(
            v_flex()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(loaded.catalog.name(tip.id)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("{} subsystem, {state}", tip.slot)),
                ),
        );
    let chips = tip.figures.iter().map(|q| {
        h_flex()
            .flex_none()
            .gap_1()
            .px_1p5()
            .py_0p5()
            .rounded_md()
            .bg(chip_bg)
            .text_xs()
            .child(icon_box(&loaded.catalog, &loaded.icons, q.icon, 16.))
            .child(q.text.clone())
    });
    let cut = tip.cut.iter().map(|&(slot, n)| {
        let rack = match slot {
            Slot::High => "high",
            Slot::Mid => "med",
            _ => "low",
        };
        let modules = count(n, "module", "modules");
        div()
            .text_xs()
            .text_color(danger)
            .child(format!("{modules} too many for the {rack} slots"))
    });
    let section = |title: String, bonuses: &[crate::item_data::Bonus]| {
        v_flex()
            .gap_0p5()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child(title),
            )
            .children(bonuses.iter().map(|bonus| {
                h_flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .w(px(40.))
                            .flex_none()
                            .text_right()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accent)
                            .child(
                                bonus
                                    .number
                                    .clone()
                                    .unwrap_or_else(|| "\u{2022}".to_owned()),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(item_stats::bonus_text(bonus)),
                    )
            }))
    };
    // The misc bonuses only spell out the chips.
    let traits = data
        .as_ref()
        .and_then(|data| data.type_info(tip.id)?.traits.as_ref());
    let sections = traits.into_iter().flat_map(|traits| {
        let role =
            (!traits.role.is_empty()).then(|| section("Role bonus".to_owned(), &traits.role));
        let skills = traits.skills.iter().map(|(skill, bonuses)| {
            section(
                format!("{}, per level", loaded.catalog.name(*skill)),
                bonuses,
            )
        });
        role.into_iter().chain(skills).collect::<Vec<_>>()
    });
    v_flex()
        .w(px(TIP_W))
        .p_1()
        .gap_2()
        .child(head)
        .when(!tip.figures.is_empty(), |d| {
            d.child(h_flex().flex_wrap().gap_1().children(chips))
        })
        .children(cut)
        .child(div().h_px().w_full().bg(border))
        .children(sections)
}
