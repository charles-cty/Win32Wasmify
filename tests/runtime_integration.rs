use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use win32wasmify::backend;
use win32wasmify::model::Program;
use win32wasmify::pe::Image;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn model() -> &'static Program {
    static MODEL: OnceLock<Program> = OnceLock::new();
    MODEL.get_or_init(|| {
        Program::parse(
            &fs::read_to_string(root().join("build/model/x86.ir"))
                .expect("run `zig build model-ir` first"),
        )
        .unwrap()
    })
}

fn command(command: &mut Command) {
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("{command:?}: {error}"));
    assert!(
        output.status.success(),
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn directory(name: &str) -> PathBuf {
    let directory = root()
        .join("build/integration")
        .join(format!("generic-{name}-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn validate(path: &Path) {
    command(Command::new("wasm-tools").arg("validate").arg(path));
}

#[test]
fn binary_archive_retains_values_without_a_runtime_object_graph() {
    use win32wasmify::zig::{Binding, Expression, Module};
    let directory = directory("archive");
    backend::emit_runtime(model(), &directory, backend::Profile::Standard32).unwrap();
    let repeated = serde_json::json!([true, null, "same"]);
    let value = serde_json::json!({
        "numbers": [i64::MIN, i64::MAX, u64::MAX, -1, 0],
        "unicode": "Å⚙\n\"\\",
        "object": {"z": 26, "a": 1, "2": 2, "10": 10},
        "repeat_a": repeated, "repeat_b": repeated,
        "schema": 2, "global_types": {}, "decoded_names": [],
        "program": {
            "initializers": [],
            "structs": {
                "1": [[11, "String"], [12, {"Vector": "Integer"}]],
                "2": [[21, "String"], [22, {"FixedVector": [2, "MachineInteger"]}]],
            },
            "tuple_fields": {"1": [11, 12], "2": [21, 22]},
        },
        "destination_vector": {"FixedVector": [2, {"Struct": 2}]},
    });
    fs::write(
        directory.join("archive.bin"),
        win32wasmify::archive::encode(&value).unwrap(),
    )
    .unwrap();
    let fixture = Module {
        bindings: vec![Binding {
            name: "data".into(),
            public: true,
            value: Expression::Builtin("embedFile", vec![Expression::String("archive.bin".into())]),
        }],
        ..Module::default()
    };
    fs::write(directory.join("fixture.zig"), fixture.to_string()).unwrap();
    command(
        Command::new("zig")
            .args(["test", "--dep", "model", "--dep", "fixture"])
            .arg(format!(
                "-Mroot={}",
                root().join("tests/runtime/archive.zig").display()
            ))
            .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
            .arg(format!(
                "-Mfixture={}",
                directory.join("fixture.zig").display()
            )),
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn residual_model_preserves_branches_failures_and_state_effects() {
    use win32wasmify::execute::Machine;
    use win32wasmify::value::Value;
    let program = Program::parse(
        r#"
val zcoerce = "%i->%i64" : (%i) -> %i64
val zadd = "add_int" : (%i, %i) -> %i
val zmultiply = "mult_int" : (%i, %i) -> %i
register zstate : %i
register zleft : %i
register zright : %i
struct zpair { zfirst: %i, zsecond: %i }
register zpair_a : %struct zpair
register zpair_b : %struct zpair
register zvector_a : %fvec(4, %i)
register zvector_b : %fvec(4, %i)
val zswap : (%unit) -> %i
fn zswap(zu) {
    zsaved : %i;
    zsaved = zleft;
    zleft = zright;
    zright = zsaved;
    return = zright;
    end;
}
val zcopy_pair : (%unit) -> %unit
fn zcopy_pair(zu) {
    zpair_b = zpair_a;
    zpair_a.zfirst = zright;
    return = ();
    end;
}
val zcopy_vector : (%unit) -> %unit
fn zcopy_vector(zu) {
    zvector_b = zvector_a;
    return = ();
    end;
}
val zwrite_reference : (%i) -> %unit
fn zwrite_reference(zvalue) {
    zreference : &(%i);
    zreference = &zleft;
    zreference* = zvalue;
    return = ();
    end;
}
val zwrite_then_fail : (%i) -> %i64
fn zwrite_then_fail(zvalue) {
    zleft = zvalue;
    zright = zvalue;
    zwide : %i;
    zwide = zadd(9223372036854775807, 1);
    return = zcoerce(zwide);
    end;
}
val zchoose : (%bool) -> %i
fn zchoose(zcondition) {
    zvalue : %i;
    jump zcondition goto 4;
    zvalue = 41;
    goto 5;
    zvalue = 17;
    zresult : %i;
    zresult = zadd(zvalue, 5);
    return = zresult;
    end;
}


val zwrite : (%unit) -> %i
fn zwrite(zu) {
    zvalue : %i;
    zvalue = zadd(17, 5);
    zstate = zvalue;
    return = zstate;
    end;
}
val zbad : (%unit) -> %i64
fn zbad(zu) {
    zwide : %i;
    zwide = zadd(9223372036854775807, 1);
    zunused : %i64;
    zunused = zcoerce(zwide);
    return = 7;
    end;
}
val zloop : (%i) -> %i
fn zloop(zcount) {
    zcount = zadd(zcount, -1);
    jump @eq(zcount, 0) goto 3;
    goto 0;
    return = zcount;
    end;
}
val zwide : (%unit) -> %i
fn zwide(zu) {
    zvalue : %i;
    zvalue = zmultiply(9223372036854775807, 9223372036854775807);
    return = zmultiply(zvalue, zvalue);
    end;
}
val zspin : (%unit) -> %unit
fn zspin(zu) {
    goto 0;
}
val zbudget : (%unit) -> %i
fn zbudget(zu) {
    zignored : %unit;
    zignored = zspin(());
    return = 3;
    end;
}
"#,
    )
    .unwrap();
    let mut reference = Machine::new(&program).unwrap();
    for (input, output) in [(false, 46), (true, 22)] {
        assert_eq!(
            reference.call("choose", vec![Value::Bool(input)]).unwrap(),
            Value::Integer(output.into())
        );
    }
    assert_eq!(
        reference.call("write", vec![Value::Unit]).unwrap(),
        Value::Integer(22.into())
    );
    assert!(reference.call("bad", vec![Value::Unit]).is_err());
    assert_eq!(
        reference
            .call("loop", vec![Value::Integer(3.into())])
            .unwrap(),
        Value::Integer(0.into())
    );
    let directory = directory("residual");
    backend::emit_runtime(&program, &directory, backend::Profile::Standard32).unwrap();
    command(
        Command::new("zig")
            .args(["test", "--dep", "model"])
            .arg(format!(
                "-Mroot={}",
                root().join("tests/runtime/residual.zig").display()
            ))
            .arg(format!("-Mmodel={}", directory.join("model.zig").display())),
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn native_profile_compiles_pe32_and_pe64_with_wani_memory_imports() {
    let directory = directory("wani");
    for width in [32, 64] {
        let image = Image::parse(
            fs::read(root().join(format!("build/fixtures/image{width}.exe"))).unwrap(),
        )
        .unwrap();
        let output = directory.join(format!("pe{width}"));
        command(
            Command::new(env!("CARGO_BIN_EXE_win32wasmify"))
                .arg("emit-pe")
                .arg(root().join("build/model/x86.ir"))
                .arg(root().join(format!("build/fixtures/image{width}.exe")))
                .arg(&output)
                .arg("wani-native64"),
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("image.json")).unwrap()).unwrap();
        assert_eq!(manifest["profile"], "wani_native64");
        let expected_base = if width == 32 {
            0x40000000
        } else {
            image.preferred_base
        };
        assert_eq!(manifest["modules"][0]["state"]["base"], expected_base);
        command(Command::new("zig").arg("build").current_dir(&output));
        let wasm = output.join("zig-out/bin/program.wasm");
        validate(&wasm);
        let skeleton = Command::new("wasm-tools")
            .args(["print", "--skeleton"])
            .arg(wasm)
            .output()
            .unwrap();
        assert!(skeleton.status.success());
        let skeleton = String::from_utf8(skeleton.stdout).unwrap();
        let imports: Vec<_> = skeleton
            .lines()
            .filter(|line| line.trim_start().starts_with("(import "))
            .collect();
        assert_eq!(imports.len(), 5);
        for name in [
            "vm_allocate",
            "vm_free",
            "vm_protect",
            "process_id",
            "thread_id",
        ] {
            let declaration = format!("(import \"wani_v5\" \"{name}\"");
            assert!(
                imports
                    .iter()
                    .any(|line| line.trim_start().starts_with(&declaration))
            );
        }
        assert!(
            skeleton
                .lines()
                .any(|line| line.trim_start().starts_with("(memory (;0;) i64 "))
        );
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn staged_instruction_prefixes_resume_exact_state_and_validate_guards() {
    use std::collections::BTreeMap;
    use win32wasmify::memory::Permissions;
    use win32wasmify::residual::Literal;
    use win32wasmify::runtime::X86;
    let program = model();
    let cases: &[(&str, &[u8], u64, bool)] = &[
        ("add64", &[0x48, 0x83, 0xc0, 1], u64::MAX, true),
        ("mov8", &[0xb0, 0x5a], 0x1122334455667788, true),
        ("mov64", &[0xb8, 0x5a, 0xa5, 0x3c, 0xc3], u64::MAX, true),
        ("branch", &[0x75, 3], 0x1234, true),
        ("call", &[0xe8, 0, 0, 0, 0], 0x1234, true),
        ("add8", &[0x80, 0xc0, 1], 0x112233445566777f, true),
        ("adc64", &[0x48, 0x83, 0xd0, 1], u64::MAX, true),
        ("sub32", &[0x83, 0xe8, 1], 0xffffffff80000000, true),
        ("xchg64", &[0x48, 0x93], 0x1122334455667788, true),
        (
            "cmovz64",
            &[0x48, 0x0f, 0x44, 0xc3],
            0x1122334455667788,
            true,
        ),
        ("load64", &[0x48, 0x8b, 0x00], 0x200f8, true),
        ("store64", &[0x48, 0x89, 0x00], 0x200f8, true),
        ("ret64", &[0xc3], 0x1122334455667788, true),
        ("retimm64", &[0xc2, 0x18, 0], 0x1122334455667788, true),
    ];
    let mut entries = BTreeMap::new();
    let mut expected = BTreeMap::new();
    let cases32: &[(&str, &[u8], u64, bool)] = &[
        ("add32_mode", &[0x83, 0xc0, 1], u64::MAX, true),
        ("sub32_mode", &[0x83, 0xe8, 1], 0x80000000, true),
        ("branch32_mode", &[0x75, 3], 0x1234, true),
        ("ret32_mode", &[0xc3], 0x11223344, true),
        ("retimm32_mode", &[0xc2, 0x0c, 0], 0x11223344, true),
    ];
    let selected: Vec<_> = cases
        .iter()
        .map(|case| (true, case))
        .chain(cases32.iter().map(|case| (false, case)))
        .collect();
    for (index, (guest64, (name, code, rax, lowered))) in selected.iter().enumerate() {
        let address = 0x100000 + (index as u64) * 0x1000;
        let mut cpu = if *guest64 {
            X86::user64(program)
        } else {
            X86::user32(program)
        }
        .unwrap();
        cpu.machine
            .memory
            .map(address, code.to_vec(), Permissions::READ_EXECUTE)
            .unwrap();
        let entry = win32wasmify::stage::instruction(cpu, address)
            .unwrap()
            .unwrap();
        assert!(entry.model_steps > 1000, "{name}: {}", entry.model_steps);
        entries.insert(address, entry);
        for (suffix, flags) in [
            ("clear", 2u64),
            ("set", 0x42),
            ("carry", 3),
            ("carry_set", 0x43),
        ] {
            let mut reference = if *guest64 {
                X86::user64(program)
            } else {
                X86::user32(program)
            }
            .unwrap();
            reference
                .machine
                .memory
                .map(address, code.to_vec(), Permissions::READ_EXECUTE)
                .unwrap();
            reference
                .machine
                .memory
                .map(0x20000, vec![0; 256], Permissions::READ_WRITE)
                .unwrap();
            reference.configure("rip", address.into()).unwrap();
            reference.configure("rax", (*rax).into()).unwrap();
            let rsp = if name.starts_with("ret") {
                0x200f8u64
            } else {
                0x20100
            };
            let return_target = if name.starts_with("ret") {
                if *guest64 {
                    0x1122334455u64
                } else {
                    0x33445566
                }
            } else {
                0
            };
            if name.starts_with("ret") {
                reference
                    .machine
                    .memory
                    .write(0x200f8, &return_target.to_le_bytes())
                    .unwrap();
            }
            reference.configure("rsp", rsp.into()).unwrap();
            reference.configure("rflags", flags.into()).unwrap();
            reference.machine.events.clear();
            reference.step().unwrap();
            let globals: BTreeMap<_, _> = reference
                .machine
                .globals
                .iter()
                .filter(|(symbol, _)| program.registers.contains_key(symbol))
                .map(|(symbol, value)| (*symbol, Literal::from(value)))
                .collect();
            expected.insert(
                format!("{name}_{suffix}"),
                serde_json::json!({
                    "address": address, "code": code, "rax": rax.to_string(), "rflags": flags,
                    "globals": globals, "stack": reference.machine.memory.read(0x200f8,8).unwrap(),
                    "events": reference.machine.events,
                    "lowered": lowered,
                    "guest64": guest64,
                    "rsp": rsp, "return": return_target.to_string(),
                }),
            );
        }
    }
    let mut chains = Vec::new();
    for guest64 in [false, true] {
        let address = if guest64 { 0x400000 } else { 0x300000 };
        let code = vec![
            0xb8, 0xff, 0xff, 0xff, 0xff, // mov eax, 0xffffffff
            0x83, 0xc0, 1, // add eax, 1
            0x83, 0xd0, 0, // adc eax, 0
            0x75, 2, // jnz over the byte write
            0xb0, 0xff, // mov al, 0xff
            0x83, 0xe8, 2, // sub eax, 2
            0x50, 0x58, 0x90, // push, pop, nop
        ];
        for offset in [0, 5, 8, 11, 13, 15, 18, 19, 20] {
            let mut cpu = if guest64 {
                X86::user64(program)
            } else {
                X86::user32(program)
            }
            .unwrap();
            cpu.machine
                .memory
                .map(address, code.clone(), Permissions::READ_EXECUTE)
                .unwrap();
            entries.insert(
                address + offset,
                win32wasmify::stage::instruction(cpu, address + offset)
                    .unwrap()
                    .unwrap(),
            );
        }
        let mut reference = if guest64 {
            X86::user64(program)
        } else {
            X86::user32(program)
        }
        .unwrap();
        reference
            .machine
            .memory
            .map(address, code.clone(), Permissions::READ_EXECUTE)
            .unwrap();
        reference
            .machine
            .memory
            .map(0x20000, vec![0; 256], Permissions::READ_WRITE)
            .unwrap();
        reference.configure("rip", address.into()).unwrap();
        reference.configure("rsp", 0x20100.into()).unwrap();
        reference.configure("rflags", 2.into()).unwrap();
        reference.machine.events.clear();
        for _ in 0..8 {
            reference.step().unwrap();
        }
        let announcements: Vec<_> = reference
            .machine
            .memory
            .events
            .iter()
            .filter_map(|event| match event {
                win32wasmify::memory::MemoryEvent::AnnounceWrite { address, length } => {
                    Some(serde_json::json!({ "address": address, "length": length }))
                }
                _ => None,
            })
            .collect();
        let globals: BTreeMap<_, _> = reference
            .machine
            .globals
            .iter()
            .filter(|(symbol, _)| program.registers.contains_key(symbol))
            .map(|(symbol, value)| (*symbol, Literal::from(value)))
            .collect();
        chains.push(serde_json::json!({
            "address": address, "code": code, "rax": "0", "rflags": 2,
            "globals": globals, "stack": reference.machine.memory.read(0x200f8,8).unwrap(),
            "events": reference.machine.events, "guest64": guest64,
            "announcements": announcements,
        }));
    }
    let directory = directory("staged");
    backend::emit_runtime_with_entries(program, &directory, backend::Profile::Standard32, entries)
        .unwrap();
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("instructions.json")).unwrap()).unwrap();
    for (index, (_, (name, _, _, lowered))) in selected.iter().enumerate() {
        let address = (0x100000 + index * 0x1000).to_string();
        assert_eq!(
            report["accepted"].get(&address).is_some(),
            *lowered,
            "{name}: {}",
            report["rejected"][&address]
        );
    }
    fs::write(
        directory.join("expected.bin"),
        win32wasmify::archive::encode(&serde_json::to_value(&expected).unwrap()).unwrap(),
    )
    .unwrap();
    fs::write(
        directory.join("chains.bin"),
        win32wasmify::archive::encode(&serde_json::to_value(chains).unwrap()).unwrap(),
    )
    .unwrap();
    use win32wasmify::zig::{Binding, Expression, Module};
    let fixture = Module {
        bindings: vec![
            Binding {
                name: "data".into(),
                public: true,
                value: Expression::Builtin(
                    "embedFile",
                    vec![Expression::String("expected.bin".into())],
                ),
            },
            Binding {
                name: "chains".into(),
                public: true,
                value: Expression::Builtin(
                    "embedFile",
                    vec![Expression::String("chains.bin".into())],
                ),
            },
        ],
        ..Module::default()
    };
    fs::write(directory.join("fixture.zig"), fixture.to_string()).unwrap();
    command(
        Command::new("zig")
            .args(["test", "--dep", "model", "--dep", "fixture"])
            .arg(format!(
                "-Mroot={}",
                root().join("tests/runtime/staged.zig").display()
            ))
            .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
            .arg(format!(
                "-Mfixture={}",
                directory.join("fixture.zig").display()
            )),
    );
    for architecture in ["wasm32", "wasm64"] {
        let output = directory.join(format!("lowered-{architecture}.wasm"));
        command(
            Command::new("zig")
                .args([
                    "build-exe",
                    "-target",
                    &format!("{architecture}-freestanding"),
                    "-O",
                    "ReleaseSafe",
                    "-fno-entry",
                    "-rdynamic",
                    "--dep",
                    "model",
                    "--dep",
                    "fixture",
                ])
                .arg(format!(
                    "-Mroot={}",
                    root().join("tests/runtime/lowered-wasm.zig").display()
                ))
                .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
                .arg(format!(
                    "-Mfixture={}",
                    directory.join("fixture.zig").display()
                ))
                .arg(format!("-femit-bin={}", output.display())),
        );
        validate(&output);
        if architecture == "wasm32" {
            command(
                Command::new("node")
                    .arg(root().join("tests/runtime/run-lowered.mjs"))
                    .arg(output)
                    .arg(expected.len().to_string()),
            );
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn generic_zig_runtime_executes_the_full_model_on_native_and_standard_wasm() {
    let directory = directory("model");
    backend::emit_runtime(model(), &directory, backend::Profile::Standard32).unwrap();
    command(
        Command::new("zig")
            .arg("test")
            .arg("--dep")
            .arg("model")
            .arg(format!(
                "-Mroot={}",
                root().join("tests/runtime/model.zig").display()
            ))
            .arg(format!("-Mmodel={}", directory.join("model.zig").display())),
    );
    for arch in ["wasm32", "wasm64"] {
        let output = directory.join(format!("{arch}.wasm"));
        command(
            Command::new("zig")
                .args([
                    "build-exe",
                    "-target",
                    &format!("{arch}-freestanding"),
                    "-O",
                    "ReleaseSafe",
                    "-fno-entry",
                    "-rdynamic",
                    "--dep",
                    "model",
                ])
                .arg(format!(
                    "-Mroot={}",
                    root().join("tests/runtime/wasm.zig").display()
                ))
                .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
                .arg(format!("-femit-bin={}", output.display())),
        );
        validate(&output);
        if arch == "wasm32" {
            command(
                Command::new("node")
                    .arg(root().join("tests/runtime/run.mjs"))
                    .arg(output),
            );
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn pe32_and_pe64_compile_to_zig_and_execute_after_relocation_in_wasm() {
    let directory = directory("pe");
    for width in [32, 64] {
        let image = Image::parse(
            fs::read(root().join(format!("build/fixtures/image{width}.exe")))
                .expect("run `zig build fixtures` first"),
        )
        .unwrap();
        for (index, base) in [
            image.preferred_base,
            image.preferred_base - 0x100000,
            image.preferred_base + 0x200000,
        ]
        .into_iter()
        .enumerate()
        {
            let output = directory.join(format!("pe{width}-{index}"));
            if width == 32 && index == 0 {
                let hints = directory.join("hints.json");
                fs::write(
                    &hints,
                    serde_json::to_vec(&serde_json::json!({
                        "entries":[image.entry_rva+1],
                        "regions":[[image.entry_rva,image.entry_rva+1],[u32::MAX]],
                    }))
                    .unwrap(),
                )
                .unwrap();
                command(
                    Command::new(env!("CARGO_BIN_EXE_win32wasmify"))
                        .arg("emit-pe")
                        .arg(root().join("build/model/x86.ir"))
                        .arg(root().join("build/fixtures/image32.exe"))
                        .arg(&output)
                        .arg(format!("0x{base:x}"))
                        .arg("--hints")
                        .arg(hints),
                );
            } else {
                backend::emit_pe(model(), &image, base, &output, backend::Profile::Standard32)
                    .unwrap();
            }
            command(
                Command::new("zig")
                    .arg("build")
                    .arg("-Doptimize=ReleaseSafe")
                    .current_dir(&output),
            );
            let wasm = output.join("zig-out/bin/program.wasm");
            validate(&wasm);
            command(
                Command::new("node")
                    .arg(root().join("tests/runtime/run-pe.mjs"))
                    .arg(wasm)
                    .arg("13"),
            );
            if index == 0 {
                command(
                    Command::new("zig")
                        .args(["build", "-Doptimize=ReleaseSafe", "-Dregions=false"])
                        .current_dir(&output),
                );
                command(
                    Command::new("node")
                        .arg(root().join("tests/runtime/run-pe.mjs"))
                        .arg(output.join("zig-out/bin/program.wasm"))
                        .arg("13"),
                );
            }
        }
    }
    let imports =
        Image::parse(fs::read(root().join("build/fixtures/imports64.exe")).unwrap()).unwrap();
    assert!(
        backend::emit_pe(
            model(),
            &imports,
            imports.preferred_base,
            &directory.join("imports"),
            backend::Profile::Standard32
        )
        .is_err()
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn pe_tls_callbacks_run_before_and_after_entry_in_standard_wasm() {
    let directory = directory("tls");
    for width in [32, 64] {
        let mut image =
            Image::parse(fs::read(root().join(format!("build/fixtures/tls{width}.exe"))).unwrap())
                .unwrap();
        image.stack_reserve = if width == 32 { 0x10001 } else { 0x1ffff };
        let output = directory.join(format!("pe{width}"));
        backend::emit_pe(
            model(),
            &image,
            image.preferred_base + 0x100000,
            &output,
            backend::Profile::Standard32,
        )
        .unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("image.json")).unwrap()).unwrap();
        assert_eq!(manifest["stack_bytes"], 0x20000);
        command(Command::new("zig").arg("build").current_dir(&output));
        let wasm = output.join("zig-out/bin/program.wasm");
        validate(&wasm);
        command(
            Command::new("node")
                .arg(root().join("tests/runtime/run-pe.mjs"))
                .arg(&wasm)
                .args(["13", "4"]),
        );
        if width == 32 {
            command(
                Command::new("zig")
                    .args(["build", "-Dregions=false"])
                    .current_dir(&output),
            );
            command(
                Command::new("node")
                    .arg(root().join("tests/runtime/run-pe.mjs"))
                    .arg(&wasm)
                    .args(["13", "4"]),
            );
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn supplied_dlls_initialize_tls_and_preserve_static_attach_failures_in_wasm() {
    let directory = directory("dll");
    for (width, fail) in [(32, false), (64, false), (64, true)] {
        let image = Image::parse(
            fs::read(root().join(format!("build/fixtures/lifecycle{width}.exe"))).unwrap(),
        )
        .unwrap();
        let output = directory.join(format!("pe{width}-{fail}"));
        let leaf = root().join(format!("build/fixtures/leaf{width}.dll"));
        let branch = root().join(format!(
            "build/fixtures/branch{}{width}.dll",
            if fail { "-fail" } else { "" }
        ));
        command(
            Command::new(env!("CARGO_BIN_EXE_win32wasmify"))
                .arg("emit-pe")
                .arg(root().join("build/model/x86.ir"))
                .arg(root().join(format!("build/fixtures/lifecycle{width}.exe")))
                .arg(&output)
                .args([
                    "--dll",
                    &format!("branch.dll={}", branch.display()),
                    "--dll",
                    &format!("leaf.dll={}", leaf.display()),
                ]),
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("image.json")).unwrap()).unwrap();
        assert_eq!(manifest["modules"].as_array().unwrap().len(), 3);
        assert_eq!(
            manifest["modules"][0]["state"]["base"],
            image.preferred_base
        );
        command(Command::new("zig").arg("build").current_dir(&output));
        let wasm = output.join("zig-out/bin/program.wasm");
        validate(&wasm);
        command(
            Command::new("node")
                .arg(root().join("tests/runtime/run-dll.mjs"))
                .arg(&wasm)
                .arg(if fail { "fail" } else { "pass" }),
        );
        if width == 32 {
            command(
                Command::new("zig")
                    .args(["build", "-Dregions=false"])
                    .current_dir(&output),
            );
            command(
                Command::new("node")
                    .arg(root().join("tests/runtime/run-dll.mjs"))
                    .arg(&wasm)
                    .arg("pass"),
            );
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn suspended_pure_calls_retain_their_parent_return_instruction() {
    use std::collections::BTreeMap;
    use win32wasmify::model::{Location, RETURN, Type};
    use win32wasmify::residual::Literal;
    use win32wasmify::stage::{Entry, Frame, Local};
    let program = Program::parse(
        r#"
register zstate : %i
val zleaf : (%unit) -> %i
fn zleaf(zu) {
    zvalue : %i;
    zvalue = 17;
    return = @iadd(zvalue, 5);
    end;
}
val zouter : (%unit) -> %i
fn zouter(zu) {
    zvalue : %i;
    zvalue = zleaf(());
    zstate = 25;
    return = zstate;
    end;
}
"#,
    )
    .unwrap();
    let value = program.find("value").unwrap();
    let unit = program.find("u").unwrap();
    let local = |symbol, ty: Type, value| Local { symbol, ty, value };
    let frame = |name: &str, pc, destination, value_: Literal| Frame {
        function: program.find(name).unwrap(),
        pc,
        destination,
        locals: vec![
            local(RETURN, Type::Integer, Literal::Uninitialized(Type::Integer)),
            local(unit, Type::Unit, Literal::Unit),
            local(value, Type::Integer, value_),
        ],
    };
    let entry = Entry {
        address: 0,
        model_steps: 2,
        inputs: BTreeMap::new(),
        fetches: vec![],
        writes: BTreeMap::new(),
        frames: vec![
            frame("outer", 1, None, Literal::Uninitialized(Type::Integer)),
            frame(
                "leaf",
                2,
                Some(Location::Variable(value)),
                Literal::Integer("17".into()),
            ),
        ],
        dynamic_input: None,
        operation: None,
        events: vec![],
        configuration: BTreeMap::new(),
        code: BTreeMap::new(),
    };
    let directory = directory("nested");
    backend::emit_runtime_with_entries(
        &program,
        &directory,
        backend::Profile::Standard32,
        BTreeMap::from([(0, entry)]),
    )
    .unwrap();
    command(
        Command::new("zig")
            .args(["test", "--dep", "model"])
            .arg(format!(
                "-Mroot={}",
                root().join("tests/runtime/nested.zig").display()
            ))
            .arg(format!("-Mmodel={}", directory.join("model.zig").display())),
    );
    fs::remove_dir_all(directory).unwrap();
}
