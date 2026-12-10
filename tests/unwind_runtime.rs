use std::{fs, path::PathBuf, process::Command};

#[test]
fn unwind_runtime_checks_prologue_boundaries_and_metadata_bounds() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join("build/integration/unwind-runtime");
    fs::create_dir_all(&directory).unwrap();
    for name in [
        "context.zig",
        "unwind.zig",
        "lookup.zig",
        "memory.zig",
        "support.zig",
        "number.zig",
    ] {
        fs::copy(root.join("runtime").join(name), directory.join(name)).unwrap();
    }
    // The unwind API consumes memory and an NT CONTEXT record. No CPU execution
    // or host API is involved in these instruction-boundary cases.
    fs::copy(
        root.join("tests/direct/unwind-memory.zig"),
        directory.join("semantics.zig"),
    )
    .unwrap();
    fs::copy(
        root.join("tests/direct/unwind.zig"),
        directory.join("main.zig"),
    )
    .unwrap();
    let output = Command::new("zig")
        .args(["test", "main.zig"])
        .current_dir(&directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
