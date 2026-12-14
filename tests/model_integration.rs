use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use num_bigint::BigInt;
use num_traits::{One, ToPrimitive};
use win32wasmify::cfg::ControlFlow;
use win32wasmify::effects::Analysis;
use win32wasmify::execute::{FailureKind, Machine};
use win32wasmify::memory::{Access, MemoryError, MemoryEvent, Permissions};
use win32wasmify::model::Program;
use win32wasmify::runtime::X86;
use win32wasmify::value::{Bits, Value};

fn project() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn model() -> &'static Program {
    static MODEL: OnceLock<Program> = OnceLock::new();
    MODEL.get_or_init(|| {
        let path = project().join("build/model/x86.ir");
        let contents = fs::read_to_string(&path)
            .expect("run `zig build model-ir` before the model integration tests");
        Program::parse(&contents).expect("load the pinned model")
    })
}

fn flags(machine: &X86<'_>) -> u64 {
    let Value::Struct { fields, .. } = machine.register("rflags").unwrap() else {
        panic!("RFLAGS type")
    };
    fields
        .values()
        .next()
        .unwrap()
        .bits()
        .unwrap()
        .value
        .to_u64()
        .unwrap()
}

fn bits(value: u64, width: u32) -> Value {
    Value::Bits(Bits::new(width, value.into()))
}

#[test]
fn full_export_has_valid_control_flow_and_closed_external_catalog() {
    let model = model();
    for function in model.functions.values() {
        ControlFlow::build(&function.body)
            .unwrap_or_else(|error| panic!("{}: {error}", model.name(function.name)));
    }
    let analysis = Analysis::compute(model);
    for effects in analysis.effects.values() {
        assert!(effects.unknown.is_empty(), "{:?}", effects.unknown);
    }
    let decoder = model.find("x86_fetch_decode_execute").unwrap();
    assert!(analysis.effects[&decoder].reads_memory);
    assert!(analysis.effects[&decoder].writes_memory);
    assert!(analysis.effects[&decoder].may_raise);
    let add = model.find("gpr_add_spec_8").unwrap();
    assert!(!analysis.effects[&add].reads_memory);
    assert!(!analysis.effects[&add].writes_memory);
}

#[test]
fn mathematical_integers_and_wide_bits_are_not_narrowed_to_i128() {
    let mut machine = Machine::new(model()).unwrap();
    let left = (BigInt::one() << 200u32) + BigInt::from(19);
    let result = machine
        .call_checked(
            "loghead_int",
            vec![Value::Integer(201.into()), Value::Integer(left.clone())],
        )
        .unwrap();
    assert_eq!(result, Value::Integer(left.clone()));
    let result = machine
        .call_checked("pow2", vec![Value::Integer(200.into())])
        .unwrap();
    assert_eq!(result, Value::Integer(BigInt::one() << 200u32));
    let result = machine
        .call_checked(
            "bits_of_int",
            vec![Value::Integer(-left.clone()), Value::Integer(257.into())],
        )
        .unwrap();
    let wide = Bits::from_integer(257, &(-left.clone()));
    assert_eq!(wide.signed(), -left);
    assert_eq!(result, Value::Bits(wide.clone()));
    assert_eq!(wide.slice(200, 57).unwrap().width, 57);
}

#[test]
fn raw_decoder_preserves_register_slices_and_rex_selection() {
    let cases: [(Vec<u8>, u64, u64); 4] = [
        (vec![0xb0, 0x5a], 0x1122334455667788, 0x112233445566775a),
        (vec![0xb4, 0x5a], 0x1122334455667788, 0x1122334455665a88),
        (
            vec![0x66, 0xb8, 0x5a, 0xa5],
            0x1122334455667788,
            0x112233445566a55a,
        ),
        (
            vec![0xb8, 0x5a, 0xa5, 0x3c, 0xc3],
            0x1122334455667788,
            0x00000000c33ca55a,
        ),
    ];
    for (bytes, initial, expected) in cases {
        let mut runtime = X86::user64(model()).unwrap();
        runtime
            .machine
            .memory
            .map(0x10000, bytes.clone(), Permissions::READ_EXECUTE)
            .unwrap();
        runtime.configure("rip", 0x10000.into()).unwrap();
        runtime.configure("rax", BigInt::from(initial)).unwrap();
        runtime.run_until(0x10000 + bytes.len() as u64, 1).unwrap();
        assert_eq!(runtime.register("rax").unwrap(), &bits(expected, 64));
    }
    let mut runtime = X86::user64(model()).unwrap();
    runtime
        .machine
        .memory
        .map(0x10000, vec![0x40, 0xb4, 0x5a], Permissions::READ_EXECUTE)
        .unwrap();
    runtime.configure("rip", 0x10000.into()).unwrap();
    runtime
        .configure("rax", BigInt::from(0x1122334455667788u64))
        .unwrap();
    runtime.configure("rsp", 0x2080.into()).unwrap();
    runtime.step().unwrap();
    assert_eq!(
        runtime.register("rax").unwrap(),
        &bits(0x1122334455667788, 64)
    );
    assert_eq!(runtime.register("rsp").unwrap(), &bits(0x205a, 64));
}

#[test]
fn generic_dispatch_executes_unpredicted_and_overlapping_targets() {
    // Jump into the immediate of a different valid instruction stream.
    let code = vec![0xeb, 0x01, 0xb8, 0xb0, 0x5a, 0x90, 0x90];
    let mut runtime = X86::user64(model()).unwrap();
    runtime
        .machine
        .memory
        .map(0x10000, code, Permissions::READ_EXECUTE)
        .unwrap();
    runtime.configure("rip", 0x10000.into()).unwrap();
    runtime.run_until(0x10007, 5).unwrap();
    assert_eq!(runtime.register("rax").unwrap(), &bits(0x5a, 64));
    assert_eq!(runtime.guest_instructions, 4);
}

#[test]
fn guest_call_and_altered_return_use_guest_memory_stack() {
    // call +0; pop rax; add rax, 6; push rax; ret; mov al, 0x5a
    let code = vec![
        0xe8, 0, 0, 0, 0, 0x58, 0x48, 0x83, 0xc0, 6, 0x50, 0xc3, 0xb0, 0x5a,
    ];
    let mut runtime = X86::user64(model()).unwrap();
    runtime
        .machine
        .memory
        .map(0x10000, code, Permissions::READ_EXECUTE)
        .unwrap();
    runtime
        .machine
        .memory
        .map(0x20000, vec![0; 256], Permissions::READ_WRITE)
        .unwrap();
    runtime.configure("rip", 0x10000.into()).unwrap();
    runtime.configure("rsp", 0x20100.into()).unwrap();
    // Overwrite the return address with the final MOV entry (base + 12).
    // The immediate 7 takes the call-pop value (base + 5) there.
    runtime
        .machine
        .memory
        .protect(0x10000, 14, Permissions::READ_WRITE)
        .unwrap();
    runtime.machine.memory.write(0x10009, &[7]).unwrap();
    runtime
        .machine
        .memory
        .protect(0x10000, 14, Permissions::READ_EXECUTE)
        .unwrap();
    runtime.run_until(0x1000e, 8).unwrap();
    assert_eq!(runtime.register("rax").unwrap(), &bits(0x1005a, 64));
    assert_eq!(runtime.register("rsp").unwrap(), &bits(0x20100, 64));
}

#[test]
fn x87_no_wait_controls_commit_only_after_complete_decode() {
    for (guest64, opcode) in [(false, 0xe2), (false, 0xe3), (true, 0xe2), (true, 0xe3)] {
        let prepare = |code| {
            let mut cpu = if guest64 {
                X86::user64(model())
            } else {
                X86::user32(model())
            }
            .unwrap();
            assert_eq!(cpu.register("x87_control").unwrap(), &bits(0x027f, 16));
            cpu.configure("rip", 0x10000.into()).unwrap();
            // Include pending exceptions, busy, condition codes and TOP.
            cpu.configure("x87_control", 0x0a7e.into()).unwrap();
            cpu.configure("x87_status", 0xffff.into()).unwrap();
            cpu.configure("rflags", 0x8d7.into()).unwrap();
            cpu.machine
                .memory
                .map(0x10000, code, Permissions::READ_EXECUTE)
                .unwrap();
            cpu
        };
        let assert_unchanged = |cpu: &X86<'_>| {
            assert_eq!(cpu.pc().unwrap(), 0x10000);
            assert_eq!(cpu.register("x87_control").unwrap(), &bits(0x0a7e, 16));
            assert_eq!(cpu.register("x87_status").unwrap(), &bits(0xffff, 16));
            assert_eq!(flags(cpu), 0x8d7);
        };
        for (prefix_count, status, cleared) in
            [(0, 0x80ff, 0), (1, 0xffff, 0x7f00), (13, 0x5521, 0x5500)]
        {
            let mut code = vec![0x66; prefix_count];
            code.extend([0xdb, opcode]);
            let mut cpu = prepare(code);
            cpu.configure("x87_status", status.into()).unwrap();
            cpu.step().unwrap();
            assert_eq!(cpu.pc().unwrap(), 0x10002 + prefix_count as u64);
            assert_eq!(
                cpu.register("x87_control").unwrap(),
                &bits(if opcode == 0xe3 { 0x037f } else { 0x0a7e }, 16)
            );
            assert_eq!(
                cpu.register("x87_status").unwrap(),
                &bits(if opcode == 0xe3 { 0 } else { cleared }, 16)
            );
            assert_eq!(flags(&cpu), 0x8d7);
        }
        for (code, fault) in [
            (vec![0xdb, 0xe4], None),
            (vec![0xf0, 0xdb, opcode], Some(":UD")),
            ([&[0x66; 14][..], &[0xdb, opcode]].concat(), Some(":GP")),
        ] {
            let mut cpu = prepare(code);
            let failure = cpu.step().unwrap_err();
            match fault {
                Some(name) => assert!(
                    matches!(&failure.kind, FailureKind::ArchitecturalFault(message) if message.contains(name)),
                    "{failure}"
                ),
                None => assert!(matches!(failure.kind, FailureKind::Capability(_))),
            }
            assert_unchanged(&cpu);
        }
        for cr0_mask in [1 << 2, 1 << 3] {
            let mut cpu = prepare(vec![0xdb, opcode]);
            let ctrs = model().find("ctrs").unwrap();
            let Value::Vector(registers) = cpu.machine.globals.get_mut(&ctrs).unwrap() else {
                panic!("control register vector")
            };
            let cr0 = registers[0].bits().unwrap().value.to_u64().unwrap();
            registers[0] = bits(cr0 | cr0_mask, 64);
            let failure = cpu.step().unwrap_err();
            assert!(
                matches!(&failure.kind, FailureKind::ArchitecturalFault(message) if message.contains(":NM")),
                "{failure}"
            );
            assert_unchanged(&cpu);
        }
        let mut cpu = prepare(vec![0xdb]);
        cpu.machine
            .memory
            .map(0x10001, vec![opcode], Permissions::READ_WRITE)
            .unwrap();
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(MemoryError::Protection {
                address: 0x10001,
                access: Access::Execute,
                completed: 0
            })
        ));
        assert_unchanged(&cpu);
    }
}

#[test]
fn x87_wait_and_control_memory_preserve_state_and_fault_before_commit() {
    let cr0 = |cpu: &mut X86<'_>, value: u64| {
        let ctrs = model().find("ctrs").unwrap();
        let Value::Vector(registers) = cpu.machine.globals.get_mut(&ctrs).unwrap() else {
            panic!("ctrs")
        };
        registers[0] = bits(value, 64);
    };
    let fault = |cpu: &mut X86<'_>, name: &str| {
        let pc = cpu.pc().unwrap();
        let error = cpu.step().unwrap_err();
        assert!(
            matches!(&error.kind, FailureKind::ArchitecturalFault(message) if message.contains(name)),
            "{error}"
        );
        assert_eq!(cpu.pc().unwrap(), pc);
    };
    for guest64 in [false, true] {
        for prefix_count in [0, 14] {
            let mut code = vec![0x66; prefix_count];
            code.push(0x9b);
            let mut cpu = instruction(guest64, code);
            cpu.configure("x87_status", 0xffff.into()).unwrap();
            cpu.step().unwrap();
            assert_eq!(cpu.pc().unwrap(), 0x10001 + prefix_count as u64);
            assert_eq!(cpu.register("x87_status").unwrap(), &bits(0xffff, 16));
            assert_eq!(flags(&cpu), 0x8d7);
        }
        for exception in 0..6 {
            for code in [vec![0x9b], vec![0xd9, 0x28]] {
                let mut cpu = instruction(guest64, code);
                cpu.configure("x87_control", (0x027f ^ (1 << exception)).into())
                    .unwrap();
                cpu.configure("x87_status", (1 << exception).into())
                    .unwrap();
                cpu.configure("rax", 0xdead0000u64.into()).unwrap();
                fault(&mut cpu, ":MF");
            }
        }
        for (control, expected_nm) in [
            (0, false),
            (1 << 2, false),
            (1 << 3, false),
            ((1 << 3) | (1 << 1), true),
        ] {
            let mut cpu = instruction(guest64, vec![0x9b]);
            cr0(&mut cpu, control);
            if expected_nm {
                fault(&mut cpu, ":NM");
            } else {
                cpu.step().unwrap();
            }
        }
        for code in [
            vec![0xf0, 0x9b],
            vec![0xf0, 0xd9, 0x38],
            vec![0xf0, 0xd9, 0x28],
        ] {
            let mut cpu = instruction(guest64, code);
            fault(&mut cpu, ":UD");
        }
        let mut cpu = instruction(guest64, [&[0x66; 15][..], &[0x9b]].concat());
        fault(&mut cpu, ":GP");
        for opcode in [0x28, 0x38] {
            for mask in [1 << 2, 1 << 3] {
                let mut cpu = instruction(guest64, vec![0xd9, opcode]);
                cr0(&mut cpu, mask);
                fault(&mut cpu, ":NM");
            }
            let mut cpu = instruction(guest64, vec![0x66, 0xd9, opcode]);
            cpu.configure("rax", 0x20001.into()).unwrap();
            cpu.configure("x87_control", 0x0a7e.into()).unwrap();
            if opcode == 0x38 {
                cpu.configure("x87_status", 0x21.into()).unwrap();
            }
            cpu.machine
                .memory
                .map(
                    0x20000,
                    vec![0x91, 0x7f, 0x06, 0x37],
                    Permissions::READ_WRITE,
                )
                .unwrap();
            cpu.step().unwrap();
            assert_eq!(cpu.pc().unwrap(), 0x10003);
            assert_eq!(flags(&cpu), 0x8d7);
            if opcode == 0x28 {
                assert_eq!(cpu.register("x87_control").unwrap(), &bits(0x067f, 16));
                assert_eq!(
                    cpu.machine.memory.read(0x20000, 4).unwrap(),
                    [0x91, 0x7f, 0x06, 0x37]
                );
            } else {
                assert_eq!(
                    cpu.machine.memory.read(0x20000, 4).unwrap(),
                    [0x91, 0x7e, 0x0a, 0x37]
                );
                assert_eq!(cpu.register("x87_status").unwrap(), &bits(0x21, 16));
            }
            let mut cpu = instruction(guest64, vec![0xd9, opcode]);
            cpu.configure("rax", 0x20000.into()).unwrap();
            cpu.machine
                .memory
                .map(0x20000, vec![0x7f, 0x06], Permissions::READ_EXECUTE)
                .unwrap();
            if opcode == 0x28 {
                cpu.machine
                    .memory
                    .protect(0x20000, 2, Permissions::NONE)
                    .unwrap();
            }
            assert!(matches!(
                cpu.step().unwrap_err().kind,
                FailureKind::Memory(_)
            ));
            assert_eq!(cpu.pc().unwrap(), 0x10000);
            assert_eq!(cpu.register("x87_control").unwrap(), &bits(0x027f, 16));
        }
        let mut cpu = instruction(guest64, vec![0x9b, 0xd9, 0x38]);
        cpu.configure("rax", 0x20000.into()).unwrap();
        cpu.configure("x87_control", 0x027e.into()).unwrap();
        cpu.configure("x87_status", 1.into()).unwrap();
        cpu.machine
            .memory
            .map(0x20000, vec![0x91, 0x37], Permissions::READ_WRITE)
            .unwrap();
        fault(&mut cpu, ":MF");
        assert_eq!(cpu.machine.memory.read(0x20000, 2).unwrap(), [0x91, 0x37]);
    }
    let mut cpu = instruction(true, vec![0xd9, 0x3d, 0xfa, 0xff, 0x00, 0x00]);
    cpu.machine
        .memory
        .map(0x20000, vec![0x91, 0x37], Permissions::READ_WRITE)
        .unwrap();
    cpu.step().unwrap();
    assert_eq!(cpu.machine.memory.read(0x20000, 2).unwrap(), [0x7f, 0x02]);
}

#[test]
fn cpuid_reports_fixed_virtual_cpu_and_zero_extends_results() {
    for guest64 in [false, true] {
        for (leaf, expected) in [
            (0, [1u32, 0x336e6957, 0x7966696d, 0x73615732]),
            (1, [0x600, 0x10000, 0, 0]),
            (7, [0; 4]),
            (0x80000000, [0x80000000, 0, 0, 0]),
            (0x80000001, [0; 4]),
            (u32::MAX, [0; 4]),
        ] {
            for prefixes in [0, 13] {
                let mut code = vec![0x66; prefixes];
                code.extend([0x0f, 0xa2]);
                let mut cpu = instruction(guest64, code);
                for name in ["rax", "rbx", "rcx", "rdx"] {
                    cpu.configure(name, BigInt::from(0xdeadbeef_ffffffffu64))
                        .unwrap();
                }
                cpu.configure(
                    "rax",
                    BigInt::from(0xdeadbeef_00000000u64 | u64::from(leaf)),
                )
                .unwrap();
                cpu.step().unwrap();
                for (name, value) in ["rax", "rbx", "rcx", "rdx"].into_iter().zip(expected) {
                    assert_eq!(cpu.register(name).unwrap(), &bits(value.into(), 64));
                }
                assert_eq!(flags(&cpu), 0x8d7);
                assert_eq!(cpu.pc().unwrap(), 0x10002 + prefixes as u64);
            }
        }
        for (code, fault) in [
            (vec![0xf0, 0x0f, 0xa2], ":UD"),
            ([&[0x66; 14][..], &[0x0f, 0xa2]].concat(), ":GP"),
        ] {
            let mut cpu = instruction(guest64, code);
            let before = cpu.machine.globals.clone();
            let failure = cpu.step().unwrap_err();
            assert!(
                matches!(failure.kind, FailureKind::ArchitecturalFault(ref message) if message.contains(fault)),
                "{failure}"
            );
            for name in ["rax", "rbx", "rcx", "rdx", "rip", "rflags"] {
                assert_eq!(
                    cpu.register(name).unwrap(),
                    &before[&model().find(name).unwrap()]
                );
            }
        }
    }
}

fn instruction(guest64: bool, code: Vec<u8>) -> X86<'static> {
    let mut cpu = if guest64 {
        X86::user64(model())
    } else {
        X86::user32(model())
    }
    .unwrap();
    cpu.machine
        .memory
        .map(0x10000, code, Permissions::READ_EXECUTE)
        .unwrap();
    cpu.configure("rip", 0x10000.into()).unwrap();
    cpu.configure("rflags", 0x8d7.into()).unwrap();
    cpu
}

#[test]
fn packed_logic_preserves_upper_bits_and_checks_memory_and_encoding() {
    let left = 0x9137_00ff_a5a5_5a5a_0123_4567_89ab_cdefu128;
    let right = 0x37a9_f00f_5a5a_a5a5_fedc_ba98_7654_3210u128;
    let upper = BigInt::from(0x7139u32) << 400;
    for opcode in [0x54, 0x57] {
        for guest64 in [false, true] {
            for (code, destination, source, memory, fault) in [
                (vec![0x0f, opcode, 0xc1], 0, 1, None, None),
                (vec![0x66, 0x0f, opcode, 0xc1], 0, 1, None, None),
                (vec![0x0f, opcode, 0xc0], 0, 0, None, None),
                (vec![0x66, 0x0f, opcode, 0x00], 0, 1, Some(0x20000), None),
                (vec![0x0f, opcode, 0x00], 0, 1, Some(0x20001), Some(":GP")),
                (vec![0xf0, 0x0f, opcode, 0xc1], 0, 1, None, Some(":UD")),
                (vec![0xf2, 0x0f, opcode, 0xc1], 0, 1, None, Some(":UD")),
                (vec![0xf3, 0x0f, opcode, 0xc1], 0, 1, None, Some(":UD")),
                (vec![0x45, 0x0f, opcode, 0xc1], 8, 9, None, None),
                (vec![0x41, 0x0f, opcode, 0xc1], 0, 9, None, None),
                (vec![0x44, 0x0f, opcode, 0xc1], 8, 1, None, None),
                (
                    [&[0x66; 12][..], &[0x0f, opcode, 0xc1]].concat(),
                    0,
                    1,
                    None,
                    None,
                ),
                (
                    [&[0x66; 13][..], &[0x0f, opcode, 0xc1]].concat(),
                    0,
                    1,
                    None,
                    Some(":GP"),
                ),
            ] {
                if !guest64 && (destination >= 8 || source >= 8) {
                    continue;
                }
                let length = code.len();
                let encoding = code.clone();
                let mut cpu = instruction(guest64, code);
                if let Some(address) = memory {
                    cpu.machine
                        .memory
                        .map(
                            address,
                            right.to_le_bytes().to_vec(),
                            Permissions::READ_EXECUTE,
                        )
                        .unwrap();
                    cpu.configure("rax", address.into()).unwrap();
                }
                let symbol = model().find("zmms").unwrap();
                let mut values = vec![Value::Bits(Bits::from_integer(512, &upper)); 32];
                values[source] = Value::Bits(Bits::from_integer(512, &(&upper + right)));
                values[destination] = Value::Bits(Bits::from_integer(512, &(&upper + left)));
                cpu.machine
                    .globals
                    .insert(symbol, Value::Vector(values.clone()));
                let result = cpu.step();
                if let Some(fault) = fault {
                    assert!(
                        result.is_err(),
                        "guest64={guest64}, encoding={encoding:02x?}, memory={memory:?}"
                    );
                    let failure = result.unwrap_err();
                    assert!(
                        matches!(failure.kind, FailureKind::ArchitecturalFault(ref message) if message.to_ascii_uppercase().contains(fault)),
                        "{failure}"
                    );
                    assert_eq!(cpu.pc().unwrap(), 0x10000);
                } else {
                    result.unwrap();
                    let input = if source == destination { left } else { right };
                    let low = if opcode == 0x54 {
                        left & input
                    } else {
                        left ^ input
                    };
                    values[destination] = Value::Bits(Bits::from_integer(512, &(&upper + low)));
                    assert_eq!(cpu.pc().unwrap(), 0x10000 + length as u64);
                }
                assert_eq!(cpu.machine.globals[&symbol], Value::Vector(values));
                assert_eq!(flags(&cpu), 0x8d7);
            }
            let mut cpu = instruction(guest64, vec![0x0f, opcode, 0x00]);
            cpu.configure("rax", 0x20000.into()).unwrap();
            cpu.machine
                .memory
                .map(0x20000, vec![0; 16], Permissions::NONE)
                .unwrap();
            assert!(matches!(
                cpu.step().unwrap_err().kind,
                FailureKind::Memory(MemoryError::Protection {
                    access: Access::Read,
                    ..
                })
            ));
            assert_eq!(cpu.pc().unwrap(), 0x10000);
        }
    }
}

#[test]
fn packed_unpack_interleaves_low_quadwords_and_preserves_upper_state() {
    let low_left = 0x9137_0123_4567_89abu64;
    let low_right = 0x7139_fedc_ba98_7654u64;
    let left = (0xa5a5u128 << 64) | u128::from(low_left);
    let right = (0x5a5au128 << 64) | u128::from(low_right);
    let upper = BigInt::from(0x3197u32) << 400;
    for guest64 in [false, true] {
        for (code, destination, source, address, fault) in [
            (vec![0x66, 0x0f, 0x6c, 0xc1], 0, 1, None, None),
            (vec![0x66, 0x0f, 0x6c, 0xc0], 0, 0, None, None),
            (vec![0x66, 0x45, 0x0f, 0x6c, 0xc1], 8, 9, None, None),
            (vec![0x66, 0x41, 0x0f, 0x6c, 0xc1], 0, 9, None, None),
            (vec![0x66, 0x44, 0x0f, 0x6c, 0xc1], 8, 1, None, None),
            (vec![0x66, 0x0f, 0x6c, 0x00], 0, 1, Some(0x20000), None),
            (
                vec![0x66, 0x0f, 0x6c, 0x00],
                0,
                1,
                Some(0x20001),
                Some(":GP"),
            ),
            (vec![0x0f, 0x6c, 0xc1], 0, 1, None, Some(":UD")),
            (vec![0xf2, 0x66, 0x0f, 0x6c, 0xc1], 0, 1, None, Some(":UD")),
            (vec![0xf3, 0x66, 0x0f, 0x6c, 0xc1], 0, 1, None, Some(":UD")),
            (vec![0xf0, 0x66, 0x0f, 0x6c, 0xc1], 0, 1, None, Some(":UD")),
            (
                [&[0x66; 12][..], &[0x0f, 0x6c, 0xc1]].concat(),
                0,
                1,
                None,
                None,
            ),
            (
                [&[0x66; 13][..], &[0x0f, 0x6c, 0xc1]].concat(),
                0,
                1,
                None,
                Some(":GP"),
            ),
        ] {
            if !guest64 && (destination >= 8 || source >= 8) {
                continue;
            }
            let length = code.len();
            let mut cpu = instruction(guest64, code.clone());
            if let Some(address) = address {
                cpu.machine
                    .memory
                    .map(
                        address,
                        right.to_le_bytes().to_vec(),
                        Permissions::READ_EXECUTE,
                    )
                    .unwrap();
                cpu.configure("rax", address.into()).unwrap();
            }
            let mut values = vec![Value::Bits(Bits::from_integer(512, &upper)); 32];
            values[source] = Value::Bits(Bits::from_integer(512, &(&upper + right)));
            values[destination] = Value::Bits(Bits::from_integer(512, &(&upper + left)));
            let symbol = model().find("zmms").unwrap();
            cpu.machine
                .globals
                .insert(symbol, Value::Vector(values.clone()));
            let result = cpu.step();
            if let Some(fault) = fault {
                let failure = result.unwrap_err();
                assert!(
                    matches!(&failure.kind, FailureKind::ArchitecturalFault(message) if message.to_ascii_uppercase().contains(fault.trim_start_matches(':'))),
                    "{code:02x?}: {failure}"
                );
                assert_eq!(cpu.pc().unwrap(), 0x10000);
            } else {
                result.unwrap();
                let high = if source == destination {
                    low_left
                } else {
                    low_right
                };
                let expected = (u128::from(high) << 64) | u128::from(low_left);
                values[destination] = Value::Bits(Bits::from_integer(512, &(&upper + expected)));
                assert_eq!(cpu.pc().unwrap(), 0x10000 + length as u64);
            }
            assert_eq!(cpu.machine.globals[&symbol], Value::Vector(values));
            assert_eq!(flags(&cpu), 0x8d7);
        }
        for (bytes, permissions) in [(8, Permissions::READ_EXECUTE), (16, Permissions::NONE)] {
            let mut cpu = instruction(guest64, vec![0x66, 0x0f, 0x6c, 0x00]);
            cpu.machine
                .memory
                .map(0x20000, vec![0; bytes], permissions)
                .unwrap();
            cpu.configure("rax", 0x20000.into()).unwrap();
            assert!(matches!(
                cpu.step().unwrap_err().kind,
                FailureKind::Memory(_)
            ));
            assert_eq!(cpu.pc().unwrap(), 0x10000);
        }
    }
}

#[test]
fn packed_shuffle_selects_all_four_source_lanes_before_writing() {
    let lanes = [0x91370123u32, 0x456789ab, 0x7139fedc, 0xba987654];
    let source = lanes
        .iter()
        .enumerate()
        .fold(0u128, |value, (index, lane)| {
            value | (u128::from(*lane) << (index * 32))
        });
    let upper = BigInt::from(0x3197u32) << 400;
    for guest64 in [false, true] {
        for control in 0..=255u8 {
            for (destination, input) in [(0, 0), (0, 1), (8, 9)] {
                if !guest64 && destination == 8 {
                    continue;
                }
                let mut code = vec![0x66];
                if destination == 8 {
                    code.push(0x45);
                }
                code.extend([0x0f, 0x70, 0xc0 | if input == 0 { 0 } else { 1 }, control]);
                let length = code.len();
                let mut cpu = instruction(guest64, code);
                let mut vectors = vec![Value::Bits(Bits::from_integer(512, &upper)); 32];
                vectors[input] = Value::Bits(Bits::from_integer(512, &(&upper + source)));
                let symbol = model().find("zmms").unwrap();
                cpu.machine
                    .globals
                    .insert(symbol, Value::Vector(vectors.clone()));
                cpu.step().unwrap();
                let expected = (0..4).fold(0u128, |value, index| {
                    value
                        | (u128::from(lanes[usize::from(control >> (index * 2) & 3)])
                            << (index * 32))
                });
                vectors[destination] = Value::Bits(Bits::from_integer(512, &(&upper + expected)));
                assert_eq!(
                    cpu.machine.globals[&symbol],
                    Value::Vector(vectors),
                    "control={control:#x}"
                );
                assert_eq!(cpu.pc().unwrap(), 0x10000 + length as u64);
                assert_eq!(flags(&cpu), 0x8d7);
            }
        }
        for (address, length, permissions, expected) in [
            (0x20000u64, 16, Permissions::READ_EXECUTE, None),
            (0x20001, 16, Permissions::READ_EXECUTE, Some("GP")),
            (0x20000, 8, Permissions::READ_EXECUTE, Some("memory")),
            (0x20000, 16, Permissions::NONE, Some("memory")),
        ] {
            let mut cpu = instruction(guest64, vec![0x66, 0x0f, 0x70, 0x00, 0x1b]);
            cpu.configure("rax", address.into()).unwrap();
            cpu.machine
                .memory
                .map(
                    address,
                    source.to_le_bytes()[..length].to_vec(),
                    permissions,
                )
                .unwrap();
            match expected {
                None => {
                    cpu.step().unwrap();
                    let expected = lanes
                        .iter()
                        .rev()
                        .enumerate()
                        .fold(0u128, |value, (index, lane)| {
                            value | (u128::from(*lane) << (index * 32))
                        });
                    let value = cpu
                        .machine
                        .call_checked("xmmi_size", vec![bits(16, 5), bits(0, 4)])
                        .unwrap();
                    assert_eq!(value, Value::Bits(Bits::new(128, expected.into())));
                }
                Some("memory") => assert!(matches!(
                    cpu.step().unwrap_err().kind,
                    FailureKind::Memory(_)
                )),
                Some(fault) => assert!(
                    matches!(cpu.step().unwrap_err().kind, FailureKind::ArchitecturalFault(ref message) if message.to_ascii_uppercase().contains(fault))
                ),
            }
        }
        for count in [11, 12] {
            let mut code = vec![0x66; count];
            code.extend([0x0f, 0x70, 0xc0, 0]);
            let mut cpu = instruction(guest64, code);
            if count == 11 {
                cpu.step().unwrap();
                assert_eq!(cpu.pc().unwrap(), 0x1000f);
            } else {
                assert!(matches!(
                    cpu.step().unwrap_err().kind,
                    FailureKind::ArchitecturalFault(_)
                ));
            }
        }
        let mut cpu = instruction(guest64, vec![0x66, 0x0f, 0x70, 0xc0]);
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(_)
        ));
        let mut cpu = instruction(guest64, vec![0xf0, 0x66, 0x0f, 0x70, 0xc0, 0]);
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::ArchitecturalFault(_)
        ));
    }
    let mut cpu = instruction(true, vec![0x66, 0x0f, 0x70, 0x05, 0x08, 0, 0, 0, 0x1b]);
    cpu.machine
        .memory
        .map(
            0x10011,
            source.to_le_bytes().to_vec(),
            Permissions::READ_EXECUTE,
        )
        .unwrap();
    // The immediate is part of RIP-relative addressing; the unaligned target
    // faults before a read at an incorrectly shortened instruction end.
    assert!(matches!(
        cpu.step().unwrap_err().kind,
        FailureKind::ArchitecturalFault(_)
    ));
}

#[test]
fn repeated_moves_stop_at_zero_independently_of_flags_and_preserve_fault_progress() {
    for guest64 in [false, true] {
        for prefix in [0xf2, 0xf3] {
            for size in [1usize, 2, 4, 8] {
                if size == 8 && !guest64 {
                    continue;
                }
                let mut code = vec![prefix];
                if size == 2 {
                    code.push(0x66);
                }
                if size == 8 {
                    code.push(0x48);
                }
                code.push(if size == 1 { 0xa4 } else { 0xa5 });
                for count in [0u64, 1, 3] {
                    for backwards in [false, true] {
                        for zf in [false, true] {
                            let mut cpu = instruction(guest64, code.clone());
                            let initial_flags = (0x8d7 & !0x440)
                                | if backwards { 0x400 } else { 0 }
                                | if zf { 0x40 } else { 0 };
                            cpu.configure("rflags", initial_flags.into()).unwrap();
                            let offset = if backwards { 2 * size } else { 0 };
                            for (name, value) in [
                                ("rcx", count),
                                ("rsi", 0x20000 + offset as u64),
                                ("rdi", 0x30000 + offset as u64),
                            ] {
                                cpu.configure(name, value.into()).unwrap();
                            }
                            let input: Vec<u8> =
                                (0..3 * size).map(|n| (n * 37 + 0x13) as u8).collect();
                            if count != 0 {
                                cpu.machine
                                    .memory
                                    .map(0x20000, input.clone(), Permissions::READ_WRITE)
                                    .unwrap();
                                cpu.machine
                                    .memory
                                    .map(0x30000, vec![0xa5; input.len()], Permissions::READ_WRITE)
                                    .unwrap();
                            }
                            for iteration in 0..count.max(1) {
                                cpu.step().unwrap();
                                let finished = iteration + 1 >= count;
                                assert_eq!(
                                    cpu.pc().unwrap(),
                                    0x10000 + if finished { code.len() as u64 } else { 0 }
                                );
                            }
                            let distance = count * size as u64;
                            let advance = |base: u64| {
                                if backwards {
                                    base - distance
                                } else {
                                    base + distance
                                }
                            };
                            assert_eq!(cpu.register("rcx").unwrap(), &bits(0, 64));
                            assert_eq!(
                                cpu.register("rsi").unwrap(),
                                &bits(advance(0x20000 + offset as u64), 64)
                            );
                            assert_eq!(
                                cpu.register("rdi").unwrap(),
                                &bits(advance(0x30000 + offset as u64), 64)
                            );
                            assert_eq!(flags(&cpu), initial_flags);
                            if count == 3 {
                                assert_eq!(
                                    cpu.machine.memory.read(0x30000, input.len()).unwrap(),
                                    input
                                );
                            }
                        }
                    }
                }
            }
        }
        // Address-size override selects CX in PE32 and ECX in PE64. High count
        // bits must not turn a zero-count move into a memory access.
        let mut cpu = instruction(guest64, vec![0x67, 0xf3, 0xa5]);
        let high = if guest64 { 1u64 << 32 } else { 1u64 << 16 };
        cpu.configure("rcx", high.into()).unwrap();
        cpu.step().unwrap();
        assert_eq!(cpu.pc().unwrap(), 0x10003);
        assert_eq!(cpu.register("rcx").unwrap(), &bits(high, 64));
        let mut cpu = instruction(guest64, vec![0xf3, 0xa5]);
        for (name, value) in [("rcx", 2u64), ("rsi", 0x20000), ("rdi", 0x30000)] {
            cpu.configure(name, value.into()).unwrap();
        }
        cpu.machine
            .memory
            .map(0x20000, vec![0x13; 8], Permissions::READ_WRITE)
            .unwrap();
        cpu.machine
            .memory
            .map(0x30000, vec![0; 4], Permissions::READ_WRITE)
            .unwrap();
        cpu.step().unwrap();
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(_)
        ));
        assert_eq!(cpu.pc().unwrap(), 0x10000);
        assert_eq!(cpu.register("rcx").unwrap(), &bits(1, 64));
        assert_eq!(cpu.register("rsi").unwrap(), &bits(0x20004, 64));
        assert_eq!(cpu.register("rdi").unwrap(), &bits(0x30004, 64));
        // Ordinary MOVS ignores RCX and executes once.
        let mut cpu = instruction(guest64, vec![0xa5]);
        cpu.configure("rsi", 0x20000.into()).unwrap();
        cpu.configure("rdi", 0x30000.into()).unwrap();
        cpu.machine
            .memory
            .map(0x20000, vec![0x71; 4], Permissions::READ_WRITE)
            .unwrap();
        cpu.machine
            .memory
            .map(0x30000, vec![0; 4], Permissions::READ_WRITE)
            .unwrap();
        cpu.step().unwrap();
        assert_eq!(cpu.pc().unwrap(), 0x10001);
        assert_eq!(cpu.machine.memory.read(0x30000, 4).unwrap(), vec![0x71; 4]);
    }
}

#[test]
fn packed_dword_add_wraps_each_lane_without_carry_or_flag_changes() {
    let left = [u32::MAX, 0x7fff_ffff, 0x8000_0000, 0x9137_0123];
    let right = [1, 1, 0x8000_0000, 0x7139_fedc];
    let pack = |lanes: [u32; 4]| {
        lanes
            .iter()
            .enumerate()
            .fold(0u128, |v, (i, l)| v | (u128::from(*l) << (32 * i)))
    };
    let upper = BigInt::from(0x3197u32) << 400;
    for guest64 in [false, true] {
        for (code, destination, source, address) in [
            (vec![0x66, 0x0f, 0xfe, 0xc1], 0, 1, None),
            (vec![0x66, 0x0f, 0xfe, 0xc0], 0, 0, None),
            (vec![0x66, 0x45, 0x0f, 0xfe, 0xc1], 8, 9, None),
            (vec![0x66, 0x41, 0x0f, 0xfe, 0xc1], 0, 9, None),
            (vec![0x66, 0x44, 0x0f, 0xfe, 0xc1], 8, 1, None),
            (vec![0x66, 0x0f, 0xfe, 0x00], 0, 1, Some(0x20000u64)),
        ] {
            if !guest64 && (destination >= 8 || source >= 8) {
                continue;
            }
            let mut cpu = instruction(guest64, code.clone());
            if let Some(address) = address {
                cpu.configure("rax", address.into()).unwrap();
                cpu.machine
                    .memory
                    .map(
                        address,
                        pack(right).to_le_bytes().to_vec(),
                        Permissions::READ_WRITE,
                    )
                    .unwrap();
            }
            let symbol = model().find("zmms").unwrap();
            let mut vectors = vec![Value::Bits(Bits::from_integer(512, &upper)); 32];
            vectors[source] = Value::Bits(Bits::from_integer(512, &(&upper + pack(right))));
            vectors[destination] = Value::Bits(Bits::from_integer(512, &(&upper + pack(left))));
            cpu.machine
                .globals
                .insert(symbol, Value::Vector(vectors.clone()));
            cpu.step().unwrap();
            let input = if source == destination { left } else { right };
            let expected = std::array::from_fn(|i| left[i].wrapping_add(input[i]));
            vectors[destination] = Value::Bits(Bits::from_integer(512, &(&upper + pack(expected))));
            assert_eq!(cpu.machine.globals[&symbol], Value::Vector(vectors));
            assert_eq!(cpu.pc().unwrap(), 0x10000 + code.len() as u64);
            assert_eq!(flags(&cpu), 0x8d7);
        }
        for (address, bytes, permissions, memory_fault) in [
            (0x20001u64, 16, Permissions::READ_WRITE, false),
            (0x20000, 8, Permissions::READ_WRITE, true),
            (0x20000, 16, Permissions::NONE, true),
        ] {
            let mut cpu = instruction(guest64, vec![0x66, 0x0f, 0xfe, 0x00]);
            cpu.configure("rax", address.into()).unwrap();
            cpu.machine
                .memory
                .map(address, vec![0; bytes], permissions)
                .unwrap();
            let failure = cpu.step().unwrap_err();
            assert!(if memory_fault {
                matches!(failure.kind, FailureKind::Memory(_))
            } else {
                matches!(failure.kind, FailureKind::ArchitecturalFault(_))
            });
            assert_eq!(cpu.pc().unwrap(), 0x10000);
        }
        for prefix in [0xf0, 0xf2, 0xf3] {
            let mut cpu = instruction(guest64, vec![prefix, 0x66, 0x0f, 0xfe, 0xc1]);
            assert!(matches!(
                cpu.step().unwrap_err().kind,
                FailureKind::ArchitecturalFault(_)
            ));
        }
        for count in [12, 13] {
            let mut code = vec![0x66; count];
            code.extend([0x0f, 0xfe, 0xc0]);
            let mut cpu = instruction(guest64, code);
            if count == 12 {
                cpu.step().unwrap();
                assert_eq!(cpu.pc().unwrap(), 0x1000f);
            } else {
                assert!(matches!(
                    cpu.step().unwrap_err().kind,
                    FailureKind::ArchitecturalFault(_)
                ));
            }
        }
    }
}

#[test]
fn packed_unsigned_bytes_saturate_signed_words_and_preserve_source_order() {
    let left = [i16::MIN, -1, 0, 1, 254, 255, 256, i16::MAX];
    let right = [257i16, 42, -32767, 128, 32766, -256, 253, 2];
    let words = |input: [i16; 8]| {
        input.iter().enumerate().fold(0u128, |value, (i, word)| {
            value | (u128::from(*word as u16) << (16 * i))
        })
    };
    let upper = BigInt::from(0x7139u32) << 400;
    let symbol = model().find("zmms").unwrap();
    for guest64 in [false, true] {
        for (code, destination, source, address) in [
            (vec![0x66, 0x0f, 0x67, 0xc1], 0, 1, None),
            (vec![0x66, 0x0f, 0x67, 0xc0], 0, 0, None),
            (vec![0x66, 0x45, 0x0f, 0x67, 0xc1], 8, 9, None),
            (vec![0x66, 0x41, 0x0f, 0x67, 0xc1], 0, 9, None),
            (vec![0x66, 0x44, 0x0f, 0x67, 0xc1], 8, 1, None),
            (vec![0x66, 0x0f, 0x67, 0x00], 0, 1, Some(0x20000u64)),
        ] {
            if !guest64 && (destination >= 8 || source >= 8) {
                continue;
            }
            let mut cpu = instruction(guest64, code.clone());
            if let Some(address) = address {
                cpu.configure("rax", address.into()).unwrap();
                cpu.machine
                    .memory
                    .map(
                        address,
                        words(right).to_le_bytes().to_vec(),
                        Permissions::READ_WRITE,
                    )
                    .unwrap();
            }
            let mut vectors = vec![Value::Bits(Bits::from_integer(512, &upper)); 32];
            vectors[source] = Value::Bits(Bits::from_integer(512, &(&upper + words(right))));
            vectors[destination] = Value::Bits(Bits::from_integer(512, &(&upper + words(left))));
            cpu.machine
                .globals
                .insert(symbol, Value::Vector(vectors.clone()));
            cpu.step().unwrap();
            let input = if source == destination { left } else { right };
            let expected = left
                .iter()
                .chain(input.iter())
                .enumerate()
                .fold(0u128, |value, (i, word)| {
                    value | ((*word).clamp(0, 255) as u128) << (8 * i)
                });
            vectors[destination] = Value::Bits(Bits::from_integer(512, &(&upper + expected)));
            assert_eq!(cpu.machine.globals[&symbol], Value::Vector(vectors));
            assert_eq!(cpu.pc().unwrap(), 0x10000 + code.len() as u64);
            assert_eq!(flags(&cpu), 0x8d7);
        }
        for (address, length, permissions, memory_fault) in [
            (0x20001u64, 16, Permissions::READ_WRITE, false),
            (0x20000, 8, Permissions::READ_WRITE, true),
            (0x20000, 16, Permissions::NONE, true),
        ] {
            let mut cpu = instruction(guest64, vec![0x66, 0x0f, 0x67, 0x00]);
            cpu.configure("rax", address.into()).unwrap();
            cpu.machine
                .memory
                .map(address, vec![0; length], permissions)
                .unwrap();
            let failure = cpu.step().unwrap_err();
            assert!(if memory_fault {
                matches!(failure.kind, FailureKind::Memory(_))
            } else {
                matches!(failure.kind, FailureKind::ArchitecturalFault(_))
            });
            assert_eq!(cpu.pc().unwrap(), 0x10000);
            assert_eq!(flags(&cpu), 0x8d7);
        }
        for prefix in [0xf0, 0xf2, 0xf3] {
            let mut cpu = instruction(guest64, vec![prefix, 0x66, 0x0f, 0x67, 0xc1]);
            assert!(matches!(
                cpu.step().unwrap_err().kind,
                FailureKind::ArchitecturalFault(_)
            ));
        }
        for count in [12, 13] {
            let mut code = vec![0x66; count];
            code.extend([0x0f, 0x67, 0xc0]);
            let mut cpu = instruction(guest64, code);
            if count == 12 {
                cpu.step().unwrap();
                assert_eq!(cpu.pc().unwrap(), 0x1000f);
            } else {
                assert!(matches!(
                    cpu.step().unwrap_err().kind,
                    FailureKind::ArchitecturalFault(_)
                ));
            }
        }
    }
    // Exhaust the signed-word range through the exported helper. This guards
    // sign interpretation independently of the packed lane ordering checks.
    let mut machine = Machine::new(model()).unwrap();
    for word in 0..=u16::MAX {
        let expected = (word as i16).clamp(0, 255) as u64;
        assert_eq!(
            machine
                .call_checked("pack_unsigned_byte", vec![bits(u64::from(word), 16)])
                .unwrap(),
            bits(expected, 8)
        );
    }
}

#[test]
fn xadd_exchanges_old_values_sets_add_flags_and_preflights_locked_writes() {
    for guest64 in [false, true] {
        for width in [1usize, 2, 4, 8] {
            if width == 8 && !guest64 {
                continue;
            }
            let mask = if width == 8 {
                u64::MAX
            } else {
                (1u64 << (width * 8)) - 1
            };
            for (old, add) in [(mask, 1), (mask >> 1, 1), (0x13, 0x27), (0, 0)] {
                for (memory, locked, alias) in [
                    (false, false, false),
                    (false, false, true),
                    (true, false, false),
                    (true, true, false),
                ] {
                    let mut code = Vec::new();
                    if locked {
                        code.push(0xf0);
                    }
                    if width == 2 {
                        code.push(0x66);
                    }
                    if width == 8 {
                        code.push(0x48);
                    }
                    code.extend([
                        0x0f,
                        if width == 1 { 0xc0 } else { 0xc1 },
                        if memory {
                            0x08
                        } else if alias {
                            0xc9
                        } else {
                            0xc8
                        },
                    ]);
                    let mut cpu = instruction(guest64, code.clone());
                    cpu.configure("rcx", add.into()).unwrap();
                    let source = if alias { old } else { add };
                    if alias {
                        cpu.configure("rcx", old.into()).unwrap();
                    }
                    if memory {
                        cpu.configure("rax", 0x20000.into()).unwrap();
                        cpu.machine
                            .memory
                            .map(
                                0x20000,
                                old.to_le_bytes()[..width].to_vec(),
                                Permissions::READ_WRITE,
                            )
                            .unwrap();
                    } else if !alias {
                        cpu.configure("rax", old.into()).unwrap();
                    }
                    cpu.step().unwrap();
                    let result = old.wrapping_add(source) & mask;
                    let full = u128::from(old) + u128::from(source);
                    let sign = 1u64 << (8 * width - 1);
                    let expected_cf = u64::from(full > u128::from(mask));
                    let expected_of =
                        u64::from((!(old ^ source) & (old ^ result) & sign) != 0) << 11;
                    let expected_af = u64::from((old ^ source ^ result) & 0x10 != 0) << 4;
                    let expected_zf = u64::from(result == 0) << 6;
                    let expected_sf = u64::from(result & sign != 0) << 7;
                    let expected_pf = u64::from((result as u8).count_ones() % 2 == 0) << 2;
                    assert_eq!(
                        flags(&cpu) & 0x8d5,
                        expected_cf
                            | expected_of
                            | expected_af
                            | expected_zf
                            | expected_sf
                            | expected_pf
                    );
                    assert_eq!(cpu.pc().unwrap(), 0x10000 + code.len() as u64);
                    if memory {
                        assert_eq!(
                            cpu.machine.memory.read(0x20000, width).unwrap(),
                            result.to_le_bytes()[..width]
                        );
                    } else {
                        assert_eq!(
                            cpu.register(if alias { "rcx" } else { "rax" }).unwrap(),
                            &bits(result, 64)
                        );
                    }
                    if !alias {
                        assert_eq!(cpu.register("rcx").unwrap(), &bits(old, 64));
                    }
                }
            }
        }
        for (code, left_name, right_name, left_value, right_value, expected_left, expected_right) in [
            (
                vec![0x0f, 0xc0, 0xe0],
                "rax",
                "rax",
                0x1234u64,
                0x1234u64,
                0x3446u64,
                0x3446u64,
            ), // AL += AH, then AH receives old AL
            (
                vec![0x66, 0x0f, 0xc1, 0xc8],
                "rax",
                "rcx",
                0x9137ffff,
                0x71390001,
                0x91370000,
                0x7139ffff,
            ),
            (
                vec![0x45, 0x0f, 0xc1, 0xc8],
                "r8",
                "r9",
                0xffff_ffff_ffff_ffff,
                1,
                0,
                0xffff_ffff,
            ),
        ] {
            if !guest64 && left_name == "r8" {
                continue;
            }
            let mut cpu = instruction(guest64, code);
            cpu.configure(left_name, left_value.into()).unwrap();
            cpu.configure(right_name, right_value.into()).unwrap();
            cpu.step().unwrap();
            assert_eq!(cpu.register(left_name).unwrap(), &bits(expected_left, 64));
            assert_eq!(cpu.register(right_name).unwrap(), &bits(expected_right, 64));
        }
        for (count, valid) in [(11usize, true), (12, false)] {
            let mut code = vec![0x66; count];
            code.extend([0xf0, 0x0f, 0xc1, 0x08]);
            let mut cpu = instruction(guest64, code);
            cpu.configure("rax", 0x20000.into()).unwrap();
            cpu.configure("rcx", 1.into()).unwrap();
            cpu.machine
                .memory
                .map(0x20000, vec![0xff; 2], Permissions::READ_WRITE)
                .unwrap();
            if valid {
                cpu.step().unwrap();
                assert_eq!(cpu.pc().unwrap(), 0x1000f);
            } else {
                assert!(matches!(
                    cpu.step().unwrap_err().kind,
                    FailureKind::ArchitecturalFault(_)
                ));
                assert_eq!(cpu.machine.memory.read(0x20000, 2).unwrap(), vec![0xff; 2]);
            }
        }
        // Both destination bytes remain unchanged when write permission ends halfway.
        let mut cpu = instruction(guest64, vec![0xf0, 0x0f, 0xc1, 0x08]);
        cpu.configure("rax", 0x20000.into()).unwrap();
        cpu.configure("rcx", 1.into()).unwrap();
        cpu.machine
            .memory
            .map(0x20000, vec![0x13, 0x97], Permissions::READ_WRITE)
            .unwrap();
        cpu.machine
            .memory
            .map(0x20002, vec![0x71, 0x39], Permissions::READ_EXECUTE)
            .unwrap();
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(_)
        ));
        assert_eq!(
            cpu.machine.memory.read(0x20000, 4).unwrap(),
            vec![0x13, 0x97, 0x71, 0x39]
        );
        assert_eq!(cpu.register("rcx").unwrap(), &bits(1, 64));
        assert_eq!(flags(&cpu), 0x8d7);
        let mut cpu = instruction(guest64, vec![0xf0, 0x0f, 0xc1, 0xc1]);
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::ArchitecturalFault(_)
        ));
        let mut cpu = instruction(guest64, vec![0xf0, 0x0f, 0xc1, 0x08]);
        cpu.configure("rax", 0x20001.into()).unwrap();
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Capability(_)
        ));
    }
}

#[test]
fn btr_immediate_masks_offsets_preserves_zf_and_includes_immediate_in_rip() {
    for guest64 in [false, true] {
        for width in [2usize, 4, 8] {
            if width == 8 && !guest64 {
                continue;
            }
            for immediate in [0u8, 7, 15, 31, 32, 63, 255] {
                for memory in [false, true] {
                    let mut code = Vec::new();
                    if width == 2 {
                        code.push(0x66);
                    }
                    if width == 8 {
                        code.push(0x48);
                    }
                    code.extend([0x0f, 0xba, if memory { 0x30 } else { 0xf2 }, immediate]);
                    let mut cpu = instruction(guest64, code.clone());
                    let old = 0x9137_7139_a5a5_ff81u64;
                    let mask = if width == 8 {
                        u64::MAX
                    } else {
                        (1u64 << (width * 8)) - 1
                    };
                    let bit = 1u64 << (usize::from(immediate) % (width * 8));
                    if memory {
                        cpu.configure("rax", 0x20000.into()).unwrap();
                        cpu.machine
                            .memory
                            .map(
                                0x20000,
                                old.to_le_bytes()[..width].to_vec(),
                                Permissions::READ_WRITE,
                            )
                            .unwrap();
                    } else {
                        cpu.configure("rdx", old.into()).unwrap();
                    }
                    cpu.step().unwrap();
                    let result = old & mask & !bit;
                    if memory {
                        assert_eq!(
                            cpu.machine.memory.read(0x20000, width).unwrap(),
                            result.to_le_bytes()[..width]
                        );
                    } else {
                        let expected = if width == 2 {
                            old & !0xffff | result
                        } else {
                            result
                        };
                        assert_eq!(cpu.register("rdx").unwrap(), &bits(expected, 64));
                    }
                    assert_eq!(flags(&cpu) & 0x41, 0x40 | u64::from(old & bit != 0));
                    assert_eq!(cpu.pc().unwrap(), 0x10000 + code.len() as u64);
                }
            }
        }
        for count in [11usize, 12] {
            let mut code = vec![0x66; count];
            code.extend([0x0f, 0xba, 0xf2, 7]);
            let mut cpu = instruction(guest64, code);
            if count == 11 {
                cpu.step().unwrap();
                assert_eq!(cpu.pc().unwrap(), 0x1000f);
            } else {
                assert!(matches!(
                    cpu.step().unwrap_err().kind,
                    FailureKind::ArchitecturalFault(_)
                ));
            }
        }
        let mut cpu = instruction(guest64, vec![0x0f, 0xba, 0x30, 7]);
        cpu.configure("rax", 0x20000.into()).unwrap();
        cpu.machine
            .memory
            .map(0x20000, vec![0xff; 4], Permissions::READ_EXECUTE)
            .unwrap();
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(_)
        ));
        assert_eq!(flags(&cpu), 0x8d7);
        let mut cpu = instruction(guest64, vec![0xf0, 0x0f, 0xba, 0xf2, 7]);
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::ArchitecturalFault(_)
        ));
        let mut cpu = instruction(guest64, vec![0x0f, 0xba, 0xf2]);
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(_)
        ));
    }
    let mut cpu = instruction(true, vec![0x0f, 0xba, 0x35, 8, 0, 0, 0, 7]);
    cpu.machine
        .memory
        .map(
            0x10010,
            vec![0x80, 0x13, 0x71, 0x39],
            Permissions::READ_WRITE,
        )
        .unwrap();
    cpu.step().unwrap();
    assert_eq!(
        cpu.machine.memory.read(0x10010, 4).unwrap(),
        vec![0, 0x13, 0x71, 0x39]
    );
    assert_eq!(cpu.pc().unwrap(), 0x10008);
}

#[test]
fn model_gap_and_architectural_fault_are_distinct() {
    let mut runtime = X86::user64(model()).unwrap();
    runtime
        .machine
        .memory
        .map(0x10000, vec![0x0f, 0x0b], Permissions::READ_EXECUTE)
        .unwrap();
    runtime.configure("rip", 0x10000.into()).unwrap();
    assert!(matches!(
        runtime.step().unwrap_err().kind,
        FailureKind::ArchitecturalFault(_)
    ));
    let mut runtime = X86::user64(model()).unwrap();
    runtime
        .machine
        .memory
        .map(0x10000, vec![0xcc], Permissions::READ_EXECUTE)
        .unwrap();
    runtime.configure("rip", 0x10000.into()).unwrap();
    assert!(matches!(
        runtime.step().unwrap_err().kind,
        FailureKind::Capability(_)
    ));
}

#[test]
fn decoder_fetches_only_consumed_bytes_and_requires_execute_permission() {
    let program = model();
    for user32 in [false, true] {
        let runtime = || {
            if user32 {
                X86::user32(program)
            } else {
                X86::user64(program)
            }
            .unwrap()
        };
        let mut cpu = runtime();
        cpu.machine
            .memory
            .map(0x10000, vec![0xb0, 0x5a], Permissions::READ_WRITE)
            .unwrap();
        cpu.configure("rip", 0x10000.into()).unwrap();
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(MemoryError::Protection {
                address: 0x10000,
                access: Access::Execute,
                completed: 0,
            })
        ));
        assert_eq!(cpu.guest_instructions, 0);
        assert_eq!(cpu.register("rax").unwrap(), &bits(0, 64));

        let mut cpu = runtime();
        cpu.machine
            .memory
            .map(0x10000, vec![0xb0], Permissions::READ_EXECUTE)
            .unwrap();
        cpu.machine
            .memory
            .map(0x10001, vec![0x5a], Permissions::READ_WRITE)
            .unwrap();
        cpu.configure("rip", 0x10000.into()).unwrap();
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(MemoryError::Protection {
                address: 0x10001,
                access: Access::Execute,
                completed: 0,
            })
        ));
        assert_eq!(cpu.pc().unwrap(), 0x10000);
        assert_eq!(cpu.register("rax").unwrap(), &bits(0, 64));

        let mut cpu = runtime();
        cpu.machine
            .memory
            .map(
                0x10000,
                vec![0xb0, 0x5a],
                Permissions {
                    read: false,
                    write: false,
                    execute: true,
                },
            )
            .unwrap();
        cpu.configure("rip", 0x10000.into()).unwrap();
        cpu.step().unwrap();
        assert_eq!(cpu.register("rax").unwrap(), &bits(0x5a, 64));
        assert!(cpu.machine.memory.events.iter().all(|event| !matches!(
            event,
            MemoryEvent::Read {
                access: Access::Read,
                ..
            }
        )));

        let mut cpu = runtime();
        cpu.machine
            .memory
            .map(0x10000, vec![0x90], Permissions::READ_EXECUTE)
            .unwrap();
        cpu.machine
            .memory
            .map(0x10001, vec![0xcc], Permissions::READ_WRITE)
            .unwrap();
        cpu.configure("rip", 0x10000.into()).unwrap();
        cpu.step().unwrap();
        assert_eq!(cpu.pc().unwrap(), 0x10001);
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(MemoryError::Protection {
                access: Access::Execute,
                ..
            })
        ));
    }
}

#[test]
fn ordinary_loads_check_read_permission_independently_of_execution() {
    let program = model();
    // MOV RAX, moffs64; the address bytes belong to the instruction stream.
    let code = vec![0x48, 0xa1, 0x00, 0x00, 0x02, 0, 0, 0, 0, 0];
    for readable in [true, false] {
        let mut cpu = X86::user64(program).unwrap();
        cpu.machine
            .memory
            .map(0x10000, code.clone(), Permissions::READ_EXECUTE)
            .unwrap();
        cpu.machine
            .memory
            .map(
                0x20000,
                vec![0x78, 0x56, 0x34, 0x12, 0xa5, 0xb6, 0xc7, 0xd8],
                Permissions {
                    read: readable,
                    write: false,
                    execute: !readable,
                },
            )
            .unwrap();
        cpu.configure("rip", 0x10000.into()).unwrap();
        if readable {
            cpu.step().unwrap();
            assert_eq!(cpu.register("rax").unwrap(), &bits(0xd8c7b6a512345678, 64));
            assert!(cpu.machine.memory.events.contains(&MemoryEvent::Read {
                address: 0x20000,
                bytes: vec![0x78],
                access: Access::Read,
            }));
        } else {
            assert!(matches!(
                cpu.step().unwrap_err().kind,
                FailureKind::Memory(MemoryError::Protection {
                    address: 0x20000,
                    access: Access::Read,
                    completed: 0,
                })
            ));
        }
    }
}

struct TemporaryInput {
    path: PathBuf,
}

impl TemporaryInput {
    fn new(bytes: &[u8]) -> Self {
        let directory = project().join("build/integration");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!("reference-{}.bin", std::process::id()));
        fs::write(&path, bytes).unwrap();
        Self { path }
    }
}

impl Drop for TemporaryInput {
    fn drop(&mut self) {
        fs::remove_file(&self.path).unwrap();
    }
}

fn reference(program: &Path, initial: u64, code_length: u64) -> BTreeMap<String, u64> {
    let output = Command::new(project().join("build/model/x86-reference"))
        .args([
            "-b",
            &format!("0x10000,{}", program.display()),
            "-C",
            "set64bit=1",
            "-C",
            "app_view=1",
            "-C",
            "rip=0x10000",
            "-C",
            &format!("ha={:#x}", 0x10000 + code_length),
            "-C",
            "rflags=0x2",
            "-C",
            &format!("rax={initial:#x}"),
        ])
        .output()
        .expect("run `zig build model-c` before the model integration tests");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Steps = 1"), "{text}");
    text.lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(" = 0x")?;
            Some((name.to_owned(), u64::from_str_radix(value, 16).unwrap()))
        })
        .collect()
}

#[test]
fn decoded_execution_matches_the_independent_sail_c_backend() {
    let cases = [
        (
            vec![0x48, 0x83, 0xc0, 1],
            vec![0, 0x7f, 0x7fffffffffffffff, 0xffffffffffffffff],
        ),
        (
            vec![0x48, 0x83, 0xe8, 1],
            vec![0, 1, 0x8000000000000000, 0xffffffffffffffff],
        ),
        (vec![0x48, 0xc1, 0xe0, 0], vec![1, 0x8000000000000001]),
        (vec![0x48, 0xc1, 0xe0, 64], vec![1, 0x8000000000000001]),
        (vec![0x48, 0xc1, 0xe0, 65], vec![1, 0x8000000000000001]),
        (vec![0xdb, 0xe3], vec![0x123456789abcdef0]),
        (vec![0xdb, 0xe2], vec![0x123456789abcdef0]),
        (vec![0x9b], vec![0x123456789abcdef0]),
        (
            vec![0x0f, 0xa2],
            vec![0, 1, 7, 0x80000000, 0x80000001, 0xdeadbeef00000001],
        ),
    ];
    for (code, inputs) in cases {
        let input = TemporaryInput::new(&code);
        for initial in inputs {
            let expected = reference(&input.path, initial, code.len() as u64);
            let mut runtime = X86::user64(model()).unwrap();
            runtime
                .machine
                .memory
                .map(0x10000, code.clone(), Permissions::READ_EXECUTE)
                .unwrap();
            runtime.configure("rip", 0x10000.into()).unwrap();
            runtime.configure("rax", BigInt::from(initial)).unwrap();
            runtime.run_until(0x10000 + code.len() as u64, 1).unwrap();
            for (name, value) in expected {
                if name == "rflags" {
                    assert_eq!(flags(&runtime), value, "{code:02x?}, initial {initial:#x}");
                } else {
                    assert_eq!(
                        runtime.register(&name).unwrap(),
                        &bits(value, 64),
                        "{name}: {code:02x?}, initial {initial:#x}"
                    );
                }
            }
        }
    }
}

#[test]
fn eight_bit_additions_at_structured_boundaries_match_an_independent_integer_derivation() {
    let program = model();
    let flags_type = program.find("rflagsbits").unwrap();
    let field = program.structs[&flags_type][0].0;
    let mut machine = Machine::new(program).unwrap();
    let result_type = &program.signatures[&program.find("gpr_add_spec_1").unwrap()].result;
    let win32wasmify::model::Type::Struct(result_type) = result_type else {
        panic!("return tuple")
    };
    let fields = &program.tuple_fields[result_type];
    for left in 0u32..256 {
        for right in [0u32, 1, 15, 16, 127, 128, 255, 255 - left] {
            let input_flags = Value::Struct {
                ty: flags_type,
                fields: [(field, bits(0x202, 32))].into(),
            };
            let result = machine
                .call_checked(
                    "gpr_add_spec_1",
                    vec![bits(left.into(), 8), bits(right.into(), 8), input_flags],
                )
                .unwrap();
            let Value::Struct { fields: values, .. } = result else {
                panic!("return tuple")
            };
            let sum = left + right;
            let low = sum & 255;
            let carry = u32::from(sum > 255);
            let parity = u32::from(low.count_ones() % 2 == 0) << 2;
            let auxiliary = u32::from((left & 15) + (right & 15) > 15) << 4;
            let zero = u32::from(low == 0) << 6;
            let sign = low & 128;
            let signed_sum = (left as u8 as i8 as i16) + (right as u8 as i8 as i16);
            let overflow = u32::from(!(-128..=127).contains(&signed_sum)) << 11;
            let expected_flags = 0x202 | carry | parity | auxiliary | zero | sign | overflow;
            assert_eq!(values[&fields[0]], bits(low.into(), 8));
            let Value::Struct {
                fields: actual_flags,
                ..
            } = &values[&fields[1]]
            else {
                panic!("flags record")
            };
            assert_eq!(
                actual_flags[&field],
                bits(expected_flags.into(), 32),
                "{left} + {right}"
            );
            assert_eq!(
                values[&fields[2]],
                Value::Struct {
                    ty: flags_type,
                    fields: [(field, bits(0, 32))].into()
                }
            );
        }
    }
}
