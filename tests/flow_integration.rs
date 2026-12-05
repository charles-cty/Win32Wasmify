use std::fs;
use std::path::PathBuf;
use std::process::Command;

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
fn generated_tail_dispatch_has_bounded_stack_for_known_and_unknown_targets() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root
        .join("build/integration")
        .join(format!("flow-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join("blocks.zig"),
        win32wasmify::flow::blocks([0, 2].into_iter()).to_string(),
    )
    .unwrap();
    fs::copy(
        root.join("tests/flow/runtime.zig"),
        directory.join("flow.zig"),
    )
    .unwrap();
    fs::copy(
        root.join("tests/flow/harness.zig"),
        directory.join("harness.zig"),
    )
    .unwrap();
    command(
        Command::new("zig")
            .arg("test")
            .arg(directory.join("harness.zig"))
            .args(["-O", "ReleaseSafe"]),
    );
    for arch in ["wasm32", "wasm64"] {
        let output = directory.join(format!("{arch}.wasm"));
        command(
            Command::new("zig")
                .args([
                    "build-exe",
                    "-target",
                    &format!("{arch}-freestanding"),
                    "-mcpu=baseline+tail_call",
                    "-O",
                    "ReleaseSafe",
                    "-fno-entry",
                    "-rdynamic",
                ])
                .arg(directory.join("harness.zig"))
                .arg(format!("-femit-bin={}", output.display())),
        );
        command(Command::new("wasm-tools").arg("validate").arg(&output));
        let text = directory.join(format!("{arch}.wat"));
        command(
            Command::new("wasm-tools")
                .arg("print")
                .arg(&output)
                .arg("-o")
                .arg(&text),
        );
        let code = fs::read_to_string(text).unwrap();
        // LLVM can merge the mandatory tail-call cycle into a single loop.
        assert!(code.contains("return_call") || code.contains("loop"));
        if arch == "wasm32" {
            command(
                Command::new("node")
                    .arg(root.join("tests/flow/run.mjs"))
                    .arg(output),
            );
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn generated_regions_retain_generic_escapes_and_dynamic_reentry() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root
        .join("build/integration")
        .join(format!("regions-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let hints: win32wasmify::hints::Hints =
        serde_json::from_str(r#"{"entries":[99],"regions":[[0],[99]]}"#).unwrap();
    let groups = hints.groups(0, [0, 2].into_iter()).unwrap();
    fs::write(
        directory.join("blocks.zig"),
        win32wasmify::flow::grouped_regions(groups).to_string(),
    )
    .unwrap();
    fs::copy(
        root.join("tests/flow/runtime.zig"),
        directory.join("flow.zig"),
    )
    .unwrap();
    fs::copy(
        root.join("tests/flow/harness.zig"),
        directory.join("harness.zig"),
    )
    .unwrap();
    command(
        Command::new("zig")
            .arg("test")
            .arg(directory.join("harness.zig"))
            .args(["-O", "ReleaseSafe"]),
    );
    let output = directory.join("regions.wasm");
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
            .arg(directory.join("harness.zig"))
            .arg(format!("-femit-bin={}", output.display())),
    );
    command(Command::new("wasm-tools").arg("validate").arg(&output));
    command(
        Command::new("node")
            .arg(root.join("tests/flow/run.mjs"))
            .arg(output),
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn ambiguous_and_oversized_region_hints_report_domain_errors() {
    use win32wasmify::hints::Hints;
    assert!(serde_json::from_str::<Hints>(r#"{"targets":[1]}"#).is_err());
    for regions in [
        vec![vec![]],
        vec![vec![1, 1]],
        vec![vec![1], vec![1]],
        vec![(0..257).collect()],
    ] {
        assert!(
            Hints {
                regions,
                ..Hints::default()
            }
            .validate()
            .is_err()
        );
    }
    assert!(
        Hints {
            regions: vec![vec![1]],
            ..Hints::default()
        }
        .groups(u64::MAX, std::iter::empty())
        .is_err()
    );
}
