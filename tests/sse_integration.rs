use std::fs;
use std::path::PathBuf;
use win32wasmify::{
    memory::Permissions,
    model::Program,
    runtime::X86,
    stage,
    value::{Bits, Value},
};

#[test]
fn aligned_vector_moves_preserve_bits_and_reject_misalignment() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let model =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    for guest64 in [false, true] {
        for address in [0x20000u64, 0x20001, 0x2000f, 0x20010] {
            let code = vec![0x66, 0x0f, 0x7f, 0x00, 0x66, 0x0f, 0x6f, 0x08];
            let mut cpu = if guest64 {
                X86::user64(&model)
            } else {
                X86::user32(&model)
            }
            .unwrap();
            cpu.configure("rip", 0x10000u64.into()).unwrap();
            cpu.configure("rax", address.into()).unwrap();
            cpu.machine
                .memory
                .map(0x10000, code, Permissions::READ_EXECUTE)
                .unwrap();
            cpu.machine
                .memory
                .map(0x20000, vec![0; 64], Permissions::READ_WRITE)
                .unwrap();
            let vectors = cpu
                .machine
                .globals
                .get_mut(&model.find("zmms").unwrap())
                .unwrap();
            let Value::Vector(values) = vectors else {
                panic!()
            };
            let pattern: num_bigint::BigUint = (num_bigint::BigUint::from(0x8137u32) << 384usize)
                | num_bigint::BigUint::from(0x1380112233445566u64);
            values[0] = Value::Bits(Bits::new(512, pattern.clone()));
            let entry = stage::instruction(cpu.clone(), 0x10000).unwrap();
            let result = cpu.step();
            if address % 16 == 0 {
                result.unwrap_or_else(|failure| panic!("guest64={guest64}: {failure}"));
                assert!(
                    entry.is_some(),
                    "MOVDQA staging failed for guest64={guest64}"
                );
                cpu.step().unwrap();
                let Value::Vector(values) = &cpu.machine.globals[&model.find("zmms").unwrap()]
                else {
                    panic!()
                };
                assert_eq!(values[0].bits().unwrap().value, pattern);
                assert_eq!(
                    values[1].bits().unwrap().value,
                    num_bigint::BigUint::from(0x1380112233445566u64)
                );
                assert_eq!(
                    cpu.machine.memory.read(address, 8).unwrap(),
                    0x1380112233445566u64.to_le_bytes()
                );
            } else {
                assert!(result.is_err());
                assert_eq!(cpu.machine.memory.read(0x20000, 64).unwrap(), vec![0; 64]);
            }
        }
    }
}
