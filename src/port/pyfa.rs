//! pyfa's own database, `saveddata.db`: every saved fit with what is fitted, loaded, mutated and
//! projected, read the way pyfa maps it (eos/db/saveddata).
//!
//! The file is opened read-only and never written. Tables and columns that an older pyfa did not
//! have yet read as empty, so its database loads too.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use rusqlite::{Connection, OpenFlags, Row};

use crate::{
    damage_pattern::{self, DamagePattern},
    data::{Catalog, Kind, Slot, TypeId},
    fit::{
        Booster, DamageProfile, DroneStack, Fit, ImplantSource, MAX_DRONES, MAX_STACK, Module,
        ModuleState, Mutation, SystemSecurity,
        fighters::Fighter,
        projected::{EnvEffect, MAX_FIT_COPIES, ProjectedDrone, ProjectedFighter, ProjectedModule},
        trim_rack,
    },
    target_profile::{self, TargetProfile},
};

const FILE: &str = "saveddata.db";

/// pyfa's `FittingSlot`, which an empty position's `dummySlot` holds.
mod slot {
    pub const LOW: i64 = 1;
    pub const MED: i64 = 2;
    pub const HIGH: i64 = 3;
    pub const RIG: i64 = 4;
    pub const SERVICE: i64 = 8;
}

/// pyfa's `FittingModuleState`.
mod state {
    pub const OFFLINE: i64 = -1;
    pub const ONLINE: i64 = 0;
    pub const ACTIVE: i64 = 1;
}

/// pyfa's `SpoolType.CYCLES`: the spool amount is a number of cycles.
const SPOOL_CYCLES: i64 = 3;
/// pyfa's `ImplantLocation.CHARACTER`.
const IMPLANTS_OF_CHARACTER: i64 = 1;

/// One fit acting on another: `from` projects onto `onto` or boosts it. Both are places in
/// [`Database::fits`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    pub onto: usize,
    pub from: usize,
    pub amount: u32,
    pub active: bool,
    /// Surface to surface distance in m.
    pub range: Option<f64>,
}

/// What a pyfa database holds that efa takes.
#[derive(Debug, Clone, Default)]
pub struct Database {
    pub fits: Vec<Fit>,
    /// pyfa's projected fits.
    pub projected: Vec<Link>,
    /// pyfa's command fits.
    pub command: Vec<Link>,
    /// Fits left out because their ship is not in the game any more.
    pub skipped_fits: usize,
    /// Fitted items left out for the same reason, counted once per type.
    pub unknown_items: usize,
}

/// Where pyfa keeps its database unless it is started with another save path.
pub fn default_path() -> Option<PathBuf> {
    let path = dirs::home_dir()?.join(".pyfa").join(FILE);
    path.is_file().then_some(path)
}

/// Read every fit of the pyfa database at `path`.
pub fn read(catalog: &Catalog, path: &Path) -> Result<Database, String> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("{} does not open: {e}", path.display()))?;
    Reader::new(catalog, &conn).read().map_err(|e| {
        format!(
            "{} is not a pyfa database efa can read: {e}",
            path.display()
        )
    })
}

/// A row of pyfa's `fits`.
struct SavedFit {
    id: i64,
    ship: Option<i64>,
    name: Option<String>,
    notes: Option<String>,
    mode: Option<i64>,
    pattern: Option<i64>,
    builtin_pattern: Option<i64>,
    profile: Option<i64>,
    builtin_profile: Option<i64>,
    implant_location: Option<i64>,
    ignore_restrictions: Option<bool>,
    system_security: Option<i64>,
    pilot_security: Option<f64>,
    modified: Option<i64>,
}

/// A row of pyfa's `modules`.
struct SavedModule {
    id: i64,
    fit: i64,
    item: Option<i64>,
    base: Option<i64>,
    mutaplasmid: Option<i64>,
    dummy_slot: Option<i64>,
    charge: Option<i64>,
    state: Option<i64>,
    projected: Option<bool>,
    spool_type: Option<i64>,
    spool_amount: Option<f64>,
    range: Option<f64>,
}

struct Reader<'a> {
    catalog: &'a Catalog,
    conn: &'a Connection,
    unknown: HashSet<TypeId>,
}

/// A fit being put together, with the pyfa row ID its other rows point at.
struct Draft {
    id: i64,
    fit: Fit,
}

impl<'a> Reader<'a> {
    fn new(catalog: &'a Catalog, conn: &'a Connection) -> Self {
        Self {
            catalog,
            conn,
            unknown: HashSet::new(),
        }
    }

    /// A query for `columns` of `table`, with NULL for the ones this database does not have.
    /// None when the table itself is missing.
    fn select(&self, table: &str, columns: &[&str]) -> rusqlite::Result<Option<String>> {
        let mut statement = self
            .conn
            .prepare("SELECT name FROM pragma_table_info(?1)")?;
        let present: HashSet<String> = statement
            .query_map([table], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if present.is_empty() {
            return Ok(None);
        }
        // Named c1, c2, ... so a query around this one can use them whatever they hold.
        let list: Vec<String> = columns
            .iter()
            .zip(1..)
            .map(|(&column, n)| {
                if present.contains(column) {
                    format!("\"{column}\" AS c{n}")
                } else {
                    format!("NULL AS c{n}")
                }
            })
            .collect();
        Ok(Some(format!("SELECT {} FROM \"{table}\"", list.join(", "))))
    }

    /// Every row of `table`, in the order of `order` when given: the columns by their place
    /// in `columns`, as c1, c2, ...
    fn rows<T>(
        &self,
        table: &str,
        columns: &[&str],
        order: &str,
        read: impl Fn(&Row<'_>) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<Vec<T>> {
        let Some(mut sql) = self.select(table, columns)? else {
            return Ok(Vec::new());
        };
        if !order.is_empty() {
            sql = format!("{sql} ORDER BY {order}");
        }
        let mut statement = self.conn.prepare(&sql)?;
        statement.query_map([], |row| read(row))?.collect()
    }

    /// The type of a row's item, if the game still has it.
    fn known(&mut self, id: Option<i64>) -> Option<TypeId> {
        let id = TypeId::try_from(id?).ok()?;
        if self.catalog.get(id).is_some() {
            Some(id)
        } else {
            self.unknown.insert(id);
            None
        }
    }

    fn read(mut self) -> rusqlite::Result<Database> {
        let mut database = Database::default();
        let mut drafts = self.fits(&mut database.skipped_fits)?;
        let places: HashMap<i64, usize> = drafts
            .iter()
            .enumerate()
            .map(|(place, draft)| (draft.id, place))
            .collect();
        self.modules(&mut drafts, &places)?;
        self.drones(&mut drafts, &places)?;
        self.fighters(&mut drafts, &places)?;
        self.implants(&mut drafts, &places)?;
        self.boosters(&mut drafts, &places)?;
        self.cargo(&mut drafts, &places)?;
        database.projected = self.links(
            "projectedFits",
            [
                "sourceID",
                "victimID",
                "amount",
                "active",
                "projectionRange",
            ],
            &places,
        )?;
        database.command = self.links(
            "commandFits",
            ["boosterID", "boostedID", "NULL", "active", "NULL"],
            &places,
        )?;
        database.fits = drafts
            .into_iter()
            .map(|draft| {
                let mut fit = draft.fit;
                for rack in [&mut fit.high, &mut fit.mid, &mut fit.low, &mut fit.services] {
                    trim_rack(rack);
                }
                trim_rack(&mut fit.rigs);
                fit
            })
            .collect();
        database.unknown_items = self.unknown.len();
        Ok(database)
    }

    fn fits(&mut self, skipped: &mut usize) -> rusqlite::Result<Vec<Draft>> {
        let patterns: HashMap<i64, DamagePattern> = self
            .rows(
                "damagePatterns",
                &[
                    "ID",
                    "name",
                    "emAmount",
                    "thermalAmount",
                    "kineticAmount",
                    "explosiveAmount",
                ],
                "",
                |row| {
                    let name: Option<String> = row.get(1)?;
                    let amounts = amounts(row, 2)?;
                    Ok((
                        row.get(0)?,
                        DamagePattern::new(name.unwrap_or_default(), amounts),
                    ))
                },
            )?
            .into_iter()
            .collect();
        let profiles: HashMap<i64, TargetProfile> = self
            .rows(
                "targetResists",
                &[
                    "ID",
                    "name",
                    "emAmount",
                    "thermalAmount",
                    "kineticAmount",
                    "explosiveAmount",
                    "maxVelocity",
                    "signatureRadius",
                    "radius",
                    "hp",
                ],
                "",
                |row| {
                    let name: Option<String> = row.get(1)?;
                    Ok((
                        row.get(0)?,
                        TargetProfile {
                            name: name.unwrap_or_default(),
                            resists: amounts(row, 2)?,
                            max_velocity: row.get(6)?,
                            signature_radius: row.get(7)?,
                            radius: row.get(8)?,
                            hp: row.get(9)?,
                        },
                    ))
                },
            )?
            .into_iter()
            .collect();

        let Some(sql) = self.select(
            "fits",
            &[
                "ID",
                "shipID",
                "name",
                "notes",
                "modeID",
                "damagePatternID",
                "builtinDamagePatternID",
                "targetResistsID",
                "builtinTargetResistsID",
                "implantLocation",
                "ignoreRestrictions",
                "systemSecurity",
                "pilotSecurity",
                "modified",
                "created",
            ],
        )?
        else {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        };
        // The dates are text; the newer of the two as seconds since the epoch.
        let sql = format!(
            "SELECT *, CAST(strftime('%s', coalesce(c14, c15)) AS INTEGER) FROM ({sql}) \
             ORDER BY c1"
        );
        let mut statement = self.conn.prepare(&sql)?;
        let saved: Vec<SavedFit> = statement
            .query_map([], |row| {
                Ok(SavedFit {
                    id: row.get(0)?,
                    ship: row.get(1)?,
                    name: row.get(2)?,
                    notes: row.get(3)?,
                    mode: row.get(4)?,
                    pattern: row.get(5)?,
                    builtin_pattern: row.get(6)?,
                    profile: row.get(7)?,
                    builtin_profile: row.get(8)?,
                    implant_location: row.get(9)?,
                    ignore_restrictions: row.get(10)?,
                    system_security: row.get(11)?,
                    pilot_security: row.get(12)?,
                    modified: row.get(15)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;

        let mut drafts = Vec::with_capacity(saved.len());
        for row in saved {
            let ship = row
                .ship
                .and_then(|ship| TypeId::try_from(ship).ok())
                .filter(|&ship| self.catalog.get(ship).is_some_and(|t| t.kind == Kind::Ship));
            let Some(ship) = ship else {
                *skipped += 1;
                continue;
            };
            let mut fit = Fit::new(row.name.unwrap_or_default());
            fit.ship = Some(ship);
            fit.notes = row.notes.unwrap_or_default();
            let modes = self.catalog.modes_for(ship);
            fit.mode = row
                .mode
                .and_then(|mode| TypeId::try_from(mode).ok())
                .filter(|mode| modes.contains(mode))
                .or_else(|| modes.first().copied());
            fit.damage_profile = row
                .pattern
                .and_then(|id| patterns.get(&id))
                .or_else(|| builtin(&damage_pattern::BUILTINS, row.builtin_pattern))
                .map_or(DamageProfile::Uniform, damage_profile);
            fit.target_profile = row
                .profile
                .and_then(|id| profiles.get(&id))
                .or_else(|| builtin(&target_profile::BUILTINS, row.builtin_profile))
                .cloned();
            fit.implant_source = if row.implant_location == Some(IMPLANTS_OF_CHARACTER) {
                ImplantSource::Character
            } else {
                ImplantSource::Fit
            };
            fit.ignore_restrictions = row.ignore_restrictions.unwrap_or(false);
            fit.system_security = match row.system_security {
                Some(0) => SystemSecurity::HighSec,
                Some(1) => SystemSecurity::LowSec,
                Some(3) => SystemSecurity::WSpace,
                _ => SystemSecurity::NullSec,
            };
            fit.sec_status = row.pilot_security;
            fit.modified = row
                .modified
                .and_then(|at| u64::try_from(at).ok())
                .unwrap_or(0);
            drafts.push(Draft { id: row.id, fit });
        }
        Ok(drafts)
    }

    fn modules(
        &mut self,
        drafts: &mut [Draft],
        places: &HashMap<i64, usize>,
    ) -> rusqlite::Result<()> {
        let mut rolls: HashMap<i64, Vec<(i32, f64)>> = HashMap::new();
        for (module, attr, value) in
            self.rows("mutators", &["moduleID", "attrID", "value"], "", |row| {
                Ok((row.get::<_, i64>(0)?, row.get(1)?, row.get(2)?))
            })?
        {
            rolls.entry(module).or_default().push((attr, value));
        }

        // pyfa keeps a fit's modules as one list; `position` is the place in it, and within a
        // rack that order is the order of the slots.
        let saved = self.rows(
            "modules",
            &[
                "ID",
                "fitID",
                "itemID",
                "baseItemID",
                "mutaplasmidID",
                "dummySlot",
                "chargeID",
                "state",
                "projected",
                "spoolType",
                "spoolAmount",
                "projectionRange",
                "position",
            ],
            "c2, c13, c1",
            |row| {
                Ok(SavedModule {
                    id: row.get(0)?,
                    fit: row.get(1)?,
                    item: row.get(2)?,
                    base: row.get(3)?,
                    mutaplasmid: row.get(4)?,
                    dummy_slot: row.get(5)?,
                    charge: row.get(6)?,
                    state: row.get(7)?,
                    projected: row.get(8)?,
                    spool_type: row.get(9)?,
                    spool_amount: row.get(10)?,
                    range: row.get(11)?,
                })
            },
        )?;

        for row in saved {
            let Some(&place) = places.get(&row.fit) else {
                continue;
            };
            let fit = &mut drafts[place].fit;
            let state = match row.state {
                Some(state::OFFLINE) => ModuleState::Offline,
                Some(state::ONLINE) => ModuleState::Online,
                Some(state::ACTIVE) | None => ModuleState::Active,
                Some(_) => ModuleState::Overload,
            };
            let spool = (row.spool_type == Some(SPOOL_CYCLES))
                .then_some(row.spool_amount)
                .flatten()
                .map(|cycles| cycles.max(0.0) as u32);
            if row.projected == Some(true) {
                // Wormholes, incursions and the like are projected "modules" in pyfa.
                let env = row
                    .item
                    .and_then(|id| TypeId::try_from(id).ok())
                    .filter(|id| self.catalog.projection.env_types.contains_key(id));
                if let Some(type_id) = env {
                    fit.projected.env.push(EnvEffect {
                        type_id,
                        active: state != ModuleState::Offline,
                    });
                } else if let Some(type_id) = self.known(row.item) {
                    let charge = self.known(row.charge);
                    fit.projected.modules.push(ProjectedModule {
                        type_id,
                        state,
                        charge,
                        spool,
                        range: row.range,
                    });
                }
                continue;
            }
            let Some(item) = row.item else {
                // An empty position, kept so the modules after it stay where they were.
                match row.dummy_slot {
                    Some(slot::HIGH) => fit.high.push(None),
                    Some(slot::MED) => fit.mid.push(None),
                    Some(slot::LOW) => fit.low.push(None),
                    Some(slot::SERVICE) => fit.services.push(None),
                    Some(slot::RIG) => fit.rigs.push(None),
                    _ => {}
                }
                continue;
            };
            // A mutated module is stored as the abyssal type with what it was made from.
            let mutated = row.base.zip(row.mutaplasmid).and_then(|(base, muta)| {
                let base = TypeId::try_from(base).ok()?;
                let muta = TypeId::try_from(muta).ok()?;
                let values = rolls.remove(&row.id).unwrap_or_default();
                Mutation::with_values(self.catalog, base, muta, values)
            });
            let (type_id, mutation) = match mutated {
                Some((type_id, mutation)) => (type_id, Some(mutation)),
                // A mutaplasmid efa does not know leaves the item it was applied to.
                None => match self.known(row.base).or_else(|| self.known(Some(item))) {
                    Some(type_id) => (type_id, None),
                    None => continue,
                },
            };
            let Some(Kind::Module(slot)) = self.catalog.get(type_id).map(|t| t.kind) else {
                continue;
            };
            match slot {
                Slot::Rig => {
                    if state == ModuleState::Offline {
                        fit.inactive_rigs.push((fit.rigs.len(), type_id));
                    }
                    fit.rigs.push(Some(type_id));
                }
                Slot::Subsystem => {
                    fit.set_subsystem(self.catalog, type_id);
                }
                Slot::High | Slot::Mid | Slot::Low | Slot::Service => {
                    let charge = self.known(row.charge);
                    fit.rack_mut(slot).push(Some(Module {
                        type_id,
                        state,
                        charge,
                        spool,
                        mutation,
                        rah: None,
                    }));
                }
            }
        }
        Ok(())
    }

    fn drones(
        &mut self,
        drafts: &mut [Draft],
        places: &HashMap<i64, usize>,
    ) -> rusqlite::Result<()> {
        let mut rolls: HashMap<i64, Vec<(i32, f64)>> = HashMap::new();
        for (drone, attr, value) in self.rows(
            "mutatorsDrones",
            &["groupID", "attrID", "value"],
            "",
            |row| Ok((row.get::<_, i64>(0)?, row.get(1)?, row.get(2)?)),
        )? {
            rolls.entry(drone).or_default().push((attr, value));
        }
        let saved = self.rows(
            "drones",
            &[
                "groupID",
                "fitID",
                "itemID",
                "baseItemID",
                "mutaplasmidID",
                "amount",
                "amountActive",
                "projected",
                "projectionRange",
            ],
            "c2, c1",
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                    row.get::<_, Option<bool>>(7)?,
                    row.get::<_, Option<f64>>(8)?,
                ))
            },
        )?;
        for (id, fit, item, base, mutaplasmid, amount, active, projected, range) in saved {
            let Some(&place) = places.get(&fit) else {
                continue;
            };
            let fit = &mut drafts[place].fit;
            let stack = count(amount, MAX_DRONES);
            let active = count(active, stack);
            if stack == 0 {
                continue;
            }
            if projected == Some(true) {
                if let Some(type_id) = self.known(item) {
                    fit.projected.drones.push(ProjectedDrone {
                        type_id,
                        count: stack,
                        active: active > 0,
                        range,
                    });
                }
                continue;
            }
            let mutated = base.zip(mutaplasmid).and_then(|(base, muta)| {
                let base = TypeId::try_from(base).ok()?;
                let muta = TypeId::try_from(muta).ok()?;
                let values = rolls.remove(&id).unwrap_or_default();
                Mutation::with_values(self.catalog, base, muta, values)
            });
            let (type_id, mutation) = match mutated {
                Some((type_id, mutation)) => (type_id, Some(mutation)),
                None => match self.known(base).or_else(|| self.known(item)) {
                    Some(type_id) => (type_id, None),
                    None => continue,
                },
            };
            if self.catalog.get(type_id).map(|t| t.kind) != Some(Kind::Drone) {
                continue;
            }
            fit.drones.push(DroneStack {
                mutation,
                ..DroneStack::new(type_id, stack, active)
            });
        }
        Ok(())
    }

    /// Squadrons come over at their size and launched or not. Which abilities are on is left at
    /// efa's defaults: pyfa names them by effect, efa by ability.
    fn fighters(
        &mut self,
        drafts: &mut [Draft],
        places: &HashMap<i64, usize>,
    ) -> rusqlite::Result<()> {
        let saved = self.rows(
            "fighters",
            &[
                "fitID",
                "itemID",
                "active",
                "amount",
                "projected",
                "projectionRange",
                "groupID",
            ],
            "c1, c7",
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<bool>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<bool>>(4)?,
                    row.get::<_, Option<f64>>(5)?,
                ))
            },
        )?;
        for (fit, item, active, amount, projected, range) in saved {
            let Some(&place) = places.get(&fit) else {
                continue;
            };
            let Some(type_id) = self.known(item) else {
                continue;
            };
            if self.catalog.get(type_id).map(|t| t.kind) != Some(Kind::Fighter) {
                continue;
            }
            let mut fighter = Fighter::new(type_id);
            fighter.active = active.unwrap_or(true);
            // pyfa stores -1 for a full squadron.
            if let Some(amount) = amount.and_then(|amount| u32::try_from(amount).ok()) {
                let full = self.catalog.projection.squadron_size(type_id);
                fighter.set_amount(amount.min(MAX_DRONES), full);
            }
            let fit = &mut drafts[place].fit;
            if projected == Some(true) {
                fit.projected
                    .fighters
                    .push(ProjectedFighter { fighter, range });
            } else {
                fit.fighters.push(fighter);
            }
        }
        Ok(())
    }

    fn implants(
        &mut self,
        drafts: &mut [Draft],
        places: &HashMap<i64, usize>,
    ) -> rusqlite::Result<()> {
        let implants: HashMap<i64, (Option<i64>, Option<bool>)> = self
            .rows("implants", &["ID", "itemID", "active"], "", |row| {
                Ok((row.get(0)?, (row.get(1)?, row.get(2)?)))
            })?
            .into_iter()
            .collect();
        let fitted = self.rows("fitImplants", &["fitID", "implantID"], "c1, c2", |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })?;
        for (fit, implant) in fitted {
            let (Some(&place), Some(&(item, active))) = (places.get(&fit), implants.get(&implant))
            else {
                continue;
            };
            let Some(type_id) = self.known(item) else {
                continue;
            };
            if self.catalog.get(type_id).map(|t| t.kind) != Some(Kind::Implant) {
                continue;
            }
            let fit = &mut drafts[place].fit;
            // Plugging one in switches the fit to its own implants; where pyfa took them from
            // is the fit's to say.
            let source = fit.implant_source;
            fit.add_implant(self.catalog, type_id);
            fit.implant_source = source;
            if active == Some(false) && !fit.inactive_implants.contains(&type_id) {
                fit.inactive_implants.push(type_id);
            }
        }
        Ok(())
    }

    fn boosters(
        &mut self,
        drafts: &mut [Draft],
        places: &HashMap<i64, usize>,
    ) -> rusqlite::Result<()> {
        let mut side_effects: HashMap<i64, Vec<i32>> = HashMap::new();
        for (booster, effect, active) in self.rows(
            "boosterSideEffects",
            &["boosterID", "effectID", "active"],
            "c1, c2",
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i32>(1)?,
                    row.get::<_, Option<bool>>(2)?,
                ))
            },
        )? {
            if active == Some(true) {
                side_effects.entry(booster).or_default().push(effect);
            }
        }
        let saved = self.rows(
            "boosters",
            &["ID", "fitID", "itemID", "active"],
            "c2, c1",
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<bool>>(3)?,
                ))
            },
        )?;
        for (id, fit, item, active) in saved {
            let Some(&place) = places.get(&fit) else {
                continue;
            };
            let Some(type_id) = self.known(item) else {
                continue;
            };
            if self.catalog.get(type_id).map(|t| t.kind) != Some(Kind::Booster) {
                continue;
            }
            drafts[place].fit.add_booster(
                self.catalog,
                Booster {
                    type_id,
                    active: active.unwrap_or(true),
                    side_effects: side_effects.remove(&id).unwrap_or_default(),
                },
            );
        }
        Ok(())
    }

    fn cargo(
        &mut self,
        drafts: &mut [Draft],
        places: &HashMap<i64, usize>,
    ) -> rusqlite::Result<()> {
        let saved = self.rows(
            "cargo",
            &["fitID", "itemID", "amount", "ID"],
            "c1, c4",
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            },
        )?;
        for (fit, item, amount) in saved {
            let Some(&place) = places.get(&fit) else {
                continue;
            };
            let amount = count(amount, MAX_STACK);
            if amount == 0 {
                continue;
            }
            if let Some(type_id) = self.known(item) {
                drafts[place].fit.add_cargo(type_id, amount);
            }
        }
        Ok(())
    }

    /// Rows of a table that ties two fits together: who acts, on whom, how many copies, whether
    /// it is on, and from how far. "NULL" stands in for a column the table does not have.
    fn links(
        &self,
        table: &str,
        columns: [&str; 5],
        places: &HashMap<i64, usize>,
    ) -> rusqlite::Result<Vec<Link>> {
        let rows = self.rows(table, &columns, "c1, c2", |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<bool>>(3)?,
                row.get::<_, Option<f64>>(4)?,
            ))
        })?;
        Ok(rows
            .into_iter()
            .filter_map(|(from, onto, amount, active, range)| {
                let (from, onto) = (*places.get(&from)?, *places.get(&onto)?);
                (from != onto).then_some(Link {
                    onto,
                    from,
                    amount: count(amount.or(Some(1)), MAX_FIT_COPIES).max(1),
                    active: active.unwrap_or(true),
                    range,
                })
            })
            .collect())
    }
}

/// EM, thermal, kinetic and explosive from four columns starting at `first`.
fn amounts(row: &Row<'_>, first: usize) -> rusqlite::Result<[f64; 4]> {
    let mut amounts = [0.0; 4];
    for (i, amount) in amounts.iter_mut().enumerate() {
        *amount = row.get::<_, Option<f64>>(first + i)?.unwrap_or(0.0);
    }
    Ok(amounts)
}

/// pyfa numbers its builtin patterns and profiles -1, -2, ... in the order efa lists them.
fn builtin<T>(list: &[T], id: Option<i64>) -> Option<&T> {
    let place = usize::try_from(id?.checked_neg()?.checked_sub(1)?).ok()?;
    list.get(place)
}

fn damage_profile(pattern: &DamagePattern) -> DamageProfile {
    if pattern.name == "Uniform" && pattern.amounts == damage_pattern::UNIFORM {
        DamageProfile::Uniform
    } else if pattern.name == damage_pattern::SELECTED_AMMO {
        DamageProfile::SelectedAmmo
    } else {
        pattern.to_profile()
    }
}

/// A stored amount as a count of at most `max`; nothing and nonsense are zero.
fn count(amount: Option<i64>, max: u32) -> u32 {
    amount
        .and_then(|amount| u32::try_from(amount).ok())
        .unwrap_or(0)
        .min(max)
}

/// Whether two fits are the same but for what a fit only gets once it is in efa: its identity,
/// its pilot, its date and its ties to other fits. A fit imported before is found again by it.
pub fn same_fit(a: &Fit, b: &Fit) -> bool {
    if a.name != b.name || a.ship != b.ship {
        return false;
    }
    let plain = |fit: &Fit| {
        let mut fit = fit.clone();
        fit.uid = 0;
        fit.modified = 0;
        fit.character = crate::character::CharacterId::default();
        fit.projected.fits.clear();
        fit.command.clear();
        fit
    };
    plain(a) == plain(b)
}
