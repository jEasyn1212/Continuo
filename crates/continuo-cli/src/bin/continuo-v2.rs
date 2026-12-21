//! Batch-1 v2 command line (A6). See `src/v2/mod.rs`.
#[path = "../v2/mod.rs"]
mod v2;

fn main() {
    std::process::exit(v2::main());
}
