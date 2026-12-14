//! Concrete execution of normalized model IR. Guest instruction behavior is
//! supplied entirely by the model; this module implements generic IR effects.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use num_bigint::{BigInt, BigUint};
use num_traits::{One, ToPrimitive, Zero};

use crate::memory::{Memory, MemoryError};
use crate::model::{
    CURRENT_EXCEPTION, Expression, HAVE_EXCEPTION, Initializer, Instruction, InstructionKind,
    Location, NULL, Operation, Program, RETURN, Symbol, Type,
};
use crate::primitive::Primitive;
use crate::value::{Bits, Value, ValueError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultReason {
    DivideByZero,
    QuotientOverflow,
    InstructionLength,
    Alignment,
    Protection,
    InvalidOpcode,
}
impl FaultReason {
    pub fn vector(self) -> u8 {
        match self {
            Self::DivideByZero | Self::QuotientOverflow => 0,
            Self::InvalidOpcode => 6,
            _ => 13,
        }
    }
}

#[derive(Clone, Debug)]
pub enum FailureKind {
    Suspended,
    InvalidModel(String),
    Capability(String),
    ArchitecturalFault(FaultReason),
    Assertion(String),
    ModelExit(String),
    Limit(String),
    Memory(MemoryError),
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub kind: FailureKind,
    pub trace: Vec<(String, usize)>,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            FailureKind::Suspended => write!(f, "model evaluation reached a dynamic input"),
            FailureKind::InvalidModel(message) => write!(f, "invalid model IR: {message}"),
            FailureKind::Capability(message) => write!(f, "model capability: {message}"),
            FailureKind::ArchitecturalFault(message) => write!(f, "guest fault: {message:?}"),
            FailureKind::Assertion(message) => write!(f, "model assertion: {message}"),
            FailureKind::ModelExit(message) => write!(f, "model exit: {message}"),
            FailureKind::Limit(message) => write!(f, "execution limit: {message}"),
            FailureKind::Memory(error) => error.fmt(f),
        }?;
        for (function, pc) in self.trace.iter().rev().take(12) {
            write!(f, "\n  in {function} at IR instruction {pc}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Failure {}

impl From<ValueError> for FailureKind {
    fn from(error: ValueError) -> Self {
        match error {
            ValueError::Unsupported(message) => Self::Capability(message),
            ValueError::Type(message) | ValueError::Bounds(message) => Self::InvalidModel(message),
        }
    }
}

impl From<MemoryError> for FailureKind {
    fn from(error: MemoryError) -> Self {
        Self::Memory(error)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub instructions: u64,
    pub frames: usize,
    pub bit_width: u32,
    pub vector_length: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            instructions: 10_000_000,
            frames: 4096,
            bit_width: 1_048_576,
            vector_length: 1_048_576,
        }
    }
}

#[derive(Clone)]
pub struct Machine<'a> {
    pub program: &'a Program,
    pub globals: BTreeMap<Symbol, Value>,
    pub memory: Memory,
    pub events: Vec<String>,
    pub limits: Limits,
    pub instructions_executed: u64,
    global_types: std::sync::Arc<BTreeMap<Symbol, Type>>,
    pub(crate) staging: Option<std::cell::RefCell<crate::stage::State>>,
    pub(crate) path: Option<Vec<(Symbol, usize)>>,
    pub(crate) suspended: Option<Vec<crate::stage::Frame>>,
}

struct Frame<'a> {
    name: Option<Symbol>,
    body: &'a [Instruction],
    result: Type,
    variables: HashMap<Symbol, Value>,
    types: HashMap<Symbol, Type>,
    global_bindings: HashSet<Symbol>,
    pc: usize,
    destination: Option<Location>,
}

impl<'a> Machine<'a> {
    pub fn new(program: &'a Program) -> Result<Self, Failure> {
        let global_types = program.globals();
        let mut globals = BTreeMap::new();
        for (name, ty) in &global_types {
            globals.insert(
                *name,
                Value::zero(ty, program).map_err(|error| Failure {
                    kind: error.into(),
                    trace: vec![],
                })?,
            );
        }
        globals.insert(NULL, Value::List(vec![]));
        let mut machine = Self {
            program,
            globals,
            global_types: std::sync::Arc::new(global_types),
            staging: None,
            suspended: None,
            path: None,
            memory: Memory::default(),
            events: vec![],
            limits: Limits::default(),
            instructions_executed: 0,
        };
        for initializer in &program.initializers {
            machine.initialize(initializer)?;
        }
        Ok(machine)
    }

    pub(crate) fn global_type(&self, symbol: Symbol) -> Option<&Type> {
        self.global_types.get(&symbol)
    }

    fn initialize(&mut self, initializer: &'a Initializer) -> Result<(), Failure> {
        let frame = Frame {
            name: None,
            body: &initializer.body,
            result: Type::Unit,
            variables: HashMap::new(),
            types: HashMap::new(),
            global_bindings: initializer.bindings.iter().map(|(id, _)| *id).collect(),
            pc: 0,
            destination: None,
        };
        self.run(frame).map(|_| ())
    }

    pub fn call(&mut self, name: &str, arguments: Vec<Value>) -> Result<Value, Failure> {
        let symbol = self.program.find(name).ok_or_else(|| Failure {
            kind: FailureKind::Capability(format!("model function {name} is absent")),
            trace: vec![],
        })?;
        self.call_symbol(symbol, arguments)
    }

    fn call_symbol(&mut self, symbol: Symbol, arguments: Vec<Value>) -> Result<Value, Failure> {
        if !self.program.functions.contains_key(&symbol) {
            let name = self.program.name(symbol);
            let signature = self
                .program
                .signatures
                .get(&symbol)
                .ok_or_else(|| Failure {
                    kind: FailureKind::Capability(format!("no signature for {name}")),
                    trace: vec![],
                })?;
            if signature.parameters.len() != arguments.len() {
                return Err(Failure {
                    kind: FailureKind::InvalidModel(format!("argument count for {name}")),
                    trace: vec![],
                });
            }
            let arguments = arguments
                .into_iter()
                .zip(&signature.parameters)
                .map(|(argument, ty)| argument.coerce(ty, self.program))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| Failure {
                    kind: error.into(),
                    trace: vec![],
                })?;
            return self
                .external(symbol, arguments, &signature.result)
                .and_then(|value| {
                    value
                        .coerce(&signature.result, self.program)
                        .map_err(Into::into)
                })
                .map_err(|kind| Failure {
                    kind,
                    trace: vec![],
                });
        }
        let frame = self
            .frame(symbol, arguments, None)
            .map_err(|kind| Failure {
                kind,
                trace: vec![],
            })?;
        self.run(frame)
    }

    pub fn call_checked(&mut self, name: &str, arguments: Vec<Value>) -> Result<Value, Failure> {
        let result = self.call(name, arguments)?;
        self.check_result(result)
    }

    pub(crate) fn evaluate_call(
        &mut self,
        symbol: Symbol,
        arguments: Vec<Value>,
    ) -> Result<Value, Failure> {
        let result = self.call_symbol(symbol, arguments)?;
        self.check_result(result)
    }

    fn check_result(&self, result: Value) -> Result<Value, Failure> {
        if self.globals.get(&HAVE_EXCEPTION) == Some(&Value::Bool(true)) {
            let exception = self.globals.get(&CURRENT_EXCEPTION);
            let kind = match exception {
                Some(Value::Union {
                    constructor,
                    payload,
                    ..
                }) => {
                    let name = self.program.decoded_name(*constructor);
                    match (name.as_str(), payload.as_ref()) {
                        ("Emsg", Value::String(message))
                            if message.starts_with("Model error: ") =>
                        {
                            FailureKind::Capability(message[13..].to_owned())
                        }
                        ("X86Fault", Value::Bits(code)) => match code.value.to_u8() {
                            Some(1) => FailureKind::ArchitecturalFault(FaultReason::DivideByZero),
                            Some(2) => {
                                FailureKind::ArchitecturalFault(FaultReason::QuotientOverflow)
                            }
                            Some(3) => {
                                FailureKind::ArchitecturalFault(FaultReason::InstructionLength)
                            }
                            Some(4) => FailureKind::ArchitecturalFault(FaultReason::Alignment),
                            Some(5) => FailureKind::ArchitecturalFault(FaultReason::Protection),
                            Some(6) => FailureKind::ArchitecturalFault(FaultReason::InvalidOpcode),
                            _ => FailureKind::InvalidModel("unknown fault reason".into()),
                        },
                        ("Emsg", Value::String(message)) => FailureKind::ModelExit(message.clone()),
                        _ => FailureKind::Capability(format!("unhandled model event {name}")),
                    }
                }
                _ => FailureKind::InvalidModel(
                    "exception flag set without an exception value".into(),
                ),
            };
            return Err(Failure {
                kind,
                trace: vec![],
            });
        }
        Ok(result)
    }

    /// Evaluate compiler-proved constant expressions using the model primitives.
    pub(crate) fn constant_expression(
        &self,
        expression: &Expression,
        bindings: &BTreeMap<Symbol, Value>,
    ) -> Result<Value, FailureKind> {
        self.evaluate(expression, &|id| {
            if let Some(value) = bindings.get(&id) {
                return Ok(value.clone());
            }
            if id == NULL {
                return Ok(Value::List(vec![]));
            }
            self.enum_member(id)
        })
    }

    fn frame(
        &self,
        symbol: Symbol,
        arguments: Vec<Value>,
        destination: Option<Location>,
    ) -> Result<Frame<'a>, FailureKind> {
        let function = self.program.functions.get(&symbol).ok_or_else(|| {
            FailureKind::Capability(format!("{} has no model body", self.program.name(symbol)))
        })?;
        if arguments.len() != function.parameters.len() {
            return Err(FailureKind::InvalidModel(format!(
                "{} expects {} arguments, got {}",
                self.program.name(symbol),
                function.parameters.len(),
                arguments.len()
            )));
        }
        let mut variables = HashMap::new();
        let mut types: HashMap<_, _> = function.parameters.iter().cloned().collect();
        for ((parameter, ty), argument) in function.parameters.iter().zip(arguments) {
            variables.insert(*parameter, argument.coerce(ty, self.program)?);
        }
        types.insert(RETURN, function.result.clone());
        Ok(Frame {
            name: Some(symbol),
            body: &function.body,
            result: function.result.clone(),
            variables,
            types,
            global_bindings: HashSet::new(),
            pc: 0,
            destination,
        })
    }

    fn run(&mut self, root: Frame<'a>) -> Result<Value, Failure> {
        let mut frames = vec![root];
        let start = self.instructions_executed;
        loop {
            if let Some(path) = &mut self.path {
                let current = frames.last().unwrap();
                path.push((current.name.unwrap(), current.pc));
            }
            let result = self.advance(&mut frames, start);
            match result {
                Ok(Some(value)) => return Ok(value),
                Ok(None) => {}
                Err(kind) => {
                    if let Some(path) = &mut self.path {
                        path.pop();
                    }
                    if let (Some(state), FailureKind::Suspended | FailureKind::Limit(_)) =
                        (&self.staging, &kind)
                    {
                        let mut suspended = Vec::with_capacity(frames.len());
                        for (index, frame) in frames.iter().enumerate() {
                            let child = frames.get(index + 1).and_then(|callee| callee.name);
                            let function = frame
                                .name
                                .expect("instruction staging starts at a function");
                            let capture = state
                                .borrow()
                                .capture(function, frame.body, frame.pc, child)
                                .map_err(|error| Failure {
                                    kind: FailureKind::InvalidModel(error.0),
                                    trace: vec![],
                                })?;
                            let locals = capture
                                .iter()
                                .filter_map(|(&symbol, &live)| {
                                    let ty = frame.types.get(&symbol)?.clone();
                                    let value = if live {
                                        frame.variables.get(&symbol).cloned()
                                    } else {
                                        None
                                    }
                                    .unwrap_or_else(|| Value::Uninitialized(ty.clone()));
                                    Some(crate::stage::Local { symbol, ty, value })
                                })
                                .collect();
                            suspended.push(crate::stage::Frame {
                                function,
                                pc: frame.pc,
                                locals,
                            });
                        }
                        self.suspended = Some(suspended);
                    }
                    return Err(Failure {
                        kind,
                        trace: frames
                            .iter()
                            .map(|frame| {
                                (
                                    frame
                                        .name
                                        .map(|name| self.program.decoded_name(name))
                                        .unwrap_or_else(|| "<initializer>".into()),
                                    frame.pc,
                                )
                            })
                            .collect(),
                    });
                }
            }
        }
    }

    fn advance(
        &mut self,
        frames: &mut Vec<Frame<'a>>,
        start: u64,
    ) -> Result<Option<Value>, FailureKind> {
        if self.instructions_executed - start >= self.limits.instructions {
            return Err(FailureKind::Limit("IR instruction budget exhausted".into()));
        }
        self.instructions_executed += 1;
        let frame = frames.last_mut().unwrap();
        let instruction = frame.body.get(frame.pc).ok_or_else(|| {
            FailureKind::InvalidModel("execution fell past a function body".into())
        })?;
        match &instruction.kind {
            InstructionKind::Declare(id, ty) => {
                frame.types.insert(*id, ty.clone());
                if !frame.global_bindings.contains(id) {
                    frame
                        .variables
                        .insert(*id, Value::Uninitialized(ty.clone()));
                }
                frame.pc += 1;
            }
            InstructionKind::Initialize(id, ty, expression) => {
                let value = self.expression(frame, expression)?;
                frame.types.insert(*id, ty.clone());
                if !frame.global_bindings.contains(id) {
                    frame
                        .variables
                        .insert(*id, Value::Uninitialized(ty.clone()));
                }
                self.assign(frame, &Location::Variable(*id), value)?;
                frame.pc += 1;
            }
            InstructionKind::Branch(condition, target) => {
                frame.pc = if self.expression(frame, condition)?.boolean()? {
                    *target
                } else {
                    frame.pc + 1
                };
            }
            InstructionKind::Jump(target) => frame.pc = *target,
            InstructionKind::Copy(location, expression) => {
                let value = self.expression(frame, expression)?;
                self.assign(frame, location, value)?;
                frame.pc += 1;
            }
            InstructionKind::Monomorphize(..) => frame.pc += 1,
            InstructionKind::Call {
                destination,
                function,
                arguments,
                ..
            } => {
                let arguments = arguments
                    .iter()
                    .map(|argument| self.expression(frame, argument))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(state) = &self.staging {
                    let state = state.borrow();
                    // Evaluate the arguments before dropping a diagnostic call.
                    if state.diagnostics.contains(function) {
                        drop(state);
                        self.assign(frame, destination, Value::Unit)?;
                        frame.pc += 1;
                        return Ok(None);
                    }
                    let thread_segment = Some(*function) == state.segment
                        && arguments.get(1).is_some_and(|value| {
                            value.integer().is_ok_and(|index| index >= &4.into())
                        });
                    let thread_msr = Some(*function) == state.read_msr
                        && arguments.first().is_some_and(|value| {
                            value
                                .integer()
                                .is_ok_and(|index| index == &1.into() || index == &2.into())
                        });
                    if thread_segment || thread_msr {
                        return Err(FailureKind::Suspended);
                    }
                }
                if self.program.functions.contains_key(function) {
                    let next = self.frame(*function, arguments, Some(destination.clone()))?;
                    if frames.len() >= self.limits.frames {
                        return Err(FailureKind::Limit(
                            "model call stack budget exhausted".into(),
                        ));
                    }
                    frames.push(next);
                } else {
                    let result_type = self.location_type(frame, destination)?;
                    let value = self.external(*function, arguments, &result_type)?;
                    self.assign(frame, destination, value)?;
                    frame.pc += 1;
                }
            }
            InstructionKind::Return | InstructionKind::Arbitrary => {
                let value = if matches!(&instruction.kind, InstructionKind::Arbitrary) {
                    Value::zero(&frame.result, self.program)?
                } else if frame.result == Type::Unit {
                    Value::Unit
                } else {
                    self.read(frame, RETURN)?
                        .coerce(&frame.result, self.program)?
                };
                if self.staging.is_some() && frames.len() > 1 {
                    let current = frames.last().unwrap();
                    let parent = &frames[frames.len() - 2];
                    self.stage_destination(parent, current.destination.as_ref().unwrap())?;
                }
                let completed = frames.pop().unwrap();
                match frames.last_mut() {
                    Some(parent) => {
                        self.assign(parent, completed.destination.as_ref().unwrap(), value)?;
                        parent.pc += 1;
                    }
                    None => return Ok(Some(value)),
                }
            }
            InstructionKind::Exit(cause) => {
                return Err(FailureKind::ModelExit(format!("{cause:?}")));
            }
        }
        Ok(None)
    }

    fn read(&self, frame: &Frame<'_>, symbol: Symbol) -> Result<Value, FailureKind> {
        if symbol == NULL && !frame.variables.contains_key(&symbol) {
            return Ok(Value::List(vec![]));
        }
        if !frame.variables.contains_key(&symbol) && self.globals.contains_key(&symbol) {
            return self.read_global(symbol);
        }
        let value = frame
            .variables
            .get(&symbol)
            .or_else(|| self.globals.get(&symbol));
        match value {
            Some(Value::Uninitialized(_)) => Err(FailureKind::InvalidModel(format!(
                "read before initialization: {}",
                self.program.name(symbol)
            ))),
            Some(value) => Ok(value.clone()),
            None => self.enum_member(symbol),
        }
    }

    fn enum_member(&self, symbol: Symbol) -> Result<Value, FailureKind> {
        for (ty, members) in &self.program.enums {
            if members.contains(&symbol) {
                return Ok(Value::Enum {
                    ty: *ty,
                    member: symbol,
                });
            }
        }
        Err(FailureKind::InvalidModel(format!(
            "undefined variable {}",
            self.program.name(symbol)
        )))
    }

    fn read_global(&self, symbol: Symbol) -> Result<Value, FailureKind> {
        let value = self
            .globals
            .get(&symbol)
            .ok_or_else(|| FailureKind::InvalidModel("unknown global".into()))?;
        if matches!(value, Value::Uninitialized(_)) {
            return Err(FailureKind::InvalidModel("uninitialized global".into()));
        }
        if let Some(staging) = &self.staging {
            staging.borrow_mut().read(symbol, value)?;
        }
        Ok(value.clone())
    }

    fn stage_write(&self, symbol: Symbol) {
        if let Some(staging) = &self.staging {
            staging.borrow_mut().write(symbol);
        }
    }

    fn stage_destination(&self, frame: &Frame<'_>, location: &Location) -> Result<(), FailureKind> {
        match location {
            Location::Variable(_) => Ok(()),
            Location::Field(base, _) => {
                self.load_location(frame, base)?;
                self.stage_destination(frame, base)
            }
            Location::Dereference(base) => self.load_location(frame, base).map(|_| ()),
        }
    }

    fn expression(&self, frame: &Frame<'_>, expression: &Expression) -> Result<Value, FailureKind> {
        self.evaluate(expression, &|id| self.read(frame, id))
    }

    pub(crate) fn evaluate(
        &self,
        expression: &Expression,
        read: &impl Fn(Symbol) -> Result<Value, FailureKind>,
    ) -> Result<Value, FailureKind> {
        Ok(match expression {
            Expression::Constant(_, value) => value.clone(),
            Expression::Read(symbol) => read(*symbol)?,
            Expression::Reference(symbol) => Value::Reference(*symbol),
            Expression::Bool(value) => Value::Bool(*value),
            Expression::Bits { width, value } => Value::Bits(Bits::new(*width, (*value).into())),
            Expression::String(value) => Value::String(value.clone()),
            Expression::Unit => Value::Unit,
            Expression::Integer(value) => Value::Integer(value.clone()),
            Expression::Undefined(ty) => Value::zero(ty, self.program)?,
            Expression::Struct(ty, fields) => {
                let field_types: BTreeMap<_, _> =
                    self.program.structs[ty].iter().cloned().collect();
                if fields.len() != field_types.len() {
                    return Err(FailureKind::InvalidModel(
                        "record field count mismatch".into(),
                    ));
                }
                let fields = fields
                    .iter()
                    .map(|(id, expression)| {
                        let ty = field_types.get(id).ok_or_else(|| {
                            FailureKind::InvalidModel("unknown record field".into())
                        })?;
                        Ok((
                            *id,
                            self.evaluate(expression, read)?.coerce(ty, self.program)?,
                        ))
                    })
                    .collect::<Result<_, FailureKind>>()?;
                Value::Struct { ty: *ty, fields }
            }
            Expression::ConstructorMismatch(constructor, value) => {
                match self.evaluate(value, read)? {
                    Value::Union {
                        constructor: actual,
                        ..
                    } => Value::Bool(*constructor != actual),
                    _ => {
                        return Err(FailureKind::InvalidModel(
                            "constructor test on a non-union".into(),
                        ));
                    }
                }
            }
            Expression::Unwrap(constructor, value) => match self.evaluate(value, read)? {
                Value::Union {
                    constructor: actual,
                    payload,
                    ..
                } if actual == *constructor => *payload,
                _ => {
                    return Err(FailureKind::InvalidModel(
                        "union payload does not match its constructor".into(),
                    ));
                }
            },
            Expression::Field(value, field) => match self.evaluate(value, read)? {
                Value::Struct { fields, .. } => fields
                    .get(field)
                    .cloned()
                    .ok_or_else(|| FailureKind::InvalidModel("missing record field".into()))?,
                _ => {
                    return Err(FailureKind::InvalidModel(
                        "field access on a non-record".into(),
                    ));
                }
            },
            Expression::Operation(operation, arguments) => {
                let arguments = arguments
                    .iter()
                    .map(|argument| self.evaluate(argument, read))
                    .collect::<Result<Vec<_>, _>>()?;
                self.operation(*operation, &arguments)?
            }
        })
    }

    fn location_type(&self, frame: &Frame<'_>, location: &Location) -> Result<Type, FailureKind> {
        match location {
            Location::Variable(symbol) => frame
                .types
                .get(symbol)
                .or_else(|| self.global_types.get(symbol))
                .cloned()
                .ok_or_else(|| {
                    FailureKind::InvalidModel(format!(
                        "untyped destination {}",
                        self.program.name(*symbol)
                    ))
                }),
            Location::Field(location, field) => match self.location_type(frame, location)? {
                Type::Struct(ty) => self.program.structs[&ty]
                    .iter()
                    .find(|(id, _)| id == field)
                    .map(|(_, ty)| ty.clone())
                    .ok_or_else(|| FailureKind::InvalidModel("unknown destination field".into())),
                _ => Err(FailureKind::InvalidModel(
                    "field destination on a non-record".into(),
                )),
            },
            Location::Dereference(location) => match self.location_type(frame, location)? {
                Type::Reference(ty) => Ok(*ty),
                _ => Err(FailureKind::InvalidModel(
                    "dereference destination on a non-reference".into(),
                )),
            },
        }
    }

    fn load_location(&self, frame: &Frame<'_>, location: &Location) -> Result<Value, FailureKind> {
        match location {
            Location::Variable(id) => self.read(frame, *id),
            Location::Field(base, field) => match self.load_location(frame, base)? {
                Value::Struct { fields, .. } => fields
                    .get(field)
                    .cloned()
                    .ok_or_else(|| FailureKind::InvalidModel("unknown record field".into())),
                _ => Err(FailureKind::InvalidModel(
                    "field on a non-record location".into(),
                )),
            },
            Location::Dereference(base) => match self.load_location(frame, base)? {
                Value::Reference(id) => self.read_global(id),
                _ => Err(FailureKind::InvalidModel("non-reference location".into())),
            },
        }
    }

    fn assign(
        &mut self,
        frame: &mut Frame<'_>,
        location: &Location,
        value: Value,
    ) -> Result<(), FailureKind> {
        let ty = self.location_type(frame, location)?;
        let value = value.coerce(&ty, self.program)?;
        match location {
            Location::Variable(id)
                if frame.global_bindings.contains(id) || !frame.types.contains_key(id) =>
            {
                if !self.global_types.contains_key(id) {
                    return Err(FailureKind::InvalidModel(
                        "assignment to an undeclared global".into(),
                    ));
                }
                self.globals.insert(*id, value);
                self.stage_write(*id);
            }
            Location::Variable(id) => {
                frame.variables.insert(*id, value);
            }
            Location::Field(base, field) => {
                let base_value = match self.load_location(frame, base) {
                    Ok(value) => value,
                    Err(_) if matches!(base.as_ref(), Location::Variable(id) if matches!(frame.variables.get(id), Some(Value::Uninitialized(Type::Struct(_))))) =>
                    {
                        let Type::Struct(record) = self.location_type(frame, base)? else {
                            unreachable!()
                        };
                        Value::Struct {
                            ty: record,
                            fields: self.program.structs[&record]
                                .iter()
                                .map(|(id, ty)| (*id, Value::Uninitialized(ty.clone())))
                                .collect(),
                        }
                    }
                    Err(error) => return Err(error),
                };
                let Value::Struct { ty, mut fields } = base_value else {
                    return Err(FailureKind::InvalidModel(
                        "record assignment to a non-record".into(),
                    ));
                };
                fields.insert(*field, value);
                self.assign(frame, base, Value::Struct { ty, fields })?;
            }
            Location::Dereference(base) => {
                let Value::Reference(register) = self.load_location(frame, base)? else {
                    return Err(FailureKind::InvalidModel(
                        "store through a non-reference".into(),
                    ));
                };
                let register_ty = self.global_types.get(&register).ok_or_else(|| {
                    FailureKind::InvalidModel("unknown referenced register".into())
                })?;
                self.globals
                    .insert(register, value.coerce(register_ty, self.program)?);
                self.stage_write(register);
            }
        }
        Ok(())
    }

    pub(crate) fn external(
        &mut self,
        function: Symbol,
        arguments: Vec<Value>,
        result: &Type,
    ) -> Result<Value, FailureKind> {
        if self
            .program
            .externals
            .get(&function)
            .is_some_and(|external| external.abstract_)
        {
            return Err(FailureKind::Capability(format!(
                "abstract external {}",
                self.program.name(function)
            )));
        }
        for (ty, constructors) in &self.program.unions {
            if let Some((_, payload_ty)) = constructors
                .iter()
                .find(|(constructor, _)| *constructor == function)
            {
                if arguments.len() != 1 {
                    return Err(FailureKind::InvalidModel("union constructor arity".into()));
                }
                return Ok(Value::Union {
                    ty: *ty,
                    constructor: function,
                    payload: Box::new(arguments[0].clone().coerce(payload_ty, self.program)?),
                });
            }
        }
        let name = self
            .program
            .externals
            .get(&function)
            .map(|external| external.primitive.as_str())
            .unwrap_or_else(|| self.program.name(function));
        let primitive = Primitive::resolve(name)
            .ok_or_else(|| FailureKind::Capability(format!("external primitive {name}")))?;
        self.primitive(primitive, &arguments, result)
    }

    fn bounded_width(&self, value: &Value) -> Result<u32, FailureKind> {
        let width = value.integer()?.to_u32().ok_or_else(|| {
            FailureKind::InvalidModel("bit width is not a nonnegative u32".into())
        })?;
        if width > self.limits.bit_width {
            return Err(FailureKind::Limit(format!(
                "bit width {width} exceeds the resource budget"
            )));
        }
        Ok(width)
    }

    fn index(&self, value: &Value) -> Result<usize, FailureKind> {
        value
            .integer()?
            .to_usize()
            .ok_or_else(|| FailureKind::InvalidModel("index is negative or too large".into()))
    }

    fn vector_length(&self, value: &Value) -> Result<usize, FailureKind> {
        let length = self.index(value)?;
        if length > self.limits.vector_length {
            return Err(FailureKind::Limit(
                "vector length exceeds the resource budget".into(),
            ));
        }
        Ok(length)
    }

    fn primitive(
        &mut self,
        primitive: Primitive,
        args: &[Value],
        result: &Type,
    ) -> Result<Value, FailureKind> {
        use Primitive::*;
        if let Some(staging) = &self.staging {
            if matches!(primitive, WriteMemory | AnnounceWrite) {
                staging.borrow_mut().operation = Some(format!("{primitive:?}"));
                return Err(FailureKind::Suspended);
            }
        }
        let invalid = |message: &str| FailureKind::InvalidModel(message.into());
        Ok(match primitive {
            Coerce => args[0].clone().coerce(result, self.program)?,
            LessEqual => Value::Bool(args[0].integer()? <= args[1].integer()?),
            GreaterEqual => Value::Bool(args[0].integer()? >= args[1].integer()?),
            Less => Value::Bool(args[0].integer()? < args[1].integer()?),
            Greater => Value::Bool(args[0].integer()? > args[1].integer()?),
            Not => Value::Bool(!args[0].boolean()?),
            And => Value::Bool(args[0].boolean()? && args[1].boolean()?),
            Or => Value::Bool(args[0].boolean()? || args[1].boolean()?),
            EqualInteger => Value::Bool(args[0].integer()? == args[1].integer()?),
            EqualBool => Value::Bool(args[0].boolean()? == args[1].boolean()?),
            AddInteger => Value::Integer(args[0].integer()? + args[1].integer()?),
            SubtractInteger => Value::Integer(args[0].integer()? - args[1].integer()?),
            NegateInteger => Value::Integer(-args[0].integer()?.clone()),
            MultiplyInteger => Value::Integer(args[0].integer()? * args[1].integer()?),
            PowerOfTwo => Value::Integer(BigInt::one() << self.bounded_width(&args[0])?),
            ShiftLeftInteger => Value::Integer(args[0].integer()? << self.bounded_width(&args[1])?),
            ShiftRightInteger => {
                Value::Integer(args[0].integer()? >> self.bounded_width(&args[1])?)
            }
            DivideTruncated | RemainderTruncated => {
                if args[1].integer()?.is_zero() {
                    return Err(invalid("integer primitive divided by zero"));
                }
                Value::Integer(if primitive == DivideTruncated {
                    args[0].integer()? / args[1].integer()?
                } else {
                    args[0].integer()? % args[1].integer()?
                })
            }
            UndefinedBool => Value::Bool(false),
            UndefinedNatural => Value::Integer(BigInt::zero()),
            UndefinedBits | Zeros => {
                Value::Bits(Bits::new(self.bounded_width(&args[0])?, BigUint::zero()))
            }
            UndefinedVector => Value::Vector(vec![args[1].clone(); self.vector_length(&args[0])?]),
            VectorInitialize => {
                let (Type::Vector(element) | Type::FixedVector(_, element)) = result else {
                    return Err(invalid("vector initialization result type"));
                };
                Value::Vector(vec![
                    Value::Uninitialized(*element.clone());
                    self.vector_length(&args[0])?
                ])
            }
            Length => Value::Integer(args[0].bits()?.width.into()),
            EqualBits => {
                args[0].bits()?.require_same_width(args[1].bits()?)?;
                Value::Bool(args[0].bits()?.value == args[1].bits()?.value)
            }
            SignExtend | ZeroExtend | Truncate => {
                let bits = args[0].bits()?;
                let width = self.bounded_width(&args[1])?;
                if primitive == Truncate && width > bits.width {
                    return Err(invalid("truncation increases a bitvector width"));
                }
                if primitive != Truncate && width < bits.width {
                    return Err(invalid("extension decreases a bitvector width"));
                }
                let value = if primitive == SignExtend {
                    bits.signed()
                } else {
                    bits.unsigned()
                };
                Value::Bits(Bits::from_integer(width, &value))
            }
            Append => {
                let (left, right) = (args[0].bits()?, args[1].bits()?);
                let width = left
                    .width
                    .checked_add(right.width)
                    .ok_or_else(|| invalid("bitvector concatenation width overflow"))?;
                if width > self.limits.bit_width {
                    return Err(FailureKind::Limit(
                        "concatenation exceeds the bit budget".into(),
                    ));
                }
                Value::Bits(Bits::new(
                    width,
                    (&left.value << right.width) | &right.value,
                ))
            }
            Access => {
                let index = self.index(&args[1])?;
                match &args[0] {
                    Value::Bits(bits) => Value::Bits(bits.slice(
                        u32::try_from(index).map_err(|_| invalid("bit index overflow"))?,
                        1,
                    )?),
                    Value::Vector(values) => values
                        .get(index)
                        .cloned()
                        .ok_or_else(|| invalid("vector access outside its bounds"))?,
                    _ => return Err(invalid("access on a non-vector")),
                }
            }
            Update | VectorInitializeUpdate => {
                let Value::Vector(mut values) = args[0].clone() else {
                    return Err(invalid("update on a non-vector"));
                };
                let index = self.index(&args[1])?;
                let destination = values
                    .get_mut(index)
                    .ok_or_else(|| invalid("vector update outside its bounds"))?;
                *destination = args[2].clone();
                Value::Vector(values)
            }
            UpdateBits => Value::Bits(
                args[0]
                    .bits()?
                    .update(self.bounded_width(&args[1])?, args[2].bits()?)?,
            ),
            AddBitsInteger => Value::Bits(Bits::from_integer(
                args[0].bits()?.width,
                &(args[0].bits()?.unsigned() + args[1].integer()?),
            )),
            NotBits => Value::Bits(Bits::new(
                args[0].bits()?.width,
                Bits::mask(args[0].bits()?.width) ^ &args[0].bits()?.value,
            )),
            AndBits | OrBits | XorBits => {
                let (left, right) = (args[0].bits()?, args[1].bits()?);
                left.require_same_width(right)?;
                let value = match primitive {
                    AndBits => &left.value & &right.value,
                    OrBits => &left.value | &right.value,
                    _ => &left.value ^ &right.value,
                };
                Value::Bits(Bits::new(left.width, value))
            }
            Subrange | UpdateSubrange => {
                let high = self.bounded_width(&args[1])?;
                let low = self.bounded_width(&args[2])?;
                let width = high
                    .checked_sub(low)
                    .and_then(|width| width.checked_add(1))
                    .ok_or_else(|| invalid("inverted bit subrange"))?;
                if primitive == Subrange {
                    Value::Bits(args[0].bits()?.slice(low, width)?)
                } else {
                    if args[3].bits()?.width != width {
                        return Err(invalid("subrange replacement width differs"));
                    }
                    Value::Bits(args[0].bits()?.update(low, args[3].bits()?)?)
                }
            }
            ShiftLeftBits | ShiftRightBits => {
                let bits = args[0].bits()?;
                let amount = args[1].integer()?;
                if amount < &BigInt::zero() {
                    return Err(invalid("negative bitvector shift"));
                }
                let value = if amount >= &BigInt::from(bits.width) {
                    BigUint::zero()
                } else {
                    let amount = amount.to_u32().unwrap();
                    if primitive == ShiftLeftBits {
                        &bits.value << amount
                    } else {
                        &bits.value >> amount
                    }
                };
                Value::Bits(Bits::new(bits.width, value))
            }
            Replicate => {
                let bits = args[0].bits()?;
                let count = self.bounded_width(&args[1])?;
                let width = bits
                    .width
                    .checked_mul(count)
                    .ok_or_else(|| invalid("replication width overflow"))?;
                if width > self.limits.bit_width {
                    return Err(FailureKind::Limit("replication exceeds bit budget".into()));
                }
                let mut value = BigUint::zero();
                for _ in 0..count {
                    value = (value << bits.width) | &bits.value;
                }
                Value::Bits(Bits::new(width, value))
            }
            GetIntegerSlice => {
                let width = self.bounded_width(&args[0])?;
                let low = self.bounded_width(&args[2])?;
                Value::Bits(Bits::from_integer(width, &(args[1].integer()? >> low)))
            }
            SetIntegerSlice => {
                let low = self.bounded_width(&args[2])?;
                let bits = args[3].bits()?;
                let mask = BigInt::from(Bits::mask(bits.width)) << low;
                Value::Integer((args[1].integer()? & !mask) | (bits.unsigned() << low))
            }
            Unsigned => Value::Integer(args[0].bits()?.unsigned()),
            Signed => Value::Integer(args[0].bits()?.signed()),
            EqualString => Value::Bool(args[0].string()? == args[1].string()?),
            ConcatString => Value::String([args[0].string()?, args[1].string()?].concat()),
            DecimalString => Value::String(args[0].integer()?.to_string()),
            BitsString => Value::String(bits_string(args[0].bits()?)),
            PrintInteger => {
                self.events
                    .push(format!("{}{}", args[0].string()?, args[1].integer()?));
                Value::Unit
            }
            PrintBits => {
                self.events.push(format!(
                    "{}{}",
                    args[0].string()?,
                    bits_string(args[1].bits()?)
                ));
                Value::Unit
            }
            PrintLine => {
                self.events.push(args[0].string()?.to_owned());
                Value::Unit
            }
            ReadMemory | WriteMemory | AnnounceWrite => {
                let address = args[2]
                    .bits()?
                    .value
                    .to_u64()
                    .ok_or_else(|| invalid("memory address exceeds 64 bits"))?;
                let length = self.vector_length(&args[3])?;
                match primitive {
                    ReadMemory => {
                        let Value::Enum { member, .. } = args[0] else {
                            return Err(invalid("memory read kind is not an enum"));
                        };
                        if let Some(staging) = &self.staging {
                            if self.program.decoded_name(member) != "Read_ifetch" {
                                staging.borrow_mut().operation = Some(format!(
                                    "ReadMemory {}",
                                    self.program.decoded_name(member)
                                ));
                                return Err(FailureKind::Suspended);
                            }
                        }
                        let bytes = match self.program.decoded_name(member).as_str() {
                            "Read_plain" => self.memory.read(address, length)?,
                            "Read_ifetch" => match self.memory.fetch(address, length) {
                                Ok(bytes) => bytes,
                                Err(_) if self.staging.is_some() => {
                                    // A snapshot boundary says nothing about live execute rights.
                                    // Capture the frame at this call, before the failed fetch.
                                    self.staging.as_ref().unwrap().borrow_mut().operation =
                                        Some("ReadMemory Read_ifetch".into());
                                    return Err(FailureKind::Suspended);
                                }
                                Err(error) => return Err(error.into()),
                            },
                            kind => {
                                return Err(FailureKind::Capability(format!(
                                    "memory read kind {kind}"
                                )));
                            }
                        };
                        let width = u32::try_from(length)
                            .ok()
                            .and_then(|length| length.checked_mul(8))
                            .ok_or_else(|| invalid("memory width overflow"))?;
                        Value::Bits(Bits::new(width, BigUint::from_bytes_le(&bytes)))
                    }
                    AnnounceWrite => {
                        self.memory.announce_write(address, length);
                        Value::Unit
                    }
                    WriteMemory => {
                        let bits = args[4].bits()?;
                        if bits.width as usize
                            != length
                                .checked_mul(8)
                                .ok_or_else(|| invalid("memory width overflow"))?
                        {
                            return Err(invalid("memory store width mismatch"));
                        }
                        let mut bytes = bits.value.to_bytes_le();
                        bytes.resize(length, 0);
                        self.memory.store(address, &bytes)?;
                        Value::Bool(true)
                    }
                    _ => unreachable!(),
                }
            }
            Cons => {
                let Value::List(values) = &args[1] else {
                    return Err(invalid("cons tail is not a list"));
                };
                let mut result = Vec::with_capacity(values.len() + 1);
                result.push(args[0].clone());
                result.extend(values.iter().cloned());
                Value::List(result)
            }
            Assert | Assume => {
                if !args[0].boolean()? {
                    return Err(FailureKind::Assertion(
                        args.get(1)
                            .and_then(|value| value.string().ok())
                            .unwrap_or("assertion failed")
                            .to_owned(),
                    ));
                }
                Value::Unit
            }
            RegisterDereference => {
                let Value::Reference(register) = args[0] else {
                    return Err(invalid("dereference argument is not a reference"));
                };
                self.read_global(register)?
            }
        })
    }

    fn operation(&self, operation: Operation, args: &[Value]) -> Result<Value, FailureKind> {
        use Operation::*;
        Ok(match operation {
            Not => Value::Bool(!args[0].boolean()?),
            Or => Value::Bool(args[0].boolean()? || args[1].boolean()?),
            And => Value::Bool(args[0].boolean()? && args[1].boolean()?),
            Equal => Value::Bool(args[0] == args[1]),
            NotEqual => Value::Bool(args[0] != args[1]),
            LessEqual => Value::Bool(args[0].integer()? <= args[1].integer()?),
            Less => Value::Bool(args[0].integer()? < args[1].integer()?),
            GreaterEqual => Value::Bool(args[0].integer()? >= args[1].integer()?),
            Greater => Value::Bool(args[0].integer()? > args[1].integer()?),
            Add => Value::Integer(args[0].integer()? + args[1].integer()?),
            Subtract => Value::Integer(args[0].integer()? - args[1].integer()?),
            Slice(width) => Value::Bits(
                args[0]
                    .bits()?
                    .slice(self.bounded_width(&args[1])?, width)?,
            ),
            SetSlice => Value::Bits(
                args[0]
                    .bits()?
                    .update(self.bounded_width(&args[1])?, args[2].bits()?)?,
            ),
            Signed(_) => Value::Integer(args[0].bits()?.signed()),
            Unsigned(_) => Value::Integer(args[0].bits()?.unsigned()),
            ZeroExtend(width) => {
                if width < args[0].bits()?.width {
                    return Err(FailureKind::InvalidModel(
                        "zero extension narrows its operand".into(),
                    ));
                }
                Value::Bits(Bits::new(width, args[0].bits()?.value.clone()))
            }
            BitsNot => Value::Bits(Bits::new(
                args[0].bits()?.width,
                Bits::mask(args[0].bits()?.width) ^ &args[0].bits()?.value,
            )),
            BitsOr | BitsXor | BitsAnd | BitsAdd | BitsSubtract => {
                let (left, right) = (args[0].bits()?, args[1].bits()?);
                left.require_same_width(right)?;
                let value = match operation {
                    BitsOr => &left.value | &right.value,
                    BitsXor => &left.value ^ &right.value,
                    BitsAnd => &left.value & &right.value,
                    BitsAdd => &left.value + &right.value,
                    BitsSubtract => &left.value + (BigUint::one() << left.width) - &right.value,
                    _ => unreachable!(),
                };
                Value::Bits(Bits::new(left.width, value))
            }
            BitAccess => Value::Bits(args[0].bits()?.slice(self.bounded_width(&args[1])?, 1)?),
            Concat => {
                let (left, right) = (args[0].bits()?, args[1].bits()?);
                let width = left
                    .width
                    .checked_add(right.width)
                    .ok_or_else(|| FailureKind::InvalidModel("concat width overflow".into()))?;
                if width > self.limits.bit_width {
                    return Err(FailureKind::Limit(
                        "concat width exceeds the resource budget".into(),
                    ));
                }
                Value::Bits(Bits::new(
                    width,
                    (&left.value << right.width) | &right.value,
                ))
            }
            Head | Tail | IsEmpty => {
                let Value::List(values) = &args[0] else {
                    return Err(FailureKind::InvalidModel(
                        "list operation on a non-list".into(),
                    ));
                };
                match operation {
                    IsEmpty => Value::Bool(values.is_empty()),
                    Head => values
                        .first()
                        .cloned()
                        .ok_or_else(|| FailureKind::InvalidModel("head of empty list".into()))?,
                    Tail => Value::List(
                        values
                            .get(1..)
                            .ok_or_else(|| FailureKind::InvalidModel("tail of empty list".into()))?
                            .to_vec(),
                    ),
                    _ => unreachable!(),
                }
            }
        })
    }
}

fn bits_string(bits: &Bits) -> String {
    if bits.width % 4 == 0 {
        format!(
            "0x{:0width$X}",
            bits.value,
            width = bits.width.div_ceil(4) as usize
        )
    } else {
        format!("0b{:0width$b}", bits.value, width = bits.width as usize)
    }
}
