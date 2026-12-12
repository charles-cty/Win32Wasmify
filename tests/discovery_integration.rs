use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use win32wasmify::discovery;
use win32wasmify::memory::Permissions;
use win32wasmify::model::Program;
use win32wasmify::pe::{Architecture, LoadedImage};
use win32wasmify::runtime::X86;

#[test]
fn discovery_crosses_branches_and_missing_overlaps_still_execute() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let program =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    for architecture in [Architecture::X86, Architecture::X64] {
        // A conditional branch, an overlapping stream inside a MOV immediate,
        // and a truncated escape at the executable protection boundary.
        let image = LoadedImage {
            architecture,
            base: 0x10000,
            entry: 0x10000,
            bytes: vec![0x75, 5, 0xb8, 0xb0, 0x7f, 0x90, 0x90, 0x0f],
            imports: vec![],
            delay_imports: vec![],
            exports: BTreeMap::new(),
            tls: None,
            runtime_functions: vec![],
            protections: vec![(0..8, Permissions::READ_EXECUTE)],
        };
        let candidates = discovery::candidates(&image);
        assert!(candidates.contains(&0x10000));
        assert!(candidates.contains(&0x10002));
        assert!(!candidates.contains(&0x10003));
        assert!(!candidates.contains(&0x10007));
        let mut no_execute = image.clone();
        no_execute.protections[0].1 = Permissions::READ_WRITE;
        assert!(discovery::candidates(&no_execute).is_empty());
        no_execute.protections[0].1 = Permissions::READ_EXECUTE;
        no_execute.bytes.fill(0);
        assert!(discovery::candidates(&no_execute).is_empty());
        let mut cpu = if architecture == Architecture::X64 {
            X86::user64(&program)
        } else {
            X86::user32(&program)
        }
        .unwrap();
        image.install(&mut cpu.machine.memory).unwrap();
        cpu.configure("rip", 0x10003.into()).unwrap();
        cpu.configure("rax", 0x123400.into()).unwrap();
        cpu.step().unwrap();
        assert_eq!(
            cpu.register("rax").unwrap().bits().unwrap().value,
            0x12347fu64.into()
        );
        assert_eq!(
            cpu.register("rip").unwrap().bits().unwrap().value,
            0x10005u64.into()
        );
        assert!(cpu.machine.memory.fetch(0x10007, 2).is_err());
    }
}

#[test]
fn discovery_follows_call_and_return_site_and_skips_dead_bytes() {
    for architecture in [Architecture::X86, Architecture::X64] {
        let base = 0x104000;
        let image = LoadedImage {
            architecture,
            base,
            entry: base,
            bytes: vec![
                0xe8, 4, 0, 0, 0, // CALL +9
                0xeb, 4, // JMP +11
                0x90, 0x90, // dead
                0xc3, 0x90, // RET, dead
                0x75, 0xf3, // JNE +0
                0xff, 0xe0, 0x90, // indirect JMP, dead
            ],
            imports: vec![],
            delay_imports: vec![],
            exports: BTreeMap::new(),
            tls: None,
            runtime_functions: vec![],
            protections: vec![(0..16, Permissions::READ_EXECUTE)],
        };
        let offsets: Vec<_> = discovery::candidates(&image)
            .into_iter()
            .map(|pc| pc - base)
            .collect();
        assert_eq!(offsets, [0, 5, 9, 11, 13]);
    }
}
