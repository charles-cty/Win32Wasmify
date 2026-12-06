//! Initial PE thread memory. Guest structure widths are independent of Wasm.

use serde::{Deserialize, Serialize};

use crate::pe::{Architecture, LoadedImage, PeError};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Thread {
    pub base: u64,
    pub last_error: u64,
    pub tls_directory: Option<u64>,
}

pub struct ThreadImage {
    pub thread: Thread,
    pub bytes: Vec<u8>,
}

impl ThreadImage {
    pub fn prepare(
        image: &mut LoadedImage,
        base: u64,
        stack_base: u64,
        stack_bytes: u32,
    ) -> Result<Self, PeError> {
        let width = image.architecture.pointer_size();
        let peb = 0x2000usize;
        let slots = 0x3000usize;
        let alignment = match image
            .tls
            .as_ref()
            .map_or(0, |tls| (tls.characteristics >> 20) & 15)
        {
            0 => 16,
            15 => return Err(PeError::Malformed("reserved TLS alignment".into())),
            encoded => 1u64 << (encoded - 1),
        };
        let data_address = base
            .checked_add(0x4000)
            .and_then(|address| address.checked_add(alignment - 1))
            .map(|address| address & !(alignment - 1))
            .ok_or_else(|| PeError::Malformed("TLS address overflow".into()))?;
        let data = usize::try_from(data_address - base)
            .map_err(|_| PeError::Limit("TLS offset overflow".into()))?;
        let mut length = data;
        if let Some(tls) = &image.tls {
            length = length
                .checked_add(tls.template.len())
                .and_then(|length| length.checked_add(tls.zero_fill as usize))
                .ok_or_else(|| PeError::Limit("initial TLS extent overflow".into()))?;
        }
        if length > 64 * 1024 * 1024 {
            return Err(PeError::Limit(
                "initial thread memory exceeds 64 MiB".into(),
            ));
        }
        let end = base
            .checked_add(length as u64)
            .ok_or_else(|| PeError::Malformed("thread memory address overflow".into()))?;
        if image.architecture == Architecture::X86 && end > 1u64 << 32 {
            return Err(PeError::Unsupported(
                "PE32 thread memory above 4 GiB".into(),
            ));
        }
        let mut bytes = vec![0; length];
        let mut pointer = |offset: usize, value: u64| -> Result<(), PeError> {
            if width == 4 && value > u64::from(u32::MAX) {
                return Err(PeError::Unsupported(
                    "PE32 startup pointer above 4 GiB".into(),
                ));
            }
            bytes[offset..offset + width].copy_from_slice(&value.to_le_bytes()[..width]);
            Ok(())
        };
        pointer(
            0,
            if width == 4 {
                u64::from(u32::MAX)
            } else {
                u64::MAX
            },
        )?;
        pointer(
            width,
            stack_base
                .checked_add(u64::from(stack_bytes))
                .ok_or_else(|| PeError::Malformed("stack extent overflow".into()))?,
        )?;
        pointer(2 * width, stack_base)?;
        pointer(6 * width, base)?;
        // Standard execution uses deterministic identities. The native launcher
        // replaces them with WANI's process and thread identifiers.
        pointer(8 * width, 1)?;
        pointer(9 * width, 1)?;
        pointer(11 * width, base + slots as u64)?;
        pointer(12 * width, base + peb as u64)?;
        pointer(peb + 2 * width, image.base)?;
        if let Some(tls) = &image.tls {
            pointer(slots, base + data as u64)?;
            bytes[data..data + tls.template.len()].copy_from_slice(&tls.template);
            let index = usize::try_from(tls.index_address - image.base)
                .map_err(|_| PeError::Malformed("TLS index offset overflow".into()))?;
            image.bytes[index..index + 4].copy_from_slice(&0u32.to_le_bytes());
        }
        Ok(Self {
            thread: Thread {
                base,
                last_error: base + (13 * width) as u64,
                tls_directory: image.tls.as_ref().map(|tls| tls.directory_address),
            },
            bytes,
        })
    }
}
