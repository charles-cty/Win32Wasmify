//! Follow direct control flow as a source of suggestions. Sail remains the
//! authority for both decoding and execution, including overlapping streams.
use std::collections::{BTreeSet, VecDeque};

use iced_x86::{Decoder, DecoderOptions, FlowControl, OpKind};

use crate::pe::{Architecture, LoadedImage};

pub(crate) struct Candidates<'a> {
    images: &'a [LoadedImage],
    pending: VecDeque<u64>,
    seen: BTreeSet<u64>,
}

impl<'a> Candidates<'a> {
    pub fn new(images: &'a [LoadedImage], seeds: impl IntoIterator<Item = u64>) -> Self {
        Self {
            images,
            pending: seeds.into_iter().collect(),
            seen: BTreeSet::new(),
        }
    }

    fn follow(&mut self, address: u64) -> bool {
        let Some((image, offset)) = self.images.iter().find_map(|image| {
            let offset = usize::try_from(address.checked_sub(image.base)?).ok()?;
            (offset < image.bytes.len()).then_some((image, offset))
        }) else {
            return false;
        };
        let Some((range, _)) = image
            .protections
            .iter()
            .find(|(range, permissions)| permissions.execute && range.contains(&(offset as u32)))
        else {
            return false;
        };
        let bitness = match image.architecture {
            Architecture::X86 => 32,
            Architecture::X64 => 64,
        };
        let bytes = &image.bytes[offset..(range.end as usize).min(offset + 15)];
        if bytes.iter().all(|byte| *byte == 0) {
            return false;
        }
        let instruction = Decoder::with_ip(bitness, bytes, address, DecoderOptions::NONE).decode();
        if instruction.is_invalid() {
            return false;
        }
        match instruction.flow_control() {
            FlowControl::Next
            | FlowControl::IndirectCall
            | FlowControl::Call
            | FlowControl::ConditionalBranch => {
                self.pending.push_back(instruction.next_ip());
            }
            _ => {}
        }
        if matches!(
            instruction.op0_kind(),
            OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
        ) {
            self.pending.push_back(instruction.near_branch_target());
        }
        true
    }
}

impl Iterator for Candidates<'_> {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        while let Some(pc) = self.pending.pop_front() {
            if self.seen.insert(pc) && self.follow(pc) {
                return Some(pc);
            }
        }
        None
    }
}

pub fn candidates(image: &LoadedImage) -> BTreeSet<u64> {
    Candidates::new(std::slice::from_ref(image), [image.entry])
        .take(crate::aot::Budget::default().entries)
        .collect()
}
