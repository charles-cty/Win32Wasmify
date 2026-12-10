//! Synthetic PE module identities built from the SDK's public export metadata.
use serde::Serialize;

use crate::api::{Api, Bound, ExportName};
use crate::pe::{Architecture, PeError};

#[derive(Clone, Debug, Serialize)]
pub struct Module {
    pub name: String,
    pub base: u64,
    pub bytes: usize,
    pub sdk: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Alias {
    pub contract: String,
    pub host: String,
}

pub fn sdk(
    architecture: Architecture,
    base: u64,
    apis: &[Api],
    supplied: &std::collections::BTreeSet<String>,
) -> Result<Bound, PeError> {
    let mut bound = Bound {
        base,
        bytes: vec![],
        entries: vec![],
        modules: vec![],
        static_apis: apis.iter().copied().collect(),
    };
    for library in &crate::api::catalog().libraries {
        if supplied.contains(library) {
            continue;
        }
        let exports: Vec<_> = apis
            .iter()
            .flat_map(|api| {
                api.bindings()
                    .iter()
                    .filter(|binding| binding.library == *library && binding.supports(architecture))
                    .map(|binding| (*api, binding))
            })
            .collect();
        if exports.is_empty() {
            continue;
        }
        let module_base = base
            .checked_add(bound.bytes.len() as u64)
            .ok_or_else(|| PeError::Limit("SDK module address overflow".into()))?;
        let selected: Vec<_> = exports.iter().map(|(api, _)| *api).collect();
        let entries = crate::api::table(architecture, &selected, module_base + 0x1000)?;
        let image = image(architecture, module_base, library, &exports, &entries.bytes)?;
        let end = module_base
            .checked_add(image.len() as u64)
            .ok_or_else(|| PeError::Limit("SDK image extent overflow".into()))?;
        if architecture == Architecture::X86 && end > 1u64 << 32 {
            return Err(PeError::Unsupported("PE32 SDK modules above 4 GiB".into()));
        }
        bound.modules.push(Module {
            name: library.clone(),
            base: module_base,
            bytes: image.len(),
            sdk: true,
        });
        bound.bytes.extend(image);
        bound.entries.extend(entries.entries);
    }
    Ok(bound)
}

fn word(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}
fn dword(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
fn text(bytes: &mut Vec<u8>, value: &str) -> u32 {
    let offset = bytes.len() as u32;
    bytes.extend_from_slice(value.as_bytes());
    bytes.push(0);
    offset
}

fn image(
    architecture: Architecture,
    base: u64,
    name: &str,
    exports: &[(Api, &ExportName)],
    code: &[u8],
) -> Result<Vec<u8>, PeError> {
    let data = 0x1000 + code.len();
    let first = exports.iter().map(|(_, e)| e.ordinal).min().unwrap();
    let last = exports.iter().map(|(_, e)| e.ordinal).max().unwrap();
    let functions = usize::from(last - first) + 1;
    let count = exports.len();
    let eat = data + 40;
    let names = eat + functions * 4;
    let ordinals = names + count * 4;
    let mut bytes = vec![0; ordinals + count * 2];
    bytes[0x1000..data].copy_from_slice(code);
    bytes[0..2].copy_from_slice(b"MZ");
    dword(&mut bytes, 0x3c, 0x80);
    bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
    word(
        &mut bytes,
        0x84,
        if architecture == Architecture::X86 {
            0x14c
        } else {
            0x8664
        },
    );
    word(&mut bytes, 0x86, 2);
    let optional = 0x98;
    let size = if architecture == Architecture::X86 {
        0xe0
    } else {
        0xf0
    };
    word(&mut bytes, 0x94, size);
    word(&mut bytes, 0x96, 0x2003);
    word(
        &mut bytes,
        optional,
        if architecture == Architecture::X86 {
            0x10b
        } else {
            0x20b
        },
    );
    let directories = if architecture == Architecture::X86 {
        dword(&mut bytes, optional + 28, base as u32);
        dword(&mut bytes, optional + 92, 16);
        optional + 96
    } else {
        bytes[optional + 24..optional + 32].copy_from_slice(&base.to_le_bytes());
        dword(&mut bytes, optional + 108, 16);
        optional + 112
    };
    dword(&mut bytes, optional + 32, 0x1000);
    dword(&mut bytes, optional + 36, 0x200);
    dword(&mut bytes, optional + 60, 0x1000);
    word(&mut bytes, optional + 68, 3);
    let module_name = text(&mut bytes, name);
    dword(&mut bytes, data + 12, module_name);
    dword(&mut bytes, data + 16, u32::from(first));
    dword(&mut bytes, data + 20, functions as u32);
    dword(&mut bytes, data + 24, count as u32);
    dword(&mut bytes, data + 28, eat as u32);
    dword(&mut bytes, data + 32, names as u32);
    dword(&mut bytes, data + 36, ordinals as u32);
    let mut sorted: Vec<_> = exports.iter().enumerate().collect();
    sorted.sort_by_key(|(_, (_, binding))| &binding.name);
    for (name_index, (function_index, (_, binding))) in sorted.into_iter().enumerate() {
        let offset = usize::from(binding.ordinal - first);
        if bytes[eat + offset * 4..eat + offset * 4 + 4] != [0; 4] {
            return Err(PeError::Malformed(format!(
                "duplicate SDK ordinal {} in {name}",
                binding.ordinal
            )));
        }
        let name = text(&mut bytes, &binding.name);
        dword(&mut bytes, names + name_index * 4, name);
        word(&mut bytes, ordinals + name_index * 2, offset as u16);
        dword(
            &mut bytes,
            eat + offset * 4,
            0x1000 + function_index as u32 * 16,
        );
    }
    dword(&mut bytes, directories, data as u32);
    let export_bytes = bytes.len() - data;
    dword(&mut bytes, directories + 4, export_bytes as u32);
    let length = bytes
        .len()
        .checked_add(0xfff)
        .map(|length| length & !0xfff)
        .ok_or_else(|| PeError::Limit("SDK export image overflow".into()))?;
    bytes.resize(length, 0);
    dword(&mut bytes, optional + 56, length as u32);
    let sections = optional + usize::from(size);
    for (index, (name, rva, length, flags)) in [
        (b".text".as_slice(), 0x1000, code.len(), 0x60000020),
        (b".edata".as_slice(), data, length - data, 0x40000040),
    ]
    .iter()
    .enumerate()
    {
        let offset = sections + index * 40;
        bytes[offset..offset + name.len()].copy_from_slice(name);
        dword(&mut bytes, offset + 8, *length as u32);
        dword(&mut bytes, offset + 12, *rva as u32);
        dword(&mut bytes, offset + 16, *length as u32);
        dword(&mut bytes, offset + 20, *rva as u32);
        dword(&mut bytes, offset + 36, *flags);
    }
    Ok(bytes)
}
