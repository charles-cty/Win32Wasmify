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
    let analysis = crate::effects::Analysis::compute(program);
    let mut evaluator = crate::execute::Machine::new(program)?;
    evaluator.limits.instructions = 50_000;
    let mut reports = BTreeMap::new();
    let mut functions = BTreeMap::new();
    for (symbol, function) in &program.functions {
        let (body, report) =
            crate::residual::function(program, function, &analysis, &mut evaluator)?;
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
    ] {
        module.bindings.push(Binding {
            name: name.into(),
            public: true,
            value: Expression::Builtin(builtin, vec![Expression::String(path.into())]),
        });
    }
    fs::create_dir_all(directory)?;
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
    ] {
        fs::write(directory.join(name), source)?;
    }
    let mut configuration = Module::default();
    configuration.bindings.push(Binding {
        name: "native64".into(),
        public: true,
        value: Expression::Bool(profile == Profile::WaniNative64),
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
    base: u64,
    entry: u64,
    stack_base: u64,
    stack_bytes: u32,
    stop: u64,
    protections: Vec<Protection>,
}

pub fn emit_pe(
    program: &Program,
    image: &crate::pe::Image,
    base: u64,
    directory: &Path,
    profile: Profile,
) -> Result<(), Box<dyn std::error::Error>> {
    use crate::pe::{Architecture, PeError};
    let loaded = image.load(base)?;
    if image.is_dll {
        return Err(PeError::Unsupported("DLL process entry".into()).into());
    }
    if !loaded.imports.is_empty() {
        return Err(PeError::Unsupported(
            "generated API and DLL import adapters are not available".into(),
        )
        .into());
    }
    if loaded.tls.is_some() {
        return Err(
            PeError::Unsupported("generated TLS initialization is not available".into()).into(),
        );
    }
    if image.directory(13).size != 0 || image.directory(14).size != 0 {
        return Err(PeError::Unsupported("delayed imports or CLR startup".into()).into());
    }
    let stack_bytes = u32::try_from(image.stack_reserve.max(0x10000))?;
    if stack_bytes > 64 * 1024 * 1024 {
        return Err(PeError::Limit("initial guest stack exceeds 64 MiB".into()).into());
    }
    let image_end = base
        .checked_add(loaded.bytes.len() as u64)
        .ok_or("image extent overflow")?;
    let mut stack_base = 0x20000000u64;
    if base < stack_base + u64::from(stack_bytes) + 0x10000 && image_end > stack_base {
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
    let manifest = ImageManifest {
        profile,
        guest64: image.architecture == Architecture::X64,
        base,
        entry: loaded.entry,
        stack_base,
        stack_bytes,
        stop,
        protections: loaded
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
    };
    emit_runtime(program, directory, profile)?;
    fs::write(directory.join("image.mem"), &loaded.bytes)?;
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
        parameters: vec![],
        result: crate::zig::Type::Signed(32),
        body: vec![Statement::Return(Expression::Call(
            Box::new(member("launcher", "run")),
            vec![
                member("model", "data"),
                Expression::Builtin("embedFile", vec![Expression::String("image.json".into())]),
                Expression::Builtin("embedFile", vec![Expression::String("image.mem".into())]),
            ],
        ))],
    });
    module.functions.push(Function {
        name: "translation_failure".into(),
        exported: true,
        parameters: vec![],
        result: crate::zig::Type::Unsigned(32),
        body: vec![Statement::Return(member("launcher", "last_error"))],
    });
    fs::write(directory.join("main.zig"), module.to_string())?;
    Ok(())
}
