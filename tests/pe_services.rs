use std::{fs, path::PathBuf, process::Command};

#[test]
fn guest_tls_and_math_error_records_use_the_guest_layout() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join("build/integration/pe-services");
    fs::create_dir_all(&directory).unwrap();
    for name in [
        "tls.zig",
        "fls.zig",
        "matherr.zig",
        "callback.zig",
        "abi.zig",
        "crt.zig",
        "signals.zig",
        "context.zig",
        "unwind.zig",
        "lookup.zig",
        "exceptions.zig",
        "memory.zig",
        "support.zig",
        "number.zig",
    ] {
        fs::copy(root.join("runtime").join(name), directory.join(name)).unwrap();
    }
    for (source, destination) in [
        ("pe-state.zig", "semantics.zig"),
        ("pe-services.zig", "main.zig"),
        ("crt-table-profile.zig", "profile.zig"),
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
