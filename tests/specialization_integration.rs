use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

use num_traits::ToPrimitive;
use serde_json::{Value as Json, json};
use win32wasmify::execute::Machine;
use win32wasmify::model::Program;
use win32wasmify::specialize::{self, Argument, Budget};
use win32wasmify::value::{Bits, Value};
use win32wasmify::zig;

fn project() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn model() -> &'static Program {
    static MODEL: OnceLock<Program> = OnceLock::new();
    MODEL.get_or_init(|| {
        Program::parse(
            &fs::read_to_string(project().join("build/model/x86.ir"))
                .expect("run `zig build model-ir` first"),
        )
        .unwrap()
    })
}

fn bits(width: u32, value: u64) -> Value {
    Value::Bits(Bits::new(width, value.into()))
}

fn leaves(value: &Value, result: &mut Vec<String>) {
    match value {
        Value::Bits(value) => result.push(value.value.to_str_radix(10)),
        Value::Integer(value) => result.push(value.to_string()),
        Value::Bool(value) => result.push(u32::from(*value).to_string()),
        Value::Struct { fields, .. } => {
            for value in fields.values() {
                leaves(value, result);
            }
        }
        _ => panic!("scalar test ABI"),
    }
}

fn append(module: &mut zig::Module, model: &Program, name: &str) {
    let mut generated = specialize::function(model, name, Budget::default()).unwrap();
    for function in &mut generated.module.functions {
        function.name = format!("{name}_{}", function.name);
    }
    module.functions.extend(generated.module.functions);
}

fn run(module: &zig::Module, name: &str, cases: Vec<Json>) {
    let directory = project()
        .join("build/integration")
        .join(format!("specialize-{name}-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let source = directory.join("model.zig");
    let manifest = directory.join("cases.json");
    fs::write(&source, module.to_string()).unwrap();
    fs::write(&manifest, serde_json::to_vec(&cases).unwrap()).unwrap();
    for architecture in ["wasm32", "wasm64"] {
        let output = directory.join(format!("{architecture}.wasm"));
        let compile = Command::new("zig")
            .args(["build-exe"])
            .arg(&source)
            .args([
                "-target",
                &format!("{architecture}-freestanding"),
                "-O",
                "ReleaseSafe",
                "-fno-entry",
                "-rdynamic",
            ])
            .arg(format!("-femit-bin={}", output.display()))
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "{}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let validate = Command::new("wasm-tools")
            .arg("validate")
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            validate.status.success(),
            "{}",
            String::from_utf8_lossy(&validate.stderr)
        );
        if architecture == "wasm32" {
            let run = Command::new("node")
                .arg(project().join("tests/specialize/run.mjs"))
                .arg(output)
                .arg(&manifest)
                .output()
                .unwrap();
            assert!(
                run.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&run.stdout),
                String::from_utf8_lossy(&run.stderr)
            );
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn finite_model_tables_fold_to_proved_in_bounds_lookups() {
    let program = model();
    let name = "get_one_byte_prefix_array_code";
    let mut module = zig::Module::default();
    append(&mut module, program, name);
    let mut reference = Machine::new(program).unwrap();
    let cases = (0..256).map(|byte| {
        let value = reference.call_checked(name, vec![bits(8, byte)]).unwrap();
        let mut expected = Vec::new();
        leaves(&value, &mut expected);
        json!({"name": name, "width": 8, "inputs": [byte.to_string()], "expected": expected, "reference_only": true})
    }).collect();
    run(&module, "finite-tables", cases);

    let bounded = Program::parse(include_str!("models/finite-tables.ir")).unwrap();
    assert!(specialize::function(&bounded, "bounded_table", Budget::default()).is_err());
    for (index, valid) in [(0, true), (2, true), (3, false)] {
        assert_eq!(
            specialize::function_with_arguments(
                &bounded,
                "bounded_table",
                Some(&[Argument::Known(bits(2, index))]),
                Budget::default()
            )
            .is_ok(),
            valid
        );
    }
}

#[test]
fn arithmetic_specializations_match_model_and_independent_wasm_results() {
    let program = model();
    let mut module = zig::Module::default();
    let mut machine = Machine::new(program).unwrap();
    let flags = program.find("rflagsbits").unwrap();
    let field = program.structs[&flags][0].0;
    let mut cases = Vec::new();
    let mut random = 0x38f24a9bcde04567u64;
    for operation in ["add", "sub"] {
        for bytes in [1, 2, 4, 8] {
            let width = bytes * 8;
            let mask = u64::MAX >> (64 - width);
            let sign = 1u64 << (width - 1);
            let name = format!("gpr_{operation}_spec_{bytes}");
            append(&mut module, program, &name);
            let boundaries = [0, 1, 15, 16, sign - 1, sign, sign + 1, mask - 1, mask];
            let mut pairs: Vec<_> = boundaries
                .iter()
                .flat_map(|left| boundaries.iter().map(move |right| (*left, *right)))
                .collect();
            for _ in 0..128 {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                let left = random & mask;
                random = random.rotate_left(23).wrapping_add(0xa3b1e289f56741cd);
                pairs.push((left, random & mask));
            }
            for (index, (left, right)) in pairs.into_iter().enumerate() {
                let input_flags = (index as u32).wrapping_mul(0x1234abcd) | 2;
                let result = machine
                    .call_checked(
                        &name,
                        vec![
                            bits(width, left),
                            bits(width, right),
                            Value::Struct {
                                ty: flags,
                                fields: [(field, bits(32, input_flags.into()))].into(),
                            },
                        ],
                    )
                    .unwrap();
                let mut expected = Vec::new();
                leaves(&result, &mut expected);
                cases.push(json!({
                    "name": name, "operation": operation, "width": width,
                    "inputs": [left.to_string(), right.to_string(), input_flags.to_string()],
                    "expected": expected,
                }));
            }
        }
    }
    run(&module, "arithmetic", cases);
}

#[test]
fn static_shift_counts_remove_inputs_and_preserve_model_flags() {
    let program = model();
    let mut machine = Machine::new(program).unwrap();
    let mut module = zig::Module::default();
    let mut cases = Vec::new();
    let flags_type = program.find("rflagsbits").unwrap();
    let field = program.structs[&flags_type][0].0;
    for operation in ["sal_shl_spec_64", "shr_spec_64"] {
        for raw_count in [0u32, 1, 2, 31, 32, 63, 64, 65] {
            let count = u64::from(raw_count & 63);
            let mut generated = specialize::function_with_arguments(
                program,
                operation,
                Some(&[
                    Argument::Dynamic,
                    Argument::Known(bits(6, count)),
                    Argument::Dynamic,
                ]),
                Budget::default(),
            )
            .unwrap();
            assert_eq!(generated.manifest.inputs.len(), 2);
            assert_eq!(generated.manifest.inputs[0].path, ["parameter_0"]);
            assert_eq!(generated.manifest.inputs[1].path, ["parameter_2", "bits"]);
            assert_eq!(generated.manifest.static_parameters[&1]["width"], 6);
            let name = format!("{operation}_count_{raw_count}");
            for function in &mut generated.module.functions {
                function.name = format!("{name}_{}", function.name);
            }
            module.functions.extend(generated.module.functions);
            for input in [0, 1, 255, 0x7fffffffffffffff, 0x8000000000000000, u64::MAX] {
                for flags in [0x2u32, 0xfffffdff] {
                    let result = machine
                        .call_checked(
                            operation,
                            vec![
                                bits(64, input),
                                bits(6, count),
                                Value::Struct {
                                    ty: flags_type,
                                    fields: [(field, bits(32, flags.into()))].into(),
                                },
                            ],
                        )
                        .unwrap();
                    let mut expected = Vec::new();
                    leaves(&result, &mut expected);
                    cases.push(json!({
                        "name": name, "width": 64, "shift": operation, "count": count,
                        "inputs": [input.to_string(), flags.to_string()], "input_bits": [64, 32],
                        "expected": expected,
                    }));
                }
            }
        }
    }
    run(&module, "static-shifts", cases);
    let directory = project()
        .join("build/integration")
        .join(format!("cli-static-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let source = directory.join("shift.zig");
    let command = Command::new(env!("CARGO_BIN_EXE_win32wasmify"))
        .arg("emit-function")
        .arg(project().join("build/model/x86.ir"))
        .arg("sal_shl_spec_64")
        .arg(&source)
        .args(["?", "0x01", "?"])
        .output()
        .unwrap();
    assert!(
        command.status.success(),
        "{}",
        String::from_utf8_lossy(&command.stderr)
    );
    let manifest: Json =
        serde_json::from_slice(&fs::read(source.with_extension("json")).unwrap()).unwrap();
    assert_eq!(manifest["static_parameters"]["1"]["width"], 6);
    assert_eq!(manifest["inputs"].as_array().unwrap().len(), 2);
    fs::remove_dir_all(directory).unwrap();
}

const INTEGER_MODEL: &str = r#"
val zsigned = "sail_signed" : (%bv) -> %i
val zdiv = "tdiv_int" : (%i, %i) -> %i
val zrem = "tmod_int" : (%i, %i) -> %i
val zslice = "get_slice_int" : (%i, %i, %i) -> %bv
val zshift = "shr_int" : (%i, %i) -> %i
val zcoerce = "%i64->%i" : (%i64) -> %i
val zquotient : (%bv64) -> %bv64
fn zquotient(zinput) {
    zvalue : %i;
    zvalue = zsigned(zinput);
    zvalue = zdiv(zvalue, -1);
    return = zslice(64, zvalue, 0);
    end;
}
val zremainder : (%bv64) -> %bv64
fn zremainder(zinput) {
    zvalue : %i;
    zvalue = zsigned(zinput);
    zvalue = zrem(zvalue, -7);
    return = zslice(64, zvalue, 0);
    end;
}
val zarithmetic_shift : (%bv64) -> %bv64
fn zarithmetic_shift(zinput) {
    zvalue : %i;
    zvalue = zsigned(zinput);
    zvalue = zshift(zvalue, 100);
    return = zslice(64, zvalue, 0);
    end;
}
val znegative_slice : (%i64) -> %bv8
fn znegative_slice(zinput) {
    zvalue : %i;
    zvalue = zcoerce(zinput);
    return = zslice(8, zvalue, 4);
    end;
}
"#;

#[test]
fn proved_integer_lowering_covers_negative_slices_and_division_extremes() {
    let program = Program::parse(INTEGER_MODEL).unwrap();
    let mut machine = Machine::new(&program).unwrap();
    let mut module = zig::Module::default();
    let mut cases = Vec::new();
    for name in [
        "quotient",
        "remainder",
        "arithmetic_shift",
        "negative_slice",
    ] {
        append(&mut module, &program, name);
        for input in [
            i64::MIN,
            i64::MIN + 1,
            -129,
            -17,
            -16,
            -1,
            0,
            1,
            16,
            129,
            i64::MAX,
        ] {
            let value = if name == "negative_slice" {
                Value::Integer(input.into())
            } else {
                bits(64, input as u64)
            };
            let result = machine.call_checked(name, vec![value]).unwrap();
            let mut expected = Vec::new();
            leaves(&result, &mut expected);
            cases.push(json!({
                "name": name, "width": 64, "signed": name == "negative_slice",
                "inputs": [input.to_string()], "expected": expected,
            }));
        }
    }
    run(&module, "integers", cases);
}

#[test]
fn unsupported_effects_preconditions_and_budgets_do_not_become_assumptions() {
    let stateful = Program::parse(
        "register zstate : %bv64 val zread : (%unit) -> %bv64 fn zread(zu) { return = zstate; end; }",
    ).unwrap();
    assert!(specialize::function(&stateful, "read", Budget::default()).is_err());
    let program = model();
    assert!(
        specialize::function(
            program,
            "gpr_add_spec_8",
            Budget {
                nodes: 0,
                ..Budget::default()
            }
        )
        .is_err()
    );
    assert!(
        specialize::function(
            program,
            "gpr_add_spec_8",
            Budget {
                model_steps: 8,
                ..Budget::default()
            }
        )
        .is_err()
    );
    let unsafe_assertion = Program::parse(
        r#"
        val zassert = "zsail_assert" : (%bool, %string) -> %unit
        val zguard : (%bool) -> %bv8
        fn zguard(zcondition) {
            zu : %unit;
            zu = zassert(zcondition, "required");
            return = 0xff;
            end;
        }
    "#,
    )
    .unwrap();
    assert!(specialize::function(&unsafe_assertion, "guard", Budget::default()).is_err());
    // Check that the independent host path actually distinguishes the two inputs.
    let mut machine = Machine::new(&unsafe_assertion).unwrap();
    assert_eq!(
        machine
            .call_checked("guard", vec![Value::Bool(true)])
            .unwrap()
            .bits()
            .unwrap()
            .value
            .to_u64(),
        Some(255)
    );
    assert!(
        machine
            .call_checked("guard", vec![Value::Bool(false)])
            .is_err()
    );
    let narrowing = Program::parse(
        r#"
        val zunsigned = "sail_unsigned" : (%bv) -> %i
        val znarrow = "%i->%i64" : (%i) -> %i64
        val zconvert : (%bv64) -> %i64
        fn zconvert(zinput) {
            zvalue : %i;
            zvalue = zunsigned(zinput);
            return = znarrow(zvalue);
            end;
        }
    "#,
    )
    .unwrap();
    assert!(specialize::function(&narrowing, "convert", Budget::default()).is_err());
    let mut machine = Machine::new(&narrowing).unwrap();
    assert!(
        machine
            .call_checked("convert", vec![bits(64, i64::MAX as u64)])
            .is_ok()
    );
    assert!(
        machine
            .call_checked("convert", vec![bits(64, i64::MAX as u64 + 1)])
            .is_err()
    );
    let looping = Program::parse(
        r#"
        val zloop : (%bool) -> %bv8
        fn zloop(zinput) {
            jump zinput goto 0;
            return = 0x01;
            end;
        }
    "#,
    )
    .unwrap();
    assert!(
        specialize::function(
            &looping,
            "loop",
            Budget {
                frames: 8,
                ..Budget::default()
            }
        )
        .is_err()
    );
}
