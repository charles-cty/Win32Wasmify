use std::fs;
use std::path::PathBuf;
use std::process::Command;

use win32wasmify::pe::{ExportTarget, Image, ImportSymbol};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn runtime_pe_loader_matches_host_mapping_and_releases_memory() {
    let root = root();
    let directory = root.join(format!(
        "build/integration/dynamic-pe-{}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    for name in [
        "pe.zig",
        "memory.zig",
        "lookup.zig",
        "library.zig",
        "value.zig",
        "data.zig",
    ] {
        fs::copy(root.join("runtime").join(name), directory.join(name)).unwrap();
    }
    let mut profile = win32wasmify::zig::Module::default();
    profile.bindings.push(win32wasmify::zig::Binding {
        name: "uses_sdk".into(),
        public: true,
        value: win32wasmify::zig::Expression::Bool(false),
    });
    fs::write(directory.join("profile.zig"), profile.to_string()).unwrap();
    fs::copy(
        root.join("tests/runtime/pe.zig"),
        directory.join("test.zig"),
    )
    .unwrap();
    let mut cases = Vec::new();
    for (index, name) in [
        "image32.exe",
        "image64.exe",
        "exports32.dll",
        "exports64.dll",
        "leaf32.dll",
        "leaf64.dll",
        "branch32.dll",
        "branch64.dll",
        "tls32.exe",
        "tls64.exe",
    ]
    .iter()
    .enumerate()
    {
        let file = fs::read(root.join("build/fixtures").join(name)).unwrap();
        let image = Image::parse(file.clone()).unwrap();
        let bases = [
            image.preferred_base - 0x200000,
            image.preferred_base + 0x300000,
        ];
        fs::write(directory.join(format!("{index}.raw")), file).unwrap();
        let original = image.load(image.preferred_base).unwrap();
        let export_rva = |name: &str| {
            original
                .export(&ImportSymbol::Name(name.into()))
                .map(|export| match export.target {
                    ExportTarget::Address(address) => address - original.base,
                    _ => panic!("expected address export"),
                })
        };
        cases.push(serde_json::json!({
            "guest64": name.contains("64"), "bases": bases,
            "imports": original.imports.iter().map(|import| serde_json::json!({
                "library": import.library, "iat": import.iat_rva,
                "name": if let ImportSymbol::Name(name) = &import.symbol { Some(name) } else { None },
                "ordinal": if let ImportSymbol::Ordinal(ordinal) = import.symbol { Some(ordinal) } else { None },
            })).collect::<Vec<_>>(),
            "protections": original.protections.iter().map(|(range, permissions)| serde_json::json!({ "rva": range.start, "length": range.end - range.start, "read": permissions.read, "write": permissions.write, "execute": permissions.execute })).collect::<Vec<_>>(),
            "pointer": export_rva("exported_pointer"), "data": export_rva("exported_data"),
        }));
        for (direction, base) in bases.into_iter().enumerate() {
            fs::write(
                directory.join(format!("{index}-{direction}.mem")),
                image.load(base).unwrap().bytes,
            )
            .unwrap();
        }
    }
    fs::write(
        directory.join("cases.json"),
        serde_json::to_vec(&cases).unwrap(),
    )
    .unwrap();
    let result = Command::new("zig")
        .arg("test")
        .arg(directory.join("test.zig"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn portable_runtime_pe_loading_runs_in_standard_wasm_without_native_imports() {
    let root = root();
    let directory = root.join(format!(
        "build/integration/dynamic-wasm-{}",
        std::process::id()
    ));
    let prefix = directory.join("output");
    let cache = directory.join("cache");
    for command in [
        Command::new("zig")
            .arg("build")
            .arg("--build-file")
            .arg(root.join("tests/runtime/pe-loader-build.zig"))
            .arg("--prefix")
            .arg(&prefix)
            .arg("--cache-dir")
            .arg(cache)
            .arg("-Dnative=false"),
        Command::new("wasm-tools")
            .arg("validate")
            .arg(prefix.join("bin/program.wasm")),
        Command::new("node")
            .arg(root.join("tests/runtime/run-pe-loader.mjs"))
            .arg(prefix.join("bin/program.wasm")),
    ] {
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{command:?}\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
    fs::remove_dir_all(directory).unwrap();
}
