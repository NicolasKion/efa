//! Mutated modules and drones: a base item rolled by a mutaplasmid into an abyssal one, the way
//! pyfa keeps them (eos/saveddata/mutatedMixin.py, mutator.py).
//!
//! The fitted item's type is the abyssal type, so names, icons and prices follow it; the base
//! type and the rolled values live here.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::data::{Catalog, TypeId, muta::short_name};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mutation {
    /// The item that was mutated, e.g. Stasis Webifier II.
    pub base: TypeId,
    pub mutaplasmid: TypeId,
    /// Rolled attribute values by attribute ID, as absolute values like pyfa stores them.
    pub attrs: BTreeMap<i32, f64>,
}

impl Mutation {
    /// `base` freshly mutated by `mutaplasmid`, every attribute at its unmutated value as pyfa
    /// starts them, with the abyssal type it becomes. None when the mutaplasmid does not take it.
    pub fn new(catalog: &Catalog, base: TypeId, mutaplasmid: TypeId) -> Option<(TypeId, Self)> {
        let mutas = &catalog.mutaplasmids;
        let result = mutas.result(mutaplasmid, base)?;
        let attrs = mutas
            .get(mutaplasmid)?
            .ranges
            .iter()
            .filter_map(|&(attr, _)| Some((attr, mutas.base_value(base, attr)?)))
            .collect();
        Some((
            result,
            Self {
                base,
                mutaplasmid,
                attrs,
            },
        ))
    }

    /// `base` mutated with these rolled values, as an import gives them; values out of range
    /// are pulled back in and attributes it does not name start unmutated.
    pub fn with_values(
        catalog: &Catalog,
        base: TypeId,
        mutaplasmid: TypeId,
        values: impl IntoIterator<Item = (i32, f64)>,
    ) -> Option<(TypeId, Self)> {
        let (result, mut mutation) = Self::new(catalog, base, mutaplasmid)?;
        for (attr, value) in values {
            mutation.set(catalog, attr, value);
        }
        Some((result, mutation))
    }

    /// Roll `attr` to `value`, kept within the mutaplasmid's range. Returns the value set, or
    /// None when the mutaplasmid does not change that attribute.
    pub fn set(&mut self, catalog: &Catalog, attr: i32, value: f64) -> Option<f64> {
        let limits = catalog
            .mutaplasmids
            .limits(self.mutaplasmid, self.base, attr)?;
        let value = limits.clamp(value);
        self.attrs.insert(attr, value);
        Some(value)
    }

    /// pyfa's `fullName`: the mutaplasmid's short name before the base item's, such as
    /// "Unstable Stasis Webifier II", where the short name says more than the full one.
    pub fn full_name(&self, catalog: &Catalog, type_id: TypeId) -> String {
        let muta = catalog.name(self.mutaplasmid);
        let short = short_name(&muta);
        if short == muta {
            catalog.name(type_id)
        } else {
            format!("{short} {}", catalog.name(self.base))
        }
    }

    /// Every rolled attribute with where it could have gone, in the mutaplasmid's order, for
    /// showing the item the way the game's own window does.
    pub fn rolls(&self, catalog: &Catalog) -> Vec<Roll> {
        let mutas = &catalog.mutaplasmids;
        let Some(muta) = mutas.get(self.mutaplasmid) else {
            return Vec::new();
        };
        muta.ranges
            .iter()
            .filter_map(|&(attr, _)| {
                let value = *self.attrs.get(&attr)?;
                let limits = mutas.limits(self.mutaplasmid, self.base, attr)?;
                let info = mutas.attrs.get(&attr)?;
                Some(Roll {
                    attr,
                    name: roll_label(&info.name),
                    value,
                    base: limits.base,
                    low: limits.low(),
                    high: limits.high(),
                    high_is_good: info.high_is_good,
                })
            })
            .collect()
    }

    /// The attributes as the muta text format writes them: by name, alphabetically.
    pub fn render_attrs(&self, catalog: &Catalog) -> String {
        let mut named: Vec<(String, f64)> = self
            .attrs
            .iter()
            .filter_map(|(attr, &value)| {
                let name = catalog.mutaplasmids.attrs.get(attr)?.name.clone();
                Some((name, value))
            })
            .collect();
        named.sort_by(|a, b| a.0.cmp(&b.0));
        named
            .into_iter()
            .map(|(name, value)| format!("{name} {}", float_unerr(value)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// One rolled attribute of a mutated item.
#[derive(Debug, Clone, PartialEq)]
pub struct Roll {
    pub attr: i32,
    /// The attribute in words, for when the game has no name for it.
    pub name: String,
    pub value: f64,
    /// The unmutated value.
    pub base: f64,
    /// The lowest and highest value the mutaplasmid can roll.
    pub low: f64,
    pub high: f64,
    pub high_is_good: bool,
}

impl Roll {
    /// How far the roll is from the unmutated value, as a share of it. Zero for a zero base.
    pub fn change(&self) -> f64 {
        if self.base == 0.0 {
            0.0
        } else {
            self.value / self.base - 1.0
        }
    }

    /// Whether the roll made the item better. None when it left the value where it was.
    pub fn better(&self) -> Option<bool> {
        let moved = self.value - self.base;
        (moved.abs() > self.base.abs() * 1e-9).then_some((moved > 0.0) == self.high_is_good)
    }

    /// How good the roll is, the way `MutaMarket` and the game's bars have it: 0 for the
    /// unmutated value, 1 for the best the mutaplasmid can roll and -1 for the worst.
    pub fn fraction(&self) -> f64 {
        let (best, worst) = if self.high_is_good {
            (self.high, self.low)
        } else {
            (self.low, self.high)
        };
        let moved = self.value - self.base;
        // How far towards an end of the range the roll went. Zero when the end is where the
        // unmutated value is.
        let towards = |end: f64| {
            let span = end - self.base;
            if span.abs() > f64::EPSILON {
                (moved / span).clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        match self.better() {
            Some(true) => towards(best),
            Some(false) => -towards(worst),
            None => 0.0,
        }
    }
}

/// A mutated attribute's internal name in words: the common ones as the game says them, the
/// rest with their camel case taken apart.
fn roll_label(name: &str) -> String {
    match name {
        "cpu" => return "CPU usage".to_owned(),
        "power" => return "Powergrid usage".to_owned(),
        "damageMultiplier" => return "Damage modifier".to_owned(),
        "speedMultiplier" => return "Rate of fire".to_owned(),
        "capacitorNeed" => return "Activation cost".to_owned(),
        _ => {}
    }
    let mut words = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            words.push(' ');
            words.extend(c.to_lowercase());
        } else if i == 0 {
            words.extend(c.to_uppercase());
        } else {
            words.push(c);
        }
    }
    words
}

/// The name a fitted item shows: the abyssal type's, or with pyfa's "Include more information in
/// names of mutated items" the mutaplasmid's grade and the base item's name.
pub fn display_name(
    catalog: &Catalog,
    type_id: TypeId,
    mutation: Option<&Mutation>,
    expanded: bool,
) -> String {
    match mutation {
        Some(m) if expanded => m.full_name(catalog, type_id),
        _ => catalog.name(type_id),
    }
}

/// pyfa's `floatUnerr`: the value rounded to seven significant digits to drop float noise,
/// printed the way Python prints a float.
pub fn float_unerr(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return python_float(value);
    }
    let digits = 7 - value.abs().log10().ceil() as i32;
    let scale = 10f64.powi(digits.abs());
    let rounded = if digits >= 0 {
        (value * scale).round() / scale
    } else {
        (value / scale).round() * scale
    };
    python_float(rounded)
}

fn python_float(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e16 {
        format!("{value:.1}")
    } else {
        format!("{value}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_roll_knows_which_way_is_better() {
        // CPU, where less is better, rolled a tenth down in a range of 0.8 to 1.5 times.
        let cpu = Roll {
            attr: 50,
            name: roll_label("cpu"),
            value: 27.0,
            base: 30.0,
            low: 24.0,
            high: 45.0,
            high_is_good: false,
        };
        assert_eq!(cpu.name, "CPU usage");
        assert_eq!(cpu.better(), Some(true));
        assert!((cpu.change() + 0.1).abs() < 1e-9);
        // Half way from the unmutated 30 to the best roll of 24.
        assert!((cpu.fraction() - 0.5).abs() < 1e-9);
        let worse = Roll {
            value: 45.0,
            ..cpu.clone()
        };
        assert!((worse.fraction() + 1.0).abs() < 1e-9);
        let same = Roll { value: 30.0, ..cpu };
        assert_eq!(same.better(), None);
        assert!(same.fraction().abs() < 1e-9);
        assert_eq!(
            roll_label("missileDamageMultiplierBonus"),
            "Missile damage multiplier bonus"
        );
    }

    #[test]
    fn floats_print_like_pyfa() {
        assert_eq!(float_unerr(1.0), "1.0");
        assert_eq!(float_unerr(-52.5), "-52.5");
        assert_eq!(float_unerr(0.1 + 0.2), "0.3");
        assert_eq!(float_unerr(12_345.678_9), "12345.68");
        assert_eq!(float_unerr(0.931_234_567_8), "0.9312346");
    }
}
