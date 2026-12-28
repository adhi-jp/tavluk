#[path = "build_support/fixed.rs"]
mod fixed;
#[path = "build_support/language.rs"]
mod language;

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build_support");
    println!("cargo:rerun-if-changed=i18n");

    let read = |locale| {
        let path = format!("i18n/{locale}.json");
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
    };
    let source =
        language::generate(&read("en"), &read("ja")).unwrap_or_else(|error| panic!("{error}"));
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(output.join("language_catalog.rs"), source).unwrap();

    let source = fixed::generate(&read("fixed")).unwrap_or_else(|error| panic!("{error}"));
    fs::write(output.join("fixed_catalog.rs"), source).unwrap();

    tauri_build::build();
}
