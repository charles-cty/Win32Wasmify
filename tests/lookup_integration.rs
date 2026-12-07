use win32wasmify::api::Api;
use win32wasmify::pe::{Architecture, ExportTarget, Image, ImportSymbol};

#[test]
fn sdk_catalog_images_parse_and_export_canonical_guest_addresses() {
    for architecture in [Architecture::X86, Architecture::X64] {
        let base = if architecture == Architecture::X86 {
            0x70000000
        } else {
            0x170000000
        };
        let bound = win32wasmify::lookup::sdk(architecture, base, &Api::all()).unwrap();
        for module in &bound.modules {
            let offset = (module.base - base) as usize;
            let image = Image::parse(bound.bytes[offset..offset + module.bytes].to_vec()).unwrap();
            let image = image.load(module.base).unwrap();
            assert_eq!(image.exports.len(), Api::all().len());
            for (index, api) in Api::all().iter().enumerate() {
                assert_eq!(
                    Api::find(&module.name, &ImportSymbol::Name(api.name().into())),
                    Some(*api)
                );
                let target = &image
                    .export(&ImportSymbol::Name(api.name().into()))
                    .unwrap()
                    .target;
                if module.name == "kernel32.dll" {
                    assert!(
                        matches!(target, ExportTarget::Address(address) if *address == bound.entries[index].address)
                    );
                } else {
                    assert!(
                        matches!(target, ExportTarget::Forwarder(name) if *name == format!("kernel32.{}", api.name()))
                    );
                }
            }
        }
    }
}
