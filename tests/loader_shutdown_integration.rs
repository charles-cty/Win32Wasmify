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
fn loaded_dlls_follow_thread_return_and_explicit_process_exit_notifications() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let program =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    for width in [32, 64] {
        let resources: Vec<_> = ["leaf", "plugin"]
            .into_iter()
            .map(|name| Resource {
                name: format!("shutdown-{name}.dll"),
                bytes: fs::read(root.join(format!("build/fixtures/shutdown-{name}{width}.dll")))
                    .unwrap(),
            })
            .collect();
        for mode in ["return", "exit"] {
            for profile in [Profile::Standard32, Profile::WaniNative64] {
                let native = profile == Profile::WaniNative64;
                let name = if native {
                    format!("shutdown-{mode}-file{width}.exe")
                } else {
                    format!("shutdown-{mode}{width}.exe")
                };
                let image =
                    Image::parse(fs::read(root.join("build/fixtures").join(&name)).unwrap())
                        .unwrap();
                let directory = if native {
                    root.join(format!("build/shutdown/native-{mode}{width}"))
                } else {
                    root.join(format!(
                        "build/integration/shutdown-{mode}{width}-{}",
                        std::process::id()
                    ))
                };
                backend::emit_process(
                    &program,
                    &image,
                    if native && width == 32 {
                        0x40000000
                    } else {
                        image.preferred_base
                    },
                    Inputs {
                        executable_name: &name,
                        libraries: &[],
                        resources: if native { &[] } else { &resources },
                    },
                    &directory,
                    profile,
                    &Default::default(),
                )
                .unwrap();
                let mut build = Command::new("zig");
                build
                    .arg("build")
                    .arg("--build-file")
                    .arg(directory.join("build.zig"));
                if native {
                    build.arg(format!(
                        "-Dwani-sdk={}/.local/share/wani/sdk64",
                        std::env::var("HOME").unwrap()
                    ));
                }
                command(&mut build);
                let wasm = directory.join("zig-out/bin/program.wasm");
                command(Command::new("wasm-tools").arg("validate").arg(&wasm));
                if native {
                    let input = directory.join("input");
                    fs::create_dir_all(&input).unwrap();
                    for resource in &resources {
                        fs::write(input.join(&resource.name), &resource.bytes).unwrap();
                    }
                } else {
                    command(
                        Command::new("node")
                            .arg(root.join("tests/runtime/run-dynamic.mjs"))
                            .arg(&wasm)
                            .arg("4")
                            .arg(if mode == "return" { "6" } else { "4" }),
                    );
                    fs::remove_dir_all(directory).unwrap();
                }
            }
        }
    }
}
