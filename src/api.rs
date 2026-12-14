//! Win32 signatures and loader-owned import entries. CPU returns execute in Sail.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::pe::{Architecture, ImportSymbol, LoadedImage, PeError};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Parameter {
    U32,
    U64,
    Pointer,
    Handle,
    Size,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultKind {
    Void,
    U32,
    U64,
    Handle,
    Pointer,
    Size,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Convention {
    Stdcall,
    Cdecl,
}

#[derive(Debug, Deserialize)]
pub struct ExportName {
    pub library: String,
    pub name: String,
    pub ordinal: u16,
    pub architectures: Vec<u8>,
}

impl ExportName {
    pub fn supports(&self, architecture: Architecture) -> bool {
        self.architectures
            .contains(&if architecture == Architecture::X86 {
                32
            } else {
                64
            })
    }
}

#[derive(Debug, Deserialize)]
pub struct Export {
    pub id: u32,
    pub name: String,
    pub result: ResultKind,
    pub behavior: String,
    pub parameters: Vec<Parameter>,
    pub bindings: Vec<ExportName>,
    pub convention: Convention,
    pub crt_domain: u32,
}

#[derive(Debug, Deserialize)]
pub struct Catalog {
    pub abi: String,
    pub libraries: Vec<String>,
    pub exports: Vec<Export>,
    pub unavailable: Vec<Unavailable>,
    pub api_sets: BTreeMap<String, String>,
}

pub fn host_library(name: &str) -> String {
    let normalized = crate::modules::library_name(name);
    let stem = normalized.strip_suffix(".dll").unwrap_or(&normalized);
    if let Some((prefix, _)) = stem.rsplit_once('-') {
        if let Some(host) = catalog().api_sets.get(prefix) {
            return host.clone();
        }
    }
    normalized
}

#[derive(Debug, Deserialize)]
pub struct Unavailable {
    pub bindings: Vec<UnavailableName>,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
pub struct UnavailableName {
    pub library: String,
    pub name: String,
}

pub fn missing(library: &str, symbol: &ImportSymbol) -> PeError {
    let host = host_library(library);
    if let ImportSymbol::Name(name) = symbol {
        for item in &catalog().unavailable {
            if item
                .bindings
                .iter()
                .any(|binding| binding.library.eq_ignore_ascii_case(&host) && binding.name == *name)
            {
                return PeError::Unsupported(format!("{library}!{name}: {}", item.reason));
            }
        }
    }
    PeError::UnresolvedImport {
        library: library.into(),
        symbol: symbol.clone(),
    }
}

pub fn catalog() -> &'static Catalog {
    static CATALOG: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
    CATALOG.get_or_init(|| {
        let result: Catalog =
            serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/pe-exports.json")))
                .expect("Incompatible WANI export catalog. Rebuild the SDK and set WANI_SDK before compiling Win32Wasmify");
        for (index, export) in result.exports.iter().enumerate() {
            assert_eq!(
                export.id as usize, index,
                "SDK export identifiers must be dense"
            );
            assert!(
                export.parameters.len() <= 16,
                "SDK parameter limit exceeded"
            );
        }
        result
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Api(u32);

impl Serialize for Api {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let name = if self.name() == "GetStartupInfoW" {
            "get_startup_info_w"
        } else if self.name() == "GetStartupInfoA" {
            "get_startup_info_a"
        } else if self.name() == "GetCommandLineW" {
            "get_command_line_w"
        } else if self.name() == "GetCommandLineA" {
            "get_command_line_a"
        } else if matches!(
            self.name(),
            "GetEnvironmentStringsW" | "GetEnvironmentStringsA"
        ) {
            if self.name() == "GetEnvironmentStringsW" {
                "get_environment_strings_w"
            } else {
                "get_environment_strings_a"
            }
        } else if matches!(
            self.name(),
            "FreeEnvironmentStringsW" | "FreeEnvironmentStringsA"
        ) {
            "free_environment_strings"
        } else if matches!(self.name(), "HeapAlloc" | "RtlAllocateHeap") {
            "heap_allocate"
        } else if matches!(self.name(), "HeapReAlloc" | "RtlReAllocateHeap") {
            "heap_reallocate"
        } else if matches!(self.name(), "HeapFree" | "RtlFreeHeap") {
            "heap_free"
        } else if self.name() == "HeapDestroy" {
            "heap_destroy"
        } else if self.name() == "RtlDestroyHeap" {
            "rtl_heap_destroy"
        } else if matches!(
            self.name(),
            "InitializeCriticalSection"
                | "InitializeCriticalSectionAndSpinCount"
                | "InitializeCriticalSectionEx"
        ) {
            "initialize_critical_section"
        } else if matches!(
            self.name(),
            "RtlInitializeCriticalSection"
                | "RtlInitializeCriticalSectionAndSpinCount"
                | "RtlInitializeCriticalSectionEx"
        ) {
            "rtl_initialize_critical_section"
        } else if self.portable() {
            match self.name() {
                "GetLastError" => "get_last_error",
                "TlsAlloc" => "tls_alloc",
                "TlsFree" => "tls_free",
                "TlsGetValue" => "tls_get_value",
                "TlsSetValue" => "tls_set_value",
                "FlsAlloc" => "fls_alloc",
                "FlsFree" => "fls_free",
                "FlsGetValue" => "fls_get_value",
                "FlsGetValue2" => "fls_get_value2",
                "FlsSetValue" => "fls_set_value",
                "ExitThread" | "RtlExitUserThread" => "exit_thread",
                "FreeLibraryAndExitThread" => "free_library_and_exit_thread",
                "__setusermatherr" => "set_user_matherr",
                "SetLastError" => "set_last_error",
                "IsDebuggerPresent" => "is_debugger_present",
                "ExitProcess" | "RtlExitUserProcess" | "_exit" => "exit_process",
                "exit" => "crt_exit",
                "quick_exit" => "crt_quick_exit",
                "_cexit" => "crt_cexit",
                "_c_exit" => "crt_c_exit",
                "_crt_atexit" => "crt_atexit",
                "_onexit" => "crt_onexit",
                "_crt_at_quick_exit" => "crt_at_quick_exit",
                "_initialize_onexit_table" => "crt_table_initialize",
                "_register_onexit_function" => "crt_table_register",
                "_execute_onexit_table" => "crt_table_execute",
                "_invalid_parameter" => "invalid_parameter",
                "_purecall" => "purecall",
                "signal" => "crt_signal",
                "raise" => "crt_raise",
                "__pxcptinfoptrs" => "crt_exception_pointers",
                "__fpecode" => "crt_fpecode",
                "_XcptFilter" => "crt_filter_exe",
                "__CppXcptFilter" => "crt_filter_dll",
                "terminate" => "crt_terminate",
                "set_terminate" => "terminate_handler_set",
                "_get_terminate" => "terminate_handler_get",
                "unexpected" => "crt_unexpected",
                "set_unexpected" => "unexpected_handler_set",
                "_get_unexpected" => "unexpected_handler_get",
                "abort" => "crt_abort",
                "_set_abort_behavior" => "abort_behavior",
                "qsort" => "crt_sort",
                "qsort_s" => "crt_sort_s",
                "bsearch" => "crt_search",
                "bsearch_s" => "crt_search_s",
                "_get_purecall_handler" => "purecall_handler_get",
                "_set_purecall_handler" => "purecall_handler_set",
                "_invalid_parameter_noinfo" => "invalid_parameter_noinfo",
                "_invalid_parameter_noinfo_noreturn" => "invalid_parameter_noreturn",
                "_get_invalid_parameter_handler" => "invalid_handler_get",
                "_set_invalid_parameter_handler" => "invalid_handler_set",
                "_get_thread_local_invalid_parameter_handler" => "invalid_thread_handler_get",
                "_set_thread_local_invalid_parameter_handler" => "invalid_thread_handler_set",
                "_register_thread_local_exe_atexit_callback" => "register_tls_atexit",
                "GetModuleHandleA" => "get_module_handle_a",
                "GetModuleHandleW" => "get_module_handle_w",
                "GetModuleHandleExA" => "get_module_handle_ex_a",
                "GetModuleHandleExW" => "get_module_handle_ex_w",
                "GetModuleFileNameA" => "get_module_file_name_a",
                "GetModuleFileNameW" => "get_module_file_name_w",
                "RtlPcToFileHeader" => "pc_to_file_header",
                "GetProcAddress" => "get_proc_address",
                "LoadLibraryA" => "load_library_a",
                "LoadLibraryW" => "load_library_w",
                "LoadLibraryExA" => "load_library_ex_a",
                "LoadLibraryExW" => "load_library_ex_w",
                "FreeLibrary" => "free_library",
                "ResolveDelayLoadedAPI" | "LdrResolveDelayLoadedAPI" => "resolve_delay_loaded_api",
                "DelayLoadFailureHook" => "delay_load_failure_hook",
                "RaiseException" => "raise_exception",
                "RtlRaiseException" => "rtl_raise_exception",
                "RtlRaiseStatus" => "rtl_raise_status",
                "RtlCaptureContext" => "capture_context",
                "RtlRestoreContext" => "restore_context",
                "NtContinue" => "continue_context",
                "AddVectoredExceptionHandler" => "add_vectored_exception_handler",
                "RemoveVectoredExceptionHandler" => "remove_vectored_exception_handler",
                "AddVectoredContinueHandler" => "add_vectored_continue_handler",
                "RemoveVectoredContinueHandler" => "remove_vectored_continue_handler",
                "SetUnhandledExceptionFilter" => "set_unhandled_exception_filter",
                "UnhandledExceptionFilter" => "unhandled_exception_filter",
                "RtlLookupFunctionEntry" => "lookup_function_entry",
                "RtlVirtualUnwind" => "virtual_unwind",
                "RtlUnwind" => "unwind",
                "RtlUnwindEx" => "unwind_ex",
                "__C_specific_handler" => "c_specific_handler",
                "_initterm" => "initterm",
                "_initterm_e" => "initterm_e",
                "_setjmp" | "_setjmpex" => "setjmp",
                "_setjmp3" => "setjmp3",
                "longjmp" => "longjmp",
                "_except_handler4_common" => "except_handler4",
                "_except_handler3" => "except_handler3",
                "_local_unwind2" => "local_unwind2",
                "_local_unwind4" => "local_unwind4",
                "_CxxThrowException" => "cxx_throw",
                "__CxxFrameHandler3" => "cxx_frame_handler",
                "__current_exception" => "current_exception",
                "__current_exception_context" => "current_exception_context",
                _ => panic!("Unknown SDK local-service contract"),
            }
        } else {
            "sdk"
        };
        serializer.serialize_str(name)
    }
}

impl Api {
    pub fn find(architecture: Architecture, library: &str, symbol: &ImportSymbol) -> Option<Self> {
        let library = host_library(library);
        catalog().exports.iter().find_map(|item| {
            item.bindings
                .iter()
                .any(|binding| {
                    binding.supports(architecture)
                        && binding.library.eq_ignore_ascii_case(&library)
                        && match symbol {
                            ImportSymbol::Name(name) => binding.name == *name,
                            ImportSymbol::Ordinal(ordinal) => binding.ordinal == *ordinal,
                        }
                })
                .then_some(Self(item.id))
        })
    }

    pub fn named(name: &str) -> Self {
        Self::find(
            Architecture::X64,
            "kernel32.dll",
            &ImportSymbol::Name(name.into()),
        )
        .expect("SDK export is absent")
    }

    pub fn all() -> Vec<Self> {
        catalog().exports.iter().map(|item| Self(item.id)).collect()
    }

    pub fn portable(self) -> bool {
        catalog().exports[self.0 as usize].behavior == "local"
    }
    pub fn name(self) -> &'static str {
        &catalog().exports[self.0 as usize].name
    }
    pub fn parameters(self) -> &'static [Parameter] {
        &catalog().exports[self.0 as usize].parameters
    }
    pub fn result(self) -> ResultKind {
        catalog().exports[self.0 as usize].result
    }
    pub fn id(self) -> u32 {
        self.0
    }
    pub fn crt_domain(self) -> u32 {
        catalog().exports[self.0 as usize].crt_domain
    }
    pub fn bindings(self) -> &'static [ExportName] {
        &catalog().exports[self.0 as usize].bindings
    }
    pub fn convention(self) -> Convention {
        catalog().exports[self.0 as usize].convention
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Binding {
    pub address: u64,
    pub api: Api,
    pub sdk_id: u32,
    pub crt_domain: u32,
    pub parameters: &'static [Parameter],
    pub result: ResultKind,
    pub code: Vec<u8>,
}

pub struct Bound {
    pub base: u64,
    pub bytes: Vec<u8>,
    pub entries: Vec<Binding>,
    pub modules: Vec<crate::lookup::Module>,
    pub static_apis: BTreeSet<Api>,
}

pub fn bind(image: &mut LoadedImage, base: u64) -> Result<Bound, PeError> {
    let mut entries = Vec::new();
    let mut selected = BTreeMap::new();
    let mut patches = Vec::new();
    for import in &image.imports {
        let api = Api::find(image.architecture, &import.library, &import.symbol)
            .ok_or_else(|| missing(&import.library, &import.symbol))?;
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
            api.name(),
            "GetProcAddress"
                | "GetModuleHandleA"
                | "GetModuleHandleW"
                | "LoadLibraryA"
                | "LoadLibraryW"
                | "ResolveDelayLoadedAPI"
                | "LdrResolveDelayLoadedAPI"
        )
    });
    let static_apis = execution_dependencies(&apis).into_iter().collect();
    let mut bound = if lookup {
        let apis: Vec<_> = Api::all()
            .into_iter()
            .filter(|api| sdk || api.portable())
            .collect();
        let supplied = modules.images.keys().cloned().collect();
        let bound = crate::lookup::sdk(architecture, base, &apis, &supplied)?;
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
    bound.static_apis = static_apis;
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
    let expanded = execution_dependencies(entries);
    let entries = expanded.as_slice();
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
        let code = if architecture == Architecture::X64 || api.convention() == Convention::Cdecl {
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
            sdk_id: api.id(),
            crt_domain: api.crt_domain(),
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
        static_apis: entries.iter().copied().collect(),
    })
}

fn execution_dependencies(entries: &[Api]) -> Vec<Api> {
    let mut result = entries.to_vec();
    for name in ["terminate", "abort"] {
        let required = result.iter().any(|api| {
            api.crt_domain() != 3
                && match api.name() {
                    "_get_unexpected" | "set_unexpected" | "unexpected" => true,
                    "_get_terminate" | "set_terminate" | "terminate" => name == "abort",
                    _ => false,
                }
        });
        if required {
            let api = Api::all()
                .into_iter()
                .find(|api| api.name() == name && api.crt_domain() == 1)
                .expect("CRT default handler must exist in the SDK catalog");
            if !result.contains(&api) {
                result.push(api);
            }
        }
    }
    result
}
