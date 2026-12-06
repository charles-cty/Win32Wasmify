//! A guarded constant prefix of an instruction's model execution. Dynamic
//! inputs suspend evaluation at an exact model instruction boundary.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Serialize;

use crate::execute::{Failure, FailureKind};
use crate::memory::{Access, MemoryEvent};
use crate::model::{Location, Program, Symbol, Type};
use crate::residual::Literal;
use crate::runtime::X86;
use crate::value::Value;

#[derive(Default)]
pub(crate) struct State {
    known: BTreeSet<Symbol>,
    pub inputs: BTreeMap<Symbol, Value>,
    pub writes: BTreeSet<Symbol>,
    pub dynamic_input: Option<Symbol>,
    pub operation: Option<String>,
}

impl State {
    pub fn new(program: &Program) -> Self {
        // These are guarded configuration inputs. All ordinary data registers
        // and data-memory reads stay dynamic, including effective addresses.
        let mut known: BTreeSet<_> = program
            .globals()
            .keys()
            .filter(|id| !program.registers.contains_key(id))
            .copied()
            .collect();
        for name in [
            "rip",
            "app_view",
            "marking_view",
            "log_register_writes",
            "ms_reg",
            "fault_reg",
            "seg_visibles",
            "seg_hidden_attrs",
            "seg_hidden_bases",
            "seg_hidden_limits",
            "ctrs",
            "msrs",
            "ssr_visibles",
        ] {
            if let Some(symbol) = program.find(name) {
                known.insert(symbol);
            }
        }
        Self {
            known,
            ..Self::default()
        }
    }

    pub fn read(&mut self, symbol: Symbol, value: &Value) -> Result<(), FailureKind> {
        if !self.known.contains(&symbol) {
            self.dynamic_input = Some(symbol);
            return Err(FailureKind::Suspended);
        }
        if !self.writes.contains(&symbol) {
            self.inputs.entry(symbol).or_insert_with(|| value.clone());
        }
        Ok(())
    }

    pub fn write(&mut self, symbol: Symbol) {
        self.known.insert(symbol);
        self.writes.insert(symbol);
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Local {
    pub symbol: Symbol,
    pub ty: Type,
    pub value: Literal,
}

#[derive(Clone, Debug, Serialize)]
pub struct Frame {
    pub function: Symbol,
    pub pc: usize,
    pub locals: Vec<Local>,
    pub destination: Option<Location>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Fetch {
    pub address: u64,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub address: u64,
    pub model_steps: u64,
    pub inputs: BTreeMap<Symbol, Literal>,
    pub fetches: Vec<Fetch>,
    pub writes: BTreeMap<Symbol, Literal>,
    pub frames: Vec<Frame>,
    pub dynamic_input: Option<Symbol>,
    pub operation: Option<String>,
    pub events: Vec<String>,
    #[serde(skip)]
    pub configuration: BTreeMap<Symbol, Value>,
    #[serde(skip)]
    pub code: BTreeMap<u64, u8>,
}

pub fn instruction(mut cpu: X86<'_>, address: u64) -> Result<Option<Entry>, Failure> {
    cpu.configure("rip", address.into())?;
    cpu.machine.memory.events.clear();
    cpu.machine.events.clear();
    cpu.machine.staging = Some(std::cell::RefCell::new(State::new(cpu.machine.program)));
    for symbol in [
        crate::model::HAVE_EXCEPTION,
        crate::model::CURRENT_EXCEPTION,
    ] {
        if let Some(value) = cpu.machine.globals.get(&symbol) {
            cpu.machine
                .staging
                .as_ref()
                .unwrap()
                .borrow_mut()
                .read(symbol, value)
                .expect("model exception state is a guarded input");
        }
    }
    cpu.machine.limits.instructions = 100_000;
    let start = cpu.machine.instructions_executed;
    match cpu.step() {
        Ok(()) => {}
        Err(Failure {
            kind: FailureKind::Suspended | FailureKind::Limit(_),
            ..
        }) => {}
        Err(_) => return Ok(None),
    }
    let fetches: Vec<_> = cpu
        .machine
        .memory
        .events
        .iter()
        .filter_map(|event| match event {
            MemoryEvent::Read {
                address,
                bytes,
                access: Access::Execute,
            } => Some(Fetch {
                address: *address,
                bytes: bytes.clone(),
            }),
            _ => None,
        })
        .collect();
    if fetches.is_empty() {
        return Ok(None);
    }
    let state = cpu.machine.staging.take().unwrap().into_inner();
    let mut code = BTreeMap::new();
    for offset in 0..64 {
        let Some(current) = address.checked_add(offset) else {
            break;
        };
        let Ok(bytes) = cpu.machine.memory.fetch(current, 1) else {
            break;
        };
        code.insert(current, bytes[0]);
    }
    let inputs = state
        .inputs
        .iter()
        .map(|(symbol, value)| (*symbol, Literal::from(value)))
        .collect();
    let writes = state
        .writes
        .iter()
        .map(|symbol| (*symbol, Literal::from(&cpu.machine.globals[symbol])))
        .collect();
    let configuration = state
        .known
        .iter()
        .filter(|symbol| {
            cpu.machine.program.registers.contains_key(symbol) && !state.writes.contains(symbol)
        })
        .filter_map(|symbol| {
            cpu.machine
                .globals
                .get(symbol)
                .map(|value| (*symbol, value.clone()))
        })
        .collect();
    Ok(Some(Entry {
        address,
        model_steps: cpu.machine.instructions_executed - start,
        inputs,
        fetches,
        writes,
        frames: cpu.machine.suspended.take().unwrap_or_default(),
        dynamic_input: state.dynamic_input,
        operation: state.operation,
        events: cpu.machine.events.clone(),
        configuration,
        code,
    }))
}

pub fn image(
    program: &Program,
    image: &crate::pe::LoadedImage,
    guest64: bool,
) -> Result<BTreeMap<u64, Entry>, Failure> {
    image_with_hints(
        program,
        image,
        guest64,
        &crate::hints::Hints::default(),
        None,
    )
}

pub fn imports(
    program: &Program,
    bound: &crate::api::Bound,
    guest64: bool,
    thread_base: u64,
) -> Result<BTreeMap<u64, Entry>, Failure> {
    let mut entries = BTreeMap::new();
    for binding in &bound.entries {
        let mut cpu = if guest64 {
            X86::user64(program)
        } else {
            X86::user32(program)
        }?;
        cpu.machine
            .memory
            .map(
                bound.base,
                bound.bytes.clone(),
                crate::memory::Permissions::READ_EXECUTE,
            )
            .map_err(|error| Failure {
                kind: error.into(),
                trace: vec![],
            })?;
        cpu.thread_base(guest64, thread_base)?;
        if let Some(entry) = instruction(cpu, binding.address)? {
            entries.insert(binding.address, entry);
        }
    }
    Ok(entries)
}

pub fn image_with_hints(
    program: &Program,
    image: &crate::pe::LoadedImage,
    guest64: bool,
    hints: &crate::hints::Hints,
    thread_base: Option<u64>,
) -> Result<BTreeMap<u64, Entry>, Failure> {
    let mut pending = VecDeque::from([image.entry]);
    if let Some(tls) = &image.tls {
        pending.extend(&tls.callbacks);
    }
    pending.extend(hints.addresses(image.base));
    pending.extend(crate::discovery::candidates(image));
    let mut seen = BTreeSet::new();
    let mut entries = BTreeMap::new();
    while let Some(address) = pending.pop_front() {
        if seen.len() >= 4096 || !seen.insert(address) {
            continue;
        }
        let Some(offset) = address.checked_sub(image.base) else {
            continue;
        };
        if offset >= image.bytes.len() as u64 {
            continue;
        }
        if !image
            .protections
            .iter()
            .any(|(range, permissions)| range.contains(&(offset as u32)) && permissions.execute)
        {
            continue;
        }
        let mut cpu = if guest64 {
            X86::user64(program)?
        } else {
            X86::user32(program)?
        };
        if let Some(base) = thread_base {
            cpu.thread_base(guest64, base)?;
        }
        cpu.machine
            .memory
            .map(
                image.base,
                image.bytes.clone(),
                crate::memory::Permissions::READ_WRITE,
            )
            .map_err(|error| Failure {
                kind: error.into(),
                trace: vec![],
            })?;
        for (range, permissions) in &image.protections {
            cpu.machine
                .memory
                .protect(
                    image.base + u64::from(range.start),
                    (range.end - range.start) as usize,
                    *permissions,
                )
                .map_err(|error| Failure {
                    kind: error.into(),
                    trace: vec![],
                })?;
        }
        if let Some(entry) = instruction(cpu, address)? {
            // A candidate is a hint only. Every runtime address retains generic
            // dispatch, including interior entries and undiscovered targets.
            entries.insert(address, entry);
        }
    }
    Ok(entries)
}
