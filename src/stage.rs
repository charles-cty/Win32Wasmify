//! A guarded constant prefix of an instruction's model execution. Dynamic
//! inputs suspend evaluation at an exact model instruction boundary.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use crate::execute::{Failure, FailureKind};
use crate::memory::{Access, MemoryEvent};
use crate::model::{Instruction, ModelError, Program, Symbol, Type};
use crate::runtime::X86;
use crate::value::Value;

type Capture = Arc<BTreeMap<Symbol, bool>>;
type CaptureCache = BTreeMap<(Symbol, usize, bool), Capture>;

#[derive(Clone, Default)]
pub(crate) struct State {
    known: BTreeSet<Symbol>,
    pub inputs: BTreeMap<Symbol, Value>,
    pub writes: BTreeSet<Symbol>,
    pub dynamic_input: Option<Symbol>,
    pub operation: Option<String>,
    pub segment: Option<Symbol>,
    pub read_msr: Option<Symbol>,
    pub diagnostics: Arc<BTreeSet<Symbol>>,
    captures: Arc<Mutex<CaptureCache>>,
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
            segment: program.find("segment_base_and_bounds"),
            read_msr: program.find("read_msr"),
            ..Self::default()
        }
    }

    // The child call has no arguments on resumption. Its identity cannot
    // change which locals the parent needs.
    pub fn capture(
        &self,
        function: Symbol,
        body: &[Instruction],
        pc: usize,
        child: Option<Symbol>,
    ) -> Result<Capture, ModelError> {
        let key = (function, pc, child.is_some());
        let mut cache = self.captures.lock().unwrap();
        if let Some(capture) = cache.get(&key) {
            return Ok(capture.clone());
        }
        let continuation = crate::cfg::continuation(body, pc, child)?;
        let capture = Arc::new(crate::cfg::capture(&continuation)?);
        cache.insert(key, capture.clone());
        Ok(capture)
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

#[derive(Clone, Debug)]
pub struct Local {
    pub symbol: Symbol,
    pub ty: Type,
    pub value: Value,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub function: Symbol,
    pub pc: usize,
    pub locals: Vec<Local>,
}

#[derive(Clone, Debug)]
pub struct Fetch {
    pub address: u64,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub address: u64,
    pub model_steps: u64,
    pub inputs: BTreeMap<Symbol, Value>,
    pub fetches: Vec<Fetch>,
    pub writes: BTreeMap<Symbol, Value>,
    pub frames: Vec<Frame>,
    pub dynamic_input: Option<Symbol>,
    pub operation: Option<String>,
    pub events: Vec<String>,
    pub configuration: BTreeMap<Symbol, Value>,
    pub code: BTreeMap<u64, u8>,
}

pub fn instruction(cpu: X86<'_>, address: u64) -> Result<Option<Entry>, Failure> {
    Environment::new(cpu).instruction(address)
}

pub(crate) struct Environment<'a> {
    cpu: X86<'a>,
    state: State,
    thread_inputs: BTreeMap<Symbol, Value>,
}

impl<'a> Environment<'a> {
    pub fn for_translation(cpu: X86<'a>, effects: &crate::effects::Analysis, trace: bool) -> Self {
        let mut environment = Self::new(cpu);
        if !trace {
            let signatures = &environment.cpu.machine.program.signatures;
            let diagnostics = Arc::get_mut(&mut environment.state.diagnostics).unwrap();
            for (&id, effect) in &effects.effects {
                if effect.diagnostic_only()
                    && signatures.get(&id).is_some_and(|s| s.result == Type::Unit)
                {
                    diagnostics.insert(id);
                }
            }
        }
        environment
    }

    fn new(cpu: X86<'a>) -> Self {
        let state = State::new(cpu.machine.program);
        let mut thread_inputs = BTreeMap::new();
        for (name, slots) in [
            ("seg_hidden_bases", &[4usize, 5][..]),
            ("msrs", &[1usize, 2][..]),
        ] {
            if let Some(symbol) = cpu.machine.program.find(name) {
                let mut value = cpu.machine.globals[&symbol].clone();
                if let Value::Vector(values) = &mut value {
                    for slot in slots {
                        values[*slot] = Value::Uninitialized(Type::Bits(64));
                    }
                }
                thread_inputs.insert(symbol, value);
            }
        }
        Self {
            cpu,
            state,
            thread_inputs,
        }
    }

    pub fn instruction(&self, address: u64) -> Result<Option<Entry>, Failure> {
        let Some(mut dynamic) =
            instruction_inner(self.cpu.clone(), self.state.clone(), address, true)?
        else {
            return Ok(None);
        };
        if dynamic.fetches.is_empty() {
            // Discover code bytes only if thread state suspended the prefix before fetch.
            let Some(discovered) =
                instruction_inner(self.cpu.clone(), self.state.clone(), address, false)?
            else {
                return Ok(None);
            };
            dynamic.model_steps += discovered.model_steps;
            dynamic.fetches = discovered.fetches;
        }
        for (&symbol, value) in &self.thread_inputs {
            if let Some(input) = dynamic.inputs.get_mut(&symbol) {
                *input = value.clone();
            }
            dynamic.configuration.insert(symbol, value.clone());
        }
        Ok(Some(dynamic))
    }
}

fn instruction_inner(
    mut cpu: X86<'_>,
    mut state: State,
    address: u64,
    dynamic_threads: bool,
) -> Result<Option<Entry>, Failure> {
    cpu.configure("rip", address.into())?;
    cpu.machine.memory.events.clear();
    cpu.machine.events.clear();
    if !dynamic_threads {
        state.segment = None;
        state.read_msr = None;
    }
    cpu.machine.staging = Some(std::cell::RefCell::new(state));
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
            kind:
                FailureKind::Suspended | FailureKind::Limit(_) | FailureKind::ArchitecturalFault(_),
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
    if fetches.is_empty() && !dynamic_threads {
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
    let inputs = state.inputs;
    let writes = state
        .writes
        .iter()
        .map(|symbol| (*symbol, cpu.machine.globals[symbol].clone()))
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
        events: cpu.machine.events,
        configuration,
        code,
    }))
}
