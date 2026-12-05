//! RVA-based discovery and grouping suggestions. They never restrict dispatch.
use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hints {
    #[serde(default)]
    pub entries: BTreeSet<u32>,
    #[serde(default)]
    pub regions: Vec<Vec<u32>>,
}

#[derive(Debug)]
pub struct HintError(pub String);
impl fmt::Display for HintError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid flow hints: {}", self.0)
    }
}
impl std::error::Error for HintError {}

impl Hints {
    pub fn validate(&self) -> Result<(), HintError> {
        let mut seen = BTreeSet::new();
        for region in &self.regions {
            if region.is_empty() || region.len() > 256 {
                return Err(HintError(
                    "each region must contain between 1 and 256 entries".into(),
                ));
            }
            for address in region {
                if !seen.insert(*address) {
                    return Err(HintError(format!(
                        "RVA {address:#x} belongs to more than one region entry"
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn addresses(&self, base: u64) -> impl Iterator<Item = u64> + '_ {
        self.entries
            .iter()
            .chain(self.regions.iter().flatten())
            .filter_map(move |rva| base.checked_add(u64::from(*rva)))
    }

    pub fn groups(
        &self,
        base: u64,
        known: impl Iterator<Item = u64>,
    ) -> Result<Vec<Vec<u64>>, HintError> {
        self.validate()?;
        let mut remaining: BTreeSet<_> = known.collect();
        let mut result = Vec::new();
        for region in &self.regions {
            let group: Vec<_> = region
                .iter()
                .map(|rva| {
                    base.checked_add(u64::from(*rva))
                        .ok_or_else(|| HintError("region address exceeds 64 bits".into()))
                })
                .collect::<Result<_, _>>()?;
            for address in &group {
                remaining.remove(address);
            }
            result.push(group);
        }
        let remaining: Vec<_> = remaining.into_iter().collect();
        result.extend(remaining.chunks(32).map(<[u64]>::to_vec));
        Ok(result)
    }
}
