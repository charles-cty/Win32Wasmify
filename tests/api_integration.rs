use std::fs;
use std::path::PathBuf;

use win32wasmify::api::{self, Api};
use win32wasmify::pe::{Image, ImportSymbol, PeError};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn termination_imports_keep_domains_and_supply_executable_defaults() {
    use win32wasmify::pe::Architecture;
    for architecture in [Architecture::X86, Architecture::X64] {
        let find = |library: &str, name: &str| {
            Api::find(architecture, library, &ImportSymbol::Name(name.into())).unwrap()
        };
        for (name, service) in [
            ("terminate", "crt_terminate"),
            ("set_terminate", "terminate_handler_set"),
            ("_get_terminate", "terminate_handler_get"),
            ("abort", "crt_abort"),
            ("_set_abort_behavior", "abort_behavior"),
        ] {
            let public = find("ucrtbase.dll", name);
            let system = find("ucrtbase.dll", &format!("_o_{name}"));
            assert_ne!(public, system);
            assert_eq!(public.crt_domain(), 1);
            assert_eq!(system.crt_domain(), 2);
            assert_eq!(serde_json::to_value(public).unwrap(), service);
            assert_eq!(serde_json::to_value(system).unwrap(), service);
        }
        assert_eq!(
            find("ucrtbase.dll", "terminate"),
            find("ucrtbase.dll", "__std_terminate")
        );
        assert_eq!(find("msvcrt.dll", "?terminate@@YAXXZ").crt_domain(), 3);
        assert_eq!(
            serde_json::to_value(find("ucrtbase.dll", "unexpected")).unwrap(),
            "crt_unexpected"
        );
    }
    let path = root().join("build/fixtures/crt-terminate32.exe");
    let bytes = fs::read(path).unwrap();
    let image = Image::parse(bytes).unwrap();
    let mut image = image.load(image.preferred_base).unwrap();
    image.imports.retain(|entry| {
        entry.library == "ucrtbase.dll"
            && entry.symbol == ImportSymbol::Name("_get_unexpected".into())
    });
    assert_eq!(image.imports.len(), 1);
    let bound = api::bind(&mut image, 0x20000000).unwrap();
    for name in ["terminate", "abort"] {
        assert!(
            bound
                .entries
                .iter()
                .any(|entry| entry.api.name() == name && entry.crt_domain == 1)
        );
    }
}

#[test]
fn crt_aliases_retain_handle_adapters_and_guest_initialization_services() {
    use win32wasmify::api::{Convention, Parameter, ResultKind};
    use win32wasmify::pe::Architecture;
    for architecture in [Architecture::X86, Architecture::X64] {
        let find = |name: &str| {
            Api::find(
                architecture,
                "ucrtbase.dll",
                &ImportSymbol::Name(name.into()),
            )
            .unwrap()
        };
        for name in [
            "_open_osfhandle",
            "_get_osfhandle",
            "_close",
            "_dup",
            "_setmode",
        ] {
            assert_ne!(find(name), find(&format!("_o_{name}")));
            assert_eq!(find(name).name(), find(&format!("_o_{name}")).name());
            assert_eq!(find(name).crt_domain(), 1);
            assert_eq!(find(&format!("_o_{name}")).crt_domain(), 2);
        }
        assert!(matches!(
            find("_open_osfhandle").parameters(),
            [Parameter::Handle, Parameter::U32]
        ));
        assert!(matches!(
            find("_get_osfhandle").result(),
            ResultKind::Handle
        ));
        assert!(matches!(find("_time32").result(), ResultKind::U32));
        for (name, service) in [("_initterm", "initterm"), ("_initterm_e", "initterm_e")] {
            let api = find(name);
            assert_eq!(api.convention(), Convention::Cdecl);
            assert!(api.portable());
            assert_eq!(
                serde_json::to_string(&api).unwrap(),
                format!("\"{service}\"")
            );
        }
    }
}

#[test]
fn crt_exit_imports_select_guest_cleanup_or_immediate_termination() {
    use win32wasmify::api::Convention;
    use win32wasmify::pe::Architecture;
    for architecture in [Architecture::X86, Architecture::X64] {
        let find = |name: &str| {
            Api::find(
                architecture,
                "ucrtbase.dll",
                &ImportSymbol::Name(name.into()),
            )
            .unwrap()
        };
        assert_eq!(find("_Exit"), find("_exit"));
        assert_ne!(find("_o__purecall"), find("_purecall"));
        assert_eq!(find("_o__purecall").name(), find("_purecall").name());
        assert_ne!(find("_o__seh_filter_exe"), find("_seh_filter_exe"));
        assert_eq!(
            find("_o__seh_filter_exe").name(),
            find("_seh_filter_exe").name()
        );
        assert_ne!(find("_o__seh_filter_dll"), find("_seh_filter_dll"));
        assert_eq!(
            find("_o__seh_filter_dll").name(),
            find("_seh_filter_dll").name()
        );
        assert_ne!(
            find("_o__initialize_onexit_table"),
            find("_initialize_onexit_table")
        );
        assert_ne!(find("exit"), find("_exit"));
        for (name, service) in [
            ("exit", "crt_exit"),
            ("_exit", "exit_process"),
            ("_cexit", "crt_cexit"),
            ("_c_exit", "crt_c_exit"),
            ("quick_exit", "crt_quick_exit"),
            ("_crt_atexit", "crt_atexit"),
            ("_crt_at_quick_exit", "crt_at_quick_exit"),
            ("_initialize_onexit_table", "crt_table_initialize"),
            ("_register_onexit_function", "crt_table_register"),
            ("_execute_onexit_table", "crt_table_execute"),
            ("_invalid_parameter_noinfo", "invalid_parameter_noinfo"),
            ("_purecall", "purecall"),
            ("signal", "crt_signal"),
            ("raise", "crt_raise"),
            ("__pxcptinfoptrs", "crt_exception_pointers"),
            ("__fpecode", "crt_fpecode"),
            ("_seh_filter_exe", "crt_filter_exe"),
            ("_seh_filter_dll", "crt_filter_dll"),
            ("_get_purecall_handler", "purecall_handler_get"),
            ("_set_purecall_handler", "purecall_handler_set"),
            (
                "_invalid_parameter_noinfo_noreturn",
                "invalid_parameter_noreturn",
            ),
            ("_get_invalid_parameter_handler", "invalid_handler_get"),
            ("_set_invalid_parameter_handler", "invalid_handler_set"),
            (
                "_get_thread_local_invalid_parameter_handler",
                "invalid_thread_handler_get",
            ),
            (
                "_set_thread_local_invalid_parameter_handler",
                "invalid_thread_handler_set",
            ),
            (
                "_register_thread_local_exe_atexit_callback",
                "register_tls_atexit",
            ),
        ] {
            let api = find(name);
            assert!(api.portable());
            assert_eq!(api.convention(), Convention::Cdecl);
            assert_eq!(serde_json::to_value(api).unwrap(), service);
        }
        let onexit = Api::find(
            architecture,
            "msvcrt.dll",
            &ImportSymbol::Name("_onexit".into()),
        )
        .unwrap();
        assert!(onexit.portable());
        assert_eq!(onexit.convention(), Convention::Cdecl);
        assert_eq!(serde_json::to_value(onexit).unwrap(), "crt_onexit");
        let invalid = Api::find(
            architecture,
            "msvcrt.dll",
            &ImportSymbol::Name("_invalid_parameter".into()),
        )
        .unwrap();
        assert_eq!(serde_json::to_value(invalid).unwrap(), "invalid_parameter");
        assert_ne!(
            find("_o__invalid_parameter_noinfo"),
            find("_invalid_parameter_noinfo")
        );
    }
}

#[test]
fn ordinary_sdk_imports_preserve_cdecl_and_dll_identity() {
    use win32wasmify::api::Convention;
    for name in ["GetCurrentProcess", "GetCurrentProcessId", "GetProcessHeap"] {
        let symbol = ImportSymbol::Name(name.into());
        for architecture in [
            win32wasmify::pe::Architecture::X86,
            win32wasmify::pe::Architecture::X64,
        ] {
            assert_eq!(
                Api::find(architecture, "kernelbase.dll", &symbol),
                Api::find(architecture, "kernel32.dll", &symbol)
            );
            assert!(Api::find(architecture, "kernel32.dll", &symbol).is_some());
        }
    }
    for width in [32, 64] {
        let image = Image::parse(
            fs::read(root().join(format!("build/fixtures/auto-api{width}.exe"))).unwrap(),
        )
        .unwrap();
        let mut loaded = image.load(image.preferred_base).unwrap();
        let bound = api::bind(&mut loaded, 0x70000000).unwrap();
        let length = Api::find(
            image.architecture,
            "msvcrt.dll",
            &ImportSymbol::Name("strlen".into()),
        )
        .unwrap();
        assert_eq!(length.convention(), Convention::Cdecl);
        let entry = bound
            .entries
            .iter()
            .find(|entry| entry.api == length)
            .unwrap();
        assert_eq!(entry.code, [0xc3]);
        assert!(
            Api::find(
                image.architecture,
                "kernel32.dll",
                &ImportSymbol::Name("strlen".into())
            )
            .is_none()
        );
        assert!(
            Api::find(
                image.architecture,
                "ntdll.dll",
                &ImportSymbol::Name("RtlNtStatusToDosError".into())
            )
            .is_some()
        );
        let thread = Api::find(
            image.architecture,
            "kernel32.dll",
            &ImportSymbol::Name("CreateThread".into()),
        )
        .expect("CreateThread requires the SDK machine adapter");
        assert!(!thread.portable());
        for name in ["ExitThread", "FreeLibraryAndExitThread"] {
            assert!(
                Api::find(
                    image.architecture,
                    "kernel32.dll",
                    &ImportSymbol::Name(name.into())
                )
                .unwrap()
                .portable()
            );
        }
    }
}

#[test]
fn crt_modes_keep_forwarding_targets_and_sdk_ownership() {
    use win32wasmify::api::Convention;
    use win32wasmify::pe::Architecture;
    for architecture in [Architecture::X86, Architecture::X64] {
        let find = |library: &str, name: &str| {
            Api::find(architecture, library, &ImportSymbol::Name(name.into())).unwrap()
        };
        let app_type = find("ucrtbase.dll", "_set_app_type");
        assert_ne!(app_type, find("ucrtbase.dll", "_o__set_app_type"));
        assert_ne!(app_type, find("msvcrt.dll", "__set_app_type"));
        for name in ["_set_app_type", "_set_new_mode", "_query_new_mode"] {
            let api = find("ucrtbase.dll", name);
            assert_eq!(api.convention(), Convention::Cdecl);
            assert!(!api.portable());
            assert_eq!(serde_json::to_value(api).unwrap(), "sdk");
        }
        assert_ne!(
            find("ucrtbase.dll", "_set_new_mode"),
            find("ucrtbase.dll", "_o__set_new_mode")
        );
    }
}

#[test]
fn crt_comparison_aliases_select_guest_cdecl_services() {
    use win32wasmify::api::Convention;
    use win32wasmify::pe::Architecture;
    for architecture in [Architecture::X86, Architecture::X64] {
        for (name, service) in [
            ("qsort", "crt_sort"),
            ("qsort_s", "crt_sort_s"),
            ("bsearch", "crt_search"),
            ("bsearch_s", "crt_search_s"),
        ] {
            let find = |library: &str, name: &str| {
                Api::find(architecture, library, &ImportSymbol::Name(name.into())).unwrap()
            };
            let api = find("ucrtbase.dll", name);
            assert_ne!(api, find("ucrtbase.dll", &format!("_o_{name}")));
            assert_eq!(
                api.name(),
                find("ucrtbase.dll", &format!("_o_{name}")).name()
            );
            assert_ne!(api, find("msvcrt.dll", name));
            assert_eq!(api.name(), find("msvcrt.dll", name).name());
            assert_eq!(api.convention(), Convention::Cdecl);
            assert!(api.portable());
            assert_eq!(serde_json::to_value(api).unwrap(), service);
        }
    }
}

#[test]
fn pe_import_binding_is_atomic_and_uses_machine_return_instructions() {
    for width in [32, 64] {
        let image = Image::parse(
            fs::read(root().join(format!("build/fixtures/win32-api{width}.exe"))).unwrap(),
        )
        .unwrap();
        let mut loaded = image.load(image.preferred_base).unwrap();
        let bound = api::bind(&mut loaded, 0x70000000).unwrap();
        assert_eq!(bound.entries.len(), 12);
        for import in &loaded.imports {
            let selected = Api::find(image.architecture, &import.library, &import.symbol).unwrap();
            let entry = bound
                .entries
                .iter()
                .find(|entry| entry.api == selected)
                .unwrap();
            let start = import.iat_rva as usize;
            let pointer = image.architecture.pointer_size();
            assert_eq!(
                &loaded.bytes[start..start + pointer],
                &entry.address.to_le_bytes()[..pointer]
            );
            if width == 64 {
                assert_eq!(entry.code, [0xc3]);
            }
        }
        if width == 32 {
            let pop = |api| {
                bound
                    .entries
                    .iter()
                    .find(|entry| entry.api == api)
                    .unwrap()
                    .code
                    .clone()
            };
            assert_eq!(pop(Api::named("SetFilePointerEx")), [0xc2, 20, 0]);
            assert_eq!(pop(Api::named("CreateFileW")), [0xc2, 28, 0]);
            assert_eq!(pop(Api::named("GetLastError")), [0xc2, 0, 0]);
        }
        let mut invalid = image.load(image.preferred_base).unwrap();
        let original = invalid.bytes.clone();
        invalid.imports.last_mut().unwrap().symbol = ImportSymbol::Name("AbsentFunction".into());
        assert!(matches!(
            api::bind(&mut invalid, 0x70000000),
            Err(PeError::UnresolvedImport { .. })
        ));
        assert_eq!(invalid.bytes, original);
        if width == 32 {
            assert!(api::bind(&mut loaded, (1_u64 << 32) - 4096).is_ok());
            assert!(api::bind(&mut loaded, (1_u64 << 32) - 4095).is_err());
        }
    }
    assert_eq!(
        Api::find(
            win32wasmify::pe::Architecture::X64,
            "KeRnElBaSe.DlL",
            &ImportSymbol::Name("GetLastError".into())
        ),
        Some(Api::named("GetLastError"))
    );
    assert_eq!(
        Api::find(
            win32wasmify::pe::Architecture::X86,
            "kernel32.dll",
            &ImportSymbol::Ordinal(0)
        ),
        None
    );
}

#[test]
fn default_mingw_startup_loads_and_binds_at_both_guest_widths() {
    for width in [32, 64] {
        let path = root().join(format!("build/fixtures/crt-main{width}.exe"));
        let image = Image::parse(fs::read(path).unwrap()).unwrap();
        let base = image.preferred_base.max(0x4000_0000);
        let mut process = win32wasmify::loader::Process::load(&image, base, &[], true).unwrap();
        let bound = api::bind_registry(&mut process.modules, 0x2000_0000, true).unwrap();
        for name in ["TlsGetValue", "__setusermatherr"] {
            let entry = bound
                .entries
                .iter()
                .find(|entry| entry.api.name() == name)
                .unwrap();
            assert!(entry.api.portable());
            if name == "__setusermatherr" {
                assert_eq!(entry.api.convention(), api::Convention::Cdecl);
                assert_ne!(entry.crt_domain, 0);
            }
        }
    }
}
