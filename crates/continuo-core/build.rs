#[path = "build/rules.rs"]
mod rules;

use std::{env, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    for path in rules::CODE {
        println!("cargo:rerun-if-changed={}", root.join(path).display());
    }
    // Cargo runs this again by itself for other features.
    let mut features: Vec<String> = env::vars()
        .filter_map(|(name, _)| Some(name.strip_prefix("CARGO_FEATURE_")?.to_owned()))
        .collect();
    features.sort_unstable();
    let number = rules::number(&root, &features).unwrap_or_default();
    println!("cargo:rustc-env=CONTINUO_RULES={number}");
}
