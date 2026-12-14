use std::error::Error;
use std::fs;

use win32wasmify::cfg::ControlFlow;
use win32wasmify::effects::Analysis;
use win32wasmify::execute::Machine;
use win32wasmify::model::Program;
use win32wasmify::value::{Bits, Value};

fn main() {
    if let Err(error) = run() {
        eprintln!("win32wasmify: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    match arguments.as_slice() {
        [
            command,
            application,
            model,
            compiler,
            output,
            zig_option,
            zig,
            linker_option,
            linker,
            optimizer_option,
            optimizer,
        ] if command == "bundle"
            && zig_option == "--zig-directory"
            && linker_option == "--linker"
            && optimizer_option == "--wasm-opt" =>
        {
            win32wasmify::bundle::create(
                application.as_ref(),
                model.as_ref(),
                compiler.as_ref(),
                output.as_ref(),
                zig.as_ref(),
                linker.as_ref(),
                optimizer.as_ref(),
            )?;
        }
        [command, model, cache, profile] if command == "serve-binary" => {
            let program = Program::parse(&fs::read_to_string(model)?)?;
            let compiler = win32wasmify::service::Compiler::new(
                program,
                std::path::Path::new(cache),
                win32wasmify::backend::Profile::parse(profile)?,
            )?;
            compiler.serve_binary(std::io::stdin().lock(), std::io::stdout().lock())?;
        }
        [command, model, cache, profile] if command == "serve" => {
            let program = Program::parse(&fs::read_to_string(model)?)?;
            let compiler = win32wasmify::service::Compiler::new(
                program,
                std::path::Path::new(cache),
                win32wasmify::backend::Profile::parse(profile)?,
            )?;
            compiler.serve(std::io::stdin().lock(), std::io::stdout().lock())?;
        }
        [command, model, image, output, options @ ..] if command == "emit-pe" => {
            let mut positional = Vec::new();
            let mut trace = false;
            let mut budget = win32wasmify::aot::Budget::default();
            let mut hints = win32wasmify::hints::Hints::default();
            let mut libraries = Vec::new();
            let mut resources = Vec::new();
            let mut index = 0;
            while index < options.len() {
                match options[index].as_str() {
                    "--trace" => trace = true,
                    "--fuse-regions" => budget.fuse = true,
                    "--fuse-memory" => {
                        budget.fuse = true;
                        budget.fuse_memory = true;
                    }
                    flag @ ("--aot-entries" | "--aot-slots" | "--aot-functions" | "--aot-steps"
                    | "--unit-entries" | "--unit-slots") => {
                        index += 1;
                        let value = options
                            .get(index)
                            .ok_or_else(|| format!("{flag} requires a nonnegative integer"))?
                            .parse::<usize>()?;
                        match flag {
                            "--aot-entries" => budget.entries = value,
                            "--aot-slots" => budget.slots = value,
                            "--aot-functions" => budget.functions = value,
                            "--aot-steps" => budget.steps = value,
                            "--unit-entries" => budget.unit_entries = value,
                            "--unit-slots" => budget.unit_slots = value,
                            _ => unreachable!(),
                        }
                    }
                    "--hints" => {
                        index += 1;
                        let path = options.get(index).ok_or("--hints requires a JSON path")?;
                        hints = serde_json::from_slice(&fs::read(path)?)?;
                    }
                    "--dll" => {
                        index += 1;
                        let specification = options.get(index).ok_or("--dll requires NAME=PATH")?;
                        let (name, path) = specification
                            .split_once('=')
                            .ok_or("--dll requires NAME=PATH")?;
                        if name.is_empty() || path.is_empty() {
                            return Err("--dll requires nonempty NAME and PATH".into());
                        }
                        libraries.push(win32wasmify::loader::Library {
                            name: name.into(),
                            image: win32wasmify::pe::Image::parse(fs::read(path)?)?,
                            base: None,
                        });
                    }
                    "--runtime-dll" => {
                        index += 1;
                        let specification = options
                            .get(index)
                            .ok_or("--runtime-dll requires NAME=PATH")?;
                        let (name, path) = specification
                            .split_once('=')
                            .ok_or("--runtime-dll requires NAME=PATH")?;
                        if name.is_empty() || path.is_empty() {
                            return Err("--runtime-dll requires nonempty NAME and PATH".into());
                        }
                        resources.push(win32wasmify::loader::Resource {
                            name: name.into(),
                            bytes: fs::read(path)?,
                        });
                    }
                    flag if flag.starts_with("--") => {
                        return Err(format!("unknown emit-pe option {flag}").into());
                    }
                    _ => positional.push(options[index].clone()),
                }
                index += 1;
            }
            let options = positional.as_slice();
            if options.len() > 2 {
                return Err(
                    "expected [PROFILE] [LOAD_BASE] [--trace] [--fuse-regions|--fuse-memory] [--aot-entries N] [--aot-slots N] [--aot-functions N] [--aot-steps N] [--unit-entries N] [--unit-slots N] [--hints FILE] [--dll NAME=PATH ...] [--runtime-dll NAME=PATH ...]".into(),
                );
            }
            let program = Program::parse(&fs::read_to_string(model)?)?;
            let executable_name = std::path::Path::new(image)
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("invalid executable file name")?;
            let image = win32wasmify::pe::Image::parse(fs::read(image)?)?;
            let (profile, base_option) = if options
                .first()
                .is_some_and(|value| value == "standard32" || value == "wani-native64")
            {
                (
                    win32wasmify::backend::Profile::parse(&options[0])?,
                    options.get(1),
                )
            } else if options.len() <= 1 {
                (
                    win32wasmify::backend::Profile::WaniNative64,
                    options.first(),
                )
            } else {
                return Err("expected PROFILE followed by an optional load base".into());
            };
            let base = if let Some(value) = base_option {
                if let Some(hex) = value.strip_prefix("0x") {
                    u64::from_str_radix(hex, 16)?
                } else {
                    value.parse()?
                }
            } else {
                if profile == win32wasmify::backend::Profile::WaniNative64
                    && image.architecture == win32wasmify::pe::Architecture::X86
                {
                    0x40000000
                } else {
                    image.preferred_base
                }
            };
            win32wasmify::backend::emit_process(
                &program,
                &image,
                base,
                win32wasmify::loader::Inputs {
                    executable_name,
                    libraries: &libraries,
                    resources: &resources,
                },
                std::path::Path::new(output),
                win32wasmify::backend::EmitOptions {
                    profile,
                    hints: &hints,
                    trace,
                    budget,
                },
            )?;
        }
        [command, path, function, output, values @ ..] if command == "emit-function" => {
            let program = Program::parse(&fs::read_to_string(path)?)?;
            let symbol = program.find(function).ok_or("model function is absent")?;
            let signature = program
                .signatures
                .get(&symbol)
                .ok_or("model symbol has no function signature")?;
            if !values.is_empty() && values.len() != signature.parameters.len() {
                return Err(
                    "specialization argument count does not match the model signature".into(),
                );
            }
            let arguments = values
                .iter()
                .enumerate()
                .map(|(index, value)| {
                    if value == "?" {
                        Ok(win32wasmify::specialize::Argument::Dynamic)
                    } else {
                        let parsed = parse_value(value, &program)?;
                        let parsed =
                            if let (win32wasmify::model::Type::Bits(width), Value::Bits(bits)) =
                                (&signature.parameters[index], &parsed)
                            {
                                if bits.value.bits() > u64::from(*width) {
                                    return Err(
                                        "bitvector literal exceeds the parameter width".into()
                                    );
                                }
                                Value::Bits(Bits::new(*width, bits.value.clone()))
                            } else {
                                parsed
                            };
                        Ok(win32wasmify::specialize::Argument::Known(parsed))
                    }
                })
                .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
            let generated = win32wasmify::specialize::function_with_arguments(
                &program,
                function,
                (!values.is_empty()).then_some(arguments.as_slice()),
                Default::default(),
            )?;
            fs::write(output, generated.module.to_string())?;
            let manifest = std::path::Path::new(output).with_extension("json");
            fs::write(manifest, serde_json::to_string_pretty(&generated.manifest)?)?;
        }
        [command, path] if command == "inspect-pe" => {
            let image = win32wasmify::pe::Image::parse(fs::read(path)?)?;
            let loaded = image.load(image.preferred_base)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "architecture": image.architecture,
                    "preferred_base": image.preferred_base,
                    "entry": loaded.entry,
                    "image_size": image.image_size,
                    "sections": image.sections,
                    "imports": loaded.imports,
                    "delay_imports": loaded.delay_imports,
                    "exports": loaded.exports,
                    "tls": loaded.tls,
                    "runtime_functions": loaded.runtime_functions,
                }))?
            );
        }
        [command, path] if command == "inspect-model" => {
            let program = Program::parse(&fs::read_to_string(path)?)?;
            let analysis = Analysis::compute(&program);
            let mut blocks = 0;
            for function in program.functions.values() {
                let cfg = ControlFlow::build(&function.body)
                    .map_err(|error| format!("{}: {error}", program.decoded_name(function.name)))?;
                blocks += cfg.blocks.len();
            }
            let unknown: std::collections::BTreeSet<_> = analysis
                .effects
                .values()
                .flat_map(|effect| effect.unknown.iter())
                .collect();
            let report = serde_json::json!({
                "functions": program.functions.len(),
                "registers": program.registers.len(),
                "externals": program.externals.len(),
                "structs": program.structs.len(),
                "blocks": blocks,
                "unknown_externals": unknown,
            });
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        [command, path, function, values @ ..] if command == "eval-model" => {
            let program = Program::parse(&fs::read_to_string(path)?)?;
            let mut machine = Machine::new(&program)?;
            let arguments = values
                .iter()
                .map(|value| parse_value(value, &program))
                .collect::<Result<_, _>>()?;
            let result = machine.call_checked(function, arguments)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&result.to_json(&program))?
            );
        }
        _ => {
            return Err(concat!(
                "usage: win32wasmify inspect-model MODEL.ir\n",
                "       win32wasmify bundle APPLICATION.wasm MODEL.ir TRANSLATOR.exe OUTPUT_DIRECTORY --zig-directory DIR --linker FILE --wasm-opt FILE\n",
                "       win32wasmify inspect-pe IMAGE.exe\n",
                "       win32wasmify eval-model MODEL.ir FUNCTION [VALUE ...]\n",
                "       win32wasmify emit-function MODEL.ir FUNCTION OUTPUT.zig [ARGUMENT ...]\n",
                "       win32wasmify serve MODEL.ir CACHE_DIRECTORY PROFILE\n",
                "       win32wasmify serve-binary MODEL.ir CACHE_DIRECTORY PROFILE\n",
                "       win32wasmify emit-pe MODEL.ir IMAGE.exe OUTPUT_DIRECTORY [PROFILE] [LOAD_BASE] [--trace] [--fuse-regions|--fuse-memory] [--aot-entries N] [--aot-slots N] [--aot-functions N] [--aot-steps N] [--unit-entries N] [--unit-slots N] [--hints FILE] [--dll NAME=PATH ...] [--runtime-dll NAME=PATH ...]\n",
                "values: (), true, false, 0xHEX, decimal integer, flags:0xHEX\n",
                "specialization arguments: ? for dynamic input, a value for static input\n",
                "profiles: wani-native64 (default for emit-pe), standard32",
            )
            .into());
        }
    }
    Ok(())
}

fn parse_value(text: &str, program: &Program) -> Result<Value, Box<dyn Error>> {
    if let Some(flags) = text.strip_prefix("flags:") {
        let ty = program
            .find("rflagsbits")
            .ok_or("model has no rflagsbits record")?;
        let fields = &program.structs[&ty];
        if fields.len() != 1 {
            return Err("rflagsbits must have one field".into());
        }
        return Ok(Value::Struct {
            ty,
            fields: [(fields[0].0, parse_value(flags, program)?)].into(),
        });
    }
    match text {
        "()" => Ok(Value::Unit),
        "true" => Ok(Value::Bool(true)),
        "false" => Ok(Value::Bool(false)),
        value if value.starts_with("0x") => {
            let digits = &value[2..];
            let width = u32::try_from(digits.len())?
                .checked_mul(4)
                .ok_or("bit width overflow")?;
            let value = num_bigint::BigUint::parse_bytes(digits.as_bytes(), 16)
                .ok_or("invalid hexadecimal value")?;
            Ok(Value::Bits(Bits::new(width, value)))
        }
        value => Ok(Value::Integer(value.parse()?)),
    }
}
