//! Host-owned model compiler and code cache. Application modules send values,
//! never model instructions or suspended interpreter frames.
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use num_bigint::BigInt;
use serde::{Deserialize, Serialize};

use crate::backend::Profile;
use crate::model::{Program, Type};
use crate::value::{Bits, Value};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u32,
    pub trace: bool,
    pub model: String,
    pub abi: serde_json::Value,
    pub address: serde_json::Value,
    pub state: BTreeMap<String, serde_json::Value>,
    pub code: Vec<u8>,
    pub code_length: usize,
}

#[derive(Serialize)]
pub struct Response {
    pub version: u32,
    pub abi: String,
    pub module: PathBuf,
}

fn number(value: &serde_json::Value) -> Result<BigInt> {
    match value {
        serde_json::Value::String(text) => Ok(text.parse()?),
        serde_json::Value::Number(value) => Ok(value.to_string().parse()?),
        _ => Err("Translation request integer has the wrong type".into()),
    }
}

fn decode(program: &Program, ty: &Type, value: &serde_json::Value) -> Result<Value> {
    Ok(match ty {
        Type::Unit => Value::Unit,
        Type::Bool => Value::Bool(value.as_bool().ok_or("Expected a Boolean model value")?),
        Type::Integer | Type::MachineInteger => Value::Integer(number(value)?),
        Type::Bits(width) => {
            let integer = number(value)?;
            let bits = Bits::from_integer(*width, &integer);
            if bits.unsigned() != integer {
                return Err("Architectural bitvector is outside its width".into());
            }
            Value::Bits(bits)
        }
        Type::String => Value::String(value.as_str().ok_or("Expected model string")?.into()),
        Type::Struct(id) => Value::Struct {
            ty: *id,
            fields: program.structs[id]
                .iter()
                .map(|(field, ty)| {
                    let value = value
                        .get(format!("m{}", field.0))
                        .ok_or("Missing model field")?;
                    Ok((*field, decode(program, ty, value)?))
                })
                .collect::<Result<_>>()?,
        },
        Type::Union(id) => {
            let object = value.as_object().ok_or("Expected tagged model value")?;
            if object.len() != 1 {
                return Err("Model union requires one active field".into());
            }
            let (constructor, ty) = program.unions[id]
                .iter()
                .find(|(tag, _)| object.contains_key(&format!("c{}", tag.0)))
                .ok_or("Unknown model constructor")?;
            Value::Union {
                ty: *id,
                constructor: *constructor,
                payload: Box::new(decode(
                    program,
                    ty,
                    &object[&format!("c{}", constructor.0)],
                )?),
            }
        }
        Type::Enum(id) => {
            let wanted = value.as_str().ok_or("Expected model enumeration")?;
            let member = program.enums[id]
                .iter()
                .find(|member| program.decoded_name(**member) == wanted)
                .ok_or("Unknown model enum member")?;
            Value::Enum {
                ty: *id,
                member: *member,
            }
        }
        Type::FixedVector(count, ty) => {
            let values = value.as_array().ok_or("Expected model vector")?;
            if values.len() != *count as usize {
                return Err("Architectural vector has the wrong length".into());
            }
            Value::Vector(
                values
                    .iter()
                    .map(|value| decode(program, ty, value))
                    .collect::<Result<_>>()?,
            )
        }
        _ => return Err("Architectural request contains an unsupported state type".into()),
    })
}

pub struct Compiler {
    model: Program,
    directory: PathBuf,
    profile: Profile,
    identity: String,
    zig: PathBuf,
    linker: PathBuf,
    optimizer: PathBuf,
}

struct PendingModule(PathBuf);

impl Drop for PendingModule {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Compiler {
    fn tool(name: &str) -> Result<PathBuf> {
        let executable = if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.into()
        };
        let base = std::env::current_exe()?
            .parent()
            .ok_or("Compiler has no parent directory")?
            .to_path_buf();
        let packaged = if name == "zig" {
            base.join("tools/zig").join(&executable)
        } else {
            base.join("tools").join(&executable)
        };
        Ok(if packaged.is_file() {
            packaged
        } else {
            executable.into()
        })
    }

    pub fn new(model: Program, directory: &Path, profile: Profile) -> Result<Self> {
        use sha2::Digest;
        let zig = Self::tool("zig")?;
        let linker = Self::tool("wasm-ld")?;
        let optimizer = Self::tool("wasm-opt")?;
        let version = Command::new(&zig).arg("version").output()?;
        if !version.status.success() {
            return Err("Cannot identify the Zig compiler".into());
        }
        let mut digest = sha2::Sha256::new();
        digest.input(&version.stdout);
        let linker_output = Command::new(&linker).arg("--version").output()?;
        if !linker_output.status.success() {
            return Err("Cannot identify the Wasm linker".into());
        }
        let linker_version = String::from_utf8(linker_output.stdout)?;
        if profile == Profile::WaniNative64
            && linker_version
                .split_whitespace()
                .nth(1)
                .and_then(|version| version.split('.').next())
                .and_then(|major| major.parse::<u32>().ok())
                .is_none_or(|major| major < 21)
        {
            return Err("WANI native64 code modules require Wasm LLD 21 or newer".into());
        }
        digest.input(linker_version.as_bytes());
        let optimizer_version = Command::new(&optimizer).arg("--version").output()?;
        if !optimizer_version.status.success() {
            return Err("Cannot identify Binaryen wasm-opt".into());
        }
        digest.input(&optimizer_version.stdout);
        for source in [
            &include_bytes!("service.rs")[..],
            &include_bytes!("translate.rs")[..],
            &include_bytes!("abstract_domain.rs")[..],
            &include_bytes!("direct.rs")[..],
            &include_bytes!("execute.rs")[..],
            &include_bytes!("value.rs")[..],
            &include_bytes!("primitive.rs")[..],
            &include_bytes!("stage.rs")[..],
            &include_bytes!("effects.rs")[..],
            &include_bytes!("model.rs")[..],
            &include_bytes!("runtime.rs")[..],
            &include_bytes!("specialize.rs")[..],
            &include_bytes!("cfg.rs")[..],
            &include_bytes!("zig.rs")[..],
            &include_bytes!("../runtime/support.zig")[..],
            &include_bytes!("../runtime/number.zig")[..],
            &include_bytes!("../runtime/translation.zig")[..],
            &include_bytes!("../runtime/allocation.zig")[..],
            &include_bytes!("../runtime/code-profile.zig")[..],
            &include_bytes!("../runtime/code-entry.zig")[..],
            &include_bytes!("../runtime/memory.zig")[..],
            &include_bytes!("../runtime/native_memory.zig")[..],
        ] {
            digest.input(source);
        }
        let identity = format!("{:x}", digest.result());
        fs::create_dir_all(directory)?;
        Ok(Self {
            model,
            directory: fs::canonicalize(directory)?,
            profile,
            identity,
            zig,
            linker,
            optimizer,
        })
    }

    pub fn compile(&self, request: Request) -> Result<Response> {
        use num_traits::ToPrimitive;
        if request.version != 1
            || request.model != self.model.identity
            || request.code_length == 0
            || request.code_length > 128
            || request.code_length > request.code.len()
        {
            return Err("Invalid host translation request".into());
        }
        let address = number(&request.address)?
            .to_u64()
            .ok_or("Guest PC exceeds 64 bits")?;
        let abi = number(&request.abi)?
            .to_u64()
            .ok_or("Invalid ABI fingerprint")?;
        let mut cpu = crate::runtime::X86::user64(&self.model)?;
        let mut state = BTreeMap::new();
        for (id, ty) in self.model.globals() {
            let value = request
                .state
                .get(&format!("g{}", id.0))
                .ok_or("Translation request omits architectural state")?;
            state.insert(id, decode(&self.model, &ty, value)?);
        }
        if state[&self.model.find("rip").ok_or("Model has no PC")?]
            .bits()?
            .value
            .to_u64()
            != Some(address)
        {
            return Err("Translation request PC differs from architectural PC".into());
        }
        cpu.machine.globals = state;
        cpu.machine.memory.map(
            address,
            request.code[..request.code_length].to_vec(),
            crate::memory::Permissions::READ_EXECUTE,
        )?;
        let mut entries = BTreeMap::new();
        let entry = crate::stage::instruction(cpu.clone(), address)?
            .ok_or_else(|| format!("Instruction at {address:#x} is outside the model execution profile (bytes {:02x?})", &request.code[..request.code_length.min(15)]))?;
        entries.insert(address, entry);
        // Decoders only suggest nearby entries. Each entry is staged through
        // Sail, guarded independently, and misses still accept any byte address.
        let mut addresses = std::collections::BTreeSet::new();
        for bitness in [32, 64] {
            let mut decoder = iced_x86::Decoder::with_ip(
                bitness,
                &request.code[..request.code_length],
                address,
                iced_x86::DecoderOptions::NONE,
            );
            while decoder.can_decode() && addresses.len() < 16 {
                let instruction = decoder.decode();
                if !instruction.is_invalid() {
                    addresses.insert(instruction.ip());
                }
            }
        }
        for candidate in addresses {
            if candidate == address || entries.len() >= 16 {
                continue;
            }
            if let Some(entry) = crate::stage::instruction(cpu.clone(), candidate)? {
                entries.insert(candidate, entry);
            }
        }
        let entry = &entries[&address];
        let key = serde_json::to_vec(&(
            &self.identity,
            &self.model.identity,
            1u32,
            abi,
            self.profile,
            request.trace,
            address,
            &entry.inputs,
            &entry.configuration,
            &entry.code,
            request.code_length,
            &request.code,
        ))?;
        use sha2::Digest;
        let published = self
            .directory
            .join(format!("{:x}", sha2::Sha256::digest(&key)));
        let published_output = published.join("code.wasm");
        if published_output.exists() {
            if fs::read(published.join("key.json"))? != key {
                return Err("Translation cache identity collision".into());
            }
            return Ok(Response {
                version: 1,
                abi: abi.to_string(),
                module: published_output,
            });
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let pending = PendingModule(
            self.directory
                .join(format!("pending-{}-{stamp}", std::process::id())),
        );
        let directory = &pending.0;
        fs::create_dir(directory)?;
        let output = directory.join("code.wasm");
        let compile_entries = |entries: &BTreeMap<u64, crate::stage::Entry>| {
            let (program, compiled) = crate::translate::batch(&self.model, entries, request.trace)?;
            crate::direct::compile_with_entries(&program, &compiled, request.trace)
        };
        let module = compile_entries(&entries).or_else(|failure| {
            if entries.len() == 1 {
                return Err(failure);
            }
            // Optional discovery cannot make a supported current entry fail.
            entries.retain(|pc, _| *pc == address);
            compile_entries(&entries)
        })?;
        fs::write(directory.join("semantics.zig"), module.to_string())?;
        for (name, source) in [
            ("main.zig", include_str!("../runtime/code-entry.zig")),
            ("support.zig", include_str!("../runtime/support.zig")),
            ("number.zig", include_str!("../runtime/number.zig")),
            ("allocation.zig", include_str!("../runtime/allocation.zig")),
            ("profile.zig", include_str!("../runtime/code-profile.zig")),
            (
                "translation.zig",
                include_str!("../runtime/translation.zig"),
            ),
            (
                "memory.zig",
                if self.profile == Profile::WaniNative64 {
                    include_str!("../runtime/native_memory.zig")
                } else {
                    include_str!("../runtime/memory.zig")
                },
            ),
        ] {
            fs::write(directory.join(name), source)?;
        }
        let target = if self.profile == Profile::WaniNative64 {
            "wasm64-freestanding"
        } else {
            "wasm32-freestanding"
        };
        let object = directory.join("code.o");
        let mut compile = Command::new(&self.zig);
        compile.arg("build-obj");
        if self.profile == Profile::WaniNative64 {
            compile.args(["-mcpu", "baseline+atomics+bulk_memory+tail_call"]);
        }
        checked(
            compile
                .arg(directory.join("main.zig"))
                .args([
                    "-target",
                    target,
                    "-O",
                    "ReleaseFast",
                    "-fllvm",
                    "-fPIC",
                    "-fsingle-threaded",
                    "-fstrip",
                    "-fcompiler-rt",
                ])
                .arg(format!("-femit-bin={}", object.display())),
        )?;
        let mut link = Command::new(&self.linker);
        if self.profile == Profile::WaniNative64 {
            link.arg("--shared-memory");
        }
        checked(
            link.args([
                "-m",
                if self.profile == Profile::WaniNative64 {
                    "wasm64"
                } else {
                    "wasm32"
                },
                "--shared",
                "--experimental-pic",
                "--import-memory=wani_v6,memory",
                "--import-table",
                "--export=w32w_code_enter",
                "--export=w32w_code_abi",
                "--export=w32w_code_count",
                "--export=w32w_code_address",
                if request.trace {
                    "--strip-debug"
                } else {
                    "--strip-all"
                },
            ])
            .arg(&object)
            .arg("-o")
            .arg(&output),
        )?;
        let optimized = directory.join("optimized.wasm");
        let mut optimize = Command::new(&self.optimizer);
        optimize.args([
            "-Oz",
            "--enable-mutable-globals",
            "--enable-nontrapping-float-to-int",
            "--enable-bulk-memory",
            "--enable-sign-ext",
            "--enable-tail-call",
            "--enable-multivalue",
            "--enable-extended-const",
            "--enable-bulk-memory-opt",
            "--enable-call-indirect-overlong",
        ]);
        if self.profile == Profile::WaniNative64 {
            optimize.args(["--enable-memory64", "--enable-threads"]);
        }
        if request.trace {
            optimize.arg("-g");
        }
        checked(optimize.arg(&output).arg("-o").arg(&optimized))?;
        fs::remove_file(&output)?;
        fs::rename(optimized, &output)?;
        fs::write(directory.join("key.json"), key)?;
        if let Err(failure) = fs::rename(directory, &published) {
            // Another compiler process can publish the same content first.
            if !published_output.exists()
                || fs::read(published.join("key.json"))? != fs::read(directory.join("key.json"))?
            {
                return Err(failure.into());
            }
        }
        Ok(Response {
            version: 1,
            abi: abi.to_string(),
            module: published_output,
        })
    }

    pub fn compile_image(&self, name: &str, bytes: &[u8]) -> Result<Response> {
        use sha2::Digest;
        if self.profile != Profile::WaniNative64
            || name.is_empty()
            || name.len() > 1024
            || name.contains(['/', '\\', '\0'])
            || bytes.len() > 256 * 1024 * 1024
        {
            return Err("Invalid child image request".into());
        }
        let archive = include_bytes!(concat!(env!("OUT_DIR"), "/wani-win32.a"));
        let mut digest = sha2::Sha256::new();
        digest.input(self.identity.as_bytes());
        digest.input(self.model.identity.as_bytes());
        digest.input(include_bytes!("backend.rs"));
        digest.input(include_bytes!("../runtime/launcher.zig"));
        digest.input(include_bytes!("../runtime/loader.zig"));
        digest.input(include_bytes!("../runtime/control.zig"));
        for source in [
            include_bytes!("../runtime/imports.zig").as_slice(),
            include_bytes!("../runtime/startup.zig").as_slice(),
            include_bytes!("../runtime/build-output.zig").as_slice(),
            include_bytes!("../runtime/native_memory.zig").as_slice(),
            include_bytes!("../runtime/pe.zig").as_slice(),
            include_bytes!("../runtime/library.zig").as_slice(),
            include_bytes!("../runtime/callback.zig").as_slice(),
            include_bytes!("../runtime/lookup.zig").as_slice(),
            include_bytes!("../runtime/signals.zig").as_slice(),
            include_bytes!("../runtime/seh.zig").as_slice(),
            include_bytes!("../runtime/exceptions.zig").as_slice(),
            include_bytes!("../runtime/crt.zig").as_slice(),
            include_bytes!("../runtime/compare.zig").as_slice(),
            include_bytes!("api.rs").as_slice(),
            include_bytes!("loader.rs").as_slice(),
            include_bytes!("pe.rs").as_slice(),
            include_bytes!("startup.rs").as_slice(),
        ] {
            digest.input(source);
        }
        digest.input((archive.len() as u64).to_le_bytes());
        digest.input(archive);
        digest.input((name.len() as u64).to_le_bytes());
        digest.input(name.as_bytes());
        digest.input((bytes.len() as u64).to_le_bytes());
        digest.input(bytes);
        let directory = self.directory.join(format!("image-{:x}", digest.result()));
        let output = directory.join("zig-out/bin/program.wasm");
        if !output.is_file() {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos();
            let pending = PendingModule(
                self.directory
                    .join(format!("pending-image-{}-{stamp}", std::process::id())),
            );
            let image = crate::pe::Image::parse(bytes.to_vec())?;
            let base = if image.architecture == crate::pe::Architecture::X86 {
                0x40000000
            } else {
                image.preferred_base
            };
            crate::backend::emit_process(
                &self.model,
                &image,
                base,
                crate::loader::Inputs {
                    executable_name: name,
                    libraries: &[],
                    resources: &[],
                },
                &pending.0,
                crate::backend::EmitOptions {
                    profile: Profile::WaniNative64,
                    hints: &crate::hints::Hints::default(),
                    trace: false,
                },
            )?;
            let sdk = pending.0.join("sdk");
            fs::create_dir_all(sdk.join("lib"))?;
            fs::write(sdk.join("lib/wani-win32.a"), archive)?;
            checked(
                Command::new(&self.zig)
                    .current_dir(&pending.0)
                    .args(["build", "-Doptimize=ReleaseFast"])
                    .arg(format!("-Dwani-sdk={}", sdk.display()))
                    .arg(format!("-Dwasm-ld={}", self.linker.display()))
                    .arg(format!("-Dwasm-opt={}", self.optimizer.display())),
            )?;
            if let Err(error) = fs::rename(&pending.0, &directory) {
                if !output.is_file() {
                    return Err(error.into());
                }
            }
        }
        Ok(Response {
            version: 1,
            abi: crate::api::catalog().abi.clone(),
            module: output,
        })
    }

    pub fn serve_binary(
        &self,
        mut input: impl std::io::Read,
        mut output: impl Write,
    ) -> Result<()> {
        loop {
            let mut header = [0u8; 4];
            if input.read(&mut header[..1])? == 0 {
                return Ok(());
            }
            input.read_exact(&mut header[1..])?;
            let header = u32::from_le_bytes(header);
            let image = header & 0x80000000 != 0;
            let length = (header & 0x7fffffff) as usize;
            if length == 0 || length > if image { 256 * 1024 * 1024 } else { 32768 } {
                return Err("Invalid translation frame length".into());
            }
            let mut request = vec![0; length];
            input.read_exact(&mut request)?;
            let result = if image {
                (|| {
                    if request.len() < 4 {
                        return Err("Invalid child image header".into());
                    }
                    let name_bytes = u32::from_le_bytes(request[..4].try_into()?) as usize;
                    if name_bytes > request.len() - 4 {
                        return Err("Invalid child image name".into());
                    }
                    self.compile_image(
                        std::str::from_utf8(&request[4..4 + name_bytes])?,
                        &request[4 + name_bytes..],
                    )
                })()
            } else {
                serde_json::from_slice(&request)
                    .map_err(Into::into)
                    .and_then(|request| self.compile(request))
            };
            let response = match result {
                Ok(response) => response,
                Err(failure) => {
                    let message = failure.to_string();
                    let bytes = message.as_bytes();
                    let mut count = bytes.len().min(32768);
                    while !message.is_char_boundary(count) {
                        count -= 1;
                    }
                    output.write_all(&(0x80000000u32 | count as u32).to_le_bytes())?;
                    output.write_all(&bytes[..count])?;
                    output.flush()?;
                    continue;
                }
            };
            let module = fs::read(response.module)?;
            output.write_all(&u32::try_from(module.len())?.to_le_bytes())?;
            output.write_all(&module)?;
            output.flush()?;
        }
    }

    pub fn serve(&self, input: impl BufRead, mut output: impl Write) -> Result<()> {
        for line in input.lines() {
            let line = line?;
            if line.len() > 32768 {
                return Err("Translation request exceeds the protocol limit".into());
            }
            let result = serde_json::from_str(&line)
                .map_err(Into::into)
                .and_then(|request| self.compile(request));
            let response = match result {
                Ok(response) => serde_json::to_value(response)?,
                Err(failure) => serde_json::json!({"version": 1, "error": failure.to_string()}),
            };
            serde_json::to_writer(&mut output, &response)?;
            writeln!(output)?;
            output.flush()?;
        }
        Ok(())
    }
}

fn checked(command: &mut Command) -> Result<()> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(format!("{command:?}: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    Ok(())
}
