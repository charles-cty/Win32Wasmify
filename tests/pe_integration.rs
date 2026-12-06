use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use num_bigint::BigInt;
use num_traits::ToPrimitive;
use win32wasmify::memory::Permissions;
use win32wasmify::model::Program;
use win32wasmify::modules::Modules;
use win32wasmify::pe::{Architecture, Image, ImportSymbol, PeError};
use win32wasmify::runtime::X86;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
fn fixture(width: u32) -> Vec<u8> {
    fs::read(root().join(format!("build/fixtures/image{width}.exe")))
        .expect("run `zig build fixtures` before PE integration tests")
}

fn model() -> &'static Program {
    static MODEL: OnceLock<Program> = OnceLock::new();
    MODEL.get_or_init(|| {
        Program::parse(
            &fs::read_to_string(root().join("build/model/x86.ir"))
                .expect("run `zig build model-ir` before PE execution tests"),
        )
        .unwrap()
    })
}

#[test]
fn both_pe_widths_execute_after_positive_and_negative_relocations() {
    for width in [32, 64] {
        let image = Image::parse(fixture(width)).unwrap();
        let bases = [
            image.preferred_base,
            image.preferred_base - 0x100000,
            image.preferred_base + 0x200000,
        ];
        for base in bases {
            let loaded = image.load(base).unwrap();
            assert!(loaded.imports.is_empty());
            let mut runtime = if width == 64 {
                X86::user64(model())
            } else {
                X86::user32(model())
            }
            .unwrap();
            loaded.install(&mut runtime.machine.memory).unwrap();
            let stack = 0x20000000;
            runtime
                .machine
                .memory
                .map(stack, vec![0; 0x10000], Permissions::READ_WRITE)
                .unwrap();
            let width_bytes = image.architecture.pointer_size();
            let stack_pointer = stack + 0x10000 - if width == 64 { 40 } else { 4 };
            let stop = 0x30000000u64;
            runtime
                .machine
                .memory
                .write(stack_pointer, &stop.to_le_bytes()[..width_bytes])
                .unwrap();
            runtime
                .configure("rip", BigInt::from(loaded.entry))
                .unwrap();
            runtime
                .configure("rsp", BigInt::from(stack_pointer))
                .unwrap();
            runtime
                .run_until(stop, 100)
                .unwrap_or_else(|error| panic!("PE{width} at {base:#x}: {error}"));
            assert_eq!(
                runtime
                    .register("rax")
                    .unwrap()
                    .bits()
                    .unwrap()
                    .value
                    .to_u64(),
                Some(13)
            );
            let code = image
                .sections
                .iter()
                .find(|section| section.name == ".text")
                .unwrap();
            let permissions = runtime
                .machine
                .memory
                .permissions(base + u64::from(code.rva))
                .unwrap();
            assert!(permissions.execute && !permissions.write);
        }
    }
}

#[test]
fn section_file_offsets_and_virtual_zero_fill_are_distinct() {
    let image = Image::parse(fixture(64)).unwrap();
    let loaded = image.load(image.preferred_base).unwrap();
    let data = image
        .sections
        .iter()
        .find(|section| section.name == ".data")
        .unwrap();
    assert_ne!(data.rva, data.file_offset);
    assert_eq!(
        &loaded.bytes[(data.rva + 8) as usize..(data.rva + 12) as usize],
        &[0, 0, 0, 0]
    );
    assert!(
        loaded.bytes[(data.rva + data.file_size) as usize..(data.rva + 4096) as usize]
            .iter()
            .all(|byte| *byte == 0)
    );
    assert!(!loaded.runtime_functions.is_empty());
}

#[test]
fn invalid_headers_and_address_widths_report_domain_errors() {
    let original = fixture(32);
    for length in [0, 1, 0x3c, 0x3f, 0x80] {
        assert!(matches!(
            Image::parse(original[..length].to_vec()),
            Err(PeError::Malformed(_))
        ));
    }
    let image = Image::parse(original.clone()).unwrap();
    assert_eq!(image.architecture, Architecture::X86);
    assert!(image.load(1u64 << 32).is_err());
    let pe = u32::from_le_bytes(original[0x3c..0x40].try_into().unwrap()) as usize;
    let mut bad = original;
    bad[pe + 24 + 56..pe + 24 + 60].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Image::parse(bad).is_err());
}

#[test]
fn named_and_ordinal_imports_execute_in_the_exporting_dll() {
    for width in [32, 64] {
        let executable = Image::parse(
            fs::read(root().join(format!("build/fixtures/imports{width}.exe"))).unwrap(),
        )
        .unwrap();
        let dll = Image::parse(
            fs::read(root().join(format!("build/fixtures/exports{width}.dll"))).unwrap(),
        )
        .unwrap();
        assert!(dll.is_dll);
        let mut loaded = executable.load(executable.preferred_base).unwrap();
        let exported = dll.load(dll.preferred_base).unwrap();
        assert_eq!(loaded.imports.len(), 2);
        assert!(
            loaded
                .imports
                .iter()
                .any(|import| import.symbol == ImportSymbol::Name("named".into()))
        );
        assert!(
            loaded
                .imports
                .iter()
                .any(|import| import.symbol == ImportSymbol::Ordinal(7))
        );
        loaded
            .bind_imports(|library, symbol| {
                assert_eq!(library, "services.dll");
                let win32wasmify::pe::ExportTarget::Address(address) =
                    exported.export(symbol)?.target
                else {
                    return None;
                };
                Some(address)
            })
            .unwrap();
        let mut runtime = if width == 64 {
            X86::user64(model())
        } else {
            X86::user32(model())
        }
        .unwrap();
        loaded.install(&mut runtime.machine.memory).unwrap();
        exported.install(&mut runtime.machine.memory).unwrap();
        runtime
            .machine
            .memory
            .map(0x20000000, vec![0; 0x10000], Permissions::READ_WRITE)
            .unwrap();
        let stack_pointer = 0x20010000 - if width == 64 { 40 } else { 4 };
        let stop = 0x30000000u64;
        runtime
            .machine
            .memory
            .write(
                stack_pointer,
                &stop.to_le_bytes()[..executable.architecture.pointer_size()],
            )
            .unwrap();
        runtime.configure("rip", loaded.entry.into()).unwrap();
        runtime.configure("rsp", stack_pointer.into()).unwrap();
        runtime
            .run_until(stop, 100)
            .unwrap_or_else(|error| panic!("PE{width} import execution: {error}"));
        assert_eq!(
            runtime
                .register("rax")
                .unwrap()
                .bits()
                .unwrap()
                .value
                .to_u64(),
            Some(25)
        );
    }
}

#[test]
fn export_forwarders_resolve_and_cycles_report_an_error() {
    let dll = Image::parse(fs::read(root().join("build/fixtures/exports64.dll")).unwrap()).unwrap();
    let mut modules = Modules::default();
    modules
        .insert("ExPoRtS.DlL", dll.load(dll.preferred_base).unwrap())
        .unwrap();
    let named = modules
        .resolve("exports", &ImportSymbol::Name("named".into()))
        .unwrap();
    assert_eq!(
        modules
            .resolve("EXPORTS.DLL", &ImportSymbol::Name("alias".into()))
            .unwrap(),
        named
    );
    assert_eq!(
        modules
            .resolve("exports", &ImportSymbol::Name("forwarded".into()))
            .unwrap(),
        named
    );
    assert_eq!(
        modules
            .resolve("exports", &ImportSymbol::Ordinal(7))
            .unwrap(),
        named
    );
    assert!(matches!(
        modules.resolve("exports", &ImportSymbol::Name("with_dot".into())),
        Err(PeError::UnresolvedImport { .. })
    ));
    assert_eq!(
        modules
            .resolve("exports", &ImportSymbol::Name("with_extension".into()))
            .unwrap(),
        named
    );
    assert!(matches!(
        modules.resolve("exports", &ImportSymbol::Name("cycle".into())),
        Err(PeError::Malformed(_))
    ));
    assert!(matches!(
        modules.resolve("exports", &ImportSymbol::Name("Named".into())),
        Err(PeError::UnresolvedImport { .. })
    ));
}
