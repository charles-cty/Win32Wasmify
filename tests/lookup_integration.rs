use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use win32wasmify::api::Api;
use win32wasmify::backend::{self, Profile};
use win32wasmify::loader::{Inputs, Library};
use win32wasmify::model::Program;
use win32wasmify::pe::{Architecture, ExportTarget, Image, ImportSymbol};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn model() -> &'static Program {
    static MODEL: OnceLock<Program> = OnceLock::new();
    MODEL.get_or_init(|| {
        Program::parse(&fs::read_to_string(root().join("build/model/x86.ir")).unwrap()).unwrap()
    })
}
fn command(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
fn fixture(name: &str) -> Image {
    Image::parse(fs::read(root().join("build/fixtures").join(name)).unwrap()).unwrap()
}

#[test]
fn sdk_catalog_images_parse_and_export_canonical_guest_addresses() {
    for architecture in [Architecture::X86, Architecture::X64] {
        let base = if architecture == Architecture::X86 {
            0x70000000
        } else {
            0x170000000
        };
        let bound = win32wasmify::lookup::sdk(architecture, base, Api::ALL).unwrap();
        for module in &bound.modules {
            let offset = (module.base - base) as usize;
            let image = Image::parse(bound.bytes[offset..offset + module.bytes].to_vec()).unwrap();
            let image = image.load(module.base).unwrap();
            assert_eq!(image.exports.len(), Api::ALL.len());
            for (index, api) in Api::ALL.iter().enumerate() {
                assert_eq!(
                    Api::find(&module.name, &ImportSymbol::Name(api.name().into())),
                    Some(*api)
                );
                let target = &image
                    .export(&ImportSymbol::Name(api.name().into()))
                    .unwrap()
                    .target;
                if module.name == "kernel32.dll" {
                    assert!(
                        matches!(target, ExportTarget::Address(address) if *address == bound.entries[index].address)
                    );
                } else {
                    assert!(
                        matches!(target, ExportTarget::Forwarder(name) if *name == format!("kernel32.{}", api.name()))
                    );
                }
            }
        }
    }
}

#[test]
fn guest_export_queries_observe_mutation_aliases_data_and_protection() {
    let directory = root().join(format!(
        "build/integration/lookup-tables-{}",
        std::process::id()
    ));
    backend::emit_runtime(model(), &directory, Profile::Standard32).unwrap();
    for (width, base) in [(32, 0x60000000), (64, 0x162000000)] {
        let loaded = fixture(&format!("exports{width}.dll")).load(base).unwrap();
        fs::write(directory.join(format!("exports{width}.mem")), loaded.bytes).unwrap();
    }
    let sdk = win32wasmify::lookup::sdk(Architecture::X64, 0x70000000, Api::ALL).unwrap();
    fs::write(directory.join("sdk.mem"), sdk.bytes).unwrap();
    fs::copy(
        root().join("tests/runtime/lookup.zig"),
        directory.join("lookup-test.zig"),
    )
    .unwrap();
    command(
        Command::new("zig")
            .arg("test")
            .arg(directory.join("lookup-test.zig")),
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn generated_portable_queries_execute_real_pe_calls_without_wasm_imports() {
    for width in [32, 64] {
        let directory = root().join(format!(
            "build/integration/lookup-pe{width}-{}",
            std::process::id()
        ));
        let executable_name = format!("lookup{width}.exe");
        let image = fixture(&executable_name);
        let libraries = [Library {
            name: "exports.dll".into(),
            image: fixture(&format!("exports{width}.dll")),
            base: None,
        }];
        backend::emit_process(
            model(),
            &image,
            image.preferred_base,
            Inputs {
                executable_name: &executable_name,
                libraries: &libraries,
                resources: &[],
            },
            &directory,
            Profile::Standard32,
            &Default::default(),
        )
        .unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.join("image.json")).unwrap()).unwrap();
        assert_eq!(manifest["lookup"][0]["name"], executable_name);
        assert_eq!(manifest["lookup"].as_array().unwrap().len(), 4);
        command(Command::new("zig").arg("build").current_dir(&directory));
        let wasm = directory.join("zig-out/bin/program.wasm");
        command(Command::new("wasm-tools").arg("validate").arg(&wasm));
        command(
            Command::new("node")
                .arg(root().join("tests/runtime/run-pe.mjs"))
                .arg(&wasm)
                .arg("13"),
        );
        if width == 32 {
            command(
                Command::new("zig")
                    .args(["build", "-Dregions=false"])
                    .current_dir(&directory),
            );
            command(
                Command::new("node")
                    .arg(root().join("tests/runtime/run-pe.mjs"))
                    .arg(&wasm)
                    .arg("13"),
            );
        }
        fs::remove_dir_all(directory).unwrap();
    }
}
