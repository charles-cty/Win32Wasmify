//! Win32 signatures and loader-owned import entries. CPU returns execute in Sail.
use std::collections::BTreeMap;

use serde::Serialize;

use crate::pe::{Architecture, ImportSymbol, LoadedImage, PeError};

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Parameter {
    U32,
    U64,
    Pointer,
    Handle,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultKind {
    Void,
    U32,
    U64,
    Handle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Api {
    GetLastError,
    SetLastError,
    GetStdHandle,
    CloseHandle,
    ReadFile,
    WriteFile,
    FlushFileBuffers,
    CreateFileW,
    CreateFileA,
    GetFileType,
    SetFilePointerEx,
    GetFileSizeEx,
    GetCurrentProcessId,
    GetCurrentThreadId,
    GetTickCount,
    GetTickCount64,
    QueryPerformanceCounter,
    QueryPerformanceFrequency,
    Sleep,
    ExitProcess,
    GetModuleHandleA,
    GetModuleHandleW,
    GetProcAddress,
    LoadLibraryA,
    LoadLibraryW,
    FreeLibrary,
}

impl Api {
    pub fn find(library: &str, symbol: &ImportSymbol) -> Option<Self> {
        if !["kernel32.dll", "kernelbase.dll"]
            .iter()
            .any(|name| library.eq_ignore_ascii_case(name))
        {
            return None;
        }
        let ImportSymbol::Name(name) = symbol else {
            return None;
        };
        Some(match name.as_str() {
            "GetLastError" => Self::GetLastError,
            "SetLastError" => Self::SetLastError,
            "GetStdHandle" => Self::GetStdHandle,
            "CloseHandle" => Self::CloseHandle,
            "ReadFile" => Self::ReadFile,
            "WriteFile" => Self::WriteFile,
            "FlushFileBuffers" => Self::FlushFileBuffers,
            "CreateFileW" => Self::CreateFileW,
            "CreateFileA" => Self::CreateFileA,
            "GetFileType" => Self::GetFileType,
            "SetFilePointerEx" => Self::SetFilePointerEx,
            "GetFileSizeEx" => Self::GetFileSizeEx,
            "GetCurrentProcessId" => Self::GetCurrentProcessId,
            "GetCurrentThreadId" => Self::GetCurrentThreadId,
            "GetTickCount" => Self::GetTickCount,
            "GetTickCount64" => Self::GetTickCount64,
            "QueryPerformanceCounter" => Self::QueryPerformanceCounter,
            "QueryPerformanceFrequency" => Self::QueryPerformanceFrequency,
            "Sleep" => Self::Sleep,
            "ExitProcess" => Self::ExitProcess,
            "GetModuleHandleA" => Self::GetModuleHandleA,
            "GetModuleHandleW" => Self::GetModuleHandleW,
            "GetProcAddress" => Self::GetProcAddress,
            "LoadLibraryA" => Self::LoadLibraryA,
            "LoadLibraryW" => Self::LoadLibraryW,
            "FreeLibrary" => Self::FreeLibrary,
            _ => return None,
        })
    }

    pub fn portable(self) -> bool {
        matches!(
            self,
            Self::GetLastError
                | Self::SetLastError
                | Self::ExitProcess
                | Self::GetModuleHandleA
                | Self::GetModuleHandleW
                | Self::GetProcAddress
                | Self::LoadLibraryA
                | Self::LoadLibraryW
                | Self::FreeLibrary
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::GetLastError => "GetLastError",
            Self::SetLastError => "SetLastError",
            Self::GetStdHandle => "GetStdHandle",
            Self::CloseHandle => "CloseHandle",
            Self::ReadFile => "ReadFile",
            Self::WriteFile => "WriteFile",
            Self::FlushFileBuffers => "FlushFileBuffers",
            Self::CreateFileW => "CreateFileW",
            Self::CreateFileA => "CreateFileA",
            Self::GetFileType => "GetFileType",
            Self::SetFilePointerEx => "SetFilePointerEx",
            Self::GetFileSizeEx => "GetFileSizeEx",
            Self::GetCurrentProcessId => "GetCurrentProcessId",
            Self::GetCurrentThreadId => "GetCurrentThreadId",
            Self::GetTickCount => "GetTickCount",
            Self::GetTickCount64 => "GetTickCount64",
            Self::QueryPerformanceCounter => "QueryPerformanceCounter",
            Self::QueryPerformanceFrequency => "QueryPerformanceFrequency",
            Self::Sleep => "Sleep",
            Self::ExitProcess => "ExitProcess",
            Self::GetModuleHandleA => "GetModuleHandleA",
            Self::GetModuleHandleW => "GetModuleHandleW",
            Self::GetProcAddress => "GetProcAddress",
            Self::LoadLibraryA => "LoadLibraryA",
            Self::LoadLibraryW => "LoadLibraryW",
            Self::FreeLibrary => "FreeLibrary",
        }
    }

    pub const ALL: &'static [Self] = &[
        Self::GetLastError,
        Self::SetLastError,
        Self::GetStdHandle,
        Self::CloseHandle,
        Self::ReadFile,
        Self::WriteFile,
        Self::FlushFileBuffers,
        Self::CreateFileW,
        Self::CreateFileA,
        Self::GetFileType,
        Self::SetFilePointerEx,
        Self::GetFileSizeEx,
        Self::GetCurrentProcessId,
        Self::GetCurrentThreadId,
        Self::GetTickCount,
        Self::GetTickCount64,
        Self::QueryPerformanceCounter,
        Self::QueryPerformanceFrequency,
        Self::Sleep,
        Self::ExitProcess,
        Self::GetModuleHandleA,
        Self::GetModuleHandleW,
        Self::GetProcAddress,
        Self::LoadLibraryA,
        Self::LoadLibraryW,
        Self::FreeLibrary,
    ];

    pub fn parameters(self) -> &'static [Parameter] {
        use Parameter::*;
        match self {
            Self::GetLastError
            | Self::GetCurrentProcessId
            | Self::GetCurrentThreadId
            | Self::GetTickCount
            | Self::GetTickCount64 => &[],
            Self::SetLastError | Self::GetStdHandle | Self::Sleep | Self::ExitProcess => &[U32],
            Self::GetModuleHandleA
            | Self::GetModuleHandleW
            | Self::LoadLibraryA
            | Self::LoadLibraryW
            | Self::FreeLibrary => &[Pointer],
            Self::GetProcAddress => &[Pointer, Pointer],
            Self::CloseHandle | Self::FlushFileBuffers | Self::GetFileType => &[Handle],
            Self::ReadFile | Self::WriteFile => &[Handle, Pointer, U32, Pointer, Pointer],
            Self::CreateFileW | Self::CreateFileA => {
                &[Pointer, U32, U32, Pointer, U32, U32, Handle]
            }
            Self::SetFilePointerEx => &[Handle, U64, Pointer, U32],
            Self::GetFileSizeEx => &[Handle, Pointer],
            Self::QueryPerformanceCounter | Self::QueryPerformanceFrequency => &[Pointer],
        }
    }

    pub fn result(self) -> ResultKind {
        match self {
            Self::SetLastError | Self::Sleep | Self::ExitProcess => ResultKind::Void,
            Self::GetStdHandle
            | Self::CreateFileW
            | Self::CreateFileA
            | Self::GetModuleHandleA
            | Self::GetModuleHandleW
            | Self::GetProcAddress => ResultKind::Handle,
            Self::LoadLibraryA | Self::LoadLibraryW => ResultKind::Handle,
            Self::GetTickCount64 => ResultKind::U64,
            _ => ResultKind::U32,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Binding {
    pub address: u64,
    pub api: Api,
    pub parameters: &'static [Parameter],
    pub result: ResultKind,
    pub code: Vec<u8>,
}

pub struct Bound {
    pub base: u64,
    pub bytes: Vec<u8>,
    pub entries: Vec<Binding>,
    pub modules: Vec<crate::lookup::Module>,
}

pub fn bind(image: &mut LoadedImage, base: u64) -> Result<Bound, PeError> {
    let mut entries = Vec::new();
    let mut selected = BTreeMap::new();
    let mut patches = Vec::new();
    for import in &image.imports {
        let api = Api::find(&import.library, &import.symbol).ok_or_else(|| {
            PeError::UnresolvedImport {
                library: import.library.clone(),
                symbol: import.symbol.clone(),
            }
        })?;
        let index = *selected.entry(api).or_insert_with(|| {
            let index = entries.len();
            entries.push(api);
            index
        });
        patches.push((import.iat_rva as usize, index));
    }
    let bound = table(image.architecture, &entries, base)?;
    for (offset, index) in patches {
        let address = bound.entries[index].address;
        let width = image.architecture.pointer_size();
        image.bytes[offset..offset + width].copy_from_slice(&address.to_le_bytes()[..width]);
    }
    Ok(bound)
}

pub fn bind_registry(
    modules: &mut crate::modules::Modules,
    base: u64,
    sdk: bool,
) -> Result<Bound, PeError> {
    use crate::modules::Target;
    let architecture = modules
        .images
        .values()
        .next()
        .expect("module registry is nonempty")
        .architecture;
    let mut patches = Vec::new();
    let mut selected = BTreeMap::new();
    let mut apis = Vec::new();
    for (name, image) in &modules.images {
        for import in &image.imports {
            let target = modules
                .resolve_import(&import.library, &import.symbol, sdk)?
                .target;
            if let Target::Api(api) = target {
                selected.entry(api).or_insert_with(|| {
                    let index = apis.len();
                    apis.push(api);
                    index
                });
            }
            patches.push((name.clone(), import.iat_rva as usize, target));
        }
    }
    let lookup = apis.iter().any(|api| {
        matches!(
            api,
            Api::GetProcAddress
                | Api::GetModuleHandleA
                | Api::GetModuleHandleW
                | Api::LoadLibraryA
                | Api::LoadLibraryW
        )
    });
    let bound = if lookup {
        let apis: Vec<_> = Api::ALL
            .iter()
            .copied()
            .filter(|api| sdk || api.portable())
            .collect();
        let bound = crate::lookup::sdk(architecture, base, &apis)?;
        selected = bound
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.api, index))
            .collect();
        bound
    } else {
        table(architecture, &apis, base)?
    };
    for (_, _, target) in &patches {
        if let Target::Address(address) = target {
            if architecture == Architecture::X86 && *address > u64::from(u32::MAX) {
                return Err(PeError::Malformed(
                    "PE32 import address exceeds 32 bits".into(),
                ));
            }
        }
    }
    for (name, offset, target) in patches {
        let address = match target {
            Target::Address(address) => address,
            Target::Api(api) => bound.entries[selected[&api]].address,
        };
        let image = modules.images.get_mut(&name).unwrap();
        let width = architecture.pointer_size();
        image.bytes[offset..offset + width].copy_from_slice(&address.to_le_bytes()[..width]);
    }
    Ok(bound)
}

pub(crate) fn table(
    architecture: Architecture,
    entries: &[Api],
    base: u64,
) -> Result<Bound, PeError> {
    let length = entries
        .len()
        .checked_mul(16)
        .and_then(|length| length.checked_add(4095))
        .map(|length| length & !4095)
        .ok_or_else(|| PeError::Limit("import entry table overflow".into()))?;
    let end = base
        .checked_add(length as u64)
        .ok_or_else(|| PeError::Malformed("import entry address overflow".into()))?;
    if architecture == Architecture::X86 && end > 1_u64 << 32 {
        return Err(PeError::Unsupported(
            "PE32 import entries exceed 32 bits".into(),
        ));
    }
    let mut bytes = vec![0xcc; length];
    let mut bindings = Vec::new();
    for (index, api) in entries.iter().copied().enumerate() {
        let parameters = api.parameters();
        let code = if architecture == Architecture::X64 {
            vec![0xc3]
        } else {
            let pop: u16 = parameters
                .iter()
                .map(|kind| if matches!(kind, Parameter::U64) { 8 } else { 4 })
                .sum();
            let [low, high] = pop.to_le_bytes();
            vec![0xc2, low, high]
        };
        bytes[index * 16..index * 16 + code.len()].copy_from_slice(&code);
        bindings.push(Binding {
            address: base + (index * 16) as u64,
            api,
            parameters,
            result: api.result(),
            code,
        });
    }
    Ok(Bound {
        base,
        bytes,
        entries: bindings,
        modules: vec![],
    })
}
