//! A guarded constant prefix of an instruction's model execution. Dynamic
//! inputs suspend evaluation at an exact model instruction boundary.
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

use crate::execute::{Failure, FailureKind};
use crate::memory::{Access, Memory, MemoryEvent};
use crate::model::{Instruction, ModelError, Program, Symbol, Type};
use crate::replay::Plan;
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub symbol: Symbol,
    pub ty: Type,
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub function: Symbol,
    pub pc: usize,
    pub locals: Vec<Local>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetch {
    pub address: u64,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

enum Cached {
    Seen,
    Ready(Box<Plan>),
    Unsupported,
}

pub(crate) struct Environment<'a> {
    cpu: X86<'a>,
    state: State,
    thread_inputs: BTreeMap<Symbol, Value>,
    bitness: Option<u32>,
    plans: VecDeque<(Vec<u8>, Cached)>,
    pub replay_hits: usize,
}

impl<'a> Environment<'a> {
    pub fn for_translation(cpu: X86<'a>, effects: &crate::effects::Analysis, trace: bool) -> Self {
        let mut environment = Self::new(cpu);
        {
            // Ask Sail for the decoder mode once. The result only selects a
            // grouping heuristic. Models without this query use ordinary staging.
            if let Ok(Value::Enum { member, .. }) = environment
                .cpu
                .machine
                .clone()
                .call_checked("x86_operation_mode", vec![Value::Unit])
            {
                environment.bitness = Some(
                    if environment.cpu.machine.program.find("Mode_64bit") == Some(member) {
                        64
                    } else {
                        32
                    },
                );
            }
        }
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
            bitness: None,
            plans: VecDeque::new(),
            replay_hits: 0,
        }
    }

    pub fn mode(&self) -> Option<u32> {
        self.bitness
    }

    pub fn instruction(&mut self, address: u64) -> Result<Option<Entry>, Failure> {
        match self.stage(address) {
            // Unsupported optional candidates may be skipped. A broken model
            // or assertion must stay visible even if a different entry works.
            Err(Failure {
                kind: FailureKind::Capability(_) | FailureKind::ModelExit(_),
                ..
            }) => Ok(None),
            other => other,
        }
    }

    #[cfg(feature = "sdk")]
    pub fn required(&mut self, address: u64) -> Result<Entry, Failure> {
        self.stage(address)?.ok_or_else(|| Failure {
            kind: FailureKind::InvalidModel(format!(
                "no initial fetch for required PC {address:#x}"
            )),
            trace: vec![],
        })
    }

    fn stage(&mut self, address: u64) -> Result<Option<Entry>, Failure> {
        let key = self
            .bitness
            .and_then(|bits| header(&self.cpu.machine.memory, address, bits));
        let mut path = None;
        if let Some(key) = &key {
            // Record the second occurrence. Unique instructions pay no path
            // construction cost. Keep hot plans across unit boundaries.
            if let Some(index) = self
                .plans
                .iter()
                .position(|(candidate, _)| candidate == key)
            {
                let cached = self.plans.remove(index).unwrap();
                self.plans.push_front(cached);
                match &self.plans[0].1 {
                    Cached::Ready(plan) => {
                        if let Some(entry) = plan.replay(self.cpu.clone(), address) {
                            self.replay_hits += 1;
                            return Ok(Some(entry));
                        }
                    }
                    Cached::Seen => path = Some(Vec::new()),
                    Cached::Unsupported => {}
                }
            } else {
                if self.plans.len() == 64 {
                    self.plans.pop_back();
                }
                self.plans.push_front((key.clone(), Cached::Seen));
            }
        }
        let Some(mut dynamic) = instruction_inner(
            self.cpu.clone(),
            self.state.clone(),
            address,
            true,
            &mut path,
        )?
        else {
            return Ok(None);
        };
        if dynamic.fetches.is_empty() {
            // Discover code bytes only if thread state suspended the prefix before fetch.
            let Some(discovered) = instruction_inner(
                self.cpu.clone(),
                self.state.clone(),
                address,
                false,
                &mut None,
            )?
            else {
                return Ok(None);
            };
            path = None;
            dynamic.model_steps += discovered.model_steps;
            dynamic.fetches = discovered.fetches;
        }
        for (&symbol, value) in &self.thread_inputs {
            if let Some(input) = dynamic.inputs.get_mut(&symbol) {
                *input = value.clone();
            }
            dynamic.configuration.insert(symbol, value.clone());
        }
        if let (Some(key), Some(path)) = (key, path) {
            self.plans[0].1 =
                match Plan::compile(&self.cpu, &self.state, &path, &dynamic, key.len()) {
                    Some(plan) => Cached::Ready(Box::new(plan)),
                    None => Cached::Unsupported,
                };
        }
        Ok(Some(dynamic))
    }
}

fn instruction_inner(
    mut cpu: X86<'_>,
    mut state: State,
    address: u64,
    dynamic_threads: bool,
    path: &mut Option<Vec<(Symbol, usize)>>,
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
    cpu.machine.path = path.take();
    match cpu.step() {
        Ok(())
        | Err(Failure {
            kind: FailureKind::Suspended,
            ..
        }) => {
            *path = cpu.machine.path.take();
        }
        Err(Failure {
            kind: FailureKind::Limit(_) | FailureKind::ArchitecturalFault(_),
            ..
        }) => {}
        Err(error) => return Err(error),
    }
    let fetches = fetches(&cpu.machine.memory);
    if fetches.is_empty() && !dynamic_threads {
        return Ok(None);
    }
    let state = cpu.machine.staging.take().unwrap().into_inner();
    let code = snapshot(&cpu.machine.memory, address);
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

/// Group similar prefixes without trusting the host decoder. All bytes folded
/// by a plan are checked at the addresses selected by the Sail model.
fn header(memory: &Memory, address: u64, bitness: u32) -> Option<Vec<u8>> {
    let mut bytes = memory.code_window(address, 15);
    let mut decoder = iced_x86::Decoder::new(bitness, &bytes, iced_x86::DecoderOptions::NONE);
    let instruction = decoder.decode();
    if instruction.is_invalid() {
        return None;
    }
    let offsets = decoder.get_constant_offsets(&instruction);
    let length = [
        offsets.displacement_offset(),
        offsets.immediate_offset(),
        offsets.immediate_offset2(),
    ]
    .into_iter()
    .filter(|&offset| offset > 0)
    .min()
    .unwrap_or(instruction.len());
    bytes.truncate(length);
    Some(bytes)
}

pub(crate) fn snapshot(memory: &Memory, address: u64) -> BTreeMap<u64, u8> {
    memory
        .code_window(address, 64)
        .into_iter()
        .enumerate()
        .map(|(i, byte)| (address + i as u64, byte))
        .collect()
}

pub(crate) fn fetches(memory: &Memory) -> Vec<Fetch> {
    memory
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
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::Analysis;
    use crate::memory::Permissions;

    #[test]
    fn unsupported_candidates_do_not_hide_staging_defects() {
        let mut model =
            Program::parse(&std::fs::read_to_string("build/model/x86.ir").unwrap()).unwrap();
        let mut cpu = X86::user32(&model).unwrap();
        // LODSB is outside the pinned model's profile.
        cpu.machine
            .memory
            .map(0x10000, vec![0xac], Permissions::READ_EXECUTE)
            .unwrap();
        let mut env = Environment::new(cpu);
        assert!(env.instruction(0x10000).unwrap().is_none());
        #[cfg(feature = "sdk")]
        assert!(matches!(
            env.required(0x10000).unwrap_err().kind,
            FailureKind::Capability(_)
        ));
        let step = model.find("x86_fetch_decode_execute").unwrap();
        model.functions.get_mut(&step).unwrap().body.clear();
        let mut env = Environment::new(X86::user32(&model).unwrap());
        assert!(matches!(
            env.instruction(0x10000).unwrap_err().kind,
            FailureKind::InvalidModel(_)
        ));
    }

    #[test]
    fn replay_matches_independent_staging_for_operands_branches_and_fetch_boundaries() {
        let model =
            Program::parse(&std::fs::read_to_string("build/model/x86.ir").unwrap()).unwrap();
        let effects = Analysis::compute(&model);
        for wide in [false, true] {
            let mut cpu = if wide {
                X86::user64(&model)
            } else {
                X86::user32(&model)
            }
            .unwrap();
            let mut addresses = Vec::new();
            let start = if wide { 0x1_0000_0000 } else { 0x10000 };
            let mut map = |code: &[u8], split: usize, executable: bool| {
                let pc = start + addresses.len() as u64 * 0x101;
                cpu.machine
                    .memory
                    .map(pc, code[..split].to_vec(), Permissions::READ_EXECUTE)
                    .unwrap();
                if split != code.len() {
                    let permissions = if executable {
                        Permissions::READ_EXECUTE
                    } else {
                        Permissions::READ_WRITE
                    };
                    cpu.machine
                        .memory
                        .map(pc + split as u64, code[split..].to_vec(), permissions)
                        .unwrap();
                }
                addresses.push(pc);
            };
            for i in [0, 1, 127, 128, 254, 255] {
                for code in [
                    &[0xb8, i, 0, 0, 0x81][..],
                    &[0x8b, 0x43, i],
                    &[0x75, i],
                    &[0x83, 0xc0, i],
                    &[0x89, 0xd0],
                    &[0xe9, i, 0xff, 0xff, 0xff],
                ] {
                    map(code, 1, true);
                }
            }
            // Unavailable trailing bytes must never come from a previous entry.
            map(&[0xb8, 1, 2, 3, 4], 4, false);
            map(&[0xb8, 1, 2, 3], 4, true);
            let mut reference = Environment::for_translation(cpu.clone(), &effects, false);
            reference.bitness = None;
            let mut cached = Environment::for_translation(cpu.clone(), &effects, false);
            let mut trace = Environment::for_translation(cpu, &effects, true);
            for &pc in &addresses {
                let expected = reference.instruction(pc).unwrap();
                let mut actual = cached.instruction(pc).unwrap();
                if let (Some(left), Some(right)) = (&mut actual, &expected) {
                    left.model_steps = right.model_steps;
                }
                assert_eq!(actual, expected, "PC {pc:#x}");
            }
            assert!(cached.replay_hits >= 12);
            for &pc in &addresses[..18] {
                trace.instruction(pc).unwrap();
            }
            assert_eq!(trace.replay_hits, 0);
        }
    }
}
