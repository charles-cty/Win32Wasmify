//! Initial PE thread memory. Guest structure widths are independent of Wasm.

use serde::{Deserialize, Serialize};

use crate::pe::{Architecture, LoadedImage, PeError};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Thread {
    pub base: u64,
    pub last_error: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Module {
    pub base: u64,
    pub entry: Option<u64>,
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
        Self::prepare_modules(std::slice::from_mut(image), base, stack_base, stack_bytes)
    }

    pub fn prepare_modules(
        images: &mut [LoadedImage],
        base: u64,
        stack_base: u64,
        stack_bytes: u32,
    ) -> Result<Self, PeError> {
        let main = images.first().expect("process has a main image");
        let width = main.architecture.pointer_size();
        let image_base = main.base;
        let architecture = main.architecture;
        let peb = 0x2000usize;
        let slots = 0x3000usize;
        let count = images.iter().filter(|image| image.tls.is_some()).count();
        let mut length = 0x4000usize.max(slots + count * width);
        let mut layouts = Vec::new();
        for image in images.iter() {
            assert_eq!(image.architecture, architecture);
            let Some(tls) = &image.tls else {
                layouts.push(None);
                continue;
            };
            let alignment = match (tls.characteristics >> 20) & 15 {
                0 => 16,
                15 => return Err(PeError::Malformed("reserved TLS alignment".into())),
                encoded => 1u64 << (encoded - 1),
            };
            let address = base
                .checked_add(length as u64)
                .and_then(|address| address.checked_add(alignment - 1))
                .map(|address| address & !(alignment - 1))
                .ok_or_else(|| PeError::Malformed("TLS address overflow".into()))?;
            let data = usize::try_from(address - base)
                .map_err(|_| PeError::Limit("TLS offset overflow".into()))?;
            length = data
                .checked_add(tls.template.len())
                .and_then(|length| length.checked_add(tls.zero_fill as usize))
                .ok_or_else(|| PeError::Limit("initial TLS extent overflow".into()))?;
            layouts.push(Some(data));
        }
        if length > 64 * 1024 * 1024 {
            return Err(PeError::Limit(
                "initial thread memory exceeds 64 MiB".into(),
            ));
        }
        let end = base
            .checked_add(length as u64)
            .ok_or_else(|| PeError::Malformed("thread memory address overflow".into()))?;
        if architecture == Architecture::X86 && end > 1u64 << 32 {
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
        pointer(peb + 2 * width, image_base)?;
        let mut slot = 0u32;
        for (image, layout) in images.iter_mut().zip(layouts) {
            let Some(data) = layout else {
                continue;
            };
            let tls = image.tls.as_ref().unwrap();
            let offset = slots + slot as usize * width;
            bytes[offset..offset + width]
                .copy_from_slice(&(base + data as u64).to_le_bytes()[..width]);
            bytes[data..data + tls.template.len()].copy_from_slice(&tls.template);
            let index = usize::try_from(tls.index_address - image.base)
                .map_err(|_| PeError::Malformed("TLS index offset overflow".into()))?;
            image.bytes[index..index + 4].copy_from_slice(&slot.to_le_bytes());
            slot += 1;
        }
        Ok(Self {
            thread: Thread {
                base,
                last_error: base + (13 * width) as u64,
            },
            bytes,
        })
    }
}
