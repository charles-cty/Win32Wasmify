use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use win32wasmify::api;
use win32wasmify::backend::{self, Profile};
use win32wasmify::memory::Permissions;
use win32wasmify::model::Program;
use win32wasmify::pe::{ExportTarget, Image, ImportSymbol};
use win32wasmify::runtime::X86;

fn command(command: &mut Command) {
    let result = command.output().unwrap();
    assert!(
        result.status.success(),
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn callback_frames_reenter_the_guest_and_resume_staged_and_generic_api_returns() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join(format!(
        "build/integration/callbacks-{}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    let program =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    let mut entries = BTreeMap::new();
    let mut cases = Vec::new();
    for width in [32, 64] {
        let file = Image::parse(
            fs::read(root.join(format!("build/fixtures/callbacks{width}.exe"))).unwrap(),
        )
        .unwrap();
        let mut image = file
            .load(if width == 32 {
                0x60000000
            } else {
                file.preferred_base
            })
            .unwrap();
        assert_eq!(image.imports.len(), 1);
        // The fixture API has two integer arguments, just like this catalog thunk.
        image.imports[0].library = "kernel32.dll".into();
        image.imports[0].symbol = ImportSymbol::Name("GetProcAddress".into());
        let api_base = if width == 32 { 0x50000000 } else { 0x50010000 };
        let bound = api::bind(&mut image, api_base).unwrap();
        let mut cpu = if width == 32 {
            X86::user32(&program)
        } else {
            X86::user64(&program)
        }
        .unwrap();
        cpu.machine
            .memory
            .map(bound.base, bound.bytes.clone(), Permissions::READ_EXECUTE)
            .unwrap();
        let ret = win32wasmify::stage::instruction(cpu, bound.base)
            .unwrap()
            .unwrap();
        entries.insert(bound.base, ret);
        entries.extend(win32wasmify::stage::image(&program, &image, width == 64).unwrap());
        let address = |name: &str| match image
            .export(&ImportSymbol::Name(name.into()))
            .unwrap()
            .target
        {
            ExportTarget::Address(address) => address,
            _ => panic!("expected address export"),
        };
        cases.push(serde_json::json!({
            "guest64": width == 64, "base": image.base, "entry": image.entry,
            "api": bound.base, "continuation": bound.base + 0x800,
            "rounds": address("Rounds"), "depth": address("Depth"),
            "code": bound.entries[0].code,
            "protections": image.protections.iter().map(|(range, permissions)|serde_json::json!({"start":range.start,"length":range.end-range.start,"read":permissions.read,"write":permissions.write,"execute":permissions.execute})).collect::<Vec<_>>(),
        }));
        fs::write(directory.join(format!("image{width}.mem")), image.bytes).unwrap();
        fs::write(directory.join(format!("api{width}.mem")), bound.bytes).unwrap();
    }
    fs::write(
        directory.join("cases.json"),
        serde_json::to_vec(&cases).unwrap(),
    )
    .unwrap();
    backend::emit_runtime_with_entries(&program, &directory, Profile::Standard32, entries).unwrap();
    fs::copy(
        root.join("tests/runtime/callbacks.zig"),
        directory.join("callback-test.zig"),
    )
    .unwrap();
    command(
        Command::new("zig")
            .arg("test")
            .arg(directory.join("callback-test.zig"))
            .args(["-O", "ReleaseSafe"]),
    );
    let wasm = directory.join("callbacks.wasm");
    command(
        Command::new("zig")
            .args([
                "build-exe",
                "-target",
                "wasm32-freestanding",
                "-mcpu=baseline+tail_call",
                "-O",
                "ReleaseSafe",
                "-fno-entry",
                "-rdynamic",
            ])
            .arg(directory.join("callback-test.zig"))
            .arg(format!("-femit-bin={}", wasm.display())),
    );
    command(Command::new("wasm-tools").arg("validate").arg(&wasm));
    command(
        Command::new("node")
            .arg(root.join("tests/runtime/run-callbacks.mjs"))
            .arg(&wasm),
    );
    let native = root.join("build/callback/native");
    fs::create_dir_all(&native).unwrap();
    for entry in fs::read_dir(&directory).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file()
            && entry
                .path()
                .extension()
                .is_none_or(|extension| extension != "wasm")
        {
            fs::copy(entry.path(), native.join(entry.file_name())).unwrap();
        }
    }
    fs::copy(
        root.join("runtime/native_memory.zig"),
        native.join("memory.zig"),
    )
    .unwrap();
    let mut profile = win32wasmify::zig::Module::default();
    for (name, value) in [
        ("native64", true),
        ("uses_sdk", false),
        ("has_imports", false),
    ] {
        profile.bindings.push(win32wasmify::zig::Binding {
            name: name.into(),
            public: true,
            value: win32wasmify::zig::Expression::Bool(value),
        });
    }
    fs::write(native.join("profile.zig"), profile.to_string()).unwrap();
    let native_wasm = native.join("program.wasm");
    command(
        Command::new("zig")
            .args([
                "build-exe",
                "-target",
                "wasm64-freestanding",
                "-mcpu=baseline+tail_call",
                "-O",
                "ReleaseSafe",
                "-fno-entry",
                "-rdynamic",
            ])
            .arg(native.join("callback-test.zig"))
            .arg(format!("-femit-bin={}", native_wasm.display())),
    );
    command(Command::new("wasm-tools").arg("validate").arg(native_wasm));
    fs::remove_dir_all(directory).unwrap();
}
