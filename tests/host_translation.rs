use std::fs;
use std::path::PathBuf;

use win32wasmify::{
    execute::Machine, memory::Permissions, model::Program, runtime::X86, stage, translate,
    value::Value,
};

#[test]
fn one_specialization_reads_each_threads_segment_base() {
    use win32wasmify::value::Bits;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let model =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    for guest64 in [false, true] {
        let code = if guest64 {
            vec![0x65, 0x48, 0x8b, 0x04, 0x25, 0x30, 0, 0, 0]
        } else {
            vec![0x64, 0xa1, 0x18, 0, 0, 0]
        };
        let prepare = |base: u64| {
            let mut cpu = if guest64 {
                X86::user64(&model)
            } else {
                X86::user32(&model)
            }
            .unwrap();
            cpu.configure("rip", 0x10000u64.into()).unwrap();
            let Value::Vector(bases) = cpu
                .machine
                .globals
                .get_mut(&model.find("seg_hidden_bases").unwrap())
                .unwrap()
            else {
                panic!()
            };
            bases[if guest64 { 5 } else { 4 }] = Value::Bits(Bits::new(64, base.into()));
            let Value::Vector(msrs) = cpu
                .machine
                .globals
                .get_mut(&model.find("msrs").unwrap())
                .unwrap()
            else {
                panic!()
            };
            if guest64 {
                msrs[2] = Value::Bits(Bits::new(64, base.into()));
            }
            cpu.machine
                .memory
                .map(0x10000, code.clone(), Permissions::READ_EXECUTE)
                .unwrap();
            let mut data = vec![0u8; 64];
            let offset = if guest64 { 0x30 } else { 0x18 };
            data[offset..offset + 8].copy_from_slice(&(base ^ 0x8137).to_le_bytes());
            cpu.machine
                .memory
                .map(base, data, Permissions::READ_WRITE)
                .unwrap();
            cpu
        };
        let entry = stage::instruction(prepare(0x20000), 0x10000)
            .unwrap()
            .unwrap();
        let translation = translate::instruction(&model, &entry, false).unwrap();
        for base in [0x20000, 0x37000, 0x81000] {
            let mut reference = prepare(base);
            let mut actual = Machine::new(&translation.program).unwrap();
            actual.globals = reference.machine.globals.clone();
            actual.memory = reference.machine.memory.clone();
            actual.globals.extend(entry.writes.clone());
            actual
                .call_checked(&translation.program.decoded_name(translation.entry), vec![])
                .unwrap();
            reference.step().unwrap();
            assert_eq!(
                reference.machine.globals[&model.find("rax").unwrap()]
                    .bits()
                    .unwrap()
                    .value,
                (base ^ 0x8137).into()
            );
            for register in model.registers.keys() {
                assert_eq!(
                    actual.globals[register],
                    reference.machine.globals[register],
                    "guest64={guest64} base={base:x} register={}",
                    model.decoded_name(*register)
                );
            }
        }
    }
}

#[test]
fn binary_service_frames_request_errors_and_accepts_the_next_request() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let model =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    let compiler = win32wasmify::service::Compiler::new(
        model,
        &root.join("build/host-binary-errors"),
        win32wasmify::backend::Profile::Standard32,
    )
    .unwrap();
    let mut input = Vec::new();
    let boundary = serde_json::to_vec(&serde_json::json!({ "中".repeat(10916): 0 })).unwrap();
    for request in [b"{}".as_slice(), b"[]".as_slice(), boundary.as_slice()] {
        input.extend_from_slice(&(request.len() as u32).to_le_bytes());
        input.extend_from_slice(request);
    }
    // Malformed images are recoverable request errors, including counted names
    // that extend beyond their frame. A later JSON request must still be read.
    for request in [
        vec![0],
        17u32.to_le_bytes().to_vec(),
        [1u32.to_le_bytes().as_slice(), b"\xffMZ"].concat(),
        [0u32.to_le_bytes().as_slice(), b"MZ"].concat(),
    ] {
        input.extend_from_slice(&(0x80000000 | request.len() as u32).to_le_bytes());
        input.extend_from_slice(&request);
    }
    input.extend_from_slice(&2u32.to_le_bytes());
    input.extend_from_slice(b"{}");
    let mut output = Vec::new();
    compiler
        .serve_binary(input.as_slice(), &mut output)
        .unwrap();
    let mut cursor = 0;
    for _ in 0..8 {
        let header = u32::from_le_bytes(output[cursor..cursor + 4].try_into().unwrap());
        assert_ne!(header & 0x80000000, 0);
        let bytes = (header & 0x7fffffff) as usize;
        assert!(bytes > 0 && bytes <= 32768);
        cursor += 4;
        assert!(
            !std::str::from_utf8(&output[cursor..cursor + bytes])
                .unwrap()
                .is_empty()
        );
        cursor += bytes;
    }
    assert_eq!(cursor, output.len());
}

#[test]
fn specialized_effects_agree_with_model_for_flags_memory_and_branches() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let model =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    for code in [
        vec![0x48, 0x83, 0xd0, 7],
        vec![0x48, 0x8b, 0x03],
        vec![0x48, 0x89, 0x03],
        vec![0x74, 0x03],
    ] {
        let mut staging = X86::user64(&model).unwrap();
        staging.configure("rip", 0x10000u64.into()).unwrap();
        staging
            .machine
            .memory
            .map(0x10000, code.clone(), Permissions::READ_EXECUTE)
            .unwrap();
        let entry = stage::instruction(staging, 0x10000).unwrap().unwrap();
        let compiled = translate::instruction(&model, &entry, false).unwrap();
        for (initial, flags) in [(0x7fffffffffffffffu64, 2u64), (0xffffffffffffffff, 0x43)] {
            let mut reference = X86::user64(&model).unwrap();
            for (name, value) in [
                ("rip", 0x10000),
                ("rax", initial),
                ("rbx", 0x20000),
                ("rflags", flags),
            ] {
                reference.configure(name, value.into()).unwrap();
            }
            reference
                .machine
                .memory
                .map(0x10000, code.clone(), Permissions::READ_EXECUTE)
                .unwrap();
            reference
                .machine
                .memory
                .map(
                    0x20000,
                    vec![0x81, 0x02, 0x43, 0x04, 0xa5, 0x06, 0xc7, 0x08],
                    Permissions::READ_WRITE,
                )
                .unwrap();
            let mut actual = Machine::new(&compiled.program).unwrap();
            actual.globals = reference.machine.globals.clone();
            actual.memory = reference.machine.memory.clone();
            actual.globals.extend(entry.writes.clone());
            actual
                .call_checked(&compiled.program.decoded_name(compiled.entry), vec![])
                .unwrap();
            reference.step().unwrap();
            for register in model.registers.keys() {
                assert_eq!(
                    actual.globals[register],
                    reference.machine.globals[register],
                    "code={code:x?} input={initial:x} flags={flags:x} register={}",
                    model.decoded_name(*register)
                );
            }
            assert_eq!(
                actual.memory.read(0x20000, 8).unwrap(),
                reference.machine.memory.read(0x20000, 8).unwrap()
            );
        }
    }
}

#[test]
fn instruction_specialization_preserves_dynamic_registers_without_a_decoder() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let model =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    for code in [
        vec![0xb8, 0x12, 0x34, 0x56, 0x78],
        vec![0x48, 0x83, 0xc0, 7],
    ] {
        let mut cpu = X86::user64(&model).unwrap();
        cpu.configure("rip", 0x10000u64.into()).unwrap();
        let initial = cpu.machine.globals.clone();
        cpu.machine
            .memory
            .map(0x10000, code.clone(), Permissions::READ_EXECUTE)
            .unwrap();
        let entry = stage::instruction(cpu, 0x10000).unwrap().unwrap();
        let compiled = translate::instruction(&model, &entry, false).unwrap();
        let source = win32wasmify::direct::compile_translation(&compiled, &entry, false).unwrap();
        let directory = root.join("build/host-translation");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("semantics.zig"), source.to_string()).unwrap();
        for name in ["support.zig", "number.zig", "memory.zig"] {
            fs::copy(root.join("runtime").join(name), directory.join(name)).unwrap();
        }
        assert!(
            !compiled
                .program
                .functions
                .keys()
                .any(|id| model.functions.contains_key(id))
        );
        eprintln!(
            "specialized functions={}, fetched bytes={}",
            compiled.program.functions.len(),
            compiled.fetches.len()
        );
        let mut machine = Machine::new(&compiled.program).unwrap();
        machine.globals = initial;
        machine
            .memory
            .map(0x10000, code.clone(), Permissions::READ_EXECUTE)
            .unwrap();
        machine.globals.insert(
            model.find("rax").unwrap(),
            Value::Bits(win32wasmify::value::Bits::new(64, 0xfffffff0u64.into())),
        );
        machine.globals.extend(entry.writes.clone());
        machine
            .call_checked(&compiled.program.decoded_name(compiled.entry), vec![])
            .unwrap();
        let actual = machine.globals.clone();
        let mut reference = X86::user64(&model).unwrap();
        reference
            .machine
            .memory
            .map(0x10000, code, Permissions::READ_EXECUTE)
            .unwrap();
        reference.configure("rip", 0x10000u64.into()).unwrap();
        reference.configure("rax", 0xfffffff0u64.into()).unwrap();
        reference.step().unwrap();
        for register in model.registers.keys() {
            assert_eq!(
                actual[register],
                reference.machine.globals[register],
                "{}",
                model.decoded_name(*register)
            );
        }
        assert!(
            machine.globals[&model.find("rip").unwrap()]
                .bits()
                .unwrap()
                .value
                > 0x10000u64.into()
        );
    }
    let directory = root.join("build/host-translation");
    fs::copy(
        root.join("tests/direct/host-entry.zig"),
        directory.join("main.zig"),
    )
    .unwrap();
    for command in [
        std::process::Command::new("zig")
            .arg("build-exe")
            .arg(directory.join("main.zig"))
            .args([
                "-O",
                "ReleaseFast",
                "-target",
                "wasm32-freestanding",
                "-fsingle-threaded",
                "-fno-entry",
                "-rdynamic",
            ])
            .arg(format!(
                "-femit-bin={}",
                directory.join("entry.wasm").display()
            )),
        std::process::Command::new("wasm-tools")
            .arg("validate")
            .arg(directory.join("entry.wasm")),
        std::process::Command::new("node")
            .arg(root.join("tests/direct/run-host-entry.mjs"))
            .arg(directory.join("entry.wasm")),
    ] {
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{command:?}\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
    for source in [
        "translation.zig",
        "translation-exports.zig",
        "allocation.zig",
    ] {
        fs::copy(root.join("runtime").join(source), directory.join(source)).unwrap();
    }
    fs::copy(
        root.join("runtime/code-profile.zig"),
        directory.join("profile.zig"),
    )
    .unwrap();
    fs::copy(
        root.join("tests/direct/host-miss.zig"),
        directory.join("main.zig"),
    )
    .unwrap();
    for command in [
        std::process::Command::new("zig")
            .arg("build-obj")
            .arg(directory.join("main.zig"))
            .args([
                "-O",
                "ReleaseFast",
                "-target",
                "wasm32-freestanding",
                "-fsingle-threaded",
                "-fcompiler-rt",
            ])
            .arg(format!(
                "-femit-bin={}",
                directory.join("application.o").display()
            )),
        std::process::Command::new("wasm-ld")
            .args([
                "-m",
                "wasm32",
                "--no-entry",
                "--export=run",
                "--export=status",
                "--export=run_fault",
                "--export=run32",
                "--export=run_block",
                "--export=probe",
                "--export=w32w_application_abi",
                "--export=w32w_register_slot",
                "--export=w32w_reserve",
                "--export=__stack_pointer",
                "--export-table",
                "--growable-table",
                "-z",
                "stack-size=16777216",
            ])
            .arg(directory.join("application.o"))
            .arg("-o")
            .arg(directory.join("application.wasm")),
        std::process::Command::new("node")
            .arg(root.join("tests/direct/run-host-miss.mjs"))
            .arg(directory.join("application.wasm"))
            .arg(env!("CARGO_BIN_EXE_win32wasmify"))
            .arg(root.join("build/model/x86.ir"))
            .arg(directory.join("cache")),
    ] {
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{command:?}\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[test]
fn release_removes_memory_formatting_but_trace_preserves_ordered_events() {
    use win32wasmify::cfg::ControlFlow;
    use win32wasmify::model::InstructionKind;
    let model = Program::parse(&fs::read_to_string("build/model/x86.ir").unwrap()).unwrap();
    let mut cpu = X86::user64(&model).unwrap();
    cpu.configure("rip", 0x10000.into()).unwrap();
    cpu.configure("rbx", 0x20000.into()).unwrap();
    cpu.machine
        .memory
        .map(0x10000, vec![0x48, 0x8b, 0x03], Permissions::READ_EXECUTE)
        .unwrap();
    cpu.machine
        .memory
        .map(
            0x20000,
            vec![1, 2, 3, 4, 5, 6, 7, 8],
            Permissions::READ_WRITE,
        )
        .unwrap();
    let entry = stage::instruction(cpu.clone(), 0x10000).unwrap().unwrap();
    let mut reference = cpu.clone();
    reference.machine.events.clear();
    reference.step().unwrap();
    assert!(!reference.machine.events.is_empty());
    for trace in [false, true] {
        let translation = translate::instruction(&model, &entry, trace).unwrap();
        let program = &translation.program;
        let mut formatting = false;
        for f in program.functions.values() {
            let flow = ControlFlow::build(&f.body).unwrap();
            assert_eq!(flow.blocks.len(), flow.reachable.len());
            for instruction in &f.body {
                if let InstructionKind::Call { function, .. } = instruction.kind {
                    formatting |= program.externals.get(&function).is_some_and(|e| {
                        matches!(e.primitive.as_str(), "concat_str" | "string_of_bits")
                    });
                }
            }
        }
        assert_eq!(formatting, trace);
        let mut actual = Machine::new(program).unwrap();
        actual.globals = cpu.machine.globals.clone();
        actual.globals.extend(entry.writes.clone());
        actual.memory = cpu.machine.memory.clone();
        if trace {
            actual.events = entry.events.clone();
        }
        actual
            .call_checked(&program.decoded_name(translation.entry), vec![])
            .unwrap();
        assert_eq!(actual.globals, reference.machine.globals);
        if trace {
            assert_eq!(actual.events, reference.machine.events);
        } else {
            assert!(actual.events.is_empty());
        }
    }
}

#[test]
fn shared_continuations_preserve_registers_displacements_and_pc() {
    use std::collections::BTreeMap;
    let model = Program::parse(&fs::read_to_string("build/model/x86.ir").unwrap()).unwrap();
    for guest64 in [false, true] {
        let mut cpu = if guest64 {
            X86::user64(&model)
        } else {
            X86::user32(&model)
        }
        .unwrap();
        for (register, value) in [
            ("rax", 0x8000_0001u64),
            ("rbx", 0x20080),
            ("rcx", 0xdead_beef),
            ("rdx", 0x1234_5678),
        ] {
            cpu.configure(register, value.into()).unwrap();
        }
        cpu.machine
            .memory
            .map(0x20000, (0u8..=255).collect(), Permissions::READ_WRITE)
            .unwrap();
        let start = if guest64 { 0x1_0000_0000 } else { 0x10000 };
        let mut entries = BTreeMap::new();
        let cases = [
            vec![0x89, 0xc8],
            vec![0x89, 0xd0], // distinct source registers
            vec![0x8b, 0x43, 0x87],
            vec![0x8b, 0x43, 0x77], // signed displacements
            vec![0x75, 0x80],
            vec![0x75, 0x7f], // both directions
            vec![0x83, 0xc0, 0xff],
            vec![0x83, 0xc0, 0x7f], // residual fetch
        ];
        for (i, code) in cases.iter().enumerate() {
            let address = start + i as u64 * 0x103;
            cpu.machine
                .memory
                .map(address, code.clone(), Permissions::READ_EXECUTE)
                .unwrap();
            let entry = stage::instruction(cpu.clone(), address).unwrap().unwrap();
            entries.insert(address, entry);
        }
        let (program, compiled) = translate::batch(&model, &entries, false).unwrap();
        for pair in compiled.values().collect::<Vec<_>>().chunks_exact(2) {
            assert_eq!(
                pair[0].function, pair[1].function,
                "PC {:#x}",
                pair[0].address
            );
        }
        assert_eq!(compiled.len(), cases.len());
        for ((&pc, entry), code) in compiled.iter().zip(&cases) {
            assert_eq!(entry.fetches.get(&pc), code.first());
            for (&address, &byte) in &entry.fetches {
                assert_eq!(byte, code[(address - pc) as usize]);
            }
            for flags in [2, 0x42] {
                let mut reference = cpu.clone();
                reference.configure("rip", pc.into()).unwrap();
                reference.configure("rflags", flags.into()).unwrap();
                let mut actual = Machine::new(&program).unwrap();
                actual.globals = reference.machine.globals.clone();
                actual.globals.extend(entry.writes.clone());
                actual.memory = reference.machine.memory.clone();
                let mut args = entry.operands.clone();
                if let Some(source) = entry.register {
                    args.push(actual.globals[&source].clone());
                }
                actual
                    .call_checked(&program.decoded_name(entry.function), args)
                    .unwrap();
                reference.step().unwrap();
                assert_eq!(
                    actual.globals, reference.machine.globals,
                    "PC {pc:#x}, flags {flags}"
                );
            }
        }
    }
}
