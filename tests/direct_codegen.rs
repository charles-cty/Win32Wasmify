use std::fs;
use std::path::PathBuf;
use std::process::Command;

use std::collections::BTreeMap;
use win32wasmify::backend::{self, Profile};
use win32wasmify::model::Program;
use win32wasmify::model::{Location, Type};
use win32wasmify::residual::Literal;
use win32wasmify::stage::{Entry, Fetch, Frame, Local};

fn check(command: &mut Command) {
    let result = command.output().unwrap();
    assert!(
        result.status.success(),
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

fn native_objects(directory: &std::path::Path) -> Vec<PathBuf> {
    let mut sources: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("isa-part-")
                && path.extension().is_some_and(|extension| extension == "zig")
        })
        .collect();
    sources.sort();
    sources
        .into_iter()
        .map(|source| {
            let object = source.with_extension("o");
            check(
                Command::new("zig")
                    .arg("build-obj")
                    .arg(&source)
                    .args(["-O", "ReleaseSafe", "-fsingle-threaded"])
                    .arg(format!("-femit-bin={}", object.display())),
            );
            object
        })
        .collect()
}

#[test]
fn large_model_functions_use_compiled_control_flow_with_precise_errors() {
    use isla_lib::source_loc::SourceLoc;
    use win32wasmify::model::{
        Expression, Function, Instruction, InstructionKind as I, Signature, Symbol,
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut program = Program::parse(include_str!("direct/types.ir")).unwrap();
    let mut symbol = |name: String| {
        let id = Symbol(program.symbols.len() as u32);
        program.symbols.push(name);
        id
    };
    let parameter = symbol("ztyped_flag".into());
    let locals: Vec<_> = (0..260)
        .map(|index| symbol(format!("ztyped_local_{index}")))
        .collect();
    let functions = [
        (symbol("zlarge_control".into()), false),
        (symbol("zlarge_error".into()), true),
    ];
    let wide = program.find("wide").unwrap();
    for (name, fail) in functions {
        let mut body = Vec::new();
        let mut emit = |kind| {
            body.push(Instruction {
                kind,
                origin: SourceLoc::unknown(),
            })
        };
        for (index, local) in locals.iter().enumerate() {
            emit(I::Declare(*local, Type::Integer));
            emit(I::Initialize(
                *local,
                Type::Integer,
                Expression::Integer(if index == 1 { 3 } else { index }.into()),
            ));
        }
        for value in 0..100 {
            let start = body.len();
            for kind in [
                I::Branch(Expression::Read(parameter), start + 3),
                I::Copy(
                    Location::Variable(wide),
                    Expression::Integer((-value).into()),
                ),
                I::Jump(start + 4),
                I::Copy(Location::Variable(wide), Expression::Integer(value.into())),
            ] {
                body.push(Instruction {
                    kind,
                    origin: SourceLoc::unknown(),
                });
            }
            if fail && value == 49 {
                body.push(Instruction {
                    kind: I::Exit(win32wasmify::model::ExitCause::Explicit),
                    origin: SourceLoc::unknown(),
                });
            }
        }
        if !fail {
            use win32wasmify::model::Operation;
            // The backward edge crosses several outlined groups. Returning
            // after one pass gives different results from all three passes.
            for kind in [
                I::Copy(
                    Location::Variable(wide),
                    Expression::Operation(
                        Operation::Add,
                        vec![Expression::Read(wide), Expression::Read(locals[1])],
                    ),
                ),
                I::Copy(
                    Location::Variable(locals[1]),
                    Expression::Operation(
                        Operation::Subtract,
                        vec![Expression::Read(locals[1]), Expression::Integer(1.into())],
                    ),
                ),
                I::Branch(
                    Expression::Operation(
                        Operation::NotEqual,
                        vec![Expression::Read(locals[1]), Expression::Integer(0.into())],
                    ),
                    locals.len() * 2,
                ),
            ] {
                body.push(Instruction {
                    kind,
                    origin: SourceLoc::unknown(),
                });
            }
        }
        body.push(Instruction {
            kind: I::Copy(
                Location::Variable(win32wasmify::model::RETURN),
                Expression::Read(wide),
            ),
            origin: SourceLoc::unknown(),
        });
        body.push(Instruction {
            kind: I::Return,
            origin: SourceLoc::unknown(),
        });
        program.signatures.insert(
            name,
            Signature {
                parameters: vec![Type::Bool],
                result: Type::Integer,
            },
        );
        program.functions.insert(
            name,
            Function {
                name,
                parameters: vec![(parameter, Type::Bool)],
                result: Type::Integer,
                body,
            },
        );
    }
    let directory = root.join(format!(
        "build/integration/direct-groups-{}",
        std::process::id()
    ));
    backend::emit_runtime(&program, &directory, Profile::Standard32).unwrap();
    fs::copy(
        root.join("tests/direct/groups.zig"),
        directory.join("test.zig"),
    )
    .unwrap();
    let objects = native_objects(&directory);
    check(
        Command::new("zig")
            .arg("test")
            .arg(directory.join("test.zig"))
            .args(&objects)
            .args(["-O", "ReleaseSafe", "-fsingle-threaded"]),
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn typed_model_runs_without_runtime_ir_or_stage_archives() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let program = Program::parse(include_str!("direct/types.ir")).unwrap();
    let output = root.join(format!(
        "build/integration/direct-types-{}",
        std::process::id()
    ));
    backend::emit_runtime(&program, &output, Profile::Standard32).unwrap();
    let symbol = |name: &str| program.find(name).unwrap();
    let entry = Entry {
        address: 0x10000,
        model_steps: 1,
        inputs: BTreeMap::from([(symbol("wide"), Literal::Integer("9".into()))]),
        writes: BTreeMap::from([(symbol("wide"), Literal::Integer("11".into()))]),
        fetches: vec![Fetch {
            address: 0x10000,
            bytes: vec![0x90],
        }],
        frames: vec![
            Frame {
                function: symbol("outer"),
                pc: 1,
                destination: None,
                locals: vec![
                    Local {
                        symbol: symbol("flag"),
                        ty: Type::Bool,
                        value: Literal::Bool(true),
                    },
                    Local {
                        symbol: symbol("temporary"),
                        ty: Type::Integer,
                        value: Literal::Uninitialized(Type::Integer),
                    },
                ],
            },
            Frame {
                function: symbol("choose"),
                pc: 5,
                destination: Some(Location::Variable(symbol("temporary"))),
                locals: vec![
                    Local {
                        symbol: symbol("condition"),
                        ty: Type::Bool,
                        value: Literal::Bool(true),
                    },
                    Local {
                        symbol: symbol("value"),
                        ty: Type::Union(symbol("choice")),
                        value: Literal::Union {
                            ty: symbol("choice"),
                            constructor: symbol("Left"),
                            payload: Box::new(Literal::Integer("17".into())),
                        },
                    },
                ],
            },
        ],
        dynamic_input: None,
        operation: None,
        events: vec!["prefix".into()],
        configuration: BTreeMap::new(),
        code: BTreeMap::new(),
    };
    fs::write(
        output.join("semantics.zig"),
        win32wasmify::direct::compile_with_entries(
            &program,
            &BTreeMap::from([(entry.address, entry)]),
        )
        .unwrap()
        .to_string(),
    )
    .unwrap();
    for excluded in [
        "model.bin",
        "stages.bin",
        "data.zig",
        "program.zig",
        "compiled.zig",
        "value.zig",
    ] {
        assert!(
            !output.join(excluded).exists(),
            "Unexpected runtime artifact {excluded}"
        );
    }
    fs::copy(root.join("tests/direct/types.zig"), output.join("test.zig")).unwrap();
    let result = Command::new("zig")
        .arg("test")
        .arg(output.join("test.zig"))
        .args(["-O", "ReleaseSafe"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    fs::copy(
        root.join("tests/direct/types-main.zig"),
        output.join("main.zig"),
    )
    .unwrap();
    let wasm = output.join("program.wasm");
    for command in [
        Command::new("zig")
            .arg("build-exe")
            .arg(output.join("main.zig"))
            .args([
                "-target",
                "wasm32-freestanding",
                "-O",
                "ReleaseSmall",
                "-fno-entry",
                "-rdynamic",
                "-fsingle-threaded",
            ])
            .arg(format!("-femit-bin={}", wasm.display())),
        Command::new("wasm-tools").arg("validate").arg(&wasm),
        Command::new("node")
            .arg(root.join("tests/direct/run-types.mjs"))
            .arg(&wasm),
    ] {
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{command:?}\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
    fs::remove_dir_all(output).unwrap();
}
