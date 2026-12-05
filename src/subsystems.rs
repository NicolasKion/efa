//! A strategic cruiser's subsystems as a choice per slot: which ones the ship takes, what each
//! does to the slot layout, the icon that says what each is for and the figures it adds.

use crate::{
    data::{Catalog, Kind, Slot, TypeId},
    icons::Icon,
    item_data::{ItemData, TypeInfo},
};

/// The subsystem groups, in the order the game lists a ship's subsystem slots.
const SLOTS: [(i32, &str); 4] = [
    (958, "Core"),
    (954, "Defensive"),
    (956, "Offensive"),
    (957, "Propulsion"),
];

mod attr {
    pub const HIGH: i32 = 1374;
    pub const MID: i32 = 1375;
    pub const LOW: i32 = 1376;
    pub const TURRETS: i32 = 1368;
    pub const LAUNCHERS: i32 = 1369;
    pub const LOCK_RANGE: i32 = 76;
}

/// Icon IDs of the attributes the figures stand for.
mod icon {
    pub const HIGH: i32 = 293;
    pub const MID: i32 = 294;
    pub const LOW: i32 = 295;
    pub const TURRETS: i32 = 387;
    pub const LAUNCHERS: i32 = 168;
    pub const SHIELD: i32 = 1384;
    pub const ARMOR: i32 = 1383;
    pub const HULL: i32 = 67;
    pub const CAPACITOR: i32 = 1668;
    pub const POWERGRID: i32 = 1400;
    pub const CPU: i32 = 1405;
    pub const DRONE_BANDWIDTH: i32 = 2987;
    pub const DRONE_BAY: i32 = 1084;
    pub const SIGNATURE: i32 = 1390;
    pub const CARGO: i32 = 71;
    pub const RANGE: i32 = 1391;
    pub const LOCKED_TARGETS: i32 = 109;
    pub const AGILITY: i32 = 1401;
    pub const VELOCITY: i32 = 1389;
    pub const SENSOR_STRENGTH: i32 = 2031;
}

/// What a subsystem adds to the hull flat out, with the icon each shows under. The slots and
/// hardpoints come before these.
const FLAT: [(i32, i32); 13] = [
    (263, icon::SHIELD),
    (1159, icon::ARMOR),
    (2688, icon::HULL),
    (482, icon::CAPACITOR),
    (11, icon::POWERGRID),
    (48, icon::CPU),
    (1271, icon::DRONE_BANDWIDTH),
    (283, icon::DRONE_BAY),
    (552, icon::SIGNATURE),
    (2689, icon::CARGO),
    (attr::LOCK_RANGE, icon::RANGE),
    (235, icon::LOCKED_TARGETS),
    (2690, icon::AGILITY),
];

/// The icon a subsystem shows under.
#[derive(Debug, Clone, Copy)]
enum Mark {
    Attr(i32),
    /// The icon of the module the subsystem is about, by name.
    Item(&'static str),
}

/// The one icon that says what a subsystem is for, by its name without the ship and slot.
/// The weapon ones show the weapon itself: the hardpoint icons already stand next to the counts.
const MARKS: [(&str, Mark); 33] = [
    // Core
    ("Dissolution Sequencer", Mark::Attr(icon::SENSOR_STRENGTH)),
    ("Electronic Efficiency Gate", Mark::Attr(icon::CPU)),
    ("Augmented Antimatter Reactor", Mark::Attr(icon::POWERGRID)),
    ("Augmented Graviton Reactor", Mark::Attr(icon::POWERGRID)),
    ("Augmented Fusion Reactor", Mark::Attr(icon::POWERGRID)),
    ("Augmented Nuclear Reactor", Mark::Attr(icon::POWERGRID)),
    (
        "Energy Parasitic Complex",
        Mark::Item("Medium Energy Neutralizer I"),
    ),
    ("Obfuscation Manifold", Mark::Item("Multispectral ECM I")),
    (
        "Friction Extension Processor",
        Mark::Item("Warp Scrambler I"),
    ),
    ("Immobility Drivers", Mark::Item("Stasis Webifier I")),
    // Defensive
    (
        "Covert Reconfiguration",
        Mark::Item("Covert Ops Cloaking Device II"),
    ),
    ("Augmented Plating", Mark::Attr(icon::ARMOR)),
    ("Nanobot Injector", Mark::Item("Medium Armor Repairer I")),
    ("Supplemental Screening", Mark::Attr(icon::SHIELD)),
    ("Amplification Node", Mark::Item("Medium Shield Booster I")),
    // The Loki's two do armor and shield alike; the game names armor first.
    ("Augmented Durability", Mark::Attr(icon::ARMOR)),
    (
        "Adaptive Defense Node",
        Mark::Item("Medium Armor Repairer I"),
    ),
    // Offensive
    (
        "Liquid Crystal Magnifiers",
        Mark::Item("Heavy Pulse Laser I"),
    ),
    (
        "Magnetic Infusion Basin",
        Mark::Item("Heavy Neutron Blaster I"),
    ),
    (
        "Hybrid Encoding Platform",
        Mark::Item("Heavy Neutron Blaster I"),
    ),
    ("Projectile Scoping Array", Mark::Item("425mm AutoCannon I")),
    (
        "Assault Optimization",
        Mark::Item("Heavy Missile Launcher I"),
    ),
    (
        "Accelerated Ejection Bay",
        Mark::Item("Heavy Missile Launcher I"),
    ),
    (
        "Launcher Efficiency Configuration",
        Mark::Item("Heavy Missile Launcher I"),
    ),
    ("Drone Synthesis Projector", Mark::Attr(icon::DRONE_BAY)),
    ("Support Processor", Mark::Item("Armor Command Burst I")),
    // Propulsion
    (
        "Interdiction Nullifier",
        Mark::Item("Interdiction Nullifier I"),
    ),
    ("Wake Limiter", Mark::Item("10MN Afterburner I")),
    ("Fuel Catalyst", Mark::Item("10MN Afterburner I")),
    ("Localized Injectors", Mark::Item("50MN Microwarpdrive I")),
    ("Intercalated Nanofibers", Mark::Attr(icon::AGILITY)),
    ("Chassis Optimization", Mark::Attr(icon::AGILITY)),
    ("Hyperspatial Optimization", Mark::Attr(icon::VELOCITY)),
];

/// How many slots and hardpoints a ship has, or how many a subsystem gives it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Layout {
    pub high: i32,
    pub mid: i32,
    pub low: i32,
    pub turrets: i32,
    pub launchers: i32,
}

impl Layout {
    fn of(info: &TypeInfo) -> Self {
        let n = |id| info.attr(id).unwrap_or(0.0) as i32;
        Self {
            high: n(attr::HIGH),
            mid: n(attr::MID),
            low: n(attr::LOW),
            turrets: n(attr::TURRETS),
            launchers: n(attr::LAUNCHERS),
        }
    }

    /// The ship's layout once the subsystem giving `out` makes way for the one giving `new`.
    #[must_use]
    pub fn swapped(self, out: Self, new: Self) -> Self {
        let swap = |have: i32, out: i32, new: i32| (have - out + new).max(0);
        Self {
            high: swap(self.high, out.high, new.high),
            mid: swap(self.mid, out.mid, new.mid),
            low: swap(self.low, out.low, new.low),
            turrets: swap(self.turrets, out.turrets, new.turrets),
            launchers: swap(self.launchers, out.launchers, new.launchers),
        }
    }

    /// What fitting the subsystem giving `self` changes when the one giving `out` makes way.
    #[must_use]
    pub const fn change_from(self, out: Self) -> Self {
        Self {
            high: self.high - out.high,
            mid: self.mid - out.mid,
            low: self.low - out.low,
            turrets: self.turrets - out.turrets,
            launchers: self.launchers - out.launchers,
        }
    }

    /// The counts that are not zero, each with the icon it shows under.
    pub fn figures(self) -> impl Iterator<Item = (Icon, i32)> {
        [
            (icon::HIGH, self.high),
            (icon::MID, self.mid),
            (icon::LOW, self.low),
            (icon::TURRETS, self.turrets),
            (icon::LAUNCHERS, self.launchers),
        ]
        .into_iter()
        .filter(|&(_, n)| n != 0)
        .map(|(icon, n)| (Icon::Id(icon), n))
    }

    /// How many slots of a module rack; nothing for the other racks.
    pub fn rack(self, slot: Slot) -> i32 {
        match slot {
            Slot::High => self.high,
            Slot::Mid => self.mid,
            Slot::Low => self.low,
            Slot::Rig | Slot::Subsystem | Slot::Service => 0,
        }
    }
}

/// One thing a subsystem gives, as an icon and the amount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quick {
    pub icon: Icon,
    pub text: String,
    /// Something added flat out, such as hitpoints: detail next to the slots.
    pub flat: bool,
}

#[derive(Debug, Clone)]
pub struct Choice {
    pub id: TypeId,
    /// The name without the ship and slot in front: "Covert Reconfiguration".
    pub name: String,
    /// The one icon that says what it is for; its own icon where nothing better is known.
    pub icon: Icon,
    /// The slots and hardpoints it gives. All zero until the item data is in.
    pub layout: Layout,
    pub quick: Vec<Quick>,
}

/// The subsystems that go into one of a ship's subsystem slots.
#[derive(Debug, Clone)]
pub struct Row {
    group: i32,
    /// "Core", "Defensive", "Offensive" or "Propulsion".
    pub label: &'static str,
    pub choices: Vec<Choice>,
}

impl Row {
    /// Which of the row's choices is among `fitted`, by its place in the row.
    pub fn fitted(&self, fitted: &[TypeId]) -> Option<usize> {
        self.choices.iter().position(|c| fitted.contains(&c.id))
    }
}

/// The subsystems `ship` takes, a row per subsystem slot; empty for ships without any. Without
/// `data` the choices are names only.
pub fn rows(catalog: &Catalog, data: Option<&ItemData>, ship: TypeId) -> Vec<Row> {
    let mut rows: Vec<Row> = SLOTS
        .iter()
        .map(|&(group, label)| Row {
            group,
            label,
            choices: Vec::new(),
        })
        .collect();
    let mut fitting: Vec<_> = catalog
        .types
        .values()
        .filter(|t| {
            t.published && t.kind == Kind::Module(Slot::Subsystem) && t.fits_ships.contains(&ship)
        })
        .collect();
    fitting.sort_by_key(|t| t.id);
    for t in fitting {
        let Some(row) = rows.iter_mut().find(|r| r.group == t.group_id) else {
            continue;
        };
        let info = data.and_then(|d| d.type_info(t.id));
        let name = t
            .name
            .rsplit_once(" - ")
            .map_or(t.name.as_str(), |(_, name)| name);
        row.choices.push(Choice {
            id: t.id,
            name: name.to_owned(),
            icon: mark(catalog, name).unwrap_or(Icon::Type(t.id)),
            layout: info.map_or_default(Layout::of),
            quick: info.map_or_else(Vec::new, quick),
        });
    }
    rows.retain(|r| !r.choices.is_empty());
    rows
}

/// The slot a subsystem goes into, as the group it is in; None for anything else.
pub fn slot_group(catalog: &Catalog, id: TypeId) -> Option<i32> {
    catalog
        .get(id)
        .filter(|t| t.kind == Kind::Module(Slot::Subsystem))
        .map(|t| t.group_id)
}

fn quick(info: &TypeInfo) -> Vec<Quick> {
    let mut quick: Vec<Quick> = Layout::of(info)
        .figures()
        .map(|(icon, n)| Quick {
            icon,
            text: n.to_string(),
            flat: false,
        })
        .collect();
    for (id, icon) in FLAT {
        if let Some(value) = info.attr(id).filter(|&v| v != 0.0) {
            quick.push(Quick {
                icon: Icon::Id(icon),
                text: flat_text(id, value),
                flat: true,
            });
        }
    }
    quick
}

/// A flat addition the way the game's traits write it: +1500, -20km, +0.1.
fn flat_text(id: i32, value: f64) -> String {
    let (value, unit) = if id == attr::LOCK_RANGE {
        (value / 1000.0, "km")
    } else {
        (value, "")
    };
    // Two decimals at most, without trailing zeros.
    let rounded = (value * 100.0).round() / 100.0;
    format!("{rounded:+}{unit}")
}

/// The icon of the subsystem called `name`, if it is one the table knows.
fn mark(catalog: &Catalog, name: &str) -> Option<Icon> {
    let (_, mark) = MARKS.iter().find(|(known, _)| *known == name)?;
    match *mark {
        Mark::Attr(id) => Some(Icon::Id(id)),
        Mark::Item(item) => catalog.find(item).map(|t| Icon::Type(t.id)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swap_takes_one_share_out_and_puts_the_other_in() {
        let ship = Layout {
            high: 6,
            mid: 4,
            low: 6,
            turrets: 6,
            launchers: 0,
        };
        let out = Layout {
            mid: 1,
            low: 3,
            ..Layout::default()
        };
        let new = Layout {
            high: 1,
            mid: 1,
            low: 2,
            ..Layout::default()
        };
        assert_eq!(
            ship.swapped(out, new),
            Layout {
                high: 7,
                mid: 4,
                low: 5,
                turrets: 6,
                launchers: 0,
            }
        );
    }

    #[test]
    fn flat_additions_read_like_the_games_traits() {
        assert_eq!(flat_text(1159, 1500.0), "+1500");
        assert_eq!(flat_text(attr::LOCK_RANGE, -20_000.0), "-20km");
        assert_eq!(flat_text(2690, 0.1), "+0.1");
    }
}
