//! A quick look at a fit's tank and fitting room, for searches that try many fits: the fitting
//! wizard's tank optimiser. The fit is built once and each tank tried goes on and comes off again
//! in a transaction, and only what the score needs is read, so a probe costs a fraction of
//! [`Engine::compute_for`].

use serde::{Deserialize, Serialize};

use rc::{
    ItemTypeId, ModRack,
    stats::{StatCritOptions, StatDmgItemKinds},
};

use super::{
    BuildOptions, Built, CalcOptions, Cap, Damage, Engine, Layer, Pilot, Resource, Tank,
    build::{add_fit_module, at},
    pane, resource, stats,
};
use crate::{
    data::{Slot, TypeId},
    fit::{Fit, Module},
};

/// How much of a fitting resource a search may use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Limit {
    /// What the ship has.
    #[default]
    Ship,
    /// However much it takes: the resource does not hold a set back.
    Ignored,
    /// This much for the whole fit, whatever the ship has.
    Fixed(u32),
}

impl Limit {
    /// The resource as the search is to see it.
    fn of(self, resource: Resource) -> Resource {
        match self {
            Self::Ship => resource,
            Self::Ignored => Resource {
                output: None,
                ..resource
            },
            Self::Fixed(most) => Resource {
                output: Some(f64::from(most)),
                ..resource
            },
        }
    }

    /// The limit as its field shows it: nothing for the ship's own.
    pub fn label(self) -> String {
        match self {
            Self::Ship => String::new(),
            Self::Ignored => "Ignore".to_owned(),
            Self::Fixed(most) => most.to_string(),
        }
    }

    /// The limit typed into its field: nothing for the ship's, "ignore" or a whole number.
    /// None for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            Some(Self::Ship)
        } else if "ignore".starts_with(&text.to_lowercase()) {
            Some(Self::Ignored)
        } else {
            let digits: String = text
                .chars()
                .filter(|c| !matches!(c, ' ' | ',' | '_'))
                .collect();
            digits.parse().ok().map(Self::Fixed)
        }
    }
}

/// The CPU and powergrid a search may use. Calibration is always the ship's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub cpu: Limit,
    pub powergrid: Limit,
}

/// What the optimiser scores a fit by.
#[derive(Debug, Clone, Copy, Default)]
pub struct TankProbe {
    pub cpu: Resource,
    pub powergrid: Resource,
    pub calibration: Resource,
    pub shield: Layer,
    pub armor: Layer,
    pub hull: Layer,
    /// The damage mix the layers are judged against: EM, thermal, kinetic, explosive.
    pub incoming: [f64; 4],
    /// Local repairs per second while the repairers run, reloads counted.
    pub repairs: Tank,
    pub cap_stable: bool,
}

impl TankProbe {
    /// Whether CPU, powergrid and calibration are within the ship's output.
    pub fn fits(&self) -> bool {
        [&self.cpu, &self.powergrid, &self.calibration]
            .into_iter()
            .all(|r| !r.is_over())
    }
}

/// A fit built once to try tanks on: modules go into its free rack positions and rigs into its
/// free rig slots, one tank at a time. Each search thread takes a copy of its own.
#[derive(Clone)]
pub struct TankBench {
    built: Built,
    limits: Limits,
}

/// Reloads count, so an ancillary repairer is judged by what it repairs on average.
const PROBE_OPTIONS: CalcOptions = CalcOptions {
    factor_reload: true,
    default_spool: None,
};

impl Engine {
    /// The fit's resources, layers and repair, flown by `pilot` alone in space.
    pub fn probe_tank(&self, fit: &Fit, pilot: &Pilot) -> TankProbe {
        self.tank_bench(fit, pilot)
            .map_or_default(|mut bench| bench.probe(&[], &[]))
    }

    /// `fit` flown by `pilot` alone in space, built to try tanks on. None without a ship.
    pub fn tank_bench(&self, fit: &Fit, pilot: &Pilot) -> Option<TankBench> {
        Some(TankBench {
            built: self.build(fit, pilot, BuildOptions::default())?,
            limits: Limits::default(),
        })
    }
}

impl TankBench {
    /// The bench with CPU and powergrid as the search is to see them.
    #[must_use]
    pub fn limited(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The probe of the fit with `modules` put on at their rack positions and `rigs` fitted.
    /// The bench is left as it was.
    pub fn probe(&mut self, modules: &[(Slot, usize, &Module)], rigs: &[TypeId]) -> TankProbe {
        let fit_id = self.built.fit.fit_id;
        let limits = self.limits;
        let incoming = self.built.incoming;
        let mut tx = self.built.sol.begin_tx();
        let Ok(mut f) = tx.get_fit(&fit_id) else {
            return TankProbe::default();
        };
        for &(slot, i, module) in modules {
            let Some(rack) = rack(slot) else { continue };
            let _ = add_fit_module(&mut f, rack, at(i), module);
        }
        for &rig in rigs {
            f.add_rig(ItemTypeId::from_i32(rig));
        }

        let mut s = f.stats();
        let [shield, armor, hull] = stats::layers(&mut s, pane::dps_profile(incoming));
        let mut probe = TankProbe {
            cpu: limits.cpu.of(resource(s.get_stat_cpu())),
            powergrid: limits.powergrid.of(resource(s.get_stat_powergrid())),
            calibration: resource(s.get_stat_calibration()),
            shield,
            armor,
            hull,
            incoming,
            cap_stable: matches!(stats::cap(&mut s, PROBE_OPTIONS), Some(Cap::Stable(_))),
            ..TankProbe::default()
        };
        let time = PROBE_OPTIONS.time();
        // The repairs while the repairers cycle, cap permitting: an active tank fights on its
        // cap booster, so whether the capacitor lasts is the preview's warning, not the score.
        probe.repairs = pane::repairs(&mut f, time);
        probe
    }
}

/// What a damage search scores a fit by.
#[derive(Debug, Clone, Copy, Default)]
pub struct DamageProbe {
    pub cpu: Resource,
    pub powergrid: Resource,
    pub calibration: Resource,
    /// Weapons and drones together, fully spooled.
    pub dps: f64,
    pub volley: f64,
}

impl DamageProbe {
    /// Whether CPU, powergrid and calibration are within the ship's output.
    pub fn fits(&self) -> bool {
        [&self.cpu, &self.powergrid, &self.calibration]
            .into_iter()
            .all(|r| !r.is_over())
    }
}

/// A fit built once to try damage modules on, the way [`TankBench`] tries tanks.
#[derive(Clone)]
pub struct DamageBench {
    built: Built,
    limits: Limits,
}

impl Engine {
    /// `fit` flown by `pilot` alone in space, built to try damage modules on. None without a
    /// ship.
    pub fn damage_bench(&self, fit: &Fit, pilot: &Pilot) -> Option<DamageBench> {
        Some(DamageBench {
            built: self.build(fit, pilot, BuildOptions::default())?,
            limits: Limits::default(),
        })
    }
}

impl DamageBench {
    /// The bench with CPU and powergrid as the search is to see them.
    #[must_use]
    pub fn limited(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The probe of the fit with `modules` put on at their rack positions and `rigs` fitted.
    /// The bench is left as it was.
    pub fn probe(&mut self, modules: &[(Slot, usize, &Module)], rigs: &[TypeId]) -> DamageProbe {
        let fit_id = self.built.fit.fit_id;
        let limits = self.limits;
        let mut tx = self.built.sol.begin_tx();
        let Ok(mut f) = tx.get_fit(&fit_id) else {
            return DamageProbe::default();
        };
        for &(slot, i, module) in modules {
            let Some(rack) = rack(slot) else { continue };
            let _ = add_fit_module(&mut f, rack, at(i), module);
        }
        for &rig in rigs {
            f.add_rig(ItemTypeId::from_i32(rig));
        }
        let mut s = f.stats();
        // One question to the engine for both numbers: everything that deals damage, spooled
        // up, as the stats pane's totals have it.
        let damage = s.get_stat_dmg(
            StatDmgItemKinds::default(),
            pane::burst_at(1.0),
            StatCritOptions::default(),
        );
        DamageProbe {
            cpu: limits.cpu.of(resource(s.get_stat_cpu())),
            powergrid: limits.powergrid.of(resource(s.get_stat_powergrid())),
            calibration: resource(s.get_stat_calibration()),
            dps: Damage::from(&damage.dps).total(),
            volley: Damage::from(&damage.volley).total(),
        }
    }
}

/// The rack a module of this slot goes in; None for slots tanks are not built in.
fn rack(slot: Slot) -> Option<ModRack> {
    match slot {
        Slot::High => Some(ModRack::High),
        Slot::Mid => Some(ModRack::Mid),
        Slot::Low => Some(ModRack::Low),
        Slot::Rig | Slot::Subsystem | Slot::Service => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_typed_as_nothing_ignore_or_an_amount() {
        assert_eq!(Limit::parse("  "), Some(Limit::Ship));
        assert_eq!(Limit::parse("Ignore"), Some(Limit::Ignored));
        assert_eq!(Limit::parse("ign"), Some(Limit::Ignored));
        assert_eq!(Limit::parse("1,250"), Some(Limit::Fixed(1250)));
        assert_eq!(Limit::parse("lots"), None);
        for limit in [Limit::Ship, Limit::Ignored, Limit::Fixed(350)] {
            assert_eq!(Limit::parse(&limit.label()), Some(limit));
        }
    }

    #[test]
    fn a_limit_stands_in_for_what_the_ship_has() {
        let cpu = Resource {
            used: 400.0,
            output: Some(350.0),
        };
        assert!(Limit::Ship.of(cpu).is_over());
        assert!(!Limit::Ignored.of(cpu).is_over());
        assert!(!Limit::Fixed(400).of(cpu).is_over());
        assert!(Limit::Fixed(399).of(cpu).is_over());
    }
}
