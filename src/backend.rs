//! Compile the Sail model and PE process into standalone typed Zig source.
use std::fs;
use std::io::Write;
use std::path::Path;

use serde::Serialize;

use crate::model::Program;
use crate::zig::{Binding, Expression, Function, Module, Statement};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Standard32,
    WaniNative64,
}

pub struct EmitOptions<'a> {
    pub profile: Profile,
    pub hints: &'a crate::hints::Hints,
    pub trace: bool,
    pub budget: crate::aot::Budget,
}

fn configuration_expression(value: &serde_json::Value, field: &str) -> Expression {
    match value {
        serde_json::Value::Null => Expression::Null,
        serde_json::Value::Bool(value) => Expression::Bool(*value),
        serde_json::Value::Number(value) => Expression::Integer(
            value
                .to_string()
                .parse()
                .expect("PE metadata contains only integers"),
        ),
        serde_json::Value::String(value) => {
            if matches!(field, "profile" | "api" | "result" | "parameters") {
                Expression::EnumLiteral(value.clone())
            } else {
                Expression::String(value.clone())
            }
        }
        serde_json::Value::Array(values) => Expression::AddressOf(Box::new(Expression::Tuple(
            values
                .iter()
                .map(|value| configuration_expression(value, field))
                .collect(),
        ))),
        serde_json::Value::Object(fields) => Expression::Struct(
            fields
                .iter()
                .map(|(field, value)| (field.clone(), configuration_expression(value, field)))
                .collect(),
        ),
    }
}

impl Profile {
    pub fn parse(text: &str) -> Result<Self, Box<dyn std::error::Error>> {
        match text {
            "standard32" => Ok(Self::Standard32),
            "wani-native64" => Ok(Self::WaniNative64),
            _ => Err("unknown execution profile".into()),
        }
    }
}

fn emit_runtime(directory: &Path, profile: Profile) -> Result<(), Box<dyn std::error::Error>> {
    for (name, source) in [
        ("support.zig", include_str!("../runtime/support.zig")),
        ("allocation.zig", include_str!("../runtime/allocation.zig")),
        ("control.zig", include_str!("../runtime/control.zig")),
        ("number.zig", include_str!("../runtime/number.zig")),
        (
            "translation.zig",
            include_str!("../runtime/translation.zig"),
        ),
        (
            "translation-exports.zig",
            include_str!("../runtime/translation-exports.zig"),
        ),
        ("x86.zig", include_str!("../runtime/x86.zig")),
        ("abi.zig", include_str!("../runtime/abi.zig")),
        ("imports.zig", include_str!("../runtime/imports.zig")),
        ("startup.zig", include_str!("../runtime/startup.zig")),
        ("lookup.zig", include_str!("../runtime/lookup.zig")),
        ("pe.zig", include_str!("../runtime/pe.zig")),
        ("library.zig", include_str!("../runtime/library.zig")),
        ("callback.zig", include_str!("../runtime/callback.zig")),
        ("delay.zig", include_str!("../runtime/delay.zig")),
        ("context.zig", include_str!("../runtime/context.zig")),
        ("unwind.zig", include_str!("../runtime/unwind.zig")),
        ("exceptions.zig", include_str!("../runtime/exceptions.zig")),
        ("seh.zig", include_str!("../runtime/seh.zig")),
        ("cpp.zig", include_str!("../runtime/cpp.zig")),
        ("crt.zig", include_str!("../runtime/crt.zig")),
        ("tls.zig", include_str!("../runtime/tls.zig")),
        ("matherr.zig", include_str!("../runtime/matherr.zig")),
        ("signals.zig", include_str!("../runtime/signals.zig")),
        ("compare.zig", include_str!("../runtime/compare.zig")),
        ("loader.zig", include_str!("../runtime/loader.zig")),
        ("flow.zig", include_str!("../runtime/flow.zig")),
        (
            "memory.zig",
            if profile == Profile::WaniNative64 {
                include_str!("../runtime/native_memory.zig")
            } else {
                include_str!("../runtime/memory.zig")
            },
        ),
    ] {
        fs::write(directory.join(name), source)?;
    }
    Ok(())
}

#[derive(Serialize)]
struct Protection {
    start: u32,
    length: u32,
    read: bool,
    write: bool,
    execute: bool,
}

#[derive(Serialize)]
struct ImageManifest {
    profile: Profile,
    guest64: bool,
    stack_base: u64,
    stack_bytes: u32,
    stop: u64,
    modules: Vec<ModuleManifest>,
    lookup: Vec<crate::lookup::Module>,
    api_sets: Vec<crate::lookup::Alias>,
    thunk_base: u64,
    imports: Vec<crate::api::Binding>,
    thread: crate::startup::Thread,
    files: Vec<FileManifest>,
}

#[derive(Serialize)]
struct FileManifest {
    name: String,
    offset: usize,
    bytes: usize,
}

#[derive(Serialize)]
struct ModuleManifest {
    state: crate::startup::Module,
    offset: usize,
    bytes: usize,
    protections: Vec<Protection>,
}

pub fn emit_pe(
    program: &Program,
    image: &crate::pe::Image,
    base: u64,
    directory: &Path,
    profile: Profile,
) -> Result<(), Box<dyn std::error::Error>> {
    emit_pe_with_hints(
        program,
        image,
        base,
        directory,
        profile,
        &crate::hints::Hints::default(),
    )
}

pub fn emit_pe_with_hints(
    program: &Program,
    image: &crate::pe::Image,
    base: u64,
    directory: &Path,
    profile: Profile,
    hints: &crate::hints::Hints,
) -> Result<(), Box<dyn std::error::Error>> {
    emit_process(
        program,
        image,
        base,
        crate::loader::Inputs {
            executable_name: "main.exe",
            libraries: &[],
            resources: &[],
        },
        directory,
        EmitOptions {
            profile,
            hints,
            trace: false,
            budget: Default::default(),
        },
    )
}

pub fn emit_process(
    program: &Program,
    image: &crate::pe::Image,
    base: u64,
    inputs: crate::loader::Inputs<'_>,
    directory: &Path,
    options: EmitOptions<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    let EmitOptions { profile, hints, .. } = options;
    hints.validate()?;
    use crate::pe::{Architecture, PeError};
    let mut resource_bytes = 0;
    let mut files = Vec::new();
    let mut resource_names = std::collections::BTreeSet::new();
    for resource in inputs.resources {
        if resource.name.is_empty()
            || !resource.name.is_ascii()
            || resource
                .name
                .bytes()
                .any(|byte| matches!(byte, b'/' | b'\\' | b':' | 0))
        {
            return Err(PeError::Unsupported(
                "runtime resource name must be an ASCII basename".into(),
            )
            .into());
        }
        let mut name = resource.name.to_ascii_lowercase();
        if !name.contains('.') {
            name.push_str(".dll");
        }
        if !resource_names.insert(name.clone()) {
            return Err(PeError::Malformed(format!("duplicate runtime resource {name}")).into());
        }
        let offset = resource_bytes;
        resource_bytes += resource.bytes.len();
        files.push(FileManifest {
            name,
            offset,
            bytes: resource.bytes.len(),
        });
    }
    let mut process = crate::loader::Process::load(
        image,
        base,
        inputs.libraries,
        profile == Profile::WaniNative64,
    )?;
    if process
        .modules
        .images
        .values()
        .any(|image| image.tls.as_ref().is_some_and(|tls| tls.zero_fill != 0))
    {
        return Err(PeError::Unsupported(
            "Windows initialization for nonzero TLS SizeOfZeroFill is not established".into(),
        )
        .into());
    }
    let stack_bytes = u32::try_from(
        image
            .stack_reserve
            .max(0x10000)
            .checked_add(0xffff)
            .ok_or("stack reservation overflow")?
            & !0xffff,
    )?;
    if stack_bytes > 64 * 1024 * 1024 {
        return Err(PeError::Limit("initial guest stack exceeds 64 MiB".into()).into());
    }
    let image_end = process
        .modules
        .images
        .values()
        .map(|image| image.base + image.bytes.len() as u64)
        .max()
        .unwrap();
    let image_start = process
        .modules
        .images
        .values()
        .map(|image| image.base)
        .min()
        .unwrap();
    let mut stack_base = 0x20000000u64;
    if image_start < stack_base + u64::from(stack_bytes) + 0x10000 && image_end > stack_base {
        stack_base = image_end
            .checked_add(0xffff)
            .ok_or("stack placement overflow")?
            & !0xffff;
    }
    let stop = stack_base
        .checked_add(u64::from(stack_bytes) + 0x1000)
        .ok_or("return boundary overflow")?;
    if image.architecture == Architecture::X86 && stop > u64::from(u32::MAX) {
        return Err(PeError::Unsupported("PE32 stack placement above 4 GiB".into()).into());
    }
    let mut thunk_base = stop
        .checked_add(0xffff)
        .ok_or("import placement overflow")?
        & !0xffff;
    if thunk_base < image_end
        && image_start
            < thunk_base
                .checked_add(0x10000)
                .ok_or("import extent overflow")?
    {
        thunk_base = image_end
            .checked_add(0xffff)
            .ok_or("import placement overflow")?
            & !0xffff;
    }
    let mut bound = crate::api::bind_registry(
        &mut process.modules,
        thunk_base,
        profile == Profile::WaniNative64,
    )?;
    if process.modules.images.values().any(|image| {
        bound.base < image.base + image.bytes.len() as u64
            && image.base < bound.base + bound.bytes.len() as u64
    }) {
        thunk_base = image_end
            .checked_add(0xffff)
            .ok_or("import placement overflow")?
            & !0xffff;
        bound = crate::api::bind_registry(
            &mut process.modules,
            thunk_base,
            profile == Profile::WaniNative64,
        )?;
    }
    let mut lookup = vec![crate::lookup::Module {
        name: inputs.executable_name.into(),
        base,
        bytes: process.modules.images[crate::loader::MAIN].bytes.len(),
        sdk: false,
    }];
    lookup.extend(process.order.iter().map(|name| crate::lookup::Module {
        name: name.clone(),
        base: process.modules.images[name].base,
        bytes: process.modules.images[name].bytes.len(),
        sdk: false,
    }));
    lookup.extend(bound.modules.clone());
    let uses_sdk = bound.entries.iter().any(|entry| !entry.api.portable());
    let (mut images, module_entries) = process.into_images();
    let environment_base = image_end
        .max(bound.base + bound.bytes.len() as u64)
        .max(stop + 0x10000)
        .checked_add(0xffff)
        .ok_or("thread placement overflow")?
        & !0xffff;
    let thread = crate::startup::ThreadImage::prepare_modules(
        &mut images,
        environment_base,
        stack_base,
        stack_bytes,
    )?;
    let has_imports = !bound.entries.is_empty();
    let mut image_bytes = 0;
    let modules = images
        .iter()
        .zip(module_entries)
        .map(|(image, entry)| {
            let offset = image_bytes;
            image_bytes += image.bytes.len();
            ModuleManifest {
                state: crate::startup::Module {
                    base: image.base,
                    entry,
                    tls_directory: image.tls.as_ref().map(|tls| tls.directory_address),
                },
                offset,
                bytes: image.bytes.len(),
                protections: image
                    .protections
                    .iter()
                    .map(|(range, permissions)| Protection {
                        start: range.start,
                        length: range.end - range.start,
                        read: permissions.read,
                        write: permissions.write,
                        execute: permissions.execute,
                    })
                    .collect(),
            }
        })
        .collect();
    fs::create_dir_all(directory)?;
    let (semantics, addresses, mut metrics) = crate::aot::compile(
        program,
        &images,
        &bound,
        environment_base,
        directory,
        &options,
    )?;
    let groups = hints.groups(base, addresses.into_iter())?;
    let start = std::time::Instant::now();
    let output = directory.join("semantics.zig");
    crate::zig::write_module(&output, &semantics)?;
    metrics.printing_us += start.elapsed().as_micros();
    metrics.zig_bytes += fs::metadata(&output)?.len();
    drop(semantics);
    emit_runtime(directory, profile)?;
    let manifest = ImageManifest {
        profile,
        guest64: image.architecture == Architecture::X64,
        stack_base,
        stack_bytes,
        stop,
        modules,
        lookup,
        api_sets: crate::api::catalog()
            .api_sets
            .iter()
            .map(|(contract, host)| crate::lookup::Alias {
                contract: contract.clone(),
                host: host.clone(),
            })
            .collect(),
        thunk_base: bound.base,
        imports: bound.entries,
        thread: thread.thread,
        files,
    };
    crate::zig::write_module(
        &directory.join("blocks.zig"),
        &crate::flow::blocks(groups.iter().flatten().copied()),
    )?;
    crate::zig::write_module(
        &directory.join("regions.zig"),
        &crate::flow::grouped_regions(groups),
    )?;
    fs::write(
        directory.join("hints.json"),
        serde_json::to_vec_pretty(hints)?,
    )?;
    let mut memory = fs::File::create(directory.join("image.mem"))?;
    for loaded in images {
        memory.write_all(&loaded.bytes)?;
    }
    fs::write(directory.join("thread.mem"), &thread.bytes)?;
    fs::write(directory.join("imports.bin"), &bound.bytes)?;
    let mut resources = fs::File::create(directory.join("files.bin"))?;
    for resource in inputs.resources {
        resources.write_all(&resource.bytes)?;
    }
    let mut configuration = Module::default();
    configuration.bindings.push(Binding {
        name: "unit_count".into(),
        public: true,
        value: Expression::Integer(metrics.units.len().into()),
    });
    configuration.bindings.push(Binding {
        name: "native64".into(),
        public: true,
        value: Expression::Bool(profile == Profile::WaniNative64),
    });
    configuration.bindings.push(Binding {
        name: "uses_sdk".into(),
        public: true,
        value: Expression::Bool(uses_sdk),
    });
    configuration.bindings.push(Binding {
        name: "has_imports".into(),
        public: true,
        value: Expression::Bool(has_imports),
    });
    configuration.bindings.push(Binding {
        name: "sdk_abi".into(),
        public: true,
        value: Expression::Integer(crate::api::catalog().abi.parse()?),
    });
    fs::write(directory.join("profile.zig"), configuration.to_string())?;
    fs::write(directory.join("image.json"), serde_json::to_vec(&manifest)?)?;
    fs::write(
        directory.join("launcher.zig"),
        include_str!("../runtime/launcher.zig"),
    )?;
    fs::write(
        directory.join("build.zig"),
        include_str!("../runtime/build-output.zig"),
    )?;
    let mut module = Module::default();
    module.comptime.push(Statement::Discard(Expression::Builtin(
        "import",
        vec![Expression::String("translation-exports.zig".into())],
    )));
    module.bindings.push(Binding {
        name: "launcher".into(),
        public: false,
        value: Expression::Builtin("import", vec![Expression::String("launcher.zig".into())]),
    });
    let member = |base: &str, name: &str| {
        Expression::Member(Box::new(Expression::Identifier(base.into())), name.into())
    };
    module.functions.push(Function {
        name: "wani_main".into(),
        exported: true,
        c_calling_convention: false,
        parameters: vec![],
        result: crate::zig::Type::Signed(32),
        body: vec![Statement::Return(Expression::Call(
            Box::new(member("launcher", "run")),
            vec![
                configuration_expression(&serde_json::to_value(&manifest)?, ""),
                Expression::Builtin("embedFile", vec![Expression::String("image.mem".into())]),
                Expression::Builtin("embedFile", vec![Expression::String("imports.bin".into())]),
                Expression::Builtin("embedFile", vec![Expression::String("thread.mem".into())]),
                Expression::Builtin("embedFile", vec![Expression::String("files.bin".into())]),
            ],
        ))],
    });
    module.functions.push(Function {
        name: "translation_failure".into(),
        exported: true,
        c_calling_convention: false,
        parameters: vec![],
        result: crate::zig::Type::Unsigned(32),
        body: vec![Statement::Return(member("launcher", "last_error"))],
    });
    for (export, field) in [
        ("translation_imports", "last_imports"),
        ("translation_tls_callbacks", "last_callbacks"),
        ("translation_dll_calls", "last_dll_calls"),
        ("translation_loader_status", "last_loader_status"),
        ("translation_pc", "last_pc"),
        ("translation_fault_address", "last_fault"),
        ("translation_exception_code", "last_exception_code"),
        ("translation_exception_address", "last_exception_address"),
        (
            "translation_exception_parameter",
            "last_exception_parameter",
        ),
    ] {
        module.functions.push(Function {
            name: export.into(),
            exported: true,
            c_calling_convention: false,
            parameters: vec![],
            result: crate::zig::Type::Unsigned(64),
            body: vec![Statement::Return(member("launcher", field))],
        });
    }
    crate::zig::write_module(&directory.join("main.zig"), &module)?;
    metrics.peak_rss_kib = crate::aot::peak_rss_kib();
    fs::write(
        directory.join("translation.json"),
        serde_json::to_vec_pretty(&metrics)?,
    )?;
    Ok(())
}
