use win32wasmify::memory::{Access, Memory, MemoryError, MemoryEvent, Permissions};

#[test]
fn native_linear_window_requires_executor_owned_mappings() {
    use std::{fs, path::PathBuf, process::Command};
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root.join("build/integration/native-mappings");
    fs::create_dir_all(&directory).unwrap();
    for name in ["native_memory.zig", "support.zig", "number.zig"] {
        fs::copy(root.join("runtime").join(name), directory.join(name)).unwrap();
    }
    fs::copy(
        root.join("runtime/native_memory.zig"),
        directory.join("memory.zig"),
    )
    .unwrap();
    fs::copy(
        root.join("tests/direct/unwind-memory.zig"),
        directory.join("semantics.zig"),
    )
    .unwrap();
    fs::copy(
        root.join("tests/direct/native-mappings.zig"),
        directory.join("main.zig"),
    )
    .unwrap();
    let output = Command::new("zig")
        .args(["test", "-fPIC", "main.zig"])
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
fn aliases_share_bytes_and_invalidation_generation() {
    let mut memory = Memory::default();
    memory
        .map(0x10000, vec![1, 2, 3, 4], Permissions::READ_WRITE)
        .unwrap();
    memory
        .alias(0x20000, 0x10001, 2, Permissions::READ_WRITE)
        .unwrap();
    let original = memory.generation(0x10000).unwrap();
    memory.write(0x20001, &[0xa5]).unwrap();
    assert_eq!(memory.read(0x10000, 4).unwrap(), [1, 2, 0xa5, 4]);
    assert_eq!(
        memory.generation(0x10000).unwrap(),
        memory.generation(0x20000).unwrap()
    );
    assert_ne!(original, memory.generation(0x10000).unwrap());
    memory.protect(0x20000, 1, Permissions::NONE).unwrap();
    assert!(matches!(
        memory.read(0x20000, 1),
        Err(MemoryError::Protection { .. })
    ));
    assert_eq!(memory.read(0x10001, 1).unwrap(), [2]);
    assert_eq!(memory.read(0x20001, 1).unwrap(), [0xa5]);
}

#[test]
fn split_protection_preserves_backing_offsets_and_committed_bytes() {
    let mut memory = Memory::default();
    memory
        .map(0x10000, vec![1, 2, 3, 4, 5, 6], Permissions::READ_WRITE)
        .unwrap();
    memory
        .protect(0x10002, 2, Permissions::READ_EXECUTE)
        .unwrap();
    let error = memory.write(0x10001, &[0xa1, 0xa2, 0xa3]).unwrap_err();
    assert_eq!(
        error,
        MemoryError::Protection {
            address: 0x10002,
            access: Access::Write,
            completed: 1
        }
    );
    assert_eq!(memory.read(0x10000, 6).unwrap(), [1, 0xa1, 3, 4, 5, 6]);
    memory.write(0x10004, &[0xb4, 0xb5]).unwrap();
    assert_eq!(
        memory.read(0x10000, 6).unwrap(),
        [1, 0xa1, 3, 4, 0xb4, 0xb5]
    );
    assert!(memory.events.contains(&MemoryEvent::Write {
        address: 0x10001,
        bytes: vec![0xa1]
    }));
}

#[test]
fn mapping_boundaries_and_zero_length_access_are_distinct() {
    let mut memory = Memory::default();
    memory
        .map(0x10000, vec![1, 2], Permissions::READ_WRITE)
        .unwrap();
    memory
        .map(0x10002, vec![3, 4], Permissions::READ_WRITE)
        .unwrap();
    assert_eq!(memory.read(0x10001, 3).unwrap(), [2, 3, 4]);
    assert!(matches!(
        memory.map(0x10001, vec![0; 2], Permissions::READ_WRITE),
        Err(MemoryError::InvalidMapping(_))
    ));
    assert!(memory.read(u64::MAX, 0).unwrap().is_empty());
    assert!(matches!(
        memory.read(u64::MAX, 1),
        Err(MemoryError::Unmapped { .. })
    ));
}

#[test]
fn instruction_fetch_and_data_read_have_separate_permissions() {
    let mut memory = Memory::default();
    memory
        .map(0x10000, vec![0x90, 0x5a], Permissions::READ_WRITE)
        .unwrap();
    memory
        .alias(
            0x20000,
            0x10000,
            2,
            Permissions {
                read: false,
                write: false,
                execute: true,
            },
        )
        .unwrap();
    assert_eq!(memory.read(0x10000, 2).unwrap(), [0x90, 0x5a]);
    assert_eq!(
        memory.fetch(0x10000, 1),
        Err(MemoryError::Protection {
            address: 0x10000,
            access: Access::Execute,
            completed: 0,
        })
    );
    assert_eq!(memory.fetch(0x20000, 2).unwrap(), [0x90, 0x5a]);
    assert_eq!(
        memory.read(0x20000, 1),
        Err(MemoryError::Protection {
            address: 0x20000,
            access: Access::Read,
            completed: 0,
        })
    );
    memory.protect(0x20001, 1, Permissions::READ_WRITE).unwrap();
    assert_eq!(
        memory.fetch(0x20000, 2),
        Err(MemoryError::Protection {
            address: 0x20001,
            access: Access::Execute,
            completed: 1,
        })
    );
    memory.write(0x10000, &[0xcc]).unwrap();
    assert_eq!(memory.fetch(0x20000, 1).unwrap(), [0xcc]);
    assert!(memory.events.contains(&MemoryEvent::Read {
        address: 0x20000,
        bytes: vec![0xcc],
        access: Access::Execute,
    }));
    assert!(memory.fetch(u64::MAX, 0).unwrap().is_empty());
}

#[test]
fn snapshots_isolate_writes_and_keep_aliases_coherent() {
    let mut original = Memory::default();
    original
        .map(0x10000, vec![1, 2, 3, 4], Permissions::READ_WRITE)
        .unwrap();
    original
        .alias(0x20000, 0x10001, 2, Permissions::READ_WRITE)
        .unwrap();
    let mut snapshot = original.clone();
    snapshot.write(0x20001, &[0xaa]).unwrap();
    original.write(0x10001, &[0xbb]).unwrap();
    assert_eq!(snapshot.read(0x10000, 4).unwrap(), [1, 2, 0xaa, 4]);
    assert_eq!(original.read(0x20000, 2).unwrap(), [0xbb, 3]);
}
