//! Which pane of the window has the keys, and moving them between panes: Alt with H or the
//! left arrow goes to the browser on the left, Alt with L, K, right or up to the fitting view,
//! Alt with J or down to the additions under it. Each pane then moves with J/K or the arrows.

use gpui_kit::{Context, KeyDownEvent, Window};

use super::{AdditionsTab, BrowserTab, Efa};

/// A pane of the fit window that takes keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pane {
    /// The market or the fittings browser, whichever shows.
    Browser,
    Fitting,
    Additions,
}

impl Pane {
    /// The pane a key asks for: Alt with a direction.
    pub(super) fn of_key(event: &KeyDownEvent) -> Option<Self> {
        let keystroke = &event.keystroke;
        let m = keystroke.modifiers;
        if !m.alt || m.control || m.shift || m.platform {
            return None;
        }
        match keystroke.key.as_str() {
            "h" | "left" => Some(Self::Browser),
            "l" | "right" | "k" | "up" => Some(Self::Fitting),
            "j" | "down" => Some(Self::Additions),
            _ => None,
        }
    }
}

impl Efa {
    /// The pane the keys are in. The window itself counts as the fitting view, which takes
    /// the keys nothing else has.
    fn focused_pane(&self, window: &Window) -> Option<Pane> {
        let on = |handle: &gpui_kit::FocusHandle| handle.is_focused(window);
        if on(&self.fitting_focus) || on(&self.root_focus) {
            Some(Pane::Fitting)
        } else if on(&self.additions_focus) || on(&self.drones_focus) {
            Some(Pane::Additions)
        } else if on(&self.market_tree_focus)
            || on(&self.market_results_focus)
            || on(&self.fittings_focus)
        {
            Some(Pane::Browser)
        } else {
            None
        }
    }

    /// Note where the keys are, for the panes to show it. Called as the window is drawn.
    pub(super) fn note_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.pending_focus.take() {
            self.focus_pane(pane, window, cx);
        }
        self.keys_in = self.focused_pane(window);
        if self.market_results_focus.is_focused(window) {
            self.market_in_results = true;
        } else if self.market_tree_focus.is_focused(window) {
            self.market_in_results = false;
        }
    }

    /// Give a pane the keys.
    pub(super) fn focus_pane(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let handle = match pane {
            Pane::Fitting => &self.fitting_focus,
            Pane::Additions if self.additions_tab == AdditionsTab::Drones => &self.drones_focus,
            Pane::Additions => &self.additions_focus,
            Pane::Browser => {
                self.side_stats = false;
                match self.browser_tab {
                    BrowserTab::Fittings => &self.fittings_focus,
                    BrowserTab::Market if self.market_in_results => &self.market_results_focus,
                    BrowserTab::Market => &self.market_tree_focus,
                }
            }
        };
        window.focus(handle, cx);
        self.keys_in = Some(pane);
        cx.notify();
    }
}
