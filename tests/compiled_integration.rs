use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use win32wasmify::backend::{self, Profile};
use win32wasmify::model::{Program, Type};
use win32wasmify::residual::Literal;
use win32wasmify::value::{Bits, Value};
use win32wasmify::zig::{Binding, Expression, Module};

fn command(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn input(program: &Program, ty: &Type, sample: usize, position: &mut u64) -> Value {
    let seed = position
        .wrapping_add(1)
        .wrapping_mul(0x9e3779b97f4a7c15)
        .rotate_left((sample * 7) as u32)
        .wrapping_mul(0xbf58476d1ce4e5b9);
    *position += 1;
    match ty {
        Type::Bits(width) => {
            let mask = if *width == 64 {
                u64::MAX
            } else {
                (1_u64 << width) - 1
            };
            let high = if *width == 0 { 0 } else { 1_u64 << (width - 1) };
            let value = match sample {
                0 => 0,
                1 => mask,
                2 => high,
                3 => 1,
                4 => high.saturating_sub(1),
                5 => {
                    if *position % 2 == 0 {
                        mask
                    } else {
                        0
                    }
                }
                6 => {
                    if *position % 2 == 0 {
                        high
                    } else {
                        high.saturating_sub(1)
                    }
                }
                7 => 0x5555555555555555,
                _ => seed,
            };
            Value::Bits(Bits::new(*width, value.into()))
        }
        Type::Bool => Value::Bool((sample as u64 + *position) % 2 != 0),
        Type::MachineInteger => Value::Integer(
            match sample {
                0 => 0,
                1 => -1,
                2 => i64::MIN,
                3 => i64::MAX,
                4 => 1,
                5 => -2,
                _ => seed as i64,
            }
            .into(),
        ),
        Type::Unit => Value::Unit,
        Type::Struct(symbol) => Value::Struct {
            ty: *symbol,
            fields: program.structs[symbol]
                .iter()
                .map(|(field, ty)| (*field, input(program, ty, sample, position)))
                .collect::<BTreeMap<_, _>>(),
        },
        _ => panic!("accepted signature has an unsupported dynamic input: {ty:?}"),
    }
}

fn write_cases(program: &Program, directory: &Path) -> usize {
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("specialization.json")).unwrap()).unwrap();
    let accepted = report["accepted"].as_object().unwrap();
    assert!(accepted.contains_key("gpr_add_spec_8"));
    assert!(accepted.contains_key("gpr_sub_spec_8"));
    assert!(report["rejected"].get("x86_fetch_decode_execute").is_some());
    let mut reference = win32wasmify::execute::Machine::new(program).unwrap();
    let mut cases = Vec::new();
    for name in accepted.keys() {
        let signature = &program.signatures[&program.find(name).unwrap()];
        for sample in 0..12 {
            let mut position = 0;
            let arguments: Vec<_> = signature
                .parameters
                .iter()
                .map(|ty| input(program, ty, sample, &mut position))
                .collect();
            let expected = reference
                .call_checked(name, arguments.clone())
                .unwrap_or_else(|error| panic!("{name}, sample {sample}: {error}"));
            cases.push(serde_json::json!({ "name": name,
                "arguments": arguments.iter().map(Literal::from).collect::<Vec<_>>(),
                "expected": Literal::from(&expected),
            }));
        }
    }
    fs::write(
        directory.join("cases.bin"),
        win32wasmify::archive::encode(&serde_json::Value::Array(cases)).unwrap(),
    )
    .unwrap();
    let fixture = Module {
        bindings: vec![Binding {
            name: "data".into(),
            public: true,
            value: Expression::Builtin("embedFile", vec![Expression::String("cases.bin".into())]),
        }],
        ..Module::default()
    };
    fs::write(directory.join("cases.zig"), fixture.to_string()).unwrap();
    accepted.len()
}

#[test]
fn automatic_typed_calls_match_both_model_executors_at_boundaries() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let program =
        Program::parse(&fs::read_to_string(root.join("build/model/x86.ir")).unwrap()).unwrap();
    let directory = root
        .join("build/integration")
        .join(format!("compiled-{}", std::process::id()));
    backend::emit_runtime(&program, &directory, Profile::Standard32).unwrap();
    let count = write_cases(&program, &directory);
    command(
        Command::new("zig")
            .args(["test", "--dep", "model", "--dep", "fixture"])
            .arg(format!(
                "-Mroot={}",
                root.join("tests/runtime/compiled.zig").display()
            ))
            .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
            .arg(format!(
                "-Mfixture={}",
                directory.join("cases.zig").display()
            )),
    );
    for architecture in ["wasm32", "wasm64"] {
        let output = directory.join(format!("{architecture}.wasm"));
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
                    root.join("tests/runtime/compiled.zig").display()
                ))
                .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
                .arg(format!(
                    "-Mfixture={}",
                    directory.join("cases.zig").display()
                ))
                .arg(format!("-femit-bin={}", output.display())),
        );
        command(Command::new("wasm-tools").arg("validate").arg(&output));
        if architecture == "wasm32" {
            command(
                Command::new("node")
                    .arg(root.join("tests/runtime/run-compiled.mjs"))
                    .arg(output)
                    .arg((count * 12).to_string()),
            );
        }
    }
    println!("Compared {count} automatically selected model functions on 12 inputs each");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn generated_dispatch_is_bound_to_its_model_archive() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root
        .join("build/integration")
        .join(format!("compiled-binding-{}", std::process::id()));
    let original = Program::parse(
        r#"
val zanswer : (%unit) -> %i
fn zanswer(zu) { return = 17; end; }
"#,
    )
    .unwrap();
    let mut replacement = Program::parse(
        r#"
val zanswer : (%unit) -> %i
fn zanswer(zu) { return = 29; end; }
"#,
    )
    .unwrap();
    // Decoding removes the first character. An unused alias must not replace
    // the first matching symbol in the runtime name index.
    replacement.symbols.push("aanswer".into());
    assert_eq!(original.find("answer"), replacement.find("answer"));
    backend::emit_runtime(&original, &directory, Profile::Standard32).unwrap();
    backend::emit_runtime(
        &replacement,
        &directory.join("alternate"),
        Profile::Standard32,
    )
    .unwrap();
    let fixture = Module {
        bindings: vec![Binding {
            name: "data".into(),
            public: true,
            value: Expression::Builtin(
                "embedFile",
                vec![Expression::String("alternate/model.bin".into())],
            ),
        }],
        ..Module::default()
    };
    fs::write(directory.join("fixture.zig"), fixture.to_string()).unwrap();
    command(
        Command::new("zig")
            .args(["test", "--dep", "model", "--dep", "fixture"])
            .arg(format!(
                "-Mroot={}",
                root.join("tests/runtime/archive-binding.zig").display()
            ))
            .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
            .arg(format!(
                "-Mfixture={}",
                directory.join("fixture.zig").display()
            )),
    );
    fs::remove_dir_all(directory).unwrap();
}
