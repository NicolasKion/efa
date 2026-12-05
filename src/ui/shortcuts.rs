//! The cheat sheet (F1, Help > Keyboard Shortcuts): every key efa takes, by where it works.
//!
//! The menu bar's commands are read from the universal search's list with the keys bound to
//! them right now, so a new command with a shortcut shows up by itself. The keys the panes
//! take are not bindings and are written out here.

use gpui_kit::component::{ActiveTheme, WindowExt, h_flex, kbd::Kbd, v_flex};
use gpui_kit::{
    AnyElement, App, AsKeystroke, Context, FocusHandle, FontWeight, IntoElement, ParentElement,
    SharedString, Styled, Window, div, px,
};

use super::{
    Efa,
    finder::commands::{COMMANDS, CommandRun},
};

/// Width of the dialog: three columns of keys and what they do.
const SHEET_W: f32 = 1040.;
/// Room for a row's keys, wide enough for "Ctrl+Shift+Tab / Ctrl+PgUp".
const KEYS_W: f32 = 132.;

struct Section {
    title: &'static str,
    /// The keys and what they do.
    rows: &'static [(&'static str, &'static str)],
}

const WINDOW: Section = Section {
    title: "Window",
    rows: &[
        ("Ctrl+Shift+P", "Universal search"),
        ("Ctrl+Tab, Ctrl+PgDn", "Next tab"),
        ("Ctrl+Shift+Tab, Ctrl+PgUp", "Previous tab"),
        ("Ctrl+F", "Search box of the browser"),
        ("Ctrl+Space", "Switch market and fittings browser"),
        ("Ctrl+1..9", "Additions tab"),
        ("Alt+1..9", "Add that item of the market's list"),
        ("Ctrl+Alt+G", "Graphs, with the hidden ones"),
    ],
};

const PANES: Section = Section {
    title: "Panes",
    rows: &[
        ("Alt+H, Alt+Left", "Keys to the browser"),
        (
            "Alt+L, Alt+K, Alt+Right, Alt+Up",
            "Keys to the fitting view",
        ),
        ("Alt+J, Alt+Down", "Keys to the additions"),
    ],
};

const LISTS: Section = Section {
    title: "Every list",
    rows: &[
        ("J, K, Down, Up", "Move"),
        ("Shift+J, Shift+K", "Move and select on"),
        ("G, Shift+G, Home, End", "First and last row"),
        ("Ctrl+A", "Select all"),
        ("Delete", "Remove the selection"),
        ("Escape", "Clear the selection"),
    ],
};

const FITTING: Section = Section {
    title: "Fitting view",
    rows: &[
        ("Tab, Shift+Tab", "Next and previous rack"),
        (
            "Alt+Shift+J, Alt+Shift+K",
            "Carry the module along its rack",
        ),
        ("Space", "Step the state"),
        ("O", "Offline and back"),
        ("T", "Overheat"),
        ("N, P", "Next and previous kind of charge"),
        ("Shift+N, Shift+P", "Charge a grade up and down"),
        ("D", "Charge with the most damage"),
        ("U", "Unload the charge"),
        ("L, H, Right, Left", "Next and previous variation"),
        ("Shift+L, Shift+H", "Last and first variation"),
        ("F", "Fill the rack"),
        ("A", "Select every module of the type"),
        ("I", "Show info"),
        ("X, Delete", "Remove"),
        ("Enter, M", "Everything the row offers"),
        ("Enter on an empty slot", "Search the modules of that rack"),
    ],
};

const MARKET: Section = Section {
    title: "Market",
    rows: &[
        ("L", "Open the group, or go on to its items"),
        ("H", "Close the group, go to its parent or back"),
        ("Enter", "Go to the items, or add the item to the fit"),
        ("I", "Show info"),
    ],
};

const FITTINGS: Section = Section {
    title: "Fittings browser",
    rows: &[("Enter, L", "Open"), ("H", "Back")],
};

const ADDITIONS: Section = Section {
    title: "Additions",
    rows: &[
        ("Space", "Switch on or off"),
        ("X", "Remove"),
        ("H, L", "Previous and next tab"),
    ],
};

const SEARCH: Section = Section {
    title: "Universal search",
    rows: &[
        ("Enter", "The first thing the result offers"),
        ("Shift+Enter", "Everything else it offers"),
        ("Tab, Shift+Tab", "Next and previous scope"),
        ("x1000 or 5x", "That many of the item"),
    ],
};

const EDITORS: Section = Section {
    title: "Editors",
    rows: &[
        ("Ctrl+F", "Search"),
        ("F2", "Rename"),
        ("Ctrl+D", "Duplicate"),
        ("Delete", "Delete"),
    ],
};

/// The menu bar's commands that have a key, with the key bound to each in the fit window.
fn commands(root: &FocusHandle, window: &Window) -> Vec<(SharedString, SharedString)> {
    COMMANDS
        .iter()
        .filter_map(|command| {
            let CommandRun::Action(make) = command.run else {
                return None;
            };
            let binding = window.highest_precedence_binding_for_action_in(make().as_ref(), root)?;
            let key = binding.keystrokes().first()?;
            Some((Kbd::format(key.as_keystroke()).into(), command.label.into()))
        })
        .collect()
}

fn section(
    title: &'static str,
    rows: impl IntoIterator<Item = (SharedString, SharedString)>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    v_flex()
        .gap_0p5()
        .child(
            div()
                .pb_0p5()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.primary)
                .child(title),
        )
        .children(rows.into_iter().map(|(keys, what)| {
            h_flex()
                .items_start()
                .gap_2()
                .child(div().flex_none().w(px(KEYS_W)).child(keys))
                .child(div().flex_1().min_w_0().text_color(muted).child(what))
        }))
        .into_any_element()
}

fn fixed(s: &Section, cx: &App) -> AnyElement {
    let rows = s
        .rows
        .iter()
        .map(|&(keys, what)| (keys.into(), what.into()));
    section(s.title, rows, cx)
}

impl Efa {
    pub(super) fn open_shortcuts(&self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.root_focus.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            let column =
                |sections: Vec<AnyElement>| v_flex().flex_1().min_w_0().gap_4().children(sections);
            let commands = section("Commands", commands(&root, window), cx);
            dialog.title("Keyboard Shortcuts").w(px(SHEET_W)).child(
                h_flex()
                    .items_start()
                    .gap_6()
                    .text_sm()
                    .child(column(vec![commands, fixed(&EDITORS, cx)]))
                    .child(column(vec![
                        fixed(&WINDOW, cx),
                        fixed(&PANES, cx),
                        fixed(&LISTS, cx),
                        fixed(&SEARCH, cx),
                    ]))
                    .child(column(vec![
                        fixed(&FITTING, cx),
                        fixed(&MARKET, cx),
                        fixed(&FITTINGS, cx),
                        fixed(&ADDITIONS, cx),
                    ])),
            )
        });
    }
}
