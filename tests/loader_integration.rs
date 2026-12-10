use std::fs;
use std::path::PathBuf;

use win32wasmify::api;
use win32wasmify::loader::{Library, MAIN, Process};
use win32wasmify::modules::{Modules, Target};
use win32wasmify::pe::{ExportTarget, Image, ImportSymbol, PeError};
use win32wasmify::startup::ThreadImage;

fn fixture(name: &str, width: u32, extension: &str) -> Image {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(format!("build/fixtures/{name}{width}.{extension}"));
    Image::parse(fs::read(path).unwrap()).unwrap()
}

fn libraries(width: u32) -> Vec<Library> {
    vec![
        Library {
            name: "BrAnCh.DlL".into(),
            image: fixture("branch", width, "dll"),
            base: None,
        },
        Library {
            name: "leaf".into(),
            image: fixture("leaf", width, "dll"),
            base: None,
        },
    ]
}

#[test]
fn supplied_system_dll_exports_take_precedence_over_the_sdk_catalog() {
    for width in [32, 64] {
        let main = fixture("auto-api", width, "exe");
        let supplied = [Library {
            name: "msvcrt.dll".into(),
            image: fixture("auto-crt", width, "dll"),
            base: None,
        }];
        let base = main.preferred_base.max(0x40000000);
        let mut process = Process::load(&main, base, &supplied, true).unwrap();
        let target = process
            .modules
            .resolve("msvcrt.dll", &ImportSymbol::Name("strlen".into()))
            .unwrap();
        let bound = api::bind_registry(&mut process.modules, 0x30000000, true).unwrap();
        assert!(
            !bound
                .modules
                .iter()
                .any(|module| module.name == "msvcrt.dll")
        );
        assert!(
            bound
                .modules
                .iter()
                .any(|module| module.name == "kernel32.dll")
        );
        let image = &process.modules.images[MAIN];
        let import = image
            .imports
            .iter()
            .find(|import| import.library.eq_ignore_ascii_case("msvcrt.dll"))
            .unwrap();
        let start = import.iat_rva as usize;
        let width = image.architecture.pointer_size();
        assert_eq!(
            &image.bytes[start..start + width],
            &target.to_le_bytes()[..width]
        );
    }
}

#[test]
fn shared_dependencies_relocate_bind_and_receive_distinct_tls_slots() {
    for width in [32, 64] {
        let main = fixture("lifecycle", width, "exe");
        let supplied = libraries(width);
        // Both DLLs request the same preferred range. One must relocate.
        assert_eq!(
            supplied[0].image.preferred_base,
            supplied[1].image.preferred_base
        );
        let base = main.preferred_base;
        let mut process = Process::load(&main, base, &supplied, false).unwrap();
        assert_eq!(process.order, ["leaf.dll", "branch.dll"]);
        assert_eq!(process.modules.images.len(), 3);
        assert!(process.modules.images["leaf.dll"].base != base);
        assert!(process.modules.images["branch.dll"].base != base);
        assert_ne!(
            process.modules.images["leaf.dll"].base,
            process.modules.images["branch.dll"].base
        );
        let bound = api::bind_registry(&mut process.modules, 0x30000000, false).unwrap();
        assert!(bound.entries.is_empty() && bound.bytes.is_empty());
        for image in process.modules.images.values() {
            for import in &image.imports {
                let target = process
                    .modules
                    .resolve(&import.library, &import.symbol)
                    .unwrap();
                let offset = import.iat_rva as usize;
                assert_eq!(
                    &image.bytes[offset..offset + image.architecture.pointer_size()],
                    &target.to_le_bytes()[..image.architecture.pointer_size()]
                );
            }
        }
        let (mut images, entries) = process.into_images();
        assert_eq!(entries.len(), 3);
        let thread =
            ThreadImage::prepare_modules(&mut images, 0x31000000, 0x20000000, 0x10000).unwrap();
        for (index, image) in images.iter().enumerate().skip(1) {
            let tls = image.tls.as_ref().unwrap();
            let offset = (tls.index_address - image.base) as usize;
            assert_eq!(
                u32::from_le_bytes(image.bytes[offset..offset + 4].try_into().unwrap()),
                (index - 1) as u32
            );
            let size = image.architecture.pointer_size();
            let address = thread.bytes[0x3000 + (index - 1) * size..][..size]
                .iter()
                .enumerate()
                .fold(0u64, |value, (index, byte)| {
                    value | (u64::from(*byte) << (index * 8))
                });
            let offset = (address - thread.thread.base) as usize;
            assert_eq!(
                &thread.bytes[offset..offset + tls.template.len()],
                tls.template
            );
            if index == 2 {
                assert_eq!(address % 64, 0);
            }
        }
    }
}

#[test]
fn unresolved_symbols_and_forwarder_cycles_leave_every_iat_unchanged() {
    let main = fixture("lifecycle", 64, "exe");
    let mut process = Process::load(&main, main.preferred_base, &libraries(64), false).unwrap();
    let originals: Vec<_> = process
        .modules
        .images
        .iter()
        .map(|(name, image)| (name.clone(), image.bytes.clone()))
        .collect();
    let import = process.modules.images[MAIN].imports[0].clone();
    process
        .modules
        .images
        .get_mut(MAIN)
        .unwrap()
        .imports
        .push(win32wasmify::pe::Import {
            library: "absent.dll".into(),
            symbol: ImportSymbol::Name("missing".into()),
            ..import
        });
    assert!(matches!(
        api::bind_registry(&mut process.modules, 0x30000000, true),
        Err(PeError::UnresolvedImport { .. })
    ));
    for (name, bytes) in &originals {
        assert_eq!(&process.modules.images[name].bytes, bytes);
    }
    let mut modules = Modules::default();
    let dll = fixture("exports", 64, "dll");
    modules
        .insert("exports", dll.load(dll.preferred_base).unwrap())
        .unwrap();
    assert!(matches!(
        modules.resolve_import("exports", &ImportSymbol::Name("cycle".into()), true),
        Err(PeError::Malformed(_))
    ));
}

#[test]
fn forwarded_exports_can_resolve_to_sdk_services_without_shadowing_supplied_dlls() {
    let dll = fixture("exports", 64, "dll");
    let mut image = dll.load(dll.preferred_base).unwrap();
    image.exports.get_mut(&3).unwrap().target =
        ExportTarget::Forwarder("kernel32.GetLastError".into());
    let mut modules = Modules::default();
    modules.insert("exports", image).unwrap();
    let resolved = modules
        .resolve_import("exports", &ImportSymbol::Name("forwarded".into()), true)
        .unwrap();
    assert!(matches!(
        resolved.target,
        Target::Api(api) if api.name() == "GetLastError"
    ));
    assert_eq!(resolved.modules, ["exports.dll", "exports.dll"]);
    assert!(matches!(
        modules
            .resolve_import("exports", &ImportSymbol::Name("forwarded".into()), false)
            .unwrap()
            .target,
        Target::Api(api) if api.name() == "GetLastError"
    ));
    assert!(matches!(
        modules.resolve("exports", &ImportSymbol::Name("forwarded".into())),
        Err(PeError::UnresolvedImport { .. })
    ));
    let other = fixture("leaf", 64, "dll");
    modules
        .insert(
            "kernel32",
            other.load(dll.preferred_base + 0x200000).unwrap(),
        )
        .unwrap();
    assert!(
        modules
            .resolve_import("kernel32", &ImportSymbol::Name("GetLastError".into()), true)
            .is_err()
    );
}

#[test]
fn missing_wrong_width_duplicate_and_overlapping_dependencies_report_errors() {
    let main = fixture("lifecycle", 64, "exe");
    assert!(matches!(
        Process::load(&main, main.preferred_base, &[], false),
        Err(PeError::UnresolvedImport { .. })
    ));
    assert!(matches!(
        Process::load(&main, main.preferred_base, &libraries(32), false),
        Err(PeError::Unsupported(_))
    ));
    let mut supplied = libraries(64);
    supplied.push(Library {
        name: "LEAF.DLL".into(),
        image: fixture("leaf", 64, "dll"),
        base: None,
    });
    assert!(matches!(
        Process::load(&main, main.preferred_base, &supplied, false),
        Err(PeError::Malformed(_))
    ));
    let mut supplied = libraries(64);
    supplied[0].base = Some(main.preferred_base);
    assert!(matches!(
        Process::load(&main, main.preferred_base, &supplied, false),
        Err(PeError::Malformed(_))
    ));
}

#[test]
fn native_pe32_dlls_avoid_the_reserved_wasm_allocation_range() {
    let main = fixture("lifecycle", 32, "exe");
    let supplied = libraries(32);
    assert!(
        supplied
            .iter()
            .any(|library| library.image.preferred_base < 0x10010000)
    );
    let process = Process::load(&main, 0x40000000, &supplied, true).unwrap();
    for image in process.modules.images.values() {
        assert!(image.base >= 0x10010000);
        assert!(image.base + image.bytes.len() as u64 <= 1u64 << 32);
    }
    assert!(matches!(
        Process::load(&main, main.preferred_base, &supplied, true),
        Err(PeError::Unsupported(_))
    ));
    let mut supplied = libraries(32);
    supplied[0].base = Some(0x10000000);
    assert!(matches!(
        Process::load(&main, 0x40000000, &supplied, true),
        Err(PeError::Unsupported(_))
    ));
}

#[test]
fn export_forwarding_depth_has_an_exact_resource_boundary() {
    for length in [256u32, 257] {
        let dll = fixture("leaf", 64, "dll");
        let mut image = dll.load(dll.preferred_base).unwrap();
        let address = image.entry;
        image.exports.clear();
        for index in 0..length {
            image.exports.insert(
                index,
                win32wasmify::pe::Export {
                    names: vec![format!("step{index}")],
                    ordinal: index,
                    target: if index + 1 == length {
                        ExportTarget::Address(address)
                    } else {
                        ExportTarget::Forwarder(format!("leaf.step{}", index + 1))
                    },
                },
            );
        }
        let mut modules = Modules::default();
        modules.insert("leaf", image).unwrap();
        let result = modules.resolve("leaf", &ImportSymbol::Name("step0".into()));
        if length == 256 {
            assert_eq!(result.unwrap(), address);
        } else {
            assert!(matches!(result, Err(PeError::Limit(_))));
        }
    }
}

#[test]
fn api_set_contracts_use_schema_hosts_and_preserve_supplied_images() {
    for width in [32, 64] {
        let architecture = if width == 32 {
            win32wasmify::pe::Architecture::X86
        } else {
            win32wasmify::pe::Architecture::X64
        };
        let symbol = ImportSymbol::Name("RaiseException".into());
        let host = api::Api::find(architecture, "kernelbase.dll", &symbol).unwrap();
        for name in [
            "api-ms-win-core-errorhandling-l1-1-0.dll",
            "API-MS-WIN-CORE-ERRORHANDLING-L1-1-3",
            "api-ms-win-core-errorhandling-l1-1-9.dll",
        ] {
            assert_eq!(api::Api::find(architecture, name, &symbol), Some(host));
        }
        assert!(
            api::Api::find(
                architecture,
                "api-ms-win-core-errorhandling-l7-1-0.dll",
                &symbol
            )
            .is_none()
        );
        let dll = fixture("exports", width, "dll");
        let mut modules = Modules::default();
        modules
            .insert("kernelbase.dll", dll.load(dll.preferred_base).unwrap())
            .unwrap();
        let symbol = ImportSymbol::Name("named".into());
        let expected = modules.resolve("kernelbase.dll", &symbol).unwrap();
        let contract = "api-ms-win-core-errorhandling-l1-1-0.dll";
        assert_eq!(modules.resolve(contract, &symbol).unwrap(), expected);
        let second_base = dll.preferred_base + 0x100000;
        modules
            .insert(contract, dll.load(second_base).unwrap())
            .unwrap();
        assert_eq!(
            modules.resolve(contract, &symbol).unwrap(),
            expected + 0x100000
        );
    }
}
