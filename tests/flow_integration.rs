use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn check(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn generated_dispatch_preserves_execution_boundaries_without_tail_calls() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join(format!("build/integration/flow-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    for name in [
        "semantics.zig",
        "x86.zig",
        "support.zig",
        "check.zig",
        "run.mjs",
    ] {
        fs::copy(root.join("tests/flow").join(name), directory.join(name)).unwrap();
    }
    fs::copy(root.join("runtime/flow.zig"), directory.join("flow.zig")).unwrap();
    for (name, module) in [
        (
            "blocks.zig",
            win32wasmify::flow::blocks([16, 17, 32, 33].into_iter()),
        ),
        (
            "regions.zig",
            win32wasmify::flow::grouped_regions(vec![vec![16, 17], vec![32, 33]]),
        ),
        ("empty.zig", win32wasmify::flow::regions(std::iter::empty())),
    ] {
        fs::write(directory.join(name), module.to_string()).unwrap();
    }
    check(
        Command::new("zig")
            .arg("test")
            .arg(directory.join("check.zig")),
    );
    let wasm = directory.join("flow.wasm");
    // Do not enable the Wasm tail-call feature. A small host stack also catches
    // ordinary recursive dispatch that native Debug execution would exhaust.
    check(
        Command::new("zig")
            .arg("build-exe")
            .arg(directory.join("check.zig"))
            .args([
                "-target",
                "wasm32-freestanding",
                "-O",
                "ReleaseSafe",
                "-fllvm",
                "-fno-entry",
                "-rdynamic",
                "-fstrip",
                "--stack",
                "1048576",
            ])
            .arg(format!("-femit-bin={}", wasm.display())),
    );
    check(
        Command::new("wasm-tools")
            .args(["validate", "--features=-tail-call"])
            .arg(&wasm),
    );
    check(
        Command::new("node")
            .args(["--stack-size=256", "--liftoff-only", "--no-wasm-tier-up"])
            .arg(directory.join("run.mjs"))
            .arg(&wasm),
    );
    fs::remove_dir_all(directory).unwrap();
}
