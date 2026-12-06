use std::fs;
use std::path::PathBuf;
use std::process::Command;

use win32wasmify::api::{self, Api};
use win32wasmify::backend::{self, Profile};
use win32wasmify::model::Program;
use win32wasmify::pe::{Image, ImportSymbol, PeError};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn pe_import_binding_is_atomic_and_uses_machine_return_instructions() {
    for width in [32, 64] {
        let image = Image::parse(
            fs::read(root().join(format!("build/fixtures/win32-api{width}.exe"))).unwrap(),
        )
        .unwrap();
        let mut loaded = image.load(image.preferred_base).unwrap();
        let bound = api::bind(&mut loaded, 0x70000000).unwrap();
        assert_eq!(bound.entries.len(), 12);
        for import in &loaded.imports {
            let selected = Api::find(&import.library, &import.symbol).unwrap();
            let entry = bound
                .entries
                .iter()
                .find(|entry| entry.api == selected)
                .unwrap();
            let start = import.iat_rva as usize;
            let pointer = image.architecture.pointer_size();
            assert_eq!(
                &loaded.bytes[start..start + pointer],
                &entry.address.to_le_bytes()[..pointer]
            );
            if width == 64 {
                assert_eq!(entry.code, [0xc3]);
            }
        }
        if width == 32 {
            let pop = |api| {
                bound
                    .entries
                    .iter()
                    .find(|entry| entry.api == api)
                    .unwrap()
                    .code
                    .clone()
            };
            assert_eq!(pop(Api::SetFilePointerEx), [0xc2, 20, 0]);
            assert_eq!(pop(Api::CreateFileW), [0xc2, 28, 0]);
            assert_eq!(pop(Api::GetLastError), [0xc2, 0, 0]);
        }
        let mut invalid = image.load(image.preferred_base).unwrap();
        let original = invalid.bytes.clone();
        invalid.imports.last_mut().unwrap().symbol = ImportSymbol::Name("AbsentFunction".into());
        assert!(matches!(
            api::bind(&mut invalid, 0x70000000),
            Err(PeError::UnresolvedImport { .. })
        ));
        assert_eq!(invalid.bytes, original);
        if width == 32 {
            assert!(api::bind(&mut loaded, (1_u64 << 32) - 4096).is_ok());
            assert!(api::bind(&mut loaded, (1_u64 << 32) - 4095).is_err());
        }
    }
    assert_eq!(
        Api::find("KeRnElBaSe.DlL", &ImportSymbol::Name("GetLastError".into())),
        Some(Api::GetLastError)
    );
    assert_eq!(Api::find("kernel32.dll", &ImportSymbol::Ordinal(7)), None);
}

#[test]
fn machine_abi_layouts_and_returns_use_real_model_state() {
    let program =
        Program::parse(&fs::read_to_string(root().join("build/model/x86.ir")).unwrap()).unwrap();
    let directory = root()
        .join("build/integration")
        .join(format!("abi-{}", std::process::id()));
    backend::emit_runtime(&program, &directory, Profile::Standard32).unwrap();
    let output = Command::new("zig")
        .args(["test", "--dep", "model"])
        .arg(format!(
            "-Mroot={}",
            root().join("tests/runtime/abi.zig").display()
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

#[test]
fn all_catalog_return_thunks_lower_from_the_model_at_both_guest_widths() {
    let program =
        Program::parse(&fs::read_to_string(root().join("build/model/x86.ir")).unwrap()).unwrap();
    let analysis = win32wasmify::effects::Analysis::compute(&program);
    for guest64 in [false, true] {
        let architecture = if guest64 {
            win32wasmify::pe::Architecture::X64
        } else {
            win32wasmify::pe::Architecture::X86
        };
        let base = if guest64 { 0x150000000 } else { 0x50000000 };
        let thread = if guest64 { 0x1a0000000 } else { 0x70000000 };
        let bound = win32wasmify::lookup::sdk(architecture, base, Api::ALL).unwrap();
        let mut entries = win32wasmify::stage::imports(&program, &bound, guest64, thread).unwrap();
        let mut reference = win32wasmify::execute::Machine::new(&program).unwrap();
        let generated =
            win32wasmify::compiled::instructions(&program, &analysis, &mut reference, &mut entries);
        for binding in bound.entries {
            assert!(
                generated
                    .report
                    .accepted
                    .contains_key(&binding.address.to_string()),
                "{guest64}: {}: {:?}",
                binding.api.name(),
                generated.report.rejected
            );
        }
        assert!(generated.report.rejected.is_empty());
    }
}
