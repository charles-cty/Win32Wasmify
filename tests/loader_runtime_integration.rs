use std::fs;
use std::path::PathBuf;
use std::process::Command;

use win32wasmify::backend::{self, Profile};
use win32wasmify::loader::{Inputs, Resource};
use win32wasmify::model::Program;
use win32wasmify::pe::Image;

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
fn dynamic_pe_apis_initialize_tls_roll_back_failures_and_reenter_the_loader() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let program =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    for width in [32, 64] {
        let name = format!("dynamic-reentrant{width}.exe");
        let image =
            Image::parse(fs::read(root.join("build/fixtures").join(&name)).unwrap()).unwrap();
        let resources: Vec<_> = ["leaf", "plugin", "fail", "error", "nested"]
            .into_iter()
            .map(|name| Resource {
                name: format!("dynamic-{name}.dll"),
                bytes: fs::read(root.join(format!("build/fixtures/dynamic-{name}{width}.dll")))
                    .unwrap(),
            })
            .collect();
        let directory = root.join(format!(
            "build/integration/dynamic-apis{width}-{}",
            std::process::id()
        ));
        backend::emit_process(
            &program,
            &image,
            image.preferred_base,
            Inputs {
                executable_name: &name,
                libraries: &[],
                resources: &resources,
            },
            &directory,
            Profile::Standard32,
            &Default::default(),
        )
        .unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.join("image.json")).unwrap()).unwrap();
        assert_eq!(
            manifest["modules"].as_array().unwrap().len(),
            1,
            "Runtime resources must not become static modules"
        );
        assert_eq!(manifest["files"].as_array().unwrap().len(), resources.len());
        command(
            Command::new("zig")
                .arg("build")
                .arg("--build-file")
                .arg(directory.join("build.zig")),
        );
        let wasm = directory.join("zig-out/bin/program.wasm");
        command(Command::new("wasm-tools").arg("validate").arg(&wasm));
        command(
            Command::new("node")
                .arg(root.join("tests/runtime/run-dynamic.mjs"))
                .arg(wasm)
                .arg("18")
                .arg("18"),
        );
        fs::remove_dir_all(directory).unwrap();

        let directory = root.join(format!("build/dynamic/native{width}"));
        backend::emit_process(
            &program,
            &image,
            if width == 32 {
                0x40000000
            } else {
                image.preferred_base
            },
            Inputs {
                executable_name: &name,
                libraries: &[],
                resources: &[],
            },
            &directory,
            Profile::WaniNative64,
            &Default::default(),
        )
        .unwrap();
        command(
            Command::new("zig")
                .arg("build")
                .arg("--build-file")
                .arg(directory.join("build.zig"))
                .arg(format!(
                    "-Dwani-sdk={}/.local/share/wani/sdk64",
                    std::env::var("HOME").unwrap()
                )),
        );
        command(
            Command::new("wasm-tools")
                .arg("validate")
                .arg(directory.join("zig-out/bin/program.wasm")),
        );
        let inputs = directory.join("input");
        fs::create_dir_all(&inputs).unwrap();
        for resource in &resources {
            fs::write(inputs.join(&resource.name), &resource.bytes).unwrap();
        }
    }
}

#[test]
fn runtime_module_ownership_and_mapping_failures_use_real_pe_tables() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let output = root.join(format!(
        "build/integration/module-manager-{}",
        std::process::id()
    ));
    let program =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    backend::emit_runtime(&program, &output, Profile::Standard32).unwrap();
    fs::copy(
        root.join("tests/runtime/loader.zig"),
        output.join("loader-test.zig"),
    )
    .unwrap();
    let mut payload = Vec::new();
    let mut cases = Vec::new();
    for width in [32, 64] {
        let main_file = fs::read(root.join(format!("build/fixtures/image{width}.exe"))).unwrap();
        fs::write(output.join(format!("loader-main{width}.raw")), &main_file).unwrap();
        let main = Image::parse(main_file).unwrap().load(0x30000000).unwrap();
        fs::write(output.join(format!("loader-main{width}.mem")), &main.bytes).unwrap();
        let mut files = Vec::new();
        for (name, stem) in [
            ("branch.dll", "branch"),
            ("leaf.dll", "leaf"),
            ("exports.dll", "exports"),
            ("peer.dll", "branch"),
            ("cycle-a.dll", "cycle-a"),
            ("cycle-b.dll", "cycle-b"),
        ] {
            let mut bytes =
                fs::read(root.join(format!("build/fixtures/{stem}{width}.dll"))).unwrap();
            let pe = u32::from_le_bytes(bytes[0x3c..0x40].try_into().unwrap()) as usize;
            let optional = pe + 24;
            bytes[optional + 16..optional + 20].fill(0);
            let directories = optional + if width == 64 { 112 } else { 96 };
            bytes[directories + 9 * 8..directories + 10 * 8].fill(0);
            let offset = payload.len();
            files.push(serde_json::json!({"name": name, "offset": offset, "bytes": bytes.len()}));
            payload.extend(bytes);
        }
        cases.push(serde_json::json!({"guest64": width == 64, "main_base": main.base, "main_entry": main.entry, "files": files}));
    }
    fs::write(output.join("loader-files.bin"), payload).unwrap();
    fs::write(
        output.join("loader-cases.json"),
        serde_json::to_vec(&cases).unwrap(),
    )
    .unwrap();
    let result = Command::new("zig")
        .arg("test")
        .arg(output.join("loader-test.zig"))
        .args(["-O", "ReleaseSafe"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    fs::remove_dir_all(output).unwrap();
}
