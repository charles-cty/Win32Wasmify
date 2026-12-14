use std::path::PathBuf;

use sha2::{Digest, Sha256};

fn compiler_identity() -> String {
    let mut files = vec![
        PathBuf::from("Cargo.lock"),
        PathBuf::from("Cargo.toml"),
        PathBuf::from("build.rs"),
    ];
    for directory in ["src", "runtime"] {
        println!("cargo:rerun-if-changed={directory}");
        files.extend(
            std::fs::read_dir(directory)
                .unwrap()
                .map(|item| item.unwrap().path())
                .filter(|path| {
                    matches!(
                        path.extension().and_then(|ext| ext.to_str()),
                        Some("rs" | "zig")
                    )
                }),
        );
    }
    files.sort();
    let mut digest = Sha256::new();
    for feature in ["CARGO_FEATURE_KNOWN_BITS", "CARGO_FEATURE_LOOP_PEELING"] {
        if std::env::var_os(feature).is_some() {
            digest.input(feature.as_bytes());
        }
    }
    for path in files {
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes = std::fs::read(&path).unwrap();
        digest.input(path.to_str().unwrap().replace('\\', "/").as_bytes());
        digest.input([0]);
        digest.input((bytes.len() as u64).to_le_bytes());
        digest.input(bytes);
    }
    format!("{:x}", digest.result())
}

fn main() {
    println!("cargo:rustc-env=W32W_COMPILER_ID={}", compiler_identity());
    println!("cargo:rerun-if-env-changed=WANI_SDK");
    if std::env::var_os("CARGO_FEATURE_SDK").is_none() {
        return;
    }
    let sdk = std::env::var_os("WANI_SDK")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let data = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(
                        std::env::var_os("HOME").expect("Set WANI_SDK to the WANI SDK directory"),
                    )
                    .join(".local/share")
                });
            data.join("wani/sdk64")
        });
    let catalog = sdk.join("pe-exports.json");
    println!("cargo:rerun-if-changed={}", catalog.display());
    std::fs::copy(
        &catalog,
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("pe-exports.json"),
    )
    .unwrap_or_else(|error| {
        panic!(
            "Cannot read {}: {error}. Build the WANI PE SDK and set WANI_SDK.",
            catalog.display()
        )
    });
    let archive = sdk.join("lib/wani-win32.a");
    println!("cargo:rerun-if-changed={}", archive.display());
    std::fs::copy(
        &archive,
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("wani-win32.a"),
    )
    .unwrap_or_else(|error| panic!("Cannot read {}: {error}", archive.display()));
}
