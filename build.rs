use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=WANI_SDK");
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
