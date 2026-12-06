// SPDX-License-Identifier: AGPL-3.0-only
//
// Compiles in the accelerator pack pins from `packaging/accelerators.toml`, or
// from the folder `NOFLEX_MODEL_PINS` names, as a sandboxed build has them.

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=NOFLEX_MODEL_PINS");
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("manifest directory"));
    let pins = env::var_os("NOFLEX_MODEL_PINS")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../packaging"));
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("build output directory"));
    let pin = pins.join("accelerators.toml");
    println!("cargo:rerun-if-changed={}", pin.display());
    fs::copy(&pin, output.join("accelerators.toml")).unwrap_or_else(|e| {
        panic!(
            "read the accelerator pins {}: {e}; set NOFLEX_MODEL_PINS to the folder holding it",
            pin.display()
        )
    });
    // The pins are chosen by the target the server is built for.
    println!(
        "cargo:rustc-env=NOFLEX_TARGET={}",
        env::var("TARGET").expect("target")
    );
}
