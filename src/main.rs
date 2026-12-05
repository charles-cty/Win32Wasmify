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
            return Err("usage: win32wasmify inspect-model MODEL.ir\n       win32wasmify inspect-pe IMAGE.exe\n       win32wasmify eval-model MODEL.ir FUNCTION [VALUE ...]\nvalues: (), true, false, 0xHEX, decimal integer, flags:0xHEX".into());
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
