use std::{fs, path::PathBuf, process::Command};

#[test]
fn floating_context_checks_groups_raw_bits_and_guest_layouts() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join("build/integration/floating-runtime");
    fs::create_dir_all(&directory).unwrap();
    for name in ["context.zig", "memory.zig", "support.zig", "number.zig"] {
        fs::copy(root.join("runtime").join(name), directory.join(name)).unwrap();
    }
    for (source, destination) in [
        ("unwind-memory.zig", "semantics.zig"),
        ("floating.zig", "main.zig"),
    ] {
        fs::copy(
            root.join("tests/direct").join(source),
            directory.join(destination),
        )
        .unwrap();
    }
    let output = Command::new("zig")
        .args(["test", "main.zig"])
        .current_dir(directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
