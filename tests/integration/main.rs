//! Every integration test in one binary: each test file used to link its own copy of the app,
//! which made a full test run link over a dozen huge binaries at once.

mod boosters;
mod browsers;
mod cargo;
mod characters;
mod columns;
mod common;
mod db;
mod drones;
mod efs;
mod eft;
mod implants;
mod item_stats;
mod mutations;
mod overrides;
mod pack;
mod port;
mod prices;
mod profiles;
mod pyfa;
mod stats;
mod subsystems;
mod surroundings;
mod synchronizer;
mod validation;
mod wizard;
mod wizard_damage;
