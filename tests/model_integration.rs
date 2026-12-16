use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use num_bigint::BigInt;
use num_traits::{One, ToPrimitive};
use win32wasmify::cfg::ControlFlow;
use win32wasmify::effects::Analysis;
use win32wasmify::execute::{FailureKind, FaultReason, Machine};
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
            (vec![0xf0, 0x0f, 0xa2], 6),
            ([&[0x66; 14][..], &[0x0f, 0xa2]].concat(), 13),
        ] {
            let mut cpu = instruction(guest64, code);
            let before = cpu.machine.globals.clone();
            let failure = cpu.step().unwrap_err();
            assert!(
                matches!(failure.kind, FailureKind::ArchitecturalFault(ref message) if message.vector() == fault),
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

        let mut prefixes = vec![0x66; 15];
        prefixes.push(0x90);
        let mut cpu = instruction(!user32, prefixes);
        let failure = cpu.step().unwrap_err();
        assert!(
            matches!(failure.kind, FailureKind::ArchitecturalFault(ref message) if message.vector() == 13),
            "{failure}"
        );
        assert_eq!(cpu.pc().unwrap(), 0x10000);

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

#[test]
fn repeated_string_steps_respect_count_direction_and_address_size() {
    for wide in [false, true] {
        for prefix in [false, true] {
            for opcode in [0xa4, 0xaa] {
                for count in 0..=2u64 {
                    for direction in [0u64, 1] {
                        for zf in [0u64, 1] {
                            let mut code = vec![0xf3, opcode];
                            if prefix {
                                code.insert(0, 0x67);
                            }
                            let end = 0x10000 + code.len() as u64;
                            let mut cpu = instruction(wide, code);
                            for (name, val) in [
                                ("rax", 0x7d),
                                ("rcx", count),
                                ("rsi", 0x3000 + direction),
                                ("rdi", 0x4000 + direction),
                                ("rflags", 2 | (direction << 10) | (zf << 6)),
                            ] {
                                cpu.configure(name, val.into()).unwrap();
                            }
                            if count > 0 {
                                cpu.machine
                                    .memory
                                    .map(0x3000, vec![0x31, 0x72], Permissions::READ_WRITE)
                                    .unwrap();
                                cpu.machine
                                    .memory
                                    .map(0x4000, vec![0xa5; 2], Permissions::READ_WRITE)
                                    .unwrap();
                            }
                            cpu.run_until(end, count.max(1)).unwrap();
                            assert_eq!(cpu.guest_instructions, 1);
                            assert_eq!(cpu.model_steps, count.max(1));
                            assert_eq!(cpu.register("rcx").unwrap(), &bits(0, 64));
                            let delta = if direction == 0 {
                                count as i64
                            } else {
                                -(count as i64)
                            };
                            assert_eq!(
                                cpu.register("rdi").unwrap(),
                                &bits((0x4000 + direction).wrapping_add_signed(delta), 64)
                            );
                            if count > 0 {
                                let mut expected = [0xa5; 2];
                                for i in 0..count {
                                    let index = (i ^ direction) as usize;
                                    expected[index] = if opcode == 0xaa {
                                        0x7d
                                    } else {
                                        [0x31, 0x72][index]
                                    };
                                }
                                assert_eq!(cpu.machine.memory.read(0x4000, 2).unwrap(), expected);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn restart_preserves_successful_iterations_and_rejects_partial_stores() {
    for wide in [false, true] {
        for remaining in 1..=3 {
            let mut cpu = instruction(wide, vec![0x89, 0x07]);
            let start = 0x41000 - remaining as u64;
            cpu.configure("rdi", start.into()).unwrap();
            cpu.configure("rax", 0x12345678.into()).unwrap();
            cpu.machine
                .memory
                .map(start, vec![0xa5; remaining], Permissions::READ_WRITE)
                .unwrap();
            cpu.machine
                .memory
                .map(0x41000, vec![0xa5; 4], Permissions::READ_EXECUTE)
                .unwrap();
            assert!(matches!(
                cpu.step().unwrap_err().kind,
                FailureKind::Memory(MemoryError::Protection {
                    address: 0x41000,
                    access: Access::Write,
                    completed: 0
                })
            ));
            assert_eq!(cpu.machine.memory.read(start, 4).unwrap(), [0xa5; 4]);
            assert_eq!(cpu.pc().unwrap(), 0x10000);
        }
        let mut cpu = instruction(wide, vec![0xf3, 0xa4]);
        for (name, val) in [
            ("rsi", 0x30000),
            ("rdi", 0x40fff),
            ("rcx", 2),
            ("rflags", 2),
        ] {
            cpu.configure(name, val.into()).unwrap();
        }
        cpu.machine
            .memory
            .map(0x30000, vec![1, 2], Permissions::READ_WRITE)
            .unwrap();
        cpu.machine
            .memory
            .map(0x40fff, vec![0], Permissions::READ_WRITE)
            .unwrap();
        cpu.step().unwrap();
        assert!(matches!(
            cpu.step().unwrap_err().kind,
            FailureKind::Memory(_)
        ));
        assert_eq!(cpu.pc().unwrap(), 0x10000);
        assert_eq!(cpu.register("rcx").unwrap(), &bits(1, 64));
        cpu.machine.memory.write(0x40fff, &[99]).unwrap();
        cpu.machine
            .memory
            .map(0x41000, vec![0], Permissions::READ_WRITE)
            .unwrap();
        cpu.step().unwrap();
        assert_eq!(cpu.machine.memory.read(0x40fff, 2).unwrap(), [99, 2]);
        assert_eq!(cpu.pc().unwrap(), 0x10002);
    }
}

#[test]
fn divide_overflow_and_zero_are_architectural_faults() {
    for wide in [false, true] {
        for opcode in [0xf1, 0xf9] {
            for divisor in [0, 2] {
                let mut cpu = instruction(wide, vec![0xf7, opcode]);
                cpu.configure("rdx", 2.into()).unwrap();
                cpu.configure("rcx", divisor.into()).unwrap();
                let err = cpu.step().unwrap_err();
                assert!(
                    matches!(err.kind,FailureKind::ArchitecturalFault(ref text) if *text == if divisor == 0 {FaultReason::DivideByZero} else {FaultReason::QuotientOverflow}),
                    "{err}"
                );
                assert_eq!(cpu.pc().unwrap(), 0x10000);
            }
        }
    }
}

#[test]
fn repeated_compare_restores_entry_flags_on_fault() {
    for wide in [false, true] {
        for (prefix, first) in [(0xf3, 1), (0xf2, 2)] {
            let mut cpu = instruction(wide, vec![prefix, 0xa6]);
            for (name, val) in [
                ("rsi", 0x30000),
                ("rdi", 0x40fff),
                ("rcx", 2),
                ("rflags", 0x802),
            ] {
                cpu.configure(name, val.into()).unwrap();
            }
            cpu.machine
                .memory
                .map(0x30000, vec![1, 2], Permissions::READ_WRITE)
                .unwrap();
            cpu.machine
                .memory
                .map(0x40fff, vec![first], Permissions::READ_WRITE)
                .unwrap();
            cpu.step().unwrap();
            assert_eq!(cpu.pc().unwrap(), 0x10000);
            assert!(matches!(
                cpu.step().unwrap_err().kind,
                FailureKind::Memory(_)
            ));
            assert_eq!(flags(&cpu), 0x802);
            assert_eq!(cpu.register("rcx").unwrap(), &bits(1, 64));
            cpu.machine
                .memory
                .map(0x41000, vec![3], Permissions::READ_WRITE)
                .unwrap();
            cpu.step().unwrap();
            assert_eq!(flags(&cpu) & 0x841, 1);
            assert_eq!(cpu.pc().unwrap(), 0x10002);
        }
    }
}

#[test]
fn aligned_xmm_moves_enforce_alignment_even_without_ac() {
    for wide in [false, true] {
        for op in [0x6f, 0x7f] {
            for offset in [0, 1] {
                let mut cpu = instruction(wide, vec![0x66, 0x0f, op, 0x00]);
                cpu.configure("rax", (0x41000 + offset).into()).unwrap();
                cpu.machine
                    .memory
                    .map(0x41000, vec![0x55; 32], Permissions::READ_WRITE)
                    .unwrap();
                if offset == 0 {
                    cpu.step().unwrap();
                    assert_eq!(cpu.pc().unwrap(), 0x10004);
                } else {
                    let failure = cpu.step().unwrap_err();
                    assert!(
                        matches!(
                            failure.kind,
                            FailureKind::ArchitecturalFault(FaultReason::Alignment)
                        ),
                        "{failure}"
                    );
                    assert_eq!(cpu.pc().unwrap(), 0x10000);
                    assert_eq!(cpu.machine.memory.read(0x41000, 32).unwrap(), [0x55; 32]);
                }
            }
        }
    }
}

#[test]
fn repeated_scan_restarts_without_replaying_or_writing_the_destination() {
    for wide in [false, true] {
        for (prefix, first, second, final_zf) in [(0xf3, 7, 8, 0), (0xf2, 8, 7, 0x40)] {
            let mut cpu = instruction(wide, vec![prefix, 0xae]);
            for (name, value) in [("rax", 7), ("rdi", 0x40fff), ("rcx", 3), ("rflags", 0x802)] {
                cpu.configure(name, value.into()).unwrap();
            }
            cpu.machine
                .memory
                .map(
                    0x40fff,
                    vec![first],
                    Permissions {
                        read: true,
                        ..Permissions::NONE
                    },
                )
                .unwrap();
            cpu.step().unwrap();
            assert_eq!(cpu.pc().unwrap(), 0x10000);
            assert_eq!((cpu.model_steps, cpu.guest_instructions), (1, 0));
            assert!(matches!(
                cpu.step().unwrap_err().kind,
                FailureKind::Memory(_)
            ));
            assert_eq!(flags(&cpu), 0x802);
            assert_eq!(cpu.register("rdi").unwrap(), &bits(0x41000, 64));
            assert_eq!(cpu.register("rcx").unwrap(), &bits(2, 64));
            cpu.machine
                .memory
                .map(
                    0x41000,
                    vec![second],
                    Permissions {
                        read: true,
                        ..Permissions::NONE
                    },
                )
                .unwrap();
            cpu.step().unwrap();
            assert_eq!(flags(&cpu) & 0x40, final_zf);
            assert_eq!(cpu.pc().unwrap(), 0x10002);
            assert_eq!(cpu.register("rcx").unwrap(), &bits(1, 64));
            assert_eq!((cpu.model_steps, cpu.guest_instructions), (2, 1));
        }
        let mut zero = instruction(wide, vec![0xf2, 0xaf]);
        zero.configure("rcx", 0.into()).unwrap();
        zero.step().unwrap();
        assert_eq!((zero.pc().unwrap(), zero.guest_instructions), (0x10002, 1));
        let mut back = instruction(wide, vec![0xeb, 0xfe]);
        back.step().unwrap();
        assert_eq!((back.pc().unwrap(), back.guest_instructions), (0x10000, 1));
    }
}

#[test]
fn scan_uses_operand_width_and_wraps_the_selected_index() {
    for wide in [false, true] {
        for size in [1u64, 2, 4, 8] {
            if !wide && size == 8 {
                continue;
            }
            let mut code = vec![0xf3];
            if size == 2 {
                code.push(0x66);
            }
            if size == 8 {
                code.push(0x48);
            }
            code.push(if size == 1 { 0xae } else { 0xaf });
            let stop = 0x10000 + code.len() as u64;
            let mut cpu = instruction(wide, code);
            let value = 0x0123_4567_89ab_cdefu64;
            for (reg, v) in [
                ("rax", value),
                ("rdi", 0x4000 + size),
                ("rflags", 0x402),
                ("rcx", 2),
            ] {
                cpu.configure(reg, v.into()).unwrap();
            }
            let mut bytes = value.to_le_bytes()[..size as usize].repeat(2);
            bytes[size as usize - 1] ^= 1;
            cpu.machine
                .memory
                .map(0x4000, bytes, Permissions::READ_EXECUTE)
                .unwrap();
            cpu.run_until(stop, 2).unwrap();
            assert_eq!(cpu.register("rdi").unwrap(), &bits(0x4000 - size, 64));
            assert_eq!(cpu.register("rcx").unwrap(), &bits(0, 64));
            assert_eq!(flags(&cpu) & 0x440, 0x400);
            assert_eq!((cpu.model_steps, cpu.guest_instructions), (2, 1));
        }
        let mut cpu = instruction(wide, vec![0x67, 0xf2, 0xae]);
        let last = if wide { 0xffff_ffff } else { 0xffff };
        cpu.configure(
            "rdi",
            (last + if wide { 0x1_0000_0000u64 } else { 0x20000u64 }).into(),
        )
        .unwrap();
        cpu.configure("rcx", 1.into()).unwrap();
        cpu.machine
            .memory
            .map(last, vec![0x77], Permissions::READ_EXECUTE)
            .unwrap();
        cpu.step().unwrap();
        assert_eq!(
            cpu.register("rdi").unwrap(),
            &bits(if wide { 0 } else { 0x20000 }, 64)
        );
    }
}
