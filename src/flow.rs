//! Sorted dispatch records. One binary lookup selects both the unit and its payload.
use std::collections::BTreeMap;
use std::io::{self, Write};

/// Encode the little-endian records consumed by runtime/flow.zig. The next
/// index is one-based so that zero can terminate a region at any address.
pub fn write_index(
    mut output: impl Write,
    owners: &BTreeMap<u64, (u32, u32)>,
    groups: &[Vec<u64>],
) -> io::Result<()> {
    let indices: BTreeMap<_, _> = owners.keys().enumerate().map(|(i, &pc)| (pc, i)).collect();
    let mut next = vec![0u32; owners.len()];
    for pair in groups.iter().flat_map(|group| group.windows(2)) {
        next[indices[&pair[0]]] = u32::try_from(indices[&pair[1]] + 1)
            .map_err(|_| io::Error::other("Dispatch index exceeds 32 bits"))?;
    }
    for ((pc, (unit, offset)), successor) in owners.iter().zip(next) {
        output.write_all(&pc.to_le_bytes())?;
        output.write_all(&unit.to_le_bytes())?;
        output.write_all(&successor.to_le_bytes())?;
        output.write_all(&offset.to_le_bytes())?;
    }
    Ok(())
}
