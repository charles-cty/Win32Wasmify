use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use win32wasmify::backend::{self, Profile};
use win32wasmify::model::{Program, RETURN, Type};
use win32wasmify::residual::Literal;
use win32wasmify::stage::{Entry, Frame, Local};

#[test]
fn stateful_paths_keep_unchanged_registers_call_order_and_configuration_guards() {
    let program = Program::parse(
        r#"
val zlog = "print_endline" : (%string) -> %unit
register zleft : %bv64
register zright : %bv64
register zcondition : %bool
register zconfiguration : %bool
register znumber : %i
register zseed : %i64
register zwide : %bv128
register ztext : %string
val zconcat = "append" : (%bv, %bv) -> %bv
val zinteger = "%i64->%i" : (%i64) -> %i
val zexecute : (%unit) -> %unit
fn zexecute(zu) {
    jump zcondition goto 4;
    zleft = zright;
    zu = zlog("right");
    goto 6;
    zright = zleft;
    zu = zlog("left");
    return = ();
    end;
}
val ztwice : (%unit) -> %unit
fn ztwice(zu) {
    zu = zexecute(());
    zcondition = @not(zcondition);
    zu = zexecute(());
    return = ();
    end;
}
val zguarded : (%unit) -> %unit
fn zguarded(zu) {
    jump zconfiguration goto 3;
    zleft = zright;
    goto 4;
    zright = zleft;
    return = ();
    end;
}
val zcontinuation : (%unit) -> %unit
fn zcontinuation(zu) {
    zsaved : %bv64;
    zsaved = zleft;
    zleft = zsaved;
    return = ();
    end;
}
val zrotate : (%unit) -> %unit
fn zrotate(zu) {
    zsaved : %bv64;
    zsaved = zleft;
    zleft = zright;
    zright = zsaved;
    zcondition = @not(zcondition);
    zu = zlog("rotate");
    return = ();
    end;
}
val zincrement : (%unit) -> %unit
fn zincrement(zu) {
    znumber = zinteger(zseed);
    znumber = @iadd(znumber, 1);
    zcondition = @not(zcondition);
    zu = zlog("increment");
    return = ();
    end;
}
val zflip_configuration : (%unit) -> %unit
fn zflip_configuration(zu) {
    zconfiguration = @not(zconfiguration);
    return = ();
    end;
}
val zclear_configuration : (%unit) -> %unit
fn zclear_configuration(zu) {
    zconfiguration = false;
    return = ();
    end;
}
val ztextual : (%unit) -> %unit
fn ztextual(zu) {
    ztext = "constant";
    zleft = zright;
    return = ();
    end;
}
val zwide_write : (%unit) -> %unit
fn zwide_write(zu) {
    zwide = zconcat(0x0000000000000001, 0x0000000000000005);
    return = ();
    end;
}
val zidentity : (%bv64) -> %bv64
fn zidentity(zvalue) {
    return = zvalue;
    end;
}
"#,
    )
    .unwrap();
    let unit = program.find("u").unwrap();
    let mut entries = BTreeMap::new();
    for (address, name) in [
        (0, "execute"),
        (1, "twice"),
        (2, "guarded"),
        (4, "rotate"),
        (5, "increment"),
        (6, "flip_configuration"),
        (7, "clear_configuration"),
        (8, "textual"),
        (9, "wide_write"),
    ] {
        entries.insert(
            address,
            Entry {
                address,
                model_steps: 0,
                inputs: BTreeMap::new(),
                fetches: vec![],
                writes: BTreeMap::new(),
                frames: vec![Frame {
                    function: program.find(name).unwrap(),
                    pc: 0,
                    destination: None,
                    locals: vec![
                        Local {
                            symbol: RETURN,
                            ty: Type::Unit,
                            value: Literal::Uninitialized(Type::Unit),
                        },
                        Local {
                            symbol: unit,
                            ty: Type::Unit,
                            value: Literal::Unit,
                        },
                    ],
                }],
                dynamic_input: None,
                operation: None,
                events: vec![],
                configuration: BTreeMap::from([(
                    program.find("configuration").unwrap(),
                    win32wasmify::value::Value::Bool(false),
                )]),
                code: BTreeMap::new(),
            },
        );
    }
    let continuation = Entry {
        address: 3,
        model_steps: 2,
        inputs: BTreeMap::new(),
        fetches: vec![],
        writes: BTreeMap::new(),
        frames: vec![Frame {
            function: program.find("continuation").unwrap(),
            pc: 2,
            destination: None,
            locals: vec![
                Local {
                    symbol: RETURN,
                    ty: Type::Unit,
                    value: Literal::Uninitialized(Type::Unit),
                },
                Local {
                    symbol: unit,
                    ty: Type::Unit,
                    value: Literal::Unit,
                },
                Local {
                    symbol: program.find("saved").unwrap(),
                    ty: Type::Bits(64),
                    value: Literal::Bits {
                        width: 64,
                        value: "17".into(),
                    },
                },
            ],
        }],
        dynamic_input: None,
        operation: None,
        events: vec![],
        configuration: BTreeMap::new(),
        code: BTreeMap::new(),
    };
    let mut alternative = continuation.clone();
    alternative.frames[0].locals[2].value = Literal::Bits {
        width: 64,
        value: "29".into(),
    };
    entries.insert(3, continuation);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let directory = root
        .join("build/integration")
        .join(format!("state-{}", std::process::id()));
    backend::emit_runtime_with_entries(&program, &directory, Profile::Standard32, entries).unwrap();
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("instructions.json")).unwrap()).unwrap();
    assert_eq!(
        report["accepted"].as_object().unwrap().len(),
        10,
        "{report}"
    );
    fs::write(
        directory.join("alternative.bin"),
        win32wasmify::archive::encode(
            &serde_json::json!({"schema": 1, "entries": {"3": alternative}}),
        )
        .unwrap(),
    )
    .unwrap();
    use win32wasmify::zig::{Binding, Expression, Module};
    let fixture = Module {
        bindings: vec![Binding {
            name: "data".into(),
            public: true,
            value: Expression::Builtin(
                "embedFile",
                vec![Expression::String("alternative.bin".into())],
            ),
        }],
        ..Module::default()
    };
    fs::write(directory.join("fixture.zig"), fixture.to_string()).unwrap();
    let output = Command::new("zig")
        .args(["test", "--dep", "model", "--dep", "fixture"])
        .arg(format!(
            "-Mroot={}",
            root.join("tests/runtime/state.zig").display()
        ))
        .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
        .arg(format!(
            "-Mfixture={}",
            directory.join("fixture.zig").display()
        ))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    fs::remove_dir_all(directory).unwrap();
}
