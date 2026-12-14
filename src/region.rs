//! Select direct calls only. The decoder never supplies executable semantics.
use crate::{stage, translate};
use iced_x86::{Decoder, DecoderOptions, FlowControl, InstructionInfoFactory, Mnemonic};
use std::collections::BTreeMap;

fn candidate(pc: u64, bits: u32, bytes: &BTreeMap<u64, u8>, memory: bool) -> Option<(u64, bool)> {
    let prefix: Vec<_> = (0..15)
        .map_while(|n| bytes.get(&pc.checked_add(n)?).copied())
        .collect();
    let i = Decoder::with_ip(bits, &prefix, pc, DecoderOptions::NONE).decode();
    if i.is_invalid()
        || i.has_lock_prefix()
        || i.has_rep_prefix()
        || i.has_repne_prefix()
        || (pc ^ pc.checked_add(i.len() as u64 - 1)?) >= 4096
    {
        return None;
    }
    let last = i.flow_control() == FlowControl::ConditionalBranch;
    if !last
        && !matches!(
            i.mnemonic(),
            Mnemonic::Mov
                | Mnemonic::Add
                | Mnemonic::Sub
                | Mnemonic::Xor
                | Mnemonic::Or
                | Mnemonic::And
                | Mnemonic::Cmp
                | Mnemonic::Test
                | Mnemonic::Dec
                | Mnemonic::Inc
                | Mnemonic::Nop
        )
    {
        return None;
    }
    if !memory
        && !InstructionInfoFactory::new()
            .info(&i)
            .used_memory()
            .is_empty()
    {
        return None;
    }
    Some((i.next_ip(), last))
}

pub fn private(e: &stage::Entry, bits: u32, memory: bool) -> bool {
    candidate(e.address, bits, &e.code, memory).is_some()
}

// A model may leave immediate fetches dynamic. Restrict these private
// candidates to their complete original bytes without removing dynamic reads.
pub fn guard(site: &mut translate::Entry, e: &stage::Entry, bits: u32, memory: bool) {
    if let Some((next, _)) =
        candidate(e.address, bits, &e.code, memory).filter(|(next, _)| *next > e.address)
    {
        site.fetches
            .extend(e.code.range(e.address..next).map(|(&a, &b)| (a, b)));
    }
}

pub fn plan(
    entries: &BTreeMap<u64, translate::Entry>,
    bits: u32,
    memory: bool,
) -> BTreeMap<u64, Vec<u64>> {
    let mut regions = BTreeMap::new();
    let mut covered = std::collections::BTreeSet::new();
    for &start in entries.keys() {
        if covered.contains(&start) {
            continue;
        }
        let mut pcs = vec![];
        let mut pc = start;
        while pcs.len() < 8 && pc >> 12 == start >> 12 {
            let Some(e) = entries.get(&pc) else { break };
            if e.template.is_some() {
                break;
            }
            let Some((next, last)) = candidate(pc, bits, &e.fetches, memory) else {
                break;
            };
            pcs.push(pc);
            if last || next <= pc {
                break;
            }
            pc = next;
        }
        if pcs.len() > 1 {
            covered.extend(pcs.iter().copied());
            regions.insert(start, pcs);
        }
    }
    regions
}
