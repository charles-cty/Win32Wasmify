use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use win32wasmify::aot::Budget;
use win32wasmify::backend::{EmitOptions, Profile, emit_process};
use win32wasmify::hints::Hints;
use win32wasmify::loader::Inputs;
use win32wasmify::model::Program;
use win32wasmify::pe::Image;

fn fixture(name: &str) -> Image {
    Image::parse(fs::read(Path::new("build/fixtures").join(name)).unwrap()).unwrap()
}

fn json(path: PathBuf) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn aot_admits_whole_entries_at_each_work_limit() {
    let directory = PathBuf::from(format!("build/integration/budget-{}", std::process::id()));
    let model = Program::parse(&fs::read_to_string("build/model/x86.ir").unwrap()).unwrap();
    let image = fixture("image32.exe");
    let emit = |budget| {
        emit_process(
            &model,
            &image,
            image.preferred_base,
            Inputs {
                executable_name: "image32.exe",
                libraries: &[],
                resources: &[],
            },
            &directory,
            EmitOptions {
                profile: Profile::Standard32,
                hints: &Hints::default(),
                trace: false,
                budget,
            },
        )
        .unwrap();
        let metrics = json(directory.join("translation.json"));
        assert_eq!(
            metrics["zig_bytes"],
            fs::metadata(directory.join("semantics.zig")).unwrap().len()
                + (0..metrics["units"].as_array().unwrap().len())
                    .map(|i| fs::metadata(directory.join(format!("unit_{i}.zig")))
                        .unwrap()
                        .len())
                    .sum::<u64>()
        );
        metrics
    };
    let zero = emit(Budget {
        entries: 0,
        ..Budget::default()
    });
    assert_eq!(zero["attempted"], 0);
    assert_eq!(zero["functions"], 0);
    let one = emit(Budget {
        entries: 1,
        ..Budget::default()
    });
    let two = emit(Budget {
        entries: 2,
        ..Budget::default()
    });
    assert_eq!(one["accepted"], 1);
    assert_eq!(two["accepted"], 2);
    let first = one["slots_before_sharing"].as_u64().unwrap() as usize;
    let total = two["slots_before_sharing"].as_u64().unwrap() as usize;
    for (unit_slots, units) in [(total, 1), (total - 1, 2)] {
        let report = emit(Budget {
            entries: 2,
            unit_slots,
            ..Budget::default()
        });
        assert_eq!(report["accepted"], 2);
        assert_eq!(report["slots_before_sharing"], total);
        assert_eq!(
            report["functions_before_sharing"],
            two["functions_before_sharing"]
        );
        let parts = report["units"].as_array().unwrap();
        assert_eq!(parts.len(), units);
        for part in parts {
            assert!(part["slots_before_sharing"].as_u64().unwrap() <= unit_slots as u64);
        }
    }
    let oversized = emit(Budget {
        unit_slots: first - 1,
        ..Budget::default()
    });
    assert_eq!(oversized["stop"], "unit_slots");
    assert_eq!(oversized["accepted"], 0);
    assert!(oversized["units"].as_array().unwrap().is_empty());
    assert_eq!(oversized["zig_bytes"], zero["zig_bytes"]);
    for (limit, cost) in [
        ("slots", "slots_before_sharing"),
        ("functions", "functions_before_sharing"),
        ("steps", "dataflow_steps"),
    ] {
        let required = two[cost].as_u64().unwrap() as usize;
        assert!(required > one[cost].as_u64().unwrap() as usize + 1);
        for value in [required - 1, required] {
            let mut budget = Budget::default();
            match limit {
                "slots" => budget.slots = value,
                "functions" => budget.functions = value,
                "steps" => budget.steps = value,
                _ => unreachable!(),
            }
            let result = emit(budget);
            let expected = if value == required { &two } else { &one };
            assert_eq!(result["stop"], limit);
            assert_eq!(result["attempted"], 2);
            for field in ["accepted", "slots", "functions", "zig_bytes"] {
                assert_eq!(result[field], expected[field], "{limit}={value} {field}");
            }
            assert!(result[cost].as_u64().unwrap() <= value as u64);
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn dlls_and_thunks_share_the_process_budget_and_keep_the_registry() {
    let directory = PathBuf::from(format!("build/integration/process-{}", std::process::id()));
    let emit = |name: &str, options: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_win32wasmify"))
            .args(["emit-pe", "build/model/x86.ir", name])
            .arg(&directory)
            .arg("standard32")
            .args(options)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        (
            json(directory.join("translation.json")),
            json(directory.join("image.json")),
        )
    };
    let (report, manifest) = emit(
        "build/fixtures/lifecycle32.exe",
        &[
            "--dll",
            "branch.dll=build/fixtures/branch32.dll",
            "--dll",
            "leaf.dll=build/fixtures/leaf32.dll",
            "--aot-entries",
            "2",
        ],
    );
    assert_eq!(manifest["modules"].as_array().unwrap().len(), 3);
    assert_eq!(report["attempted"], 2);
    assert_eq!(report["accepted"], 2);
    let image = "build/fixtures/dynamic-reentrant32.exe";
    for option in ["--unit-entries", "--unit-slots"] {
        let result = Command::new(env!("CARGO_BIN_EXE_win32wasmify"))
            .args(["emit-pe", "build/model/x86.ir", image])
            .arg(&directory)
            .args(["standard32", option, "0"])
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Unit limits must be positive"));
    }
    let (none, cold) = emit(image, &["--aot-functions", "0"]);
    assert_eq!(none["accepted"], 0);
    assert_eq!(none["stop"], "functions");
    let (some, warm) = emit(image, &["--aot-entries", "3"]);
    assert_eq!(some["accepted"], 3);
    assert_eq!(some["imports"], 2);
    assert!(warm["imports"].as_array().unwrap().len() > 3);
    assert_eq!(warm["imports"], cold["imports"]);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn shared_site_guards_check_code_before_committing_staged_writes() {
    let directory = PathBuf::from(format!("build/integration/sites-{}", std::process::id()));
    let model = Program::parse(&fs::read_to_string("build/model/x86.ir").unwrap()).unwrap();
    let mut bytes = fs::read("build/fixtures/image32.exe").unwrap();
    let image = Image::parse(bytes.clone()).unwrap();
    let text = image.sections.iter().find(|s| s.name == ".text").unwrap();
    let start = (text.file_offset + image.entry_rva - text.rva) as usize;
    // Each MOV EAX, imm32 has a distinct PC and payload. Only the first
    // batch needs an object. The final immediate crosses a mapping boundary.
    let values = [0x11u32, 0x8000_0012, 0xf021_3498];
    for (instruction, value) in bytes[start..].chunks_exact_mut(5).zip(values) {
        instruction[0] = 0xb8;
        instruction[1..].copy_from_slice(&value.to_le_bytes());
    }
    emit_process(
        &model,
        &Image::parse(bytes).unwrap(),
        image.preferred_base,
        Inputs {
            executable_name: "image32.exe",
            libraries: &[],
            resources: &[],
        },
        &directory,
        EmitOptions {
            profile: Profile::Standard32,
            hints: &Hints::default(),
            trace: false,
            budget: Budget {
                entries: values.len(),
                unit_entries: 1,
                ..Budget::default()
            },
        },
    )
    .unwrap();
    let report = json(directory.join("translation.json"));
    assert_eq!(report["accepted"], values.len());
    assert_eq!(report["units"].as_array().unwrap().len(), 1);
    assert_eq!(report["units"][0]["handlers"], 1);
    assert_eq!(report["data_only_batches"], values.len() - 1);
    let records: Vec<serde_json::Value> = fs::read_to_string(directory.join("guest-map.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(records[0]["schema"], 1);
    let sites: Vec<_> = records.iter().filter(|r| r["kind"] == "site").collect();
    assert_eq!(sites.len(), values.len());
    for site in &sites {
        assert_eq!(site["implementation"]["handler"], 0);
        assert_eq!(site["ir"], sites[0]["ir"]);
        assert!(records.iter().any(|r| r["kind"] == "ir"
            && r["unit"] == site["ir"]["unit"]
            && r["function"] == site["ir"]["function"]));
    }
    assert_ne!(sites[0]["guard"], sites[1]["guard"]);
    assert_ne!(
        sites[0]["implementation"]["site"],
        sites[1]["implementation"]["site"]
    );
    for (field, file) in [
        ("dispatch_bytes", "dispatch.bin"),
        ("payload_bytes", "sites.bin"),
    ] {
        assert_eq!(
            report[field],
            fs::metadata(directory.join(file)).unwrap().len()
        );
    }

    fs::copy("tests/direct/aot-sites.zig", directory.join("check.zig")).unwrap();
    let output = Command::new("zig")
        .current_dir(&directory)
        .args(["test", "check.zig"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn recoverable_region_has_checked_interior_boundaries() {
    let directory = PathBuf::from(format!("build/integration/region-{}", std::process::id()));
    let model = Program::parse(&fs::read_to_string("build/model/x86.ir").unwrap()).unwrap();
    let mut bytes = fs::read("build/fixtures/image32.exe").unwrap();
    let image = Image::parse(bytes.clone()).unwrap();
    let text = image.sections.iter().find(|s| s.name == ".text").unwrap();
    let start = (text.file_offset + image.entry_rva - text.rva) as usize;
    let code = [
        0xb8, 6, 0, 0, 0, 0x83, 0xc0, 7, 0x83, 0xf8, 13, 0x72, 1, 0xc3, 0xc3,
    ];
    bytes[start..start + code.len()].copy_from_slice(&code);
    emit_process(
        &model,
        &Image::parse(bytes).unwrap(),
        image.preferred_base,
        Inputs {
            executable_name: "image32.exe",
            libraries: &[],
            resources: &[],
        },
        &directory,
        EmitOptions {
            profile: Profile::Standard32,
            hints: &Hints::default(),
            trace: false,
            budget: Budget {
                entries: 6,
                fuse: true,
                ..Budget::default()
            },
        },
    )
    .unwrap();
    assert_eq!(json(directory.join("translation.json"))["fused_regions"], 1);
    fs::copy("tests/direct/region.zig", directory.join("check.zig")).unwrap();
    let output = Command::new("zig")
        .current_dir(&directory)
        .args(["test", "check.zig"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn checked_memory_region_and_indirect_exit() {
    let directory = PathBuf::from(format!("build/integration/five-{}", std::process::id()));
    let model = Program::parse(&fs::read_to_string("build/model/x86.ir").unwrap()).unwrap();
    let mut bytes = fs::read("build/fixtures/image32.exe").unwrap();
    let image = Image::parse(bytes.clone()).unwrap();
    let text = image.sections.iter().find(|s| s.name == ".text").unwrap();
    let start = (text.file_offset + image.entry_rva - text.rva) as usize;
    let code = [
        0x8b, 6, 0x83, 0xc0, 7, 0x39, 0xc8, 0x72, 7, 0xff, 0xe2, 0x90, 0x90, 0x90, 0x90, 0x90, 0xc3,
    ];
    bytes[start..start + code.len()].copy_from_slice(&code);
    emit_process(
        &model,
        &Image::parse(bytes).unwrap(),
        image.preferred_base,
        Inputs {
            executable_name: "image32.exe",
            libraries: &[],
            resources: &[],
        },
        &directory,
        EmitOptions {
            profile: Profile::Standard32,
            hints: &Hints::default(),
            trace: false,
            budget: Budget {
                entries: 6,
                fuse: true,
                fuse_memory: true,
                ..Budget::default()
            },
        },
    )
    .unwrap();
    assert_eq!(json(directory.join("translation.json"))["fused_regions"], 1);
    let records: Vec<Value> = fs::read_to_string(directory.join("guest-map.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let site = |pc: &str| records.iter().find(|r| r["pc"] == pc).unwrap();
    let branch = site("0x401007");
    let load = &site("0x401000")["decoded"];
    assert_eq!(load["evidence"], "suggested");
    assert_eq!(load["memory"][0]["base"], "ESI");
    assert_eq!(load["memory"][0]["bytes"], 4);
    assert_eq!(load["memory"][0]["fault_pc"], "0x401000");
    assert_eq!(
        site("0x401002")["decoded"]["operands"][1]["immediate"],
        "0x7"
    );
    assert_eq!(site("0x401005")["decoded"]["flags"]["written"][0], "CF");
    assert_eq!(
        branch["decoded"]["flags"]["read"],
        serde_json::json!(["CF"])
    );
    assert_eq!(branch["image"]["rva"], "0x1007");
    assert_eq!(branch["successors"][0]["when"], "CF == 0");
    assert_eq!(branch["successors"][1]["when"], "CF == 1");
    assert_eq!(branch["successors"][1]["evidence"], "proven");
    assert_eq!(branch["successors"][0]["to"], "0x401009");
    assert_eq!(branch["successors"][1]["to"], "0x401010");
    assert_eq!(site("0x401009")["successors"][0]["register"], "EDX");
    assert_eq!(site("0x401000")["residual_effects"]["reads_memory"], true);
    fs::copy("tests/direct/five.zig", directory.join("check.zig")).unwrap();
    let output = Command::new("zig")
        .current_dir(&directory)
        .args(["test", "check.zig"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::remove_dir_all(directory).unwrap();
}
