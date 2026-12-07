use std::fs;
use std::path::PathBuf;
use std::process::Command;

use num_traits::ToPrimitive;
use serde_json::json;
use win32wasmify::execute::{FailureKind, Machine};
use win32wasmify::memory::{MemoryError, Permissions};
use win32wasmify::model::Program;
use win32wasmify::value::{Bits, Value};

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
fn fixed_state_operations_preserve_wrapping_bounds_and_partial_effects_without_allocation() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let program = Program::parse(include_str!("direct/fixed-state.ir")).unwrap();
    let directory = root.join(format!(
        "build/integration/fixed-state-{}",
        std::process::id()
    ));
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join("semantics.zig"),
        win32wasmify::direct::compile(&program).unwrap().to_string(),
    )
    .unwrap();
    for name in ["support.zig", "number.zig", "memory.zig"] {
        fs::copy(root.join("runtime").join(name), directory.join(name)).unwrap();
    }
    fs::copy(
        root.join("tests/direct/fixed-state.zig"),
        directory.join("main.zig"),
    )
    .unwrap();
    let mut inputs = Vec::new();
    let boundaries = [
        0,
        1,
        0x7f,
        0x80,
        0xff,
        0x0123456789abcdef,
        i64::MAX as u64,
        1 << 63,
        u64::MAX,
    ];
    for (index, left) in boundaries.into_iter().enumerate() {
        let right = boundaries[(index + 4) % boundaries.len()];
        for offset in [-1, 0, 1, 55, 56, 57, 63, 64, 65, 1_048_577] {
            inputs.push((0, left, right, offset));
        }
        inputs.push((1, left, right, 0));
        for offset in [0, 64, 65] {
            inputs.push((2, left, right, offset));
        }
    }
    let mut random = 0x47c835e197b2ad06_u64;
    for index in 0..128 {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        inputs.push((0, random, random.rotate_left(23), (index % 58) as i64));
    }
    for (left, right) in [
        (0, 1),
        (i64::MAX, 1),
        (i64::MIN, -1),
        (i64::MIN, 1),
        (i64::MAX, -1),
        (-7, 3),
    ] {
        inputs.push((3, left as u64, right as u64, 0));
    }
    for address in [
        0xfff,
        0x1000,
        0x1001,
        0x1008,
        0x1009,
        0x100f,
        0x1010,
        0x1018,
        0x1019,
        0x1020,
        u64::MAX - 3,
    ] {
        inputs.push((4, address, 0x8123456789abcdef, 0));
    }
    let names = [
        "sum",
        "difference",
        "inverted",
        "combined",
        "masked",
        "exclusive",
        "part",
        "extended",
        "interpreted",
        "joined",
        "bit",
        "math",
        "unsigned_value",
    ];
    let mut cases = Vec::new();
    for (which, left, right, offset) in inputs {
        let mut machine = Machine::new(&program).unwrap();
        if which == 4 {
            machine
                .memory
                .map(
                    0x1000,
                    vec![
                        0x41, 0x80, 0x13, 0x92, 0x25, 0xd6, 0x07, 0xf8, 0x19, 0xaa, 0x3b, 0xcc,
                        0x5d, 0xee, 0x7f, 0x10,
                    ],
                    Permissions::READ_WRITE,
                )
                .unwrap();
            machine
                .memory
                .map(
                    0x1010,
                    vec![
                        0xa1, 0x02, 0xb3, 0x14, 0xc5, 0x26, 0xd7, 0x38, 0xe9, 0x4a, 0xfb, 0x5c,
                        0x0d, 0x6e, 0x1f, 0x70,
                    ],
                    Permissions {
                        read: true,
                        write: false,
                        execute: false,
                    },
                )
                .unwrap();
        }
        let (name, arguments) = match which {
            0 => (
                "fixed",
                vec![
                    Value::Bits(Bits::new(64, left.into())),
                    Value::Bits(Bits::new(64, right.into())),
                    Value::Integer(offset.into()),
                ],
            ),
            1 => ("mismatch", vec![Value::Bits(Bits::new(64, left.into()))]),
            2 => (
                "empty",
                vec![
                    Value::Bits(Bits::new(64, left.into())),
                    Value::Integer(offset.into()),
                ],
            ),
            3 => (
                "mathematical",
                vec![
                    Value::Integer((left as i64).into()),
                    Value::Integer((right as i64).into()),
                ],
            ),
            4 => (
                "memory",
                vec![
                    Value::Bits(Bits::new(64, left.into())),
                    Value::Bits(Bits::new(64, right.into())),
                ],
            ),
            _ => unreachable!(),
        };
        let mut fault_address = 0;
        let mut fault_completed = 0;
        let status = match machine.call_checked(name, arguments) {
            Ok(_) => 0,
            Err(failure) => match failure.kind {
                FailureKind::InvalidModel(_) => 1,
                FailureKind::Limit(_) => 2,
                FailureKind::Memory(error) => {
                    (fault_address, fault_completed) = match error {
                        MemoryError::Unmapped { address, completed }
                        | MemoryError::Protection {
                            address, completed, ..
                        }
                        | MemoryError::AddressOverflow { address, completed } => {
                            (address, completed)
                        }
                        other => panic!("{other:?}"),
                    };
                    4
                }
                other => panic!("{other:?}"),
            },
        };
        let outputs: Vec<_> = names
            .iter()
            .map(
                |name| match &machine.globals[&program.find(name).unwrap()] {
                    Value::Bits(bits) => bits.value.to_u64().unwrap().to_string(),
                    Value::Integer(value) => (value.to_i64().unwrap() as u64).to_string(),
                    other => panic!("{other:?}"),
                },
            )
            .collect();
        let memory = (which == 4).then(|| machine.memory.read(0x1000, 32).unwrap());
        cases.push(json!({"which": which, "left": left.to_string(), "right": right.to_string(), "offset": offset.to_string(), "status": status, "outputs": outputs, "memory": memory, "fault_address": fault_address.to_string(), "fault_completed": fault_completed}));
    }
    fs::write(
        directory.join("cases.json"),
        serde_json::to_vec(&cases).unwrap(),
    )
    .unwrap();
    for mode in ["ReleaseSafe", "ReleaseFast"] {
        let output = directory.join(format!("{mode}.wasm"));
        check(
            Command::new("zig")
                .arg("build-exe")
                .arg(directory.join("main.zig"))
                .args([
                    "-O",
                    mode,
                    "-fllvm",
                    "-target",
                    "wasm32-freestanding",
                    "-fno-entry",
                    "-rdynamic",
                    "-fstrip",
                ])
                .arg(format!("-femit-bin={}", output.display())),
        );
        check(
            Command::new("node")
                .arg(root.join("tests/direct/run-fixed-state.mjs"))
                .arg(&output)
                .arg(directory.join("cases.json")),
        );
        let optimized = directory.join(format!("{mode}-Oz.wasm"));
        check(
            Command::new("wasm-opt")
                .arg(&output)
                .args([
                    "-Oz",
                    "--enable-bulk-memory",
                    "--enable-bulk-memory-opt",
                    "--enable-sign-ext",
                    "--enable-mutable-globals",
                    "--enable-nontrapping-float-to-int",
                    "--enable-multivalue",
                ])
                .arg("-o")
                .arg(&optimized),
        );
        check(Command::new("wasm-tools").arg("validate").arg(&optimized));
        check(
            Command::new("node")
                .arg(root.join("tests/direct/run-fixed-state.mjs"))
                .arg(optimized)
                .arg(directory.join("cases.json")),
        );
    }
    fs::remove_dir_all(directory).unwrap();
}
