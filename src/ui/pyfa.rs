//! Fits from pyfa's own database, for someone coming over from it: File > Import from pyfa.

use std::{path::Path, rc::Rc};

use gpui_kit::{Context, PathPromptOptions, WeakEntity, Window};

use super::{Efa, dialogs, dialogs::Confirm};
use crate::{
    fit::projected::{CommandFit, ProjectedFit},
    port::pyfa::{self, Database},
};

fn fits(n: usize) -> String {
    match n {
        1 => "1 fit".to_owned(),
        n => format!("{n} fits"),
    }
}

impl Efa {
    /// Import the fits of the pyfa installed here, after saying how many there are; without
    /// one in its usual place, ask for its `saveddata.db`.
    pub(super) fn import_from_pyfa(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = pyfa::default_path() else {
            Self::pick_pyfa_database(cx);
            return;
        };
        let Some(database) = self.read_pyfa(&path) else {
            cx.notify();
            return;
        };
        let new = self.new_in(&database);
        if new == 0 {
            self.set_status(format!(
                "Nothing to import: efa has all {} from pyfa already",
                fits(database.fits.len())
            ));
            cx.notify();
            return;
        }
        let here = database.fits.len() - new;
        let message = if here == 0 {
            format!("pyfa has {}. Import them into efa?", fits(new))
        } else {
            format!(
                "pyfa has {}, {here} of them in efa already. Import the other {new}?",
                fits(database.fits.len())
            )
        };
        let question = Confirm {
            yes: "Import".into(),
            no: "Cancel".into(),
            ..Confirm::new("Import from pyfa", message)
        };
        let this = cx.weak_entity();
        let database = Rc::new(database);
        dialogs::confirm(window, cx, question, move |_, cx| {
            let _ = this.update(cx, |g, cx| g.add_from_pyfa(&database, cx));
        });
    }

    /// Ask for a pyfa database and import it; picking the file is the go-ahead.
    fn pick_pyfa_database(cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import pyfa's saveddata.db".into()),
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.first() else { return };
            let _ = this.update(cx, |g, cx| match g.read_pyfa(path) {
                Some(database) => g.add_from_pyfa(&database, cx),
                None => cx.notify(),
            });
        })
        .detach();
    }

    /// The fits of a pyfa database; a failure goes to the status line.
    fn read_pyfa(&mut self, path: &Path) -> Option<Database> {
        let loaded = self.loaded()?;
        match pyfa::read(&loaded.catalog, path) {
            Ok(database) => Some(database),
            Err(e) => {
                self.set_error(format!("Import failed: {e}"));
                None
            }
        }
    }

    /// How many of the database's fits efa does not have yet.
    fn new_in(&self, database: &Database) -> usize {
        database
            .fits
            .iter()
            .filter(|fit| !self.saved.fits.iter().any(|have| pyfa::same_fit(have, fit)))
            .count()
    }

    /// Add the fits efa does not have yet, and tie them together the way pyfa had them:
    /// projected fits and fleet boosters. Nothing opens in a tab; the fittings browser has them.
    fn add_from_pyfa(&mut self, database: &Database, cx: &mut Context<Self>) {
        // Only fits that were here before count as had: two alike in pyfa both come over.
        let before = self.saved.fits.len();
        let mut added = 0;
        let places: Vec<usize> = database
            .fits
            .iter()
            .map(|fit| {
                let have = self.saved.fits[..before]
                    .iter()
                    .position(|have| pyfa::same_fit(have, fit));
                have.unwrap_or_else(|| {
                    let mut fit = fit.clone();
                    fit.character = self.last_character;
                    if fit.modified == 0 {
                        fit.modified = crate::fit::now();
                    }
                    self.saved.push_fit(fit);
                    added += 1;
                    self.saved.fits.len() - 1
                })
            })
            .collect();
        for link in &database.projected {
            let (onto, from) = (places[link.onto], places[link.from]);
            let Some(uid) = self.saved.ensure_uid(from).filter(|_| onto != from) else {
                continue;
            };
            if !self.saved.fits[onto]
                .projected
                .fits
                .iter()
                .any(|p| p.fit == uid)
            {
                self.saved.fit_mut(onto).projected.fits.push(ProjectedFit {
                    fit: uid,
                    amount: link.amount,
                    active: link.active,
                    range: link.range,
                });
            }
        }
        for link in &database.command {
            let (onto, from) = (places[link.onto], places[link.from]);
            let Some(uid) = self.saved.ensure_uid(from).filter(|_| onto != from) else {
                continue;
            };
            if !self.saved.fits[onto].command.iter().any(|c| c.fit == uid) {
                self.saved.fit_mut(onto).command.push(CommandFit {
                    fit: uid,
                    active: link.active,
                });
            }
        }

        let mut status = format!("Imported {} from pyfa", fits(added));
        let here = database.fits.len() - added;
        if here > 0 {
            status = format!("{status}; {here} were in efa already");
        }
        if database.skipped_fits > 0 {
            status = format!(
                "{status}; left out {} whose ship is not in the game any more",
                fits(database.skipped_fits)
            );
        }
        if database.unknown_items > 0 {
            status = format!(
                "{status}; left out {} kinds of items that are not in the game any more",
                database.unknown_items
            );
        }
        self.set_status(status);
        self.clear_selection();
        self.changed(cx);
    }
}
