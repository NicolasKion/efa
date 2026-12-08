//! pyfa's database read into fits, against the real data: a database in pyfa's layout is made
//! for each test. Skipped when no dump is present.

use std::path::PathBuf;

use rusqlite::Connection;

use crate::common::setup;
use efa::{
    data::{Catalog, TypeId},
    fit::{DamageProfile, ImplantSource, ModuleState},
    port::pyfa,
};

fn id(catalog: &Catalog, name: &str) -> TypeId {
    catalog
        .find(name)
        .unwrap_or_else(|| panic!("{name} exists"))
        .id
}

/// A database file of its own for each test.
fn database(name: &str, sql: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("efa-pyfa-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("saveddata.db");
    Connection::open(&path)
        .expect("the database opens")
        .execute_batch(sql)
        .expect("the database is made");
    path
}

/// pyfa's tables as its current version has them, less the columns nothing reads.
const SCHEMA: &str = "
CREATE TABLE fits (ID INTEGER PRIMARY KEY, shipID, name, notes, modeID, damagePatternID,
    builtinDamagePatternID, targetResistsID, builtinTargetResistsID, implantLocation,
    ignoreRestrictions, systemSecurity, pilotSecurity, created, modified);
CREATE TABLE modules (ID INTEGER PRIMARY KEY, fitID, itemID, baseItemID, mutaplasmidID,
    dummySlot, chargeID, state, projected, position, spoolType, spoolAmount, projectionRange);
CREATE TABLE mutators (moduleID, attrID, value);
CREATE TABLE drones (groupID INTEGER PRIMARY KEY, fitID, itemID, baseItemID, mutaplasmidID,
    amount, amountActive, projected, projectionRange);
CREATE TABLE cargo (ID INTEGER PRIMARY KEY, fitID, itemID, amount);
CREATE TABLE implants (ID INTEGER PRIMARY KEY, itemID, active);
CREATE TABLE fitImplants (fitID, implantID);
CREATE TABLE boosters (ID INTEGER PRIMARY KEY, itemID, fitID, active);
CREATE TABLE boosterSideEffects (boosterID, effectID, active);
CREATE TABLE projectedFits (sourceID, victimID, amount, active, projectionRange);
CREATE TABLE commandFits (boosterID, boostedID, active);
";

#[test]
fn a_fit_comes_over_with_everything_on_it() {
    let Some((catalog, _)) = setup() else {
        return;
    };
    let t = |name| id(catalog, name);
    let (rifter, wolf) = (t("Rifter"), t("Wolf"));
    let (gun, ammo) = (t("200mm AutoCannon II"), t("EMP S"));
    let (web, muta, abyssal) = (
        t("Stasis Webifier II"),
        t("Unstable Stasis Webifier Mutaplasmid"),
        t("Abyssal Stasis Webifier"),
    );
    let (dc, rig) = (
        t("Damage Control II"),
        t("Small Projectile Burst Aerator I"),
    );
    let (drone, paste) = (t("Hobgoblin II"), t("Nanite Repair Paste"));
    let (implant, booster) = (t("Ocular Filter - Basic"), t("Synth Blue Pill Booster"));
    // A wormhole effect, which pyfa keeps as a projected module.
    let black_hole = 30845;
    let path = database(
        "full",
        &format!(
            "{SCHEMA}
INSERT INTO fits VALUES
    (1, {rifter}, 'Brawler', 'for roams', NULL, NULL, -2, NULL, NULL, 1, 1, NULL, -2.5,
     '2026-01-01 00:00:00.000000', '2026-01-02 03:04:05.000000'),
    (2, {wolf}, 'Booster', NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, NULL, NULL, NULL, NULL),
    (3, 999999999, 'Gone', NULL, NULL, NULL, NULL, NULL, NULL, 0, 0, NULL, NULL, NULL, NULL);
INSERT INTO modules VALUES
    (1, 1, {gun}, NULL, NULL, NULL, {ammo}, 2, 0, 0, NULL, NULL, NULL),
    (2, 1, NULL, NULL, NULL, 3, NULL, 0, 0, 1, NULL, NULL, NULL),
    (3, 1, {gun}, NULL, NULL, NULL, NULL, -1, 0, 2, NULL, NULL, NULL),
    (4, 1, {abyssal}, {web}, {muta}, NULL, NULL, 1, 0, 3, NULL, NULL, NULL),
    (5, 1, {dc}, NULL, NULL, NULL, NULL, 0, 0, 4, NULL, NULL, NULL),
    (6, 1, {rig}, NULL, NULL, NULL, NULL, -1, 0, 5, NULL, NULL, NULL),
    (7, 1, {web}, NULL, NULL, NULL, NULL, 1, 1, NULL, NULL, NULL, 5000.0),
    (8, 1, {black_hole}, NULL, NULL, NULL, NULL, 0, 1, NULL, NULL, NULL, NULL),
    (9, 1, 999999998, NULL, NULL, NULL, NULL, 0, 0, 6, NULL, NULL, NULL);
INSERT INTO mutators VALUES (4, 20, -62.0);
INSERT INTO drones VALUES (1, 1, {drone}, NULL, NULL, 5, 3, 0, NULL);
INSERT INTO cargo VALUES (1, 1, {paste}, 50);
INSERT INTO implants VALUES (1, {implant}, 0);
INSERT INTO fitImplants VALUES (1, 1);
INSERT INTO boosters VALUES (1, {booster}, 1, 1);
INSERT INTO boosterSideEffects VALUES (1, 42, 1), (1, 43, 0);
INSERT INTO projectedFits VALUES (2, 1, 3, 0, 1000.0), (3, 1, 1, 1, NULL);
INSERT INTO commandFits VALUES (2, 1, 1);
"
        ),
    );

    let read = pyfa::read(catalog, &path).expect("the database reads");
    assert_eq!(read.skipped_fits, 1);
    assert_eq!(read.unknown_items, 1);
    assert_eq!(read.fits.len(), 2);
    let fit = &read.fits[0];
    assert_eq!((fit.name.as_str(), fit.ship), ("Brawler", Some(rifter)));
    assert_eq!(fit.notes, "for roams");
    assert_eq!(fit.modified, 1_767_323_045);
    assert_eq!(fit.sec_status, Some(-2.5));
    assert!(fit.ignore_restrictions);
    assert_eq!(fit.implant_source, ImplantSource::Character);
    assert!(
        matches!(&fit.damage_profile, DamageProfile::Pattern { name, .. } if name == "[Generic]EM"),
        "{:?}",
        fit.damage_profile
    );

    // The empty position between the guns is kept, so the second gun stays third.
    assert_eq!(fit.high.len(), 3);
    let first = fit.high[0].as_ref().expect("a gun");
    assert_eq!((first.type_id, first.charge), (gun, Some(ammo)));
    assert_eq!(first.state, ModuleState::Overload);
    assert!(fit.high[1].is_none());
    assert_eq!(
        fit.high[2].as_ref().map(|m| m.state),
        Some(ModuleState::Offline)
    );

    let mutated = fit.mid[0].as_ref().expect("the web");
    assert_eq!(mutated.type_id, abyssal);
    let mutation = mutated.mutation.as_ref().expect("it is mutated");
    assert_eq!((mutation.base, mutation.mutaplasmid), (web, muta));
    assert_eq!(mutation.attrs.get(&20), Some(&-62.0));

    assert_eq!(
        fit.low[0].as_ref().map(|m| (m.type_id, m.state)),
        Some((dc, ModuleState::Online))
    );
    assert_eq!(fit.rigs, [Some(rig)]);
    assert!(!fit.rig_active(0));

    assert_eq!(fit.drones.len(), 1);
    assert_eq!(
        (
            fit.drones[0].type_id,
            fit.drones[0].count,
            fit.drones[0].active
        ),
        (drone, 5, 3)
    );
    assert_eq!(fit.cargo, [(paste, 50)]);
    assert_eq!(fit.implants, [implant]);
    assert!(!fit.implant_active(implant));
    assert_eq!(fit.boosters.len(), 1);
    assert_eq!(fit.boosters[0].side_effects, [42]);

    assert_eq!(fit.projected.modules.len(), 1);
    assert_eq!(fit.projected.modules[0].range, Some(5000.0));
    assert_eq!(fit.projected.env.len(), 1);
    assert_eq!(fit.projected.env[0].type_id, black_hole);

    // The Wolf projects onto the Rifter and boosts it; the fit that is gone does neither.
    assert_eq!(read.projected.len(), 1);
    let link = read.projected[0];
    assert_eq!((link.onto, link.from, link.amount), (0, 1, 3));
    assert!(!link.active);
    assert_eq!(link.range, Some(1000.0));
    assert_eq!(read.command.len(), 1);
    assert_eq!((read.command[0].onto, read.command[0].from), (0, 1));
}

#[test]
fn an_old_database_without_the_newer_columns_reads() {
    let Some((catalog, _)) = setup() else {
        return;
    };
    let (rifter, gun) = (id(catalog, "Rifter"), id(catalog, "200mm AutoCannon II"));
    let path = database(
        "old",
        &format!(
            "CREATE TABLE fits (ID INTEGER PRIMARY KEY, shipID, name);
CREATE TABLE modules (ID INTEGER PRIMARY KEY, fitID, itemID, state);
INSERT INTO fits VALUES (1, {rifter}, 'Old');
INSERT INTO modules VALUES (1, 1, {gun}, 1);"
        ),
    );
    let read = pyfa::read(catalog, &path).expect("the database reads");
    assert_eq!(read.fits.len(), 1);
    let fit = &read.fits[0];
    assert_eq!(fit.name, "Old");
    assert_eq!(fit.high[0].as_ref().map(|m| m.type_id), Some(gun));
    assert_eq!(fit.damage_profile, DamageProfile::Uniform);
}

#[test]
fn a_file_that_is_no_pyfa_database_is_refused() {
    let Some((catalog, _)) = setup() else {
        return;
    };
    let path = database("other", "CREATE TABLE notes (text);");
    assert!(pyfa::read(catalog, &path).is_err());
}

#[test]
fn a_fit_is_found_again_whatever_efa_added_to_it() {
    let Some((catalog, _)) = setup() else {
        return;
    };
    let rifter = id(catalog, "Rifter");
    let gun = id(catalog, "200mm AutoCannon II");
    let path = database(
        "same",
        &format!(
            "CREATE TABLE fits (ID INTEGER PRIMARY KEY, shipID, name);
CREATE TABLE modules (ID INTEGER PRIMARY KEY, fitID, itemID, state);
INSERT INTO fits VALUES (1, {rifter}, 'Mine');
INSERT INTO modules VALUES (1, 1, {gun}, 1);"
        ),
    );
    let read = pyfa::read(catalog, &path).expect("the database reads");
    let mut kept = read.fits[0].clone();
    kept.uid = 7;
    kept.modified = 123;
    assert!(pyfa::same_fit(&kept, &read.fits[0]));
    kept.high[0].as_mut().expect("the gun").state = ModuleState::Offline;
    assert!(!pyfa::same_fit(&kept, &read.fits[0]));
}
