//! Guest PE identities for module lookup and the supported SDK export catalog.
use serde::Serialize;

use crate::api::{Api, Bound};
use crate::pe::{Architecture, PeError};

#[derive(Clone, Debug, Serialize)]
pub struct Module {
    pub name: String,
    pub base: u64,
    pub bytes: usize,
    pub sdk: bool,
}

pub fn sdk(architecture: Architecture, base: u64, apis: &[Api]) -> Result<Bound, PeError> {
    let end = base
        .checked_add(0x6000)
        .ok_or_else(|| PeError::Malformed("SDK module extent overflow".into()))?;
    if architecture == Architecture::X86 && end > 1u64 << 32 {
        return Err(PeError::Unsupported("PE32 SDK modules above 4 GiB".into()));
    }
    let mut bound = crate::api::table(architecture, apis, base + 0x1000)?;
    let mut bytes = image(architecture, base, "kernel32.dll", apis, false);
    bytes[0x1000..0x1000 + bound.bytes.len()].copy_from_slice(&bound.bytes);
    bytes.extend(image(
        architecture,
        base + 0x3000,
        "kernelbase.dll",
        apis,
        true,
    ));
    bound.base = base;
    bound.bytes = bytes;
    bound.modules = vec![
        Module {
            name: "kernel32.dll".into(),
            base,
            bytes: 0x3000,
            sdk: true,
        },
        Module {
            name: "kernelbase.dll".into(),
            base: base + 0x3000,
            bytes: 0x3000,
            sdk: true,
        },
    ];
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
    apis: &[Api],
    forward: bool,
) -> Vec<u8> {
    let mut bytes = vec![0; 0x2000];
    word(&mut bytes, 0, 0x5a4d);
    dword(&mut bytes, 0x3c, 0x80);
    dword(&mut bytes, 0x80, 0x4550);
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
    dword(&mut bytes, optional + 56, 0x3000);
    dword(&mut bytes, optional + 60, 0x200);
    word(&mut bytes, optional + 68, 3);
    let sections = optional + size as usize;
    for (index, (name, rva, flags)) in [
        (b".text".as_slice(), 0x1000, 0x60000020),
        (b".edata".as_slice(), 0x2000, 0x40000040),
    ]
    .iter()
    .enumerate()
    {
        let offset = sections + index * 40;
        bytes[offset..offset + name.len()].copy_from_slice(name);
        dword(&mut bytes, offset + 8, 0x1000);
        dword(&mut bytes, offset + 12, *rva);
        dword(&mut bytes, offset + 16, 0x1000);
        dword(&mut bytes, offset + 20, *rva);
        dword(&mut bytes, offset + 36, *flags);
    }
    let count = apis.len();
    bytes.resize(0x2000 + 40 + count * 10, 0);
    let module_name = text(&mut bytes, name);
    dword(&mut bytes, 0x2000 + 12, module_name);
    dword(&mut bytes, 0x2000 + 16, 1);
    dword(&mut bytes, 0x2000 + 20, count as u32);
    dword(&mut bytes, 0x2000 + 24, count as u32);
    dword(&mut bytes, 0x2000 + 28, 0x2028);
    dword(&mut bytes, 0x2000 + 32, 0x2028 + count as u32 * 4);
    dword(&mut bytes, 0x2000 + 36, 0x2028 + count as u32 * 8);
    let mut names: Vec<_> = apis.iter().enumerate().collect();
    names.sort_by_key(|(_, api)| api.name());
    for (name_index, (function_index, api)) in names.into_iter().enumerate() {
        let name = text(&mut bytes, api.name());
        dword(&mut bytes, 0x2028 + count * 4 + name_index * 4, name);
        word(
            &mut bytes,
            0x2028 + count * 8 + name_index * 2,
            function_index as u16,
        );
        let target = if forward {
            let mut name = String::from("kernel32.");
            name.push_str(api.name());
            text(&mut bytes, &name)
        } else {
            0x1000 + function_index as u32 * 16
        };
        dword(&mut bytes, 0x2028 + function_index * 4, target);
    }
    dword(&mut bytes, directories, 0x2000);
    let export_bytes = bytes.len() as u32 - 0x2000;
    dword(&mut bytes, directories + 4, export_bytes);
    assert!(bytes.len() <= 0x3000);
    bytes.resize(0x3000, 0);
    bytes
}
