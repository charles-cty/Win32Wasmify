use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use win32wasmify::backend::{self, Profile};
use win32wasmify::model::{Program, RETURN, Type};
use win32wasmify::residual::Literal;
use win32wasmify::stage::{Entry, Frame, Local};

#[test]
fn ordered_memory_effects_preserve_faults_aliases_branches_and_diagnostics() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let program =
        Program::parse(&fs::read_to_string(root.join("tests/models/effects.ir")).unwrap()).unwrap();
    let mut entries = BTreeMap::new();
    for (address, name) in [
        "roundtrip",
        "branch",
        "alias",
        "dependent",
        "fault",
        "late_fetch",
        "guarded",
        "dependent_guard",
        "empty",
        "exceptional",
        "wrapper",
        "classify",
        "extended",
        "sign_extended",
        "option_case",
        "dynamic_fetch",
    ]
    .iter()
    .enumerate()
    {
        entries.insert(
            address as u64,
            Entry {
                address: address as u64,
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
                            symbol: program.find("u").unwrap(),
                            ty: Type::Unit,
                            value: Literal::Unit,
                        },
                    ],
                }],
                dynamic_input: None,
                operation: None,
                events: vec![],
                configuration: BTreeMap::new(),
                code: BTreeMap::from([(0x1000, 0), (0x1001, 0), (0x1002, 0), (0x1003, 0)]),
            },
        );
    }
    let directory = root
        .join("build/integration")
        .join(format!("effects-{}", std::process::id()));
    backend::emit_runtime_with_entries(&program, &directory, Profile::Standard32, entries).unwrap();
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("instructions.json")).unwrap()).unwrap();
    assert_eq!(
        report["accepted"].as_object().unwrap().len(),
        15,
        "{report}"
    );
    for value in report["accepted"].as_object().unwrap().values() {
        assert!(value["ordered_effects"].as_u64().unwrap() > 0);
    }
    assert!(
        report["rejected"]["7"]
            .as_str()
            .unwrap()
            .contains("depends on an executed memory read")
    );
    let output = Command::new("zig")
        .args(["test", "--dep", "model"])
        .arg(format!(
            "-Mroot={}",
            root.join("tests/runtime/effects.zig").display()
        ))
        .arg(format!("-Mmodel={}", directory.join("model.zig").display()))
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
