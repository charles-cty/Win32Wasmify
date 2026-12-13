//! Software guest memory for model evaluation and differential validation.
//! Mapping aliases share backing bytes and their modification generation.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    pub read: bool,
    pub write: bool,
    pub execute: bool,
}

impl Permissions {
    pub const READ_WRITE: Self = Self {
        read: true,
        write: true,
        execute: false,
    };
    pub const READ_EXECUTE: Self = Self {
        read: true,
        write: false,
        execute: true,
    };
    pub const NONE: Self = Self {
        read: false,
        write: false,
        execute: false,
    };
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    Read,
    Write,
    Execute,
}

impl fmt::Display for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Execute => "execute",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryError {
    InvalidMapping(String),
    Unmapped {
        address: u64,
        completed: usize,
    },
    Protection {
        address: u64,
        access: Access,
        completed: usize,
    },
    AddressOverflow {
        address: u64,
        completed: usize,
    },
}

impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMapping(message) => f.write_str(message),
            Self::Unmapped { address, completed } => {
                write!(f, "unmapped address {address:#x} after {completed} bytes")
            }
            Self::Protection {
                address,
                access,
                completed,
            } => write!(
                f,
                "{} protection at {address:#x} after {completed} bytes",
                access
            ),
            Self::AddressOverflow { address, completed } => write!(
                f,
                "address overflow at {address:#x} after {completed} bytes"
            ),
        }
    }
}

impl std::error::Error for MemoryError {}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryEvent {
    Read {
        address: u64,
        bytes: Vec<u8>,
        access: Access,
    },
    AnnounceWrite {
        address: u64,
        length: usize,
    },
    Write {
        address: u64,
        bytes: Vec<u8>,
    },
}

#[derive(Clone, Debug)]
struct Backing {
    bytes: Arc<Vec<u8>>,
    generation: u64,
}

#[derive(Clone, Debug)]
struct Mapping {
    end: u64,
    backing: usize,
    offset: usize,
    permissions: Permissions,
}

#[derive(Clone, Debug, Default)]
pub struct Memory {
    backings: Vec<Backing>,
    mappings: BTreeMap<u64, Mapping>,
    pub events: Vec<MemoryEvent>,
}

impl Memory {
    pub fn map(
        &mut self,
        address: u64,
        bytes: Vec<u8>,
        permissions: Permissions,
    ) -> Result<(), MemoryError> {
        let end = self.check_mapping(address, bytes.len())?;
        let backing = self.backings.len();
        self.backings.push(Backing {
            bytes: Arc::new(bytes),
            generation: 0,
        });
        self.mappings.insert(
            address,
            Mapping {
                end,
                backing,
                offset: 0,
                permissions,
            },
        );
        Ok(())
    }

    pub fn alias(
        &mut self,
        address: u64,
        source: u64,
        length: usize,
        permissions: Permissions,
    ) -> Result<(), MemoryError> {
        let end = self.check_mapping(address, length)?;
        let (start, mapping) = self.mapping(source).ok_or(MemoryError::Unmapped {
            address: source,
            completed: 0,
        })?;
        let source_end = source
            .checked_add(length as u64)
            .ok_or(MemoryError::AddressOverflow {
                address: source,
                completed: 0,
            })?;
        if source_end > mapping.end {
            return Err(MemoryError::InvalidMapping(
                "alias must name a range in one backing mapping".into(),
            ));
        }
        let mapping = Mapping {
            end,
            backing: mapping.backing,
            offset: mapping.offset + (source - start) as usize,
            permissions,
        };
        self.mappings.insert(address, mapping);
        Ok(())
    }

    pub fn generation(&self, address: u64) -> Result<(usize, u64), MemoryError> {
        let (_, mapping) = self.mapping(address).ok_or(MemoryError::Unmapped {
            address,
            completed: 0,
        })?;
        Ok((mapping.backing, self.backings[mapping.backing].generation))
    }

    pub fn permissions(&self, address: u64) -> Result<Permissions, MemoryError> {
        self.mapping(address)
            .map(|(_, mapping)| mapping.permissions)
            .ok_or(MemoryError::Unmapped {
                address,
                completed: 0,
            })
    }

    pub fn protect(
        &mut self,
        address: u64,
        length: usize,
        permissions: Permissions,
    ) -> Result<(), MemoryError> {
        let end = address
            .checked_add(length as u64)
            .ok_or(MemoryError::AddressOverflow {
                address,
                completed: 0,
            })?;
        let mut cursor = address;
        let mut changes = Vec::new();
        while cursor < end {
            let (start, mapping) = self.mapping(cursor).ok_or(MemoryError::Unmapped {
                address: cursor,
                completed: (cursor - address) as usize,
            })?;
            let next = end.min(mapping.end);
            changes.push((start, mapping.clone(), cursor, next));
            cursor = next;
        }
        for (start, mapping, lo, hi) in changes {
            self.mappings.remove(&start);
            if start < lo {
                self.mappings.insert(
                    start,
                    Mapping {
                        end: lo,
                        ..mapping.clone()
                    },
                );
            }
            self.mappings.insert(
                lo,
                Mapping {
                    end: hi,
                    offset: mapping.offset + (lo - start) as usize,
                    permissions,
                    ..mapping.clone()
                },
            );
            if hi < mapping.end {
                self.mappings.insert(
                    hi,
                    Mapping {
                        offset: mapping.offset + (hi - start) as usize,
                        ..mapping
                    },
                );
            }
        }
        Ok(())
    }

    pub fn read(&mut self, address: u64, length: usize) -> Result<Vec<u8>, MemoryError> {
        self.read_access(address, length, false)
    }

    /// A speculative code window must not generate architectural fetch events.
    pub(crate) fn code_window(&self, address: u64, limit: usize) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(limit);
        while bytes.len() < limit {
            let Some(pc) = address.checked_add(bytes.len() as u64) else {
                break;
            };
            let Some((start, mapping)) = self.mapping(pc) else {
                break;
            };
            if !mapping.permissions.execute {
                break;
            }
            let length = (mapping.end - pc).min((limit - bytes.len()) as u64) as usize;
            let offset = mapping.offset + (pc - start) as usize;
            bytes.extend_from_slice(&self.backings[mapping.backing].bytes[offset..offset + length]);
        }
        bytes
    }

    pub fn fetch(&mut self, address: u64, length: usize) -> Result<Vec<u8>, MemoryError> {
        self.read_access(address, length, true)
    }

    fn read_access(
        &mut self,
        address: u64,
        length: usize,
        execute: bool,
    ) -> Result<Vec<u8>, MemoryError> {
        let access = if execute {
            Access::Execute
        } else {
            Access::Read
        };
        let mut bytes = Vec::with_capacity(length);
        for completed in 0..length {
            let current = address
                .checked_add(completed as u64)
                .ok_or(MemoryError::AddressOverflow { address, completed })?;
            let (start, mapping) = self.mapping(current).ok_or(MemoryError::Unmapped {
                address: current,
                completed,
            })?;
            if !(if execute {
                mapping.permissions.execute
            } else {
                mapping.permissions.read
            }) {
                return Err(MemoryError::Protection {
                    address: current,
                    access,
                    completed,
                });
            }
            bytes.push(
                self.backings[mapping.backing].bytes[mapping.offset + (current - start) as usize],
            );
        }
        if !bytes.is_empty() {
            self.events.push(MemoryEvent::Read {
                address,
                bytes: bytes.clone(),
                access,
            });
        }
        Ok(bytes)
    }

    pub fn write(&mut self, address: u64, bytes: &[u8]) -> Result<(), MemoryError> {
        let mut completed = 0;
        let result = (|| {
            while completed < bytes.len() {
                let current = address
                    .checked_add(completed as u64)
                    .ok_or(MemoryError::AddressOverflow { address, completed })?;
                let (start, mapping) = self.mapping(current).ok_or(MemoryError::Unmapped {
                    address: current,
                    completed,
                })?;
                if !mapping.permissions.write {
                    return Err(MemoryError::Protection {
                        address: current,
                        access: Access::Write,
                        completed,
                    });
                }
                let (backing, offset) =
                    (mapping.backing, mapping.offset + (current - start) as usize);
                let backing = &mut self.backings[backing];
                Arc::make_mut(&mut backing.bytes)[offset] = bytes[completed];
                backing.generation = backing
                    .generation
                    .checked_add(1)
                    .expect("backing generation exhausted");
                completed += 1;
            }
            Ok(())
        })();
        if completed > 0 {
            self.events.push(MemoryEvent::Write {
                address,
                bytes: bytes[..completed].to_vec(),
            });
        }
        result
    }

    /// The evaluator owns one private CPU/memory; preflight the complete write.
    pub fn fetch_add(
        &mut self,
        address: u64,
        length: usize,
        addend: u64,
    ) -> Result<u64, MemoryError> {
        for completed in 0..length {
            let current = address
                .checked_add(completed as u64)
                .ok_or(MemoryError::AddressOverflow { address, completed })?;
            let (_, mapping) = self.mapping(current).ok_or(MemoryError::Unmapped {
                address: current,
                completed,
            })?;
            if !mapping.permissions.write {
                return Err(MemoryError::Protection {
                    address: current,
                    access: Access::Write,
                    completed,
                });
            }
        }
        let bytes = self.read(address, length)?;
        let previous = bytes
            .iter()
            .enumerate()
            .fold(0u64, |value, (i, byte)| value | u64::from(*byte) << (8 * i));
        self.write(
            address,
            &previous.wrapping_add(addend).to_le_bytes()[..length],
        )?;
        Ok(previous)
    }

    pub fn announce_write(&mut self, address: u64, length: usize) {
        self.events
            .push(MemoryEvent::AnnounceWrite { address, length });
    }

    fn mapping(&self, address: u64) -> Option<(u64, &Mapping)> {
        self.mappings
            .range(..=address)
            .next_back()
            .filter(|(_, mapping)| address < mapping.end)
            .map(|(start, mapping)| (*start, mapping))
    }

    fn check_mapping(&self, address: u64, length: usize) -> Result<u64, MemoryError> {
        if length == 0 {
            return Err(MemoryError::InvalidMapping("mapping length is zero".into()));
        }
        let end = address
            .checked_add(length as u64)
            .ok_or(MemoryError::AddressOverflow {
                address,
                completed: 0,
            })?;
        if self
            .mappings
            .range(..end)
            .next_back()
            .is_some_and(|(_, mapping)| mapping.end > address)
        {
            return Err(MemoryError::InvalidMapping(format!(
                "mapping [{address:#x}, {end:#x}) overlaps an existing mapping"
            )));
        }
        Ok(end)
    }
}
