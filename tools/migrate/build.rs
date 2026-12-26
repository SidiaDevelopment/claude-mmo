//! `sqlx::migrate!` reads the migration files when the crate is compiled.
//! Without this line cargo does not notice a new file there and keeps the old
//! binary, which then reports "migrations applied" without the new one.
fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
