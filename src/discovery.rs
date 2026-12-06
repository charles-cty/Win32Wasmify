//! Bounded instruction-address suggestions. Sail owns decoding and execution.
use std::collections::BTreeSet;

use iced_x86::{Decoder, DecoderOptions};

use crate::pe::{Architecture, LoadedImage};

pub fn candidates(image: &LoadedImage) -> BTreeSet<u64> {
    let bitness = match image.architecture {
        Architecture::X86 => 32,
        Architecture::X64 => 64,
    };
    let mut candidates = BTreeSet::new();
    let mut remaining = 1024 * 1024;
    for (range, permissions) in &image.protections {
        if !permissions.execute || remaining == 0 || candidates.len() >= 4096 {
            continue;
        }
        let bytes = &image.bytes[range.start as usize..range.end as usize];
        let bytes = &bytes[..bytes.len().min(remaining)];
        remaining -= bytes.len();
        // Executable PE pages include zero padding. Omitting these suggestions
        // keeps model work bounded; runtime dispatch still accepts every byte.
        let Some(last) = bytes.iter().rposition(|byte| *byte != 0) else {
            continue;
        };
        let bytes = &bytes[..bytes.len().min(last.saturating_add(16))];
        let mut decoder = Decoder::with_ip(
            bitness,
            bytes,
            image.base + u64::from(range.start),
            DecoderOptions::NONE,
        );
        while decoder.can_decode() && candidates.len() < 4096 {
            let instruction = decoder.decode();
            if !instruction.is_invalid() {
                candidates.insert(instruction.ip());
            }
        }
    }
    candidates
}
