use win32wasmify::api::Api;
use win32wasmify::pe::{Architecture, ExportTarget, Image, ImportSymbol};

#[test]
fn sdk_catalog_images_parse_and_export_canonical_guest_addresses() {
    let stat = ImportSymbol::Name("_fstati64".into());
    assert_ne!(
        Api::find(Architecture::X86, "msvcrt.dll", &stat).unwrap(),
        Api::find(Architecture::X64, "msvcrt.dll", &stat).unwrap()
    );
    for architecture in [Architecture::X86, Architecture::X64] {
        let base = if architecture == Architecture::X86 {
            0x70000000
        } else {
            0x170000000
        };
        let bound = win32wasmify::lookup::sdk(architecture, base, &Api::all(), &Default::default())
            .unwrap();
        for module in &bound.modules {
            let offset = (module.base - base) as usize;
            let image = Image::parse(bound.bytes[offset..offset + module.bytes].to_vec()).unwrap();
            let image = image.load(module.base).unwrap();
            let exports: Vec<_> = Api::all()
                .into_iter()
                .flat_map(|api| {
                    api.bindings()
                        .iter()
                        .filter(|binding| {
                            binding.library == module.name && binding.supports(architecture)
                        })
                        .map(move |binding| (api, binding))
                })
                .collect();
            assert_eq!(image.exports.len(), exports.len());
            for (api, binding) in exports {
                assert_eq!(
                    Api::find(
                        architecture,
                        &module.name,
                        &ImportSymbol::Name(binding.name.clone())
                    ),
                    Some(api)
                );
                assert_eq!(
                    Api::find(
                        architecture,
                        &module.name,
                        &ImportSymbol::Ordinal(binding.ordinal)
                    ),
                    Some(api)
                );
                let target = &image
                    .export(&ImportSymbol::Name(binding.name.clone()))
                    .unwrap()
                    .target;
                let ExportTarget::Address(address) = target else {
                    panic!("SDK exports must have a guest thunk")
                };
                assert!(
                    bound
                        .entries
                        .iter()
                        .any(|entry| entry.api == api && entry.address == *address)
                );
                assert!(
                    matches!(image.export(&ImportSymbol::Ordinal(binding.ordinal)).unwrap().target, ExportTarget::Address(other) if other == *address)
                );
            }
        }
    }
    assert!(
        Api::find(
            Architecture::X64,
            "ntdll.dll",
            &ImportSymbol::Name("NtClose".into())
        )
        .is_some()
    );
    assert!(
        Api::find(
            Architecture::X64,
            "kernel32.dll",
            &ImportSymbol::Name("NtClose".into())
        )
        .is_none()
    );
    assert!(
        Api::find(
            Architecture::X86,
            "ntdll.dll",
            &ImportSymbol::Name("GetFileAttributesW".into())
        )
        .is_none()
    );
}
