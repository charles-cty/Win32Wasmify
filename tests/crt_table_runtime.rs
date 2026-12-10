use std::{fs, path::PathBuf, process::Command};

#[test]
fn crt_termination_keeps_thread_handlers_and_process_abort_behavior() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join("build/integration/crt-terminate-runtime");
    fs::create_dir_all(&directory).unwrap();
    for name in [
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
        ("unwind-memory.zig", "semantics.zig"),
        ("crt-terminate.zig", "main.zig"),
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

#[test]
fn crt_comparisons_preserve_records_and_propagate_callback_transfers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join("build/integration/crt-compare-runtime");
    fs::create_dir_all(&directory).unwrap();
    for name in [
        "compare.zig",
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
        ("unwind-memory.zig", "semantics.zig"),
        ("crt-compare.zig", "main.zig"),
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

#[test]
fn crt_tables_check_growth_transfer_and_guest_widths() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join("build/integration/crt-table-runtime");
    fs::create_dir_all(&directory).unwrap();
    for name in [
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
    fs::copy(
        root.join("tests/direct/unwind-memory.zig"),
        directory.join("semantics.zig"),
    )
    .unwrap();
    fs::copy(
        root.join("tests/direct/crt-table.zig"),
        directory.join("main.zig"),
    )
    .unwrap();
    fs::copy(
        root.join("tests/direct/crt-table-profile.zig"),
        directory.join("profile.zig"),
    )
    .unwrap();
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

#[test]
fn invalid_parameter_handlers_keep_process_and_thread_ownership() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join("build/integration/crt-invalid-runtime");
    fs::create_dir_all(&directory).unwrap();
    for name in [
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
        ("unwind-memory.zig", "semantics.zig"),
        ("crt-invalid.zig", "main.zig"),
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

#[test]
fn crt_signals_keep_thread_registration_and_restore_exception_pointers() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join("build/integration/crt-signals-runtime");
    fs::create_dir_all(&directory).unwrap();
    for name in [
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
        ("unwind-memory.zig", "semantics.zig"),
        ("crt-signals.zig", "main.zig"),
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
