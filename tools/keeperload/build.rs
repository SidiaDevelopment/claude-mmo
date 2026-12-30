//! `sqlx::migrate!` reads the migration files when the crate is compiled.

fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
