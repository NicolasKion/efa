//! Everything a fitted module, rig or subsystem offers, as a list in the search: what Enter on
//! a row of the fitting view opens. Each entry does what its key does in the fitting view.

use gpui_kit::assets::IconName as AssetIcon;
use gpui_kit::{Context, Window};

use super::hits::Run;
use super::{Act, Entry, Glyph, Tag};
use crate::{
    fit::ModuleState,
    ui::{
        Efa, RowRef,
        fitting::{Pick, RowKey, charge_kinds},
    },
};

impl Efa {
    /// Open the search on what `row` of the fitting view offers.
    pub(in crate::ui) fn open_row_actions(
        &mut self,
        row: RowRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.row_entry(row) {
            self.show_finder(Some(entry), None, window, cx);
        }
    }

    fn row_entry(&self, row: RowRef) -> Option<Entry> {
        let loaded = self.loaded()?;
        let catalog = &loaded.catalog;
        let type_id = self.row_type(row)?;
        let t = catalog.get(type_id)?;
        let act = |label: String, icon: AssetIcon, key: RowKey| {
            Act::new(label, icon, Run::Row(key)).key(key.hint())
        };
        let mut acts = Vec::new();
        match row {
            RowRef::Module(slot, i) => {
                let module = self.fit()?.rack(slot).get(i)?.as_ref()?;
                acts.push(act("Next state".into(), AssetIcon::Circle, RowKey::State));
                let offline = module.state == ModuleState::Offline;
                acts.push(act(
                    if offline {
                        "Put online"
                    } else {
                        "Take offline"
                    }
                    .into(),
                    AssetIcon::Power,
                    RowKey::Offline,
                ));
                if t.overloadable {
                    let hot = module.state == ModuleState::Overload;
                    acts.push(act(
                        if hot { "Stop overheating" } else { "Overheat" }.into(),
                        AssetIcon::Flame,
                        RowKey::Overheat,
                    ));
                }
                let kinds = charge_kinds(catalog, type_id);
                if !kinds.is_empty() {
                    acts.push(act(
                        "Load the charge with the most damage".into(),
                        AssetIcon::Target,
                        RowKey::ChargeMostDamage,
                    ));
                }
                for &charge in kinds.iter().flatten() {
                    if module.charge != Some(charge) {
                        acts.push(act(
                            format!("Load {}", catalog.name(charge)),
                            AssetIcon::Plus,
                            RowKey::Charge(Some(charge)),
                        ));
                    }
                }
                if module.charge.is_some() {
                    acts.push(act(
                        "Unload the charge".into(),
                        AssetIcon::Package,
                        RowKey::Charge(None),
                    ));
                }
            }
            RowRef::Rig(_) => {
                acts.push(act(
                    "Switch on or off".into(),
                    AssetIcon::Power,
                    RowKey::State,
                ));
            }
            RowRef::Subsystem(_) => {}
        }
        for &variation in catalog.variations_of(type_id) {
            if variation != type_id {
                acts.push(act(
                    format!("Swap for {}", catalog.name(variation)),
                    AssetIcon::Pencil,
                    RowKey::Variation(Pick::Type(variation)),
                ));
            }
        }
        if !matches!(row, RowRef::Subsystem(_)) {
            acts.push(act(
                "Fill the rack with it".into(),
                AssetIcon::Layers,
                RowKey::Fill,
            ));
        }
        acts.push(act(
            "Select all of this type".into(),
            AssetIcon::Copy,
            RowKey::Similar,
        ));
        acts.push(act("Show info".into(), AssetIcon::Info, RowKey::Info));
        acts.push(act("Remove".into(), AssetIcon::Trash, RowKey::Remove));
        Some(Entry {
            glyph: Glyph::Type(type_id),
            label: t.name.clone().into(),
            detail: None,
            tag: Tag::None,
            acts,
            disabled: false,
        })
    }
}
