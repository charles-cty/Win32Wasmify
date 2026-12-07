use std::fs;
use std::path::PathBuf;

use win32wasmify::api::{self, Api};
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
            assert_eq!(pop(Api::named("SetFilePointerEx")), [0xc2, 20, 0]);
            assert_eq!(pop(Api::named("CreateFileW")), [0xc2, 28, 0]);
            assert_eq!(pop(Api::named("GetLastError")), [0xc2, 0, 0]);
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
        Some(Api::named("GetLastError"))
    );
    assert_eq!(Api::find("kernel32.dll", &ImportSymbol::Ordinal(0)), None);
}
