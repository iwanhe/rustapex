//! `sqlx::migrate!` embeds the migration files at compile time. Tell Cargo to rebuild this crate
//! whenever a migration is added or changed; otherwise a stale build can miss new migrations.
fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
