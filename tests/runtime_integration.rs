use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use win32wasmify::backend;
use win32wasmify::model::Program;
use win32wasmify::pe::Image;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn model() -> &'static Program {
    static MODEL: OnceLock<Program> = OnceLock::new();
    MODEL.get_or_init(|| {
        Program::parse(
            &fs::read_to_string(root().join("build/model/x86.ir"))
                .expect("run `zig build model-ir` first"),
        )
        .unwrap()
    })
}

fn command(command: &mut Command) {
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("{command:?}: {error}"));
    assert!(
        output.status.success(),
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn directory(name: &str) -> PathBuf {
    let directory = root()
        .join("build/integration")
        .join(format!("generic-{name}-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn validate(path: &Path) {
    command(Command::new("wasm-tools").arg("validate").arg(path));
}

#[test]
fn generic_zig_runtime_executes_the_full_model_on_native_and_standard_wasm() {
    let directory = directory("model");
    backend::emit_runtime(model(), &directory).unwrap();
    command(
        Command::new("zig")
            .arg("test")
            .arg("--dep")
            .arg("model")
            .arg(format!(
                "-Mroot={}",
                root().join("tests/runtime/model.zig").display()
            ))
            .arg(format!("-Mmodel={}", directory.join("model.zig").display())),
    );
    for arch in ["wasm32", "wasm64"] {
        let output = directory.join(format!("{arch}.wasm"));
        command(
            Command::new("zig")
                .args([
                    "build-exe",
                    "-target",
                    &format!("{arch}-freestanding"),
                    "-O",
                    "ReleaseSafe",
                    "-fno-entry",
                    "-rdynamic",
                    "--dep",
                    "model",
                ])
                .arg(format!(
                    "-Mroot={}",
                    root().join("tests/runtime/wasm.zig").display()
                ))
                .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
                .arg(format!("-femit-bin={}", output.display())),
        );
        validate(&output);
        if arch == "wasm32" {
            command(
                Command::new("node")
                    .arg(root().join("tests/runtime/run.mjs"))
                    .arg(output),
            );
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn pe32_and_pe64_compile_to_zig_and_execute_after_relocation_in_wasm() {
    let directory = directory("pe");
    for width in [32, 64] {
        let image = Image::parse(
            fs::read(root().join(format!("build/fixtures/image{width}.exe")))
                .expect("run `zig build fixtures` first"),
        )
        .unwrap();
        for (index, base) in [
            image.preferred_base,
            image.preferred_base - 0x100000,
            image.preferred_base + 0x200000,
        ]
        .into_iter()
        .enumerate()
        {
            let output = directory.join(format!("pe{width}-{index}"));
            if width == 32 && index == 0 {
                command(
                    Command::new(env!("CARGO_BIN_EXE_win32wasmify"))
                        .arg("emit-pe")
                        .arg(root().join("build/model/x86.ir"))
                        .arg(root().join("build/fixtures/image32.exe"))
                        .arg(&output)
                        .arg(format!("0x{base:x}")),
                );
            } else {
                backend::emit_pe(model(), &image, base, &output).unwrap();
            }
            command(
                Command::new("zig")
                    .arg("build")
                    .arg("-Doptimize=ReleaseSafe")
                    .current_dir(&output),
            );
            let wasm = output.join("zig-out/bin/program.wasm");
            validate(&wasm);
            command(
                Command::new("node")
                    .arg(root().join("tests/runtime/run-pe.mjs"))
                    .arg(wasm)
                    .arg("13"),
            );
        }
    }
    let imports =
        Image::parse(fs::read(root().join("build/fixtures/imports64.exe")).unwrap()).unwrap();
    assert!(
        backend::emit_pe(
            model(),
            &imports,
            imports.preferred_base,
            &directory.join("imports")
        )
        .is_err()
    );
    fs::remove_dir_all(directory).unwrap();
}
