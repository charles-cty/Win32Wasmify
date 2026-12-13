//! Partial evaluation of a successful Sail staging path. A replay rechecks
//! branches and fetches and computes new frame values from the configured
//! PC and instruction bytes. The cache belongs to one immutable environment.
use std::collections::{BTreeMap, HashMap};

use crate::execute::{FailureKind, Machine};
use crate::model::{Expression, InstructionKind as I, Location, RETURN, Symbol, Type};
use crate::primitive::Primitive;
use crate::runtime::X86;
use crate::stage::{Entry, State};
use crate::value::Value;

#[derive(Clone)]
enum Input {
    Constant(Value),
    Slot(usize),
}

impl Input {
    fn get(&self, slots: &[Value]) -> Value {
        match self {
            Self::Constant(value) => value.clone(),
            Self::Slot(index) => slots[*index].clone(),
        }
    }

    fn fixed(&self) -> bool {
        matches!(self, Self::Constant(_))
    }
}

enum Step {
    Eval(Expression, Vec<(Symbol, Input)>),
    Call(Symbol, Vec<Input>, Type),
    Convert(Input, Type),
    Field(Input, Symbol, Input),
    Guard(Input, bool),
    Fetch(Input, usize, Option<Vec<u8>>),
}

impl Step {
    fn apply(&self, machine: &mut Machine<'_>, slots: &[Value]) -> Option<Value> {
        match self {
            Self::Eval(expression, inputs) => machine
                .evaluate(expression, &|id| {
                    inputs
                        .iter()
                        .find(|(symbol, _)| *symbol == id)
                        .map(|(_, input)| input.get(slots))
                        .ok_or_else(|| FailureKind::InvalidModel("Missing replay input".into()))
                })
                .ok(),
            Self::Call(function, inputs, ty) => machine
                .external(
                    *function,
                    inputs.iter().map(|input| input.get(slots)).collect(),
                    ty,
                )
                .ok(),
            Self::Convert(input, ty) => input.get(slots).coerce(ty, machine.program).ok(),
            Self::Field(base, field, value) => {
                let Value::Struct { ty, mut fields } = base.get(slots) else {
                    return None;
                };
                fields.insert(*field, value.get(slots));
                Some(Value::Struct { ty, fields })
            }
            Self::Guard(input, expected) => {
                (input.get(slots) == Value::Bool(*expected)).then_some(Value::Unit)
            }
            Self::Fetch(address, length, expected) => {
                use num_traits::ToPrimitive;
                let pc = address.get(slots).bits().ok()?.value.to_u64()?;
                let bytes = machine.memory.fetch(pc, *length).ok()?;
                if expected.as_ref().is_some_and(|original| *original != bytes) {
                    return None;
                }
                Some(Value::Bits(crate::value::Bits::new(
                    (*length * 8) as u32,
                    num_bigint::BigUint::from_bytes_le(&bytes),
                )))
            }
        }
    }
}

struct Frame {
    function: Symbol,
    destination: Option<Location>,
    locals: HashMap<Symbol, (Type, Input)>,
}

struct Builder<'a> {
    machine: Machine<'a>,
    frames: Vec<Frame>,
    globals: BTreeMap<Symbol, Input>,
    steps: Vec<Step>,
}

impl Builder<'_> {
    fn emit(&mut self, step: Step, fixed: bool) -> Option<Input> {
        if fixed {
            return Some(Input::Constant(step.apply(&mut self.machine, &[])?));
        }
        let id = self.steps.len() + 1; // Slot zero holds the initial PC.
        self.steps.push(step);
        Some(Input::Slot(id))
    }

    fn convert(&mut self, input: Input, ty: &Type) -> Option<Input> {
        match input {
            Input::Constant(value) => Some(Input::Constant(
                value.coerce(ty, self.machine.program).ok()?,
            )),
            Input::Slot(index) => {
                if index > 0
                    && matches!(&self.steps[index-1], Step::Convert(_, previous) if previous == ty)
                {
                    return Some(input);
                }
                self.emit(Step::Convert(input, ty.clone()), false)
            }
        }
    }

    fn read(&self, id: Symbol) -> Option<Input> {
        if let Some((_, value)) = self.frames.last()?.locals.get(&id) {
            return Some(value.clone());
        }
        if let Some(value) = self.globals.get(&id) {
            return Some(value.clone());
        }
        let value = self
            .machine
            .constant_expression(&Expression::Read(id), &self.machine.globals)
            .ok()?;
        Some(Input::Constant(value))
    }

    fn inputs(&self, expression: &Expression, inputs: &mut Vec<(Symbol, Input)>) -> Option<()> {
        match expression {
            Expression::Read(id) => inputs.push((*id, self.read(*id)?)),
            Expression::Field(e, _)
            | Expression::Unwrap(_, e)
            | Expression::ConstructorMismatch(_, e) => self.inputs(e, inputs)?,
            Expression::Operation(_, args) => {
                for arg in args {
                    self.inputs(arg, inputs)?;
                }
            }
            Expression::Struct(_, fields) => {
                for (_, value) in fields {
                    self.inputs(value, inputs)?;
                }
            }
            _ => {}
        }
        Some(())
    }

    fn expression(&mut self, expression: &Expression) -> Option<Input> {
        if let Expression::Read(id) = expression {
            return self.read(*id);
        }
        let mut inputs = Vec::new();
        self.inputs(expression, &mut inputs)?;
        let fixed = inputs.iter().all(|(_, input)| input.fixed());
        self.emit(Step::Eval(expression.clone(), inputs), fixed)
    }

    fn ty(&self, place: &Location) -> Option<Type> {
        match place {
            Location::Variable(id) => self
                .frames
                .last()?
                .locals
                .get(id)
                .map(|(ty, _)| ty)
                .or_else(|| self.machine.global_type(*id))
                .cloned(),
            Location::Field(base, field) => {
                let Type::Struct(record) = self.ty(base)? else {
                    return None;
                };
                self.machine.program.structs[&record]
                    .iter()
                    .find(|(id, _)| id == field)
                    .map(|(_, ty)| ty.clone())
            }
            Location::Dereference(_) => None,
        }
    }

    fn store(&mut self, place: &Location, value: Input) -> Option<()> {
        let value = self.convert(value, &self.ty(place)?)?;
        match place {
            Location::Variable(id) => {
                if let Some((_, local)) = self.frames.last_mut()?.locals.get_mut(id) {
                    *local = value;
                } else {
                    self.globals.insert(*id, value);
                }
            }
            Location::Field(base, field) => {
                let Location::Variable(id) = **base else {
                    return None;
                };
                let mut record = self.read(id)?;
                if let Input::Constant(Value::Uninitialized(Type::Struct(ty))) = record {
                    let fields = self.machine.program.structs[&ty]
                        .iter()
                        .map(|(id, ty)| (*id, Value::Uninitialized(ty.clone())))
                        .collect();
                    record = Input::Constant(Value::Struct { ty, fields });
                }
                let fixed = record.fixed() && value.fixed();
                let updated = self.emit(Step::Field(record, *field, value), fixed)?;
                self.store(base, updated)?;
            }
            Location::Dereference(_) => return None,
        }
        Some(())
    }

    fn push(
        &mut self,
        function: Symbol,
        args: Vec<Input>,
        destination: Option<Location>,
    ) -> Option<()> {
        let f = &self.machine.program.functions[&function];
        let mut locals = HashMap::new();
        for ((id, ty), input) in f.parameters.iter().zip(args) {
            locals.insert(*id, (ty.clone(), self.convert(input, ty)?));
        }
        locals.insert(
            RETURN,
            (
                f.result.clone(),
                Input::Constant(Value::Uninitialized(f.result.clone())),
            ),
        );
        self.frames.push(Frame {
            function,
            destination,
            locals,
        });
        Some(())
    }
}

pub(crate) struct Plan {
    rip: Symbol,
    entry: Entry,
    steps: Vec<Step>,
    locals: Vec<(usize, usize, usize)>,
    writes: Vec<(Symbol, usize)>,
}

impl Plan {
    pub fn compile(
        cpu: &X86<'_>,
        state: &State,
        path: &[(Symbol, usize)],
        entry: &Entry,
        header: usize,
    ) -> Option<Self> {
        let model = cpu.machine.program;
        let rip = model.find("rip")?;
        let mut b = Builder {
            machine: cpu.machine.clone(),
            frames: vec![],
            globals: BTreeMap::from([(rip, Input::Slot(0))]),
            steps: Vec::new(),
        };
        b.push(path.first()?.0, vec![Input::Constant(Value::Unit)], None)?;
        let mut fetches = entry.fetches.iter();
        for (index, &(symbol, pc)) in path.iter().enumerate() {
            if b.frames.last()?.function != symbol || b.steps.len() > 4096 {
                return None;
            }
            let function = &model.functions[&symbol];
            match &function.body[pc].kind {
                I::Declare(id, ty) | I::Initialize(id, ty, _) => {
                    let value = if let I::Initialize(_, _, e) = &function.body[pc].kind {
                        let input = b.expression(e)?;
                        b.convert(input, ty)?
                    } else {
                        Input::Constant(Value::Uninitialized(ty.clone()))
                    };
                    b.frames.last_mut()?.locals.insert(*id, (ty.clone(), value));
                }
                I::Copy(place, e) => {
                    let value = b.expression(e)?;
                    b.store(place, value)?;
                }
                I::Branch(e, target) => {
                    let condition = b.expression(e)?;
                    if *target != pc + 1 {
                        let next = path
                            .get(index + 1)
                            .map(|&(_, p)| p)
                            .or_else(|| entry.frames.last().map(|f| f.pc))?;
                        let fixed = condition.fixed();
                        b.emit(Step::Guard(condition, next == *target), fixed)?;
                    }
                }
                I::Call {
                    function,
                    arguments,
                    destination,
                    ..
                } => {
                    let args: Vec<_> = arguments
                        .iter()
                        .map(|e| b.expression(e))
                        .collect::<Option<_>>()?;
                    if state.diagnostics.contains(function) {
                        b.store(destination, Input::Constant(Value::Unit))?;
                        continue;
                    }
                    // These selectors decide whether staging must suspend.
                    if (Some(*function) == state.segment && !args.get(1)?.fixed())
                        || (Some(*function) == state.read_msr && !args.first()?.fixed())
                    {
                        return None;
                    }
                    if model.functions.contains_key(function) {
                        b.push(*function, args, Some(destination.clone()))?;
                        continue;
                    }
                    let name = model
                        .externals
                        .get(function)
                        .map(|e| e.primitive.as_str())
                        .unwrap_or_else(|| model.name(*function));
                    let result =
                        match Primitive::resolve(name) {
                            Some(Primitive::ReadMemory) => {
                                let fetch = fetches.next()?;
                                if !args[0].fixed() || !args[3].fixed() {
                                    return None;
                                }
                                let fixed = fetch.address.checked_sub(entry.address).is_some_and(
                                    |offset| offset + fetch.bytes.len() as u64 <= header as u64,
                                );
                                let slot = b.emit(
                                    Step::Fetch(
                                        args[2].clone(),
                                        fetch.bytes.len(),
                                        fixed.then(|| fetch.bytes.clone()),
                                    ),
                                    false,
                                )?;
                                if fixed {
                                    Input::Constant(Value::Bits(crate::value::Bits::new(
                                        (fetch.bytes.len() * 8) as u32,
                                        num_bigint::BigUint::from_bytes_le(&fetch.bytes),
                                    )))
                                } else {
                                    slot
                                }
                            }
                            Some(
                                Primitive::RegisterDereference
                                | Primitive::AnnounceWrite
                                | Primitive::WriteMemory
                                | Primitive::PrintBits
                                | Primitive::PrintInteger
                                | Primitive::PrintLine,
                            ) => return None,
                            _ => {
                                let fixed = args.iter().all(Input::fixed);
                                b.emit(Step::Call(*function, args, b.ty(destination)?), fixed)?
                            }
                        };
                    b.store(destination, result)?;
                }
                I::Return => {
                    let result = if function.result == Type::Unit {
                        Input::Constant(Value::Unit)
                    } else {
                        b.convert(b.read(RETURN)?, &function.result)?
                    };
                    if let Some(place) = b.frames.pop()?.destination {
                        b.store(&place, result)?;
                    }
                }
                I::Jump(_) | I::Monomorphize(..) => {}
                I::Exit(_) | I::Arbitrary => return None,
            }
        }
        if fetches.next().is_some() || b.frames.len() != entry.frames.len() {
            return None;
        }
        let mut locals = Vec::new();
        for (i, frame) in entry.frames.iter().enumerate() {
            for (j, local) in frame.locals.iter().enumerate() {
                if matches!(local.value, Value::Uninitialized(_)) {
                    continue;
                }
                if let Input::Slot(slot) = b.frames[i].locals.get(&local.symbol)?.1 {
                    locals.push((i, j, slot));
                }
            }
        }
        let mut writes = Vec::new();
        for id in entry.writes.keys() {
            if let Input::Slot(slot) = b.globals.get(id)? {
                writes.push((*id, *slot));
            }
        }
        let mut entry = entry.clone();
        entry.code.clear();
        entry.fetches.clear();
        entry.model_steps = 0;
        Some(Self {
            rip,
            entry,
            steps: b.steps,
            locals,
            writes,
        })
    }

    pub fn replay(&self, mut cpu: X86<'_>, address: u64) -> Option<Entry> {
        cpu.configure("rip", address.into()).ok()?;
        cpu.machine.memory.events.clear();
        let mut slots = Vec::with_capacity(self.steps.len() + 1);
        slots.push(cpu.machine.globals[&self.rip].clone());
        for step in &self.steps {
            slots.push(step.apply(&mut cpu.machine, &slots)?);
        }
        let mut entry = self.entry.clone();
        entry.address = address;
        for facts in [&mut entry.configuration, &mut entry.inputs] {
            if let Some(pc) = facts.get_mut(&self.rip) {
                *pc = slots[0].clone();
            }
        }
        for &(frame, local, slot) in &self.locals {
            entry.frames[frame].locals[local].value = slots[slot].clone();
        }
        for &(id, slot) in &self.writes {
            entry.writes.insert(id, slots[slot].clone());
        }
        entry.fetches = crate::stage::fetches(&cpu.machine.memory);
        entry.code = crate::stage::snapshot(&cpu.machine.memory, address);
        Some(entry)
    }
}
