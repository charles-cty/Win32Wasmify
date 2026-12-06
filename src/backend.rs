//! The generic model archive is data. Generated source refers to that archive
//! and the shared Zig semantic runtime through structured syntax nodes.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::model::{External, InstructionKind, Program, Signature, Symbol, Type};
use crate::primitive::Primitive;
use crate::zig::{Binding, Expression, Function, Module, Statement};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Standard32,
    WaniNative64,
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

#[derive(Serialize)]
struct Constructor<'a> {
    ty: Symbol,
    payload: &'a Type,
}

#[derive(Serialize)]
struct CodeInstruction<'a> {
    kind: &'a InstructionKind,
}

#[derive(Serialize)]
struct CodeFunction<'a> {
    name: Symbol,
    parameters: &'a [(Symbol, Type)],
    result: &'a Type,
    body: Vec<crate::residual::Instruction>,
}

#[derive(Serialize)]
struct CodeInitializer<'a> {
    bindings: &'a [(Symbol, Type)],
    body: Vec<CodeInstruction<'a>>,
}

#[derive(Serialize)]
struct ExecutableModel<'a> {
    signatures: &'a BTreeMap<Symbol, Signature>,
    externals: &'a BTreeMap<Symbol, External>,
    functions: BTreeMap<Symbol, CodeFunction<'a>>,
    initializers: Vec<CodeInitializer<'a>>,
    structs: &'a BTreeMap<Symbol, Vec<(Symbol, Type)>>,
    unions: &'a BTreeMap<Symbol, Vec<(Symbol, Type)>>,
    enums: &'a BTreeMap<Symbol, Vec<Symbol>>,
    tuple_fields: &'a BTreeMap<Symbol, Vec<Symbol>>,
}

#[derive(Serialize)]
struct Archive<'a> {
    schema: u32,
    program: ExecutableModel<'a>,
    global_types: BTreeMap<Symbol, Type>,
    architectural_globals: Vec<Symbol>,
    primitives: BTreeMap<Symbol, Primitive>,
    constructors: BTreeMap<Symbol, Constructor<'a>>,
    enum_members: BTreeMap<Symbol, Symbol>,
    decoded_names: Vec<String>,
}

pub fn emit_runtime(
    program: &Program,
    directory: &Path,
    profile: Profile,
) -> Result<(), Box<dyn std::error::Error>> {
    emit_runtime_with_entries(program, directory, profile, BTreeMap::new())
}

pub fn emit_runtime_with_entries(
    program: &Program,
    directory: &Path,
    profile: Profile,
    mut entries: BTreeMap<u64, crate::stage::Entry>,
) -> Result<(), Box<dyn std::error::Error>> {
    let analysis = crate::effects::Analysis::compute(program);
    let mut evaluator = crate::execute::Machine::new(program)?;
    let instructions =
        crate::compiled::instructions(program, &analysis, &mut evaluator, &mut entries);
    evaluator.limits.instructions = 50_000;
    let mut reports = BTreeMap::new();
    let mut functions = BTreeMap::new();
    for (symbol, function) in &program.functions {
        let preserved = entries
            .values()
            .flat_map(|entry| &entry.frames)
            .filter(|frame| frame.function == *symbol)
            .map(|frame| frame.pc)
            .collect();
        let (body, report) =
            crate::residual::function(program, function, &analysis, &mut evaluator, &preserved)?;
        for entry in entries.values_mut() {
            for frame in &mut entry.frames {
                if frame.function == *symbol {
                    frame.pc = report.positions[frame.pc];
                }
            }
        }
        functions.insert(
            *symbol,
            CodeFunction {
                name: *symbol,
                parameters: &function.parameters,
                result: &function.result,
                body,
            },
        );
        if report.folded_calls != 0 || report.removed_instructions != 0 {
            reports.insert(program.decoded_name(*symbol), report);
        }
    }
    let primitives = program
        .symbols
        .iter()
        .enumerate()
        .filter_map(|(index, name)| {
            let symbol = Symbol(index as u32);
            let name = program
                .externals
                .get(&symbol)
                .map(|external| external.primitive.as_str())
                .unwrap_or(name);
            Primitive::resolve(name).map(|primitive| (symbol, primitive))
        })
        .collect();
    let constructors = program
        .unions
        .iter()
        .flat_map(|(ty, fields)| {
            fields
                .iter()
                .map(|(id, payload)| (*id, Constructor { ty: *ty, payload }))
        })
        .collect();
    let enum_members = program
        .enums
        .iter()
        .flat_map(|(ty, members)| members.iter().map(|member| (*member, *ty)))
        .collect();
    let archive = Archive {
        schema: 2,
        program: ExecutableModel {
            signatures: &program.signatures,
            externals: &program.externals,
            functions,
            initializers: program
                .initializers
                .iter()
                .map(|initializer| CodeInitializer {
                    bindings: &initializer.bindings,
                    body: initializer
                        .body
                        .iter()
                        .map(|instruction| CodeInstruction {
                            kind: &instruction.kind,
                        })
                        .collect(),
                })
                .collect(),
            structs: &program.structs,
            unions: &program.unions,
            enums: &program.enums,
            tuple_fields: &program.tuple_fields,
        },
        global_types: program.globals(),
        architectural_globals: program.registers.keys().copied().collect(),
        primitives,
        constructors,
        enum_members,
        decoded_names: (0..program.symbols.len())
            .map(|id| program.decoded_name(Symbol(id as u32)))
            .collect(),
    };
    let mut module = Module::default();
    for (name, builtin, path) in [
        ("data", "embedFile", "model.bin"),
        ("runtime", "import", "machine.zig"),
        ("cpu", "import", "x86.zig"),
        ("stages", "embedFile", "stages.bin"),
        ("abi", "import", "abi.zig"),
        ("lookup", "import", "lookup.zig"),
        ("pe", "import", "pe.zig"),
        ("callback", "import", "callback.zig"),
        ("loader", "import", "loader.zig"),
    ] {
        module.bindings.push(Binding {
            name: name.into(),
            public: true,
            value: Expression::Builtin(builtin, vec![Expression::String(path.into())]),
        });
    }
    fs::create_dir_all(directory)?;
    let mut compiled = crate::compiled::runtime(program, &analysis, &mut evaluator);
    compiled.module.functions.extend(instructions.functions);
    compiled.module.bindings.push(instructions.binding);
    compiled.module.bindings.push(Binding {
        name: "instructions".into(),
        public: true,
        value: Expression::Member(
            Box::new(Expression::Identifier("instruction_set".into())),
            "instructions".into(),
        ),
    });
    compiled.module.bindings.push(Binding {
        name: "stages".into(),
        public: true,
        value: Expression::Builtin("embedFile", vec![Expression::String("stages.bin".into())]),
    });
    fs::write(
        directory.join("instructions.json"),
        serde_json::to_vec_pretty(&instructions.report)?,
    )?;
    fs::write(directory.join("semantics.zig"), compiled.module.to_string())?;
    fs::write(
        directory.join("specialization.json"),
        serde_json::to_vec_pretty(&compiled.report)?,
    )?;
    fs::write(
        directory.join("flow.zig"),
        include_str!("../runtime/flow.zig"),
    )?;
    fs::write(
        directory.join("blocks.zig"),
        crate::flow::blocks(entries.keys().copied()).to_string(),
    )?;
    fs::write(
        directory.join("regions.zig"),
        crate::flow::regions(entries.keys().copied()).to_string(),
    )?;
    fs::write(
        directory.join("stages.bin"),
        crate::archive::encode(&serde_json::json!({"schema": 1, "entries": entries}))?,
    )?;
    fs::write(
        directory.join("stages.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "entries": entries.values().map(|entry| serde_json::json!({
                "address": entry.address, "model_steps": entry.model_steps,
            "fetches": entry.fetches, "frames": entry.frames.len(),
            "dynamic_input": entry.dynamic_input.map(|symbol| program.decoded_name(symbol)),
            "operation": entry.operation,
            "continuation": entry.frames.last().map(|frame| (program.decoded_name(frame.function), frame.pc)),
            })).collect::<Vec<_>>()
        }))?,
    )?;
    fs::write(
        directory.join("optimization.json"),
        serde_json::to_vec_pretty(&reports)?,
    )?;
    fs::write(
        directory.join("model.bin"),
        crate::archive::encode(&serde_json::to_value(&archive)?)?,
    )?;
    fs::write(directory.join("model.zig"), module.to_string())?;
    for (name, source) in [
        ("value.zig", include_str!("../runtime/value.zig")),
        ("data.zig", include_str!("../runtime/data.zig")),
        ("program.zig", include_str!("../runtime/program.zig")),
        ("compiled.zig", include_str!("../runtime/compiled.zig")),
        (
            "memory.zig",
            if profile == Profile::WaniNative64 {
                include_str!("../runtime/native_memory.zig")
            } else {
                include_str!("../runtime/memory.zig")
            },
        ),
        ("primitive.zig", include_str!("../runtime/primitive.zig")),
        ("machine.zig", include_str!("../runtime/machine.zig")),
        ("x86.zig", include_str!("../runtime/x86.zig")),
        ("abi.zig", include_str!("../runtime/abi.zig")),
        ("imports.zig", include_str!("../runtime/imports.zig")),
        ("startup.zig", include_str!("../runtime/startup.zig")),
        ("lookup.zig", include_str!("../runtime/lookup.zig")),
        ("pe.zig", include_str!("../runtime/pe.zig")),
        ("library.zig", include_str!("../runtime/library.zig")),
        ("callback.zig", include_str!("../runtime/callback.zig")),
        ("loader.zig", include_str!("../runtime/loader.zig")),
    ] {
        fs::write(directory.join(name), source)?;
    }
    let mut configuration = Module::default();
    configuration.bindings.push(Binding {
        name: "native64".into(),
        public: true,
        value: Expression::Bool(profile == Profile::WaniNative64),
    });
    configuration.bindings.push(Binding {
        name: "uses_sdk".into(),
        public: true,
        value: Expression::Bool(false),
    });
    configuration.bindings.push(Binding {
        name: "has_imports".into(),
        public: true,
        value: Expression::Bool(false),
    });
    fs::write(directory.join("profile.zig"), configuration.to_string())?;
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
        profile,
        hints,
    )
}

pub fn emit_process(
    program: &Program,
    image: &crate::pe::Image,
    base: u64,
    inputs: crate::loader::Inputs<'_>,
    directory: &Path,
    profile: Profile,
    hints: &crate::hints::Hints,
) -> Result<(), Box<dyn std::error::Error>> {
    hints.validate()?;
    use crate::pe::{Architecture, PeError};
    let mut resource_bytes = Vec::new();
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
        let offset = resource_bytes.len();
        resource_bytes.extend_from_slice(&resource.bytes);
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
    let bound = crate::api::bind_registry(
        &mut process.modules,
        thunk_base,
        profile == Profile::WaniNative64,
    )?;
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
    if bound
        .modules
        .iter()
        .any(|module| process.modules.images.contains_key(&module.name))
    {
        return Err(PeError::Unsupported(
            "SDK lookup with a supplied kernel32 or kernelbase image".into(),
        )
        .into());
    }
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
    let mut image_bytes = Vec::new();
    let modules = images
        .iter()
        .zip(module_entries)
        .map(|(image, entry)| {
            let offset = image_bytes.len();
            image_bytes.extend_from_slice(&image.bytes);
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
    let mut entries = crate::stage::imports(
        program,
        &bound,
        image.architecture == Architecture::X64,
        environment_base,
    )?;
    let manifest = ImageManifest {
        profile,
        guest64: image.architecture == Architecture::X64,
        stack_base,
        stack_bytes,
        stop,
        modules,
        lookup,
        thunk_base: bound.base,
        imports: bound.entries,
        thread: thread.thread,
        files,
    };
    let no_hints = crate::hints::Hints::default();
    for (index, loaded) in images.iter().enumerate() {
        entries.extend(crate::stage::image_with_hints(
            program,
            loaded,
            image.architecture == Architecture::X64,
            if index == 0 { hints } else { &no_hints },
            Some(environment_base),
        )?);
    }
    let groups = hints.groups(base, entries.keys().copied())?;
    emit_runtime_with_entries(program, directory, profile, entries)?;
    fs::write(
        directory.join("regions.zig"),
        crate::flow::grouped_regions(groups).to_string(),
    )?;
    fs::write(
        directory.join("hints.json"),
        serde_json::to_vec_pretty(hints)?,
    )?;
    fs::write(directory.join("image.mem"), &image_bytes)?;
    fs::write(directory.join("thread.mem"), &thread.bytes)?;
    fs::write(directory.join("imports.bin"), &bound.bytes)?;
    fs::write(directory.join("files.bin"), &resource_bytes)?;
    fs::write(
        directory.join("wani_bridge.c"),
        include_str!("../runtime/wani_bridge.c"),
    )?;
    let mut configuration = Module::default();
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
    for (name, path) in [("model", "model.zig"), ("launcher", "launcher.zig")] {
        module.bindings.push(Binding {
            name: name.into(),
            public: false,
            value: Expression::Builtin("import", vec![Expression::String(path.into())]),
        });
    }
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
                member("model", "data"),
                Expression::Builtin("embedFile", vec![Expression::String("stages.bin".into())]),
                Expression::Builtin("embedFile", vec![Expression::String("image.json".into())]),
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
        ("translation_staged", "last_staged"),
        ("translation_fallback", "last_fallback"),
        ("translation_compiled", "last_compiled"),
        ("translation_lowered", "last_lowered"),
        ("translation_effects", "last_effects"),
        ("translation_promoted", "last_promoted"),
        ("translation_imports", "last_imports"),
        ("translation_tls_callbacks", "last_callbacks"),
        ("translation_dll_calls", "last_dll_calls"),
        ("translation_loader_status", "last_loader_status"),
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
    fs::write(directory.join("main.zig"), module.to_string())?;
    Ok(())
}
