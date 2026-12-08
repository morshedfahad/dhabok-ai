//! Rebuilds this crate when a migration is added or changed: the migrations
//! are embedded by `sqlx::migrate!`, which Cargo doesn't otherwise watch, so a
//! cached build could ship without a new migration.

fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
