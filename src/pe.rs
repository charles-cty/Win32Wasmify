//! PE image loading. File offsets, RVAs, and guest virtual addresses remain
//! separate until an explicit conversion is required.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::memory::{Memory, MemoryError, Permissions};

const PAGE_SIZE: u32 = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Architecture {
    X86,
    X64,
}

impl Architecture {
    pub fn pointer_size(self) -> usize {
        match self {
            Self::X86 => 4,
            Self::X64 => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Directory {
    pub rva: u32,
    pub size: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Section {
    pub name: String,
    pub rva: u32,
    pub virtual_size: u32,
    pub file_offset: u32,
    pub file_size: u32,
    pub characteristics: u32,
}

impl Section {
    pub fn mapped_size(&self) -> u32 {
        self.virtual_size.max(self.file_size)
    }
    pub fn permissions(&self) -> Permissions {
        Permissions {
            read: self.characteristics & 0x4000_0000 != 0,
            write: self.characteristics & 0x8000_0000 != 0,
            execute: self.characteristics & 0x2000_0000 != 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Image {
    pub architecture: Architecture,
    pub preferred_base: u64,
    pub entry_rva: u32,
    pub image_size: u32,
    pub headers_size: u32,
    pub section_alignment: u32,
    pub stack_reserve: u64,
    pub stack_commit: u64,
    pub is_dll: bool,
    pub relocations_stripped: bool,
    pub directories: Vec<Directory>,
    pub sections: Vec<Section>,
    file: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub image_bytes: u32,
    pub table_entries: usize,
    pub string_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            image_bytes: 512 * 1024 * 1024,
            table_entries: 1_000_000,
            string_bytes: 65536,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeError {
    Malformed(String),
    Unsupported(String),
    Limit(String),
    UnresolvedImport {
        library: String,
        symbol: ImportSymbol,
    },
    Memory(MemoryError),
}

impl fmt::Display for PeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(message) => write!(f, "invalid PE image: {message}"),
            Self::Unsupported(message) => write!(f, "PE capability: {message}"),
            Self::Limit(message) => write!(f, "PE resource limit: {message}"),
            Self::UnresolvedImport { library, symbol } => {
                write!(f, "unresolved import {library}!{symbol:?}")
            }
            Self::Memory(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for PeError {}
impl From<MemoryError> for PeError {
    fn from(value: MemoryError) -> Self {
        Self::Memory(value)
    }
}

fn malformed(message: impl Into<String>) -> PeError {
    PeError::Malformed(message.into())
}

fn range(offset: usize, size: usize, length: usize) -> Result<Range<usize>, PeError> {
    let end = offset
        .checked_add(size)
        .ok_or_else(|| malformed("range overflow"))?;
    if end > length {
        return Err(malformed(format!(
            "range [{offset:#x}, {end:#x}) exceeds {length:#x} bytes"
        )));
    }
    Ok(offset..end)
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, PeError> {
    Ok(u16::from_le_bytes(
        bytes[range(offset, 2, bytes.len())?].try_into().unwrap(),
    ))
}
fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, PeError> {
    Ok(u32::from_le_bytes(
        bytes[range(offset, 4, bytes.len())?].try_into().unwrap(),
    ))
}
fn u64_at(bytes: &[u8], offset: usize) -> Result<u64, PeError> {
    Ok(u64::from_le_bytes(
        bytes[range(offset, 8, bytes.len())?].try_into().unwrap(),
    ))
}

fn align_up(value: u32, alignment: u32) -> Result<u32, PeError> {
    value
        .checked_add(alignment - 1)
        .map(|value| value & !(alignment - 1))
        .ok_or_else(|| malformed("alignment overflow"))
}

impl Image {
    pub fn parse(file: Vec<u8>) -> Result<Self, PeError> {
        Self::parse_with_limits(file, Limits::default())
    }

    pub fn parse_with_limits(file: Vec<u8>, limits: Limits) -> Result<Self, PeError> {
        if file.get(..2) != Some(b"MZ") {
            return Err(malformed("missing DOS signature"));
        }
        let pe = u32_at(&file, 0x3c)? as usize;
        if file.get(range(pe, 4, file.len())?) != Some(b"PE\0\0") {
            return Err(malformed("missing PE signature"));
        }
        let coff = pe + 4;
        range(coff, 20, file.len())?;
        let machine = u16_at(&file, coff)?;
        let section_count = usize::from(u16_at(&file, coff + 2)?);
        let optional_size = usize::from(u16_at(&file, coff + 16)?);
        let characteristics = u16_at(&file, coff + 18)?;
        let optional = coff + 20;
        range(optional, optional_size, file.len())?;
        let magic = u16_at(&file, optional)?;
        let (architecture, directory_offset) = match (machine, magic) {
            (0x14c, 0x10b) => (Architecture::X86, 96),
            (0x8664, 0x20b) => (Architecture::X64, 112),
            _ => {
                return Err(PeError::Unsupported(format!(
                    "machine {machine:#x} with optional header {magic:#x}"
                )));
            }
        };
        if optional_size < directory_offset {
            return Err(malformed("truncated optional header"));
        }
        let preferred_base = if architecture == Architecture::X64 {
            u64_at(&file, optional + 24)?
        } else {
            u64::from(u32_at(&file, optional + 28)?)
        };
        let entry_rva = u32_at(&file, optional + 16)?;
        let section_alignment = u32_at(&file, optional + 32)?;
        let file_alignment = u32_at(&file, optional + 36)?;
        if !section_alignment.is_power_of_two()
            || !file_alignment.is_power_of_two()
            || section_alignment < file_alignment
        {
            return Err(malformed("invalid section or file alignment"));
        }
        if section_alignment < PAGE_SIZE && section_alignment != file_alignment {
            return Err(malformed(
                "small section alignment requires equal file alignment",
            ));
        }
        let image_size = u32_at(&file, optional + 56)?;
        let headers_size = u32_at(&file, optional + 60)?;
        if image_size == 0
            || image_size % section_alignment != 0
            || headers_size == 0
            || headers_size > image_size
        {
            return Err(malformed("invalid image or header size"));
        }
        if image_size > limits.image_bytes {
            return Err(PeError::Limit(format!("image requires {image_size} bytes")));
        }
        if preferred_base.checked_add(u64::from(image_size)).is_none() {
            return Err(malformed("preferred image address overflow"));
        }
        if architecture == Architecture::X86 && preferred_base + u64::from(image_size) > 1u64 << 32
        {
            return Err(malformed("PE32 image exceeds the 32-bit address space"));
        }
        if entry_rva >= image_size {
            return Err(malformed("entry RVA exceeds image size"));
        }
        range(0, headers_size as usize, file.len())?;
        let directory_count = u32_at(&file, optional + directory_offset - 4)? as usize;
        if directory_count > (optional_size - directory_offset) / 8 {
            return Err(malformed("data directories exceed the optional header"));
        }
        let mut directories = Vec::new();
        for index in 0..directory_count {
            let offset = optional + directory_offset + index * 8;
            let directory = Directory {
                rva: u32_at(&file, offset)?,
                size: u32_at(&file, offset + 4)?,
            };
            if directory.size != 0 {
                // The certificate directory contains a file offset, not an RVA.
                let bound = if index == 4 {
                    file.len()
                } else {
                    image_size as usize
                };
                range(directory.rva as usize, directory.size as usize, bound)?;
            }
            directories.push(directory);
        }
        let section_table = optional + optional_size;
        range(section_table, section_count * 40, headers_size as usize)?;
        if section_count == 0 {
            return Err(malformed("image has no sections"));
        }
        let mut sections = Vec::new();
        let mut occupied = Vec::with_capacity(section_count + 1);
        occupied.push(0..headers_size);
        for index in 0..section_count {
            let offset = section_table + index * 40;
            let name_bytes = &file[offset..offset + 8];
            let name = String::from_utf8_lossy(
                &name_bytes[..name_bytes.iter().position(|byte| *byte == 0).unwrap_or(8)],
            )
            .into_owned();
            let section = Section {
                name,
                virtual_size: u32_at(&file, offset + 8)?,
                rva: u32_at(&file, offset + 12)?,
                file_size: u32_at(&file, offset + 16)?,
                file_offset: u32_at(&file, offset + 20)?,
                characteristics: u32_at(&file, offset + 36)?,
            };
            if section.rva % section_alignment != 0 {
                return Err(malformed("section RVA is not aligned"));
            }
            if section.file_size != 0 {
                if section.file_offset % file_alignment != 0 {
                    return Err(malformed("section file offset is not aligned"));
                }
                range(
                    section.file_offset as usize,
                    section.file_size as usize,
                    file.len(),
                )?;
            }
            let end = section
                .rva
                .checked_add(section.mapped_size())
                .ok_or_else(|| malformed("section virtual size overflow"))?;
            if end > image_size {
                return Err(malformed("section exceeds image size"));
            }
            if section.mapped_size() != 0 {
                if occupied
                    .iter()
                    .any(|span| section.rva < span.end && span.start < end)
                {
                    return Err(malformed("overlapping image sections"));
                }
                occupied.push(section.rva..end);
            }
            sections.push(section);
        }
        let stack_reserve = if architecture == Architecture::X64 {
            u64_at(&file, optional + 72)?
        } else {
            u64::from(u32_at(&file, optional + 72)?)
        };
        let stack_commit = if architecture == Architecture::X64 {
            u64_at(&file, optional + 80)?
        } else {
            u64::from(u32_at(&file, optional + 76)?)
        };
        Ok(Self {
            architecture,
            preferred_base,
            entry_rva,
            image_size,
            headers_size,
            section_alignment,
            stack_reserve,
            stack_commit,
            is_dll: characteristics & 0x2000 != 0,
            relocations_stripped: characteristics & 1 != 0,
            directories,
            sections,
            file,
        })
    }

    pub fn directory(&self, index: usize) -> Directory {
        self.directories.get(index).copied().unwrap_or_default()
    }

    pub fn load(&self, base: u64) -> Result<LoadedImage, PeError> {
        self.load_with_limits(base, Limits::default())
    }

    pub fn load_with_limits(&self, base: u64, limits: Limits) -> Result<LoadedImage, PeError> {
        if self.image_size > limits.image_bytes {
            return Err(PeError::Limit(format!(
                "image requires {} bytes",
                self.image_size
            )));
        }
        let end = base
            .checked_add(u64::from(self.image_size))
            .ok_or_else(|| malformed("loaded image address overflow"))?;
        if self.architecture == Architecture::X86 && end > 1u64 << 32 {
            return Err(malformed("PE32 load address exceeds 32 bits"));
        }
        let mut bytes = vec![0; self.image_size as usize];
        bytes[..self.headers_size as usize]
            .copy_from_slice(&self.file[..self.headers_size as usize]);
        for section in &self.sections {
            if section.file_size == 0 {
                continue;
            }
            bytes[section.rva as usize..(section.rva + section.file_size) as usize]
                .copy_from_slice(
                    &self.file[section.file_offset as usize
                        ..(section.file_offset + section.file_size) as usize],
                );
        }
        let mut loaded = LoadedImage {
            architecture: self.architecture,
            base,
            entry: base + u64::from(self.entry_rva),
            bytes,
            imports: vec![],
            delay_imports: vec![],
            exports: BTreeMap::new(),
            tls: None,
            runtime_functions: vec![],
            protections: vec![],
        };
        loaded.relocate(self, base.wrapping_sub(self.preferred_base))?;
        loaded.imports = loaded.read_imports(self.directory(1), limits)?;
        loaded.delay_imports = loaded.read_delay_imports(self.directory(13), limits)?;
        loaded.exports = loaded.read_exports(self.directory(0), limits)?;
        loaded.tls = loaded.read_tls(self.directory(9), limits)?;
        loaded.runtime_functions = loaded.read_runtime_functions(self.directory(3), limits)?;
        let mut pages = vec![Permissions::NONE; self.image_size.div_ceil(PAGE_SIZE) as usize];
        for page in pages
            .iter_mut()
            .take(self.headers_size.div_ceil(PAGE_SIZE) as usize)
        {
            page.read = true;
        }
        for section in &self.sections {
            if section.mapped_size() == 0 {
                continue;
            }
            let start = section.rva / PAGE_SIZE;
            let end = align_up(section.rva + section.mapped_size(), PAGE_SIZE)? / PAGE_SIZE;
            let permissions = section.permissions();
            for page in &mut pages[start as usize..end as usize] {
                page.read |= permissions.read;
                page.write |= permissions.write;
                page.execute |= permissions.execute;
            }
        }
        let mut start = 0;
        while start < pages.len() {
            let mut end = start + 1;
            while end < pages.len() && pages[start] == pages[end] {
                end += 1;
            }
            loaded.protections.push((
                start as u32 * PAGE_SIZE..(end as u32 * PAGE_SIZE).min(self.image_size),
                pages[start],
            ));
            start = end;
        }
        Ok(loaded)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ImportSymbol {
    Name(String),
    Ordinal(u16),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Import {
    pub library: String,
    pub symbol: ImportSymbol,
    pub iat_rva: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DelayImport {
    pub descriptor_rva: u32,
    pub module_handle_rva: u32,
    pub bound_iat_rva: Option<u32>,
    pub unload_iat_rva: Option<u32>,
    pub timestamp: u32,
    pub imports: Vec<Import>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ExportTarget {
    Address(u64),
    Forwarder(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Export {
    pub names: Vec<String>,
    pub ordinal: u32,
    pub target: ExportTarget,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tls {
    pub directory_address: u64,
    pub template: Vec<u8>,
    pub zero_fill: u32,
    pub index_address: u64,
    pub callbacks: Vec<u64>,
    pub characteristics: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuntimeFunction {
    pub start: u32,
    pub end: u32,
    pub unwind_rva: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoadedImage {
    pub architecture: Architecture,
    pub base: u64,
    pub entry: u64,
    pub bytes: Vec<u8>,
    pub imports: Vec<Import>,
    pub delay_imports: Vec<DelayImport>,
    pub exports: BTreeMap<u32, Export>,
    pub tls: Option<Tls>,
    pub runtime_functions: Vec<RuntimeFunction>,
    pub protections: Vec<(Range<u32>, Permissions)>,
}

impl LoadedImage {
    pub fn export(&self, symbol: &ImportSymbol) -> Option<&Export> {
        match symbol {
            ImportSymbol::Name(name) => self
                .exports
                .values()
                .find(|export| export.names.contains(name)),
            ImportSymbol::Ordinal(ordinal) => self.exports.get(&u32::from(*ordinal)),
        }
    }

    pub fn install(&self, memory: &mut Memory) -> Result<(), PeError> {
        memory.map(self.base, self.bytes.clone(), Permissions::READ_WRITE)?;
        for (range, permissions) in &self.protections {
            memory.protect(
                self.base + u64::from(range.start),
                (range.end - range.start) as usize,
                *permissions,
            )?;
        }
        Ok(())
    }

    pub fn bind_imports(
        &mut self,
        mut resolve: impl FnMut(&str, &ImportSymbol) -> Option<u64>,
    ) -> Result<(), PeError> {
        let bindings = self
            .imports
            .iter()
            .map(|import| {
                let address = resolve(&import.library, &import.symbol).ok_or_else(|| {
                    PeError::UnresolvedImport {
                        library: import.library.clone(),
                        symbol: import.symbol.clone(),
                    }
                })?;
                if self.architecture == Architecture::X86 && address > u64::from(u32::MAX) {
                    return Err(malformed("PE32 import address exceeds 32 bits"));
                }
                Ok((import.iat_rva as usize, address))
            })
            .collect::<Result<Vec<_>, PeError>>()?;
        for (offset, address) in bindings {
            let width = self.architecture.pointer_size();
            self.bytes[offset..offset + width].copy_from_slice(&address.to_le_bytes()[..width]);
        }
        Ok(())
    }

    fn at(&self, rva: u32, size: usize) -> Result<Range<usize>, PeError> {
        range(rva as usize, size, self.bytes.len())
    }

    fn pointer(&self, offset: usize) -> Result<u64, PeError> {
        if self.architecture == Architecture::X64 {
            u64_at(&self.bytes, offset)
        } else {
            Ok(u64::from(u32_at(&self.bytes, offset)?))
        }
    }

    fn rva_from_address(&self, address: u64) -> Result<u32, PeError> {
        let offset = address
            .checked_sub(self.base)
            .ok_or_else(|| malformed("VA precedes the image base"))?;
        if offset > self.bytes.len() as u64 {
            return Err(malformed("VA exceeds the image"));
        }
        u32::try_from(offset).map_err(|_| malformed("VA has no image RVA"))
    }

    fn string(&self, rva: u32, limits: Limits) -> Result<String, PeError> {
        let start = self.at(rva, 1)?.start;
        let bytes = &self.bytes[start..(start + limits.string_bytes).min(self.bytes.len())];
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| malformed("unterminated PE string"))?;
        let text = std::str::from_utf8(&bytes[..end])
            .map_err(|_| malformed("PE symbol string is not UTF-8"))?;
        Ok(text.to_owned())
    }

    fn relocate(&mut self, image: &Image, delta: u64) -> Result<(), PeError> {
        if delta == 0 {
            return Ok(());
        }
        let directory = image.directory(5);
        if image.relocations_stripped || directory.size == 0 {
            return Err(PeError::Unsupported("image cannot be relocated".into()));
        }
        let table = self.at(directory.rva, directory.size as usize)?;
        let mut offset = table.start;
        let mut patches = Vec::new();
        while offset < table.end {
            range(offset, 8, table.end)?;
            let page = u32_at(&self.bytes, offset)?;
            let size = u32_at(&self.bytes, offset + 4)? as usize;
            if size < 8 || size % 2 != 0 {
                return Err(malformed("invalid relocation block size"));
            }
            let block = range(offset, size, table.end)?;
            for entry in (offset + 8..block.end).step_by(2) {
                let value = u16_at(&self.bytes, entry)?;
                let kind = value >> 12;
                let target = page
                    .checked_add(u32::from(value & 0xfff))
                    .ok_or_else(|| malformed("relocation target overflow"))?;
                match (image.architecture, kind) {
                    (_, 0) => {}
                    (Architecture::X64, 10) => {
                        let target = self.at(target, 8)?.start;
                        patches.push((
                            target,
                            u64_at(&self.bytes, target)?
                                .wrapping_add(delta)
                                .to_le_bytes()
                                .to_vec(),
                        ));
                    }
                    (Architecture::X86, 3) => {
                        let target = self.at(target, 4)?.start;
                        patches.push((
                            target,
                            u32_at(&self.bytes, target)?
                                .wrapping_add(delta as u32)
                                .to_le_bytes()
                                .to_vec(),
                        ));
                    }
                    _ => return Err(PeError::Unsupported(format!("relocation type {kind}"))),
                }
            }
            offset = block.end;
        }
        for (offset, value) in patches {
            self.bytes[offset..offset + value.len()].copy_from_slice(&value);
        }
        Ok(())
    }

    fn read_imports(&self, directory: Directory, limits: Limits) -> Result<Vec<Import>, PeError> {
        if directory.size == 0 {
            return Ok(vec![]);
        }
        let table = self.at(directory.rva, directory.size as usize)?;
        let mut imports = Vec::new();
        let width = self.architecture.pointer_size();
        for offset in (table.start..table.end).step_by(20) {
            range(offset, 20, table.end)?;
            if self.bytes[offset..offset + 20]
                .iter()
                .all(|byte| *byte == 0)
            {
                return Ok(imports);
            }
            let lookup = u32_at(&self.bytes, offset)?;
            let library = self.string(u32_at(&self.bytes, offset + 12)?, limits)?;
            let iat = u32_at(&self.bytes, offset + 16)?;
            if iat == 0 || library.is_empty() {
                return Err(malformed("import descriptor has no library or IAT"));
            }
            let lookup = if lookup == 0 { iat } else { lookup };
            let ordinal_mask = 1u64 << (width * 8 - 1);
            let mut terminated = false;
            for index in 0..limits.table_entries {
                let entry_offset = (lookup as usize)
                    .checked_add(index * width)
                    .ok_or_else(|| malformed("import lookup overflow"))?;
                let entry = self.pointer(entry_offset)?;
                if entry == 0 {
                    terminated = true;
                    break;
                }
                let symbol = if entry & ordinal_mask != 0 {
                    if entry & !(ordinal_mask | 0xffff) != 0 {
                        return Err(malformed("ordinal import contains nonzero reserved bits"));
                    }
                    ImportSymbol::Ordinal(entry as u16)
                } else {
                    let name =
                        u32::try_from(entry).map_err(|_| malformed("import name is not an RVA"))?;
                    let name = name
                        .checked_add(2)
                        .ok_or_else(|| malformed("import name overflow"))?;
                    ImportSymbol::Name(self.string(name, limits)?)
                };
                let iat_rva = iat
                    .checked_add(
                        u32::try_from(index * width)
                            .map_err(|_| malformed("IAT index overflow"))?,
                    )
                    .ok_or_else(|| malformed("IAT overflow"))?;
                self.at(iat_rva, width)?;
                imports.push(Import {
                    library: library.clone(),
                    symbol,
                    iat_rva,
                });
                if imports.len() > limits.table_entries {
                    return Err(PeError::Limit("too many imports".into()));
                }
            }
            if !terminated {
                return Err(PeError::Limit("unterminated import lookup table".into()));
            }
        }
        Err(malformed("import descriptors have no terminator"))
    }

    fn read_delay_imports(
        &self,
        directory: Directory,
        limits: Limits,
    ) -> Result<Vec<DelayImport>, PeError> {
        if directory.size == 0 {
            return Ok(vec![]);
        }
        let table = self.at(directory.rva, directory.size as usize)?;
        let width = self.architecture.pointer_size();
        let mut descriptors = Vec::new();
        let mut total = 0;
        for offset in (table.start..table.end).step_by(32) {
            range(offset, 32, table.end)?;
            if self.bytes[offset..offset + 32]
                .iter()
                .all(|byte| *byte == 0)
            {
                return Ok(descriptors);
            }
            let attributes = u32_at(&self.bytes, offset)?;
            if attributes & !1 != 0 {
                return Err(malformed("unknown delay import attributes"));
            }
            let rva = |value: u64| -> Result<u32, PeError> {
                if value == 0 {
                    return Err(malformed("missing delay import address"));
                }
                let value = if attributes == 1 {
                    value
                } else {
                    value
                        .checked_sub(self.base)
                        .ok_or_else(|| malformed("delay import VA precedes image"))?
                };
                let value =
                    u32::try_from(value).map_err(|_| malformed("delay import RVA overflow"))?;
                self.at(value, 1)?;
                Ok(value)
            };
            let field = |index: usize| rva(u64::from(u32_at(&self.bytes, offset + index * 4)?));
            let library = self.string(field(1)?, limits)?;
            let module_handle_rva = field(2)?;
            self.at(module_handle_rva, width)?;
            let iat = field(3)?;
            let lookup = field(4)?;
            if library.is_empty() || module_handle_rva == 0 || iat == 0 || lookup == 0 {
                return Err(malformed("delay import descriptor has missing fields"));
            }
            let optional = |index: usize| -> Result<Option<u32>, PeError> {
                let value = u32_at(&self.bytes, offset + index * 4)?;
                if value == 0 {
                    Ok(None)
                } else {
                    rva(u64::from(value)).map(Some)
                }
            };
            let bound_iat_rva = optional(5)?;
            let unload_iat_rva = optional(6)?;
            let mut imports = Vec::new();
            let ordinal_mask = 1u64 << (width * 8 - 1);
            let mut terminated = false;
            for index in 0..limits.table_entries {
                let displacement = u32::try_from(index * width)
                    .map_err(|_| malformed("delay import index overflow"))?;
                let slot = |start: u32| -> Result<u32, PeError> {
                    let slot = start
                        .checked_add(displacement)
                        .ok_or_else(|| malformed("delay import table overflow"))?;
                    self.at(slot, width)?;
                    Ok(slot)
                };
                let entry = self.pointer(slot(lookup)? as usize)?;
                let iat_rva = slot(iat)?;
                for start in [bound_iat_rva, unload_iat_rva].into_iter().flatten() {
                    slot(start)?;
                }
                if entry == 0 {
                    terminated = true;
                    break;
                }
                let symbol = if entry & ordinal_mask != 0 {
                    if entry & !(ordinal_mask | 0xffff) != 0 {
                        return Err(malformed("delay ordinal has reserved bits"));
                    }
                    ImportSymbol::Ordinal(entry as u16)
                } else {
                    let name = rva(entry)?
                        .checked_add(2)
                        .ok_or_else(|| malformed("delay import name overflow"))?;
                    ImportSymbol::Name(self.string(name, limits)?)
                };
                total += 1;
                if total > limits.table_entries {
                    return Err(PeError::Limit("too many delay imports".into()));
                }
                imports.push(Import {
                    library: library.clone(),
                    symbol,
                    iat_rva,
                });
            }
            if !terminated {
                return Err(PeError::Limit("unterminated delay import lookup".into()));
            }
            descriptors.push(DelayImport {
                descriptor_rva: offset as u32,
                module_handle_rva,
                bound_iat_rva,
                unload_iat_rva,
                timestamp: u32_at(&self.bytes, offset + 28)?,
                imports,
            });
        }
        Err(malformed("delay import descriptors have no terminator"))
    }

    fn read_exports(
        &self,
        directory: Directory,
        limits: Limits,
    ) -> Result<BTreeMap<u32, Export>, PeError> {
        let mut exports = BTreeMap::new();
        if directory.size == 0 {
            return Ok(exports);
        }
        if directory.size < 40 {
            return Err(malformed("truncated export directory"));
        }
        let offset = self.at(directory.rva, 40)?.start;
        let ordinal_base = u32_at(&self.bytes, offset + 16)?;
        let count = u32_at(&self.bytes, offset + 20)? as usize;
        let name_count = u32_at(&self.bytes, offset + 24)? as usize;
        if count > limits.table_entries || name_count > limits.table_entries {
            return Err(PeError::Limit("too many exports".into()));
        }
        let functions = self.at(u32_at(&self.bytes, offset + 28)?, count * 4)?;
        let names = self.at(u32_at(&self.bytes, offset + 32)?, name_count * 4)?;
        let ordinals = self.at(u32_at(&self.bytes, offset + 36)?, name_count * 2)?;
        for index in 0..count {
            let rva = u32_at(&self.bytes, functions.start + index * 4)?;
            if rva == 0 {
                continue;
            }
            let ordinal = ordinal_base
                .checked_add(index as u32)
                .ok_or_else(|| malformed("export ordinal overflow"))?;
            let target = if rva >= directory.rva
                && u64::from(rva) < u64::from(directory.rva) + u64::from(directory.size)
            {
                ExportTarget::Forwarder(self.string(rva, limits)?)
            } else {
                self.at(rva, 1)?;
                ExportTarget::Address(self.base + u64::from(rva))
            };
            exports.insert(
                ordinal,
                Export {
                    names: vec![],
                    ordinal,
                    target,
                },
            );
        }
        for index in 0..name_count {
            let ordinal_index = u16_at(&self.bytes, ordinals.start + index * 2)?;
            let ordinal = ordinal_base
                .checked_add(u32::from(ordinal_index))
                .ok_or_else(|| malformed("export ordinal overflow"))?;
            let export = exports
                .get_mut(&ordinal)
                .ok_or_else(|| malformed("name references an absent export"))?;
            let name = self.string(u32_at(&self.bytes, names.start + index * 4)?, limits)?;
            export.names.push(name);
        }
        Ok(exports)
    }

    fn read_tls(&self, directory: Directory, limits: Limits) -> Result<Option<Tls>, PeError> {
        if directory.size == 0 {
            return Ok(None);
        }
        let width = self.architecture.pointer_size();
        if (directory.size as usize) < 4 * width + 8 {
            return Err(malformed("truncated TLS directory"));
        }
        let offset = self.at(directory.rva, 4 * width + 8)?.start;
        let start_address = self.pointer(offset)?;
        let end_address = self.pointer(offset + width)?;
        let template = if start_address == 0 && end_address == 0 {
            vec![]
        } else {
            let start = self.rva_from_address(start_address)?;
            let end = self.rva_from_address(end_address)?;
            let size = end
                .checked_sub(start)
                .ok_or_else(|| malformed("TLS template bounds inverted"))?;
            self.bytes[self.at(start, size as usize)?].to_vec()
        };
        let index_address = self.pointer(offset + 2 * width)?;
        let index_rva = self.rva_from_address(index_address)?;
        self.at(index_rva, 4)?;
        let callbacks_address = self.pointer(offset + 3 * width)?;
        let mut callbacks = Vec::new();
        if callbacks_address != 0 {
            let start = self.rva_from_address(callbacks_address)? as usize;
            for index in 0..limits.table_entries {
                let callback = self.pointer(start + index * width)?;
                if callback == 0 {
                    break;
                }
                // A callback VA can belong to another mapped module.
                callbacks.push(callback);
            }
            if callbacks.len() == limits.table_entries {
                return Err(PeError::Limit("unterminated TLS callback array".into()));
            }
        }
        Ok(Some(Tls {
            directory_address: self.base + u64::from(directory.rva),
            template,
            index_address,
            callbacks,
            zero_fill: u32_at(&self.bytes, offset + 4 * width)?,
            characteristics: u32_at(&self.bytes, offset + 4 * width + 4)?,
        }))
    }

    fn read_runtime_functions(
        &self,
        directory: Directory,
        limits: Limits,
    ) -> Result<Vec<RuntimeFunction>, PeError> {
        if directory.size == 0 || self.architecture != Architecture::X64 {
            return Ok(vec![]);
        }
        if directory.size % 12 != 0 {
            return Err(malformed(
                "runtime function directory size is not a multiple of 12",
            ));
        }
        if directory.size as usize / 12 > limits.table_entries {
            return Err(PeError::Limit("too many runtime functions".into()));
        }
        let table = self.at(directory.rva, directory.size as usize)?;
        let mut functions = Vec::new();
        for offset in (table.start..table.end).step_by(12) {
            let function = RuntimeFunction {
                start: u32_at(&self.bytes, offset)?,
                end: u32_at(&self.bytes, offset + 4)?,
                unwind_rva: u32_at(&self.bytes, offset + 8)?,
            };
            if function.start >= function.end {
                return Err(malformed("empty or reversed runtime function range"));
            }
            self.at(function.start, (function.end - function.start) as usize)?;
            self.at(function.unwind_rva, 1)?;
            functions.push(function);
        }
        Ok(functions)
    }
}
