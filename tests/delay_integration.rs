use std::fs;
use std::path::PathBuf;

use win32wasmify::api;
use win32wasmify::loader::{Library, MAIN, Process};
use win32wasmify::pe::{Image, ImportSymbol, Limits, PeError};

fn fixture(name: &str, width: u32, extension: &str) -> Vec<u8> {
    fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("build/fixtures/{name}{width}.{extension}")),
    )
    .unwrap()
}

fn file_offset(image: &Image, rva: u32) -> usize {
    if rva < image.headers_size {
        return rva as usize;
    }
    let section = image
        .sections
        .iter()
        .find(|section| rva >= section.rva && rva - section.rva < section.file_size)
        .unwrap();
    (section.file_offset + rva - section.rva) as usize
}

#[test]
fn delayed_dependencies_stay_unloaded_and_iats_stay_unbound() {
    for width in [32, 64] {
        let main = Image::parse(fixture("delay", width, "exe")).unwrap();
        let library = Library {
            name: "delay-target.dll".into(),
            image: Image::parse(fixture("delay-target", width, "dll")).unwrap(),
            base: None,
        };
        let base = main.preferred_base.max(0x40000000);
        let original = main.load(base).unwrap();
        assert_eq!(original.delay_imports.len(), 2);
        let named = original
            .delay_imports
            .iter()
            .flat_map(|descriptor| &descriptor.imports)
            .any(|import| import.symbol == ImportSymbol::Name("named".into()));
        let ordinal = original
            .delay_imports
            .iter()
            .flat_map(|descriptor| &descriptor.imports)
            .any(|import| import.symbol == ImportSymbol::Ordinal(7));
        assert!(named && ordinal);
        let mut process = Process::load(&main, base, &[library], true).unwrap();
        assert_eq!(process.modules.images.len(), 1);
        assert!(process.order.is_empty());
        api::bind_registry(&mut process.modules, 0x30000000, true).unwrap();
        let bound = &process.modules.images[MAIN];
        for descriptor in &bound.delay_imports {
            let width = main.architecture.pointer_size();
            let module = descriptor.module_handle_rva as usize;
            assert_eq!(&bound.bytes[module..module + width], &[0; 8][..width]);
            for import in &descriptor.imports {
                let start = import.iat_rva as usize;
                assert_eq!(
                    &bound.bytes[start..start + width],
                    &original.bytes[start..start + width]
                );
            }
        }
    }
}

#[test]
fn delay_directory_and_thunk_bounds_reject_malformed_images() {
    for width in [32, 64] {
        let bytes = fixture("delay", width, "exe");
        let image = Image::parse(bytes.clone()).unwrap();
        let descriptor = file_offset(&image, image.directory(13).rva);
        for (field, value) in [
            (0, 2),
            (4, 0),
            (8, image.image_size - 1),
            (12, image.image_size - 1),
            (16, image.image_size - 1),
            (20, image.image_size - 1),
            (24, image.image_size - 1),
        ] {
            let mut altered = bytes.clone();
            altered[descriptor + field..descriptor + field + 4]
                .copy_from_slice(&value.to_le_bytes());
            let result = Image::parse(altered).unwrap().load(image.preferred_base);
            assert!(
                matches!(result, Err(PeError::Malformed(_))),
                "PE{width} field {field}"
            );
        }
        let limited = image.load_with_limits(
            image.preferred_base,
            Limits {
                table_entries: 1,
                ..Limits::default()
            },
        );
        assert!(matches!(limited, Err(PeError::Limit(_))));
        let mut altered = bytes.clone();
        let lookup =
            u32::from_le_bytes(bytes[descriptor + 16..descriptor + 20].try_into().unwrap());
        let thunk = file_offset(&image, lookup);
        let reserved = if width == 64 {
            (1u64 << 63) | (1 << 20) | 7
        } else {
            (1u64 << 31) | (1 << 20) | 7
        };
        let pointer_bytes = image.architecture.pointer_size();
        altered[thunk..thunk + pointer_bytes]
            .copy_from_slice(&reserved.to_le_bytes()[..pointer_bytes]);
        assert!(matches!(
            Image::parse(altered).unwrap().load(image.preferred_base),
            Err(PeError::Malformed(_))
        ));
    }
}

#[test]
fn legacy_va_delay_tables_are_distinct_from_rva_tables() {
    let mut bytes = fixture("delay", 32, "exe");
    let image = Image::parse(bytes.clone()).unwrap();
    let loaded = image.load(image.preferred_base).unwrap();
    for descriptor in &loaded.delay_imports {
        let offset = file_offset(&image, descriptor.descriptor_rva);
        bytes[offset..offset + 4].fill(0);
        for field in 1..=6 {
            let location = offset + field * 4;
            let rva = u32::from_le_bytes(bytes[location..location + 4].try_into().unwrap());
            if rva != 0 {
                bytes[location..location + 4]
                    .copy_from_slice(&(rva + image.preferred_base as u32).to_le_bytes());
            }
        }
        let lookup = u32::from_le_bytes(
            fixture("delay", 32, "exe")[offset + 16..offset + 20]
                .try_into()
                .unwrap(),
        );
        for index in 0..descriptor.imports.len() {
            let slot = file_offset(&image, lookup + index as u32 * 4);
            let value = u32::from_le_bytes(bytes[slot..slot + 4].try_into().unwrap());
            if value & 0x80000000 == 0 {
                bytes[slot..slot + 4]
                    .copy_from_slice(&(value + image.preferred_base as u32).to_le_bytes());
            }
        }
    }
    let legacy = Image::parse(bytes)
        .unwrap()
        .load(image.preferred_base)
        .unwrap();
    let symbols = |image: &win32wasmify::pe::LoadedImage| {
        image
            .delay_imports
            .iter()
            .flat_map(|descriptor| {
                descriptor
                    .imports
                    .iter()
                    .map(|import| (import.library.clone(), import.symbol.clone()))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(symbols(&legacy), symbols(&loaded));
}
