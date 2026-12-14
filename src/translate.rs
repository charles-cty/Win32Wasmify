//! Context-sensitive model specialization for AOT and host compilation.
//!
//! Static facts select model paths. Dynamic architectural effects remain IR
//! operations and are compiled to Zig. There is no interpreted execution exit.
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use crate::compact::{Body, Op};
use num_traits::ToPrimitive;
use std::rc::Rc;

use crate::effects::{Analysis, Effects};
use crate::execute::Machine;
use crate::model::{
    Expression as E, Function, InstructionKind as I, Location, Program, RETURN, Signature, Symbol,
    Type,
};
use crate::primitive::Primitive;
use crate::template::{Shape, Template};
use crate::value::{Bits, Value};
use std::hash::{DefaultHasher, Hash, Hasher};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
use crate::abstract_domain::{self, Facts};

pub struct Translation {
    pub program: Program,
    pub entry: Symbol,
    pub fetches: BTreeMap<u64, u8>,
}

/// A compiled entry has a callable body and explicit validity conditions.
#[derive(Clone)]
pub struct Entry {
    pub address: u64,
    pub function: Symbol,
    pub operands: Vec<Value>,
    pub register: Option<Symbol>,
    pub(crate) template: Option<Template>,
    pub inputs: Facts,
    pub writes: Facts,
    pub fetches: BTreeMap<u64, u8>,
    pub events: Vec<String>,
}

impl Translation {
    pub fn entry(&self, original: &crate::stage::Entry) -> Entry {
        let mut inputs = original.configuration.clone();
        inputs.extend(original.inputs.clone());
        Entry {
            address: original.address,
            function: self.entry,
            operands: vec![],
            register: None,
            template: None,
            inputs,
            writes: original.writes.clone(),
            fetches: self.fetches.clone(),
            events: original.events.clone(),
        }
    }
}

pub(crate) struct Batch<'a> {
    code: HashMap<Symbol, Rc<Body<'a>>>,
    templates: HashMap<Shape, Template>,
    rip: Option<Symbol>,
    pub unit: usize,
    pub hits: usize,
    reference: Machine<'a>,
    effects: &'a Analysis,
    globals: BTreeSet<Symbol>,
    pub program: Program,
    pub entries: BTreeMap<u64, Entry>,
    bodies: HashMap<u64, Vec<Symbol>>,
    trace: bool,
    pub functions: usize,
    pub slots: usize,
    pub steps: usize,
    pub sharing_time: std::time::Duration,
}

impl<'a> Batch<'a> {
    pub fn new(source: &'a Program, effects: &'a Analysis, trace: bool) -> Result<Self> {
        let reference = Machine::new(source)?;
        let globals = source.globals();
        let program = Program {
            identity: source.identity.clone(),
            symbols: source.symbols.clone(),
            source_files: source.source_files.clone(),
            signatures: source.signatures.clone(),
            functions: BTreeMap::new(),
            externals: source.externals.clone(),
            registers: source.registers.clone(),
            initializers: vec![initializer(&globals, &reference.globals)],
            structs: source.structs.clone(),
            unions: source.unions.clone(),
            enums: source.enums.clone(),
            tuple_fields: source.tuple_fields.clone(),
        };
        Ok(Self {
            code: HashMap::new(),
            templates: HashMap::new(),
            rip: source.find("rip"),
            unit: 0,
            hits: 0,
            reference,
            effects,
            globals: globals.into_keys().collect(),
            program,
            entries: BTreeMap::new(),
            bodies: HashMap::new(),
            trace,
            functions: 0,
            slots: 0,
            steps: 0,
            sharing_time: Default::default(),
        })
    }

    fn add(&mut self, entry: &crate::stage::Entry) -> Result<()> {
        self.try_add(entry, usize::MAX, usize::MAX, usize::MAX, false)
    }

    /// Publish only complete entries. A speculative limit must leave prior
    /// roots, signatures and the canonical body index intact.
    pub fn try_add(
        &mut self,
        entry: &crate::stage::Entry,
        slots: usize,
        functions: usize,
        steps: usize,
        parameterize: bool,
    ) -> Result<()> {
        let (shape, operands, register) = if parameterize {
            let (shape, operands, register) =
                Shape::decode(self.reference.program, entry, self.rip);
            if let Some(&template) = self.templates.get(&shape) {
                self.hits += 1;
                self.publish(
                    entry,
                    template.function,
                    Some(template),
                    operands,
                    register,
                    BTreeMap::new(),
                );
                return Ok(());
            }
            (Some(shape), operands, register)
        } else {
            (None, Vec::new(), None)
        };
        let start = Symbol(self.program.symbols.len() as u32);
        let result = self.specialize(entry, slots, functions, steps, shape.as_ref());
        let (root, fetches) = match result {
            Ok(result) => result,
            Err(error) => {
                self.rollback(start);
                return Err(error);
            }
        };
        // Charge all constructed variants, including ones superseded at a join.
        for (_, f) in self.program.functions.range(start..) {
            self.functions += 1;
            self.slots += f.body.len();
        }
        let sharing = std::time::Instant::now();
        let mut pending = self.program.functions.split_off(&start);
        let mut aliases = BTreeMap::new();
        let canonical = self.intern(root, &mut pending, &mut aliases);
        for id in pending.keys() {
            self.program.signatures.remove(id);
        }
        for (id, function) in self.program.functions.range_mut(start..) {
            // Recursive edges can refer to a function which was active when
            // its caller was interned. Keep recursive identities stable.
            debug_assert_eq!(aliases[id], *id);
            for instruction in &mut function.body {
                if let I::Call {
                    function: callee, ..
                } = &mut instruction.kind
                {
                    if let Some(target) = aliases.get(callee) {
                        *callee = *target;
                    }
                }
            }
        }
        self.sharing_time += sharing.elapsed();
        let template = shape.map(|key| {
            let template = Template {
                function: canonical,
                unit: self.unit,
                index: self.templates.len(),
            };
            self.templates.insert(key, template);
            template
        });
        self.publish(entry, canonical, template, operands, register, fetches);
        Ok(())
    }

    fn publish(
        &mut self,
        entry: &crate::stage::Entry,
        canonical: Symbol,
        template: Option<Template>,
        operands: Vec<Value>,
        register: Option<Symbol>,
        mut fetches: BTreeMap<u64, u8>,
    ) {
        for fetch in &entry.fetches {
            fetches.extend(
                fetch
                    .bytes
                    .iter()
                    .enumerate()
                    .map(|(i, byte)| (fetch.address + i as u64, *byte)),
            );
        }
        let mut inputs = entry.configuration.clone();
        inputs.extend(entry.inputs.clone());
        self.entries.insert(
            entry.address,
            Entry {
                address: entry.address,
                function: canonical,
                template,
                operands,
                register,
                inputs,
                writes: entry.writes.clone(),
                fetches,
                events: if self.trace {
                    entry.events.clone()
                } else {
                    vec![]
                },
            },
        );
    }

    pub fn finish_unit(&mut self) {
        self.entries.clear();
        self.bodies.clear();
        self.rollback(Symbol(self.reference.program.symbols.len() as u32));
        self.unit += 1;
    }

    fn rollback(&mut self, start: Symbol) {
        self.program.functions.split_off(&start);
        self.program.signatures.split_off(&start);
        self.program.symbols.truncate(start.0 as usize);
    }

    /// Canonicalize only the reachable graph of this entry. A hash selects
    /// candidates. Equality ignores source locations and compares typed IR.
    fn intern(
        &mut self,
        id: Symbol,
        pending: &mut BTreeMap<Symbol, Function>,
        aliases: &mut BTreeMap<Symbol, Symbol>,
    ) -> Symbol {
        if let Some(&target) = aliases.get(&id) {
            return target;
        }
        let Some(mut f) = pending.remove(&id) else {
            return id;
        };
        for instruction in &mut f.body {
            if let I::Call {
                function: callee, ..
            } = &mut instruction.kind
            {
                *callee = self.intern(*callee, pending, aliases);
            }
        }
        let mut hash = DefaultHasher::new();
        f.parameters.hash(&mut hash);
        f.result.hash(&mut hash);
        for i in &f.body {
            i.kind.hash(&mut hash);
        }
        let candidates = self.bodies.entry(hash.finish()).or_default();
        let canonical = if let Some(&other) = candidates.iter().find(|other| {
            let g = &self.program.functions[other];
            f.parameters == g.parameters
                && f.result == g.result
                && f.body
                    .iter()
                    .map(|i| &i.kind)
                    .eq(g.body.iter().map(|i| &i.kind))
        }) {
            self.program.signatures.remove(&id);
            other
        } else {
            candidates.push(id);
            self.program.functions.insert(id, f);
            id
        };
        aliases.insert(id, canonical);
        canonical
    }
}

pub(crate) fn initializer(
    globals: &BTreeMap<Symbol, Type>,
    values: &Facts,
) -> crate::model::Initializer {
    crate::model::Initializer {
        bindings: globals.iter().map(|(&id, ty)| (id, ty.clone())).collect(),
        body: values
            .iter()
            .filter(|(id, _)| **id != crate::model::NULL)
            .map(|(id, value)| crate::model::Instruction {
                kind: I::Copy(
                    Location::Variable(*id),
                    E::Constant(globals[id].clone(), value.clone()),
                ),
                origin: isla_lib::source_loc::SourceLoc::unknown(),
            })
            .chain(std::iter::once(crate::model::Instruction {
                kind: I::Return,
                origin: isla_lib::source_loc::SourceLoc::unknown(),
            }))
            .collect(),
    }
}

pub fn batch(
    program: &Program,
    entries: &BTreeMap<u64, crate::stage::Entry>,
    trace: bool,
) -> Result<(Program, BTreeMap<u64, Entry>)> {
    let effects = Analysis::compute(program);
    batch_with_analysis(program, &effects, entries, trace)
}

pub(crate) fn batch_with_analysis(
    program: &Program,
    effects: &Analysis,
    entries: &BTreeMap<u64, crate::stage::Entry>,
    trace: bool,
) -> Result<(Program, BTreeMap<u64, Entry>)> {
    let mut batch = Batch::new(program, effects, trace)?;
    for entry in entries.values() {
        batch.try_add(entry, usize::MAX, usize::MAX, usize::MAX, true)?;
    }
    Ok((batch.program, batch.entries))
}

pub fn instruction(
    program: &Program,
    entry: &crate::stage::Entry,
    trace: bool,
) -> Result<Translation> {
    let effects = Analysis::compute(program);
    let mut batch = Batch::new(program, &effects, trace)?;
    batch.add(entry)?;
    let compiled = batch.entries.remove(&entry.address).unwrap();
    Ok(Translation {
        program: batch.program,
        entry: compiled.function,
        fetches: compiled.fetches,
    })
}

#[derive(Hash, PartialEq, Eq)]
struct Instance {
    symbol: Symbol,
    arguments: Vec<Option<Value>>,
    globals: Facts,
}

#[derive(Debug)]
pub(crate) struct Limit(pub &'static str);
impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Translation budget exhausted ({})", self.0)
    }
}
impl std::error::Error for Limit {}

struct Compiler<'a, 'b> {
    source: &'a Program,
    model_code: &'b mut HashMap<Symbol, Rc<Body<'a>>>,
    continuations: &'b BTreeMap<Symbol, Function>,
    summaries: &'b BTreeMap<Symbol, Effects>,
    globals: &'b BTreeSet<Symbol>,
    result: &'b mut Program,
    reference: &'b mut Machine<'a>,
    effects: &'b Analysis,
    instances: HashMap<Instance, Symbol>,
    returns: BTreeMap<Symbol, Option<Value>>,
    outputs: BTreeMap<Symbol, Facts>,
    code: &'b BTreeMap<u64, u8>,
    fetches: BTreeMap<u64, u8>,
    steps: &'b mut usize,
    step_limit: usize,
    function_limit: usize,
    remaining_slots: usize,
    depth: usize,
    trace: bool,
}

fn residual(value: &E, ty: &Type, constant: Option<&Value>) -> E {
    if let Some(known) = constant.filter(|v| abstract_domain::fully_known(v)) {
        E::Constant(ty.clone(), known.clone())
    } else {
        value.clone()
    }
}

impl<'a> Compiler<'a, '_> {
    fn effect(&self, id: Symbol) -> Option<&Effects> {
        self.summaries
            .get(&id)
            .or_else(|| self.effects.effects.get(&id))
    }
    fn value(&self, expression: &E, facts: &Facts) -> Option<Value> {
        abstract_domain::value(self.reference, expression, facts)
    }

    fn expression(&self, expression: &E, facts: &Facts, expected: &Type) -> E {
        if let Some(value) = self
            .value(expression, facts)
            .and_then(|value| value.coerce(expected, self.source).ok())
            .filter(abstract_domain::fully_known)
        {
            return E::Constant(expected.clone(), value);
        }
        expression.clone()
    }

    fn location_type(&self, location: &Location, types: &BTreeMap<Symbol, Type>) -> Result<Type> {
        match location {
            Location::Variable(id) => types
                .get(id)
                .or_else(|| self.reference.global_type(*id))
                .cloned()
                .ok_or_else(|| "Missing model destination type".into()),
            Location::Field(base, field) => {
                let Type::Struct(record) = self.location_type(base, types)? else {
                    return Err("Model field destination is not a record".into());
                };
                self.source.structs[&record]
                    .iter()
                    .find(|(id, _)| id == field)
                    .map(|(_, ty)| ty.clone())
                    .ok_or_else(|| "Missing model field".into())
            }
            Location::Dereference(base) => {
                let Type::Reference(ty) = self.location_type(base, types)? else {
                    return Err("Model reference destination has no pointer type".into());
                };
                Ok(*ty)
            }
        }
    }

    fn assign(&self, facts: &mut Facts, destination: &Location, value: Option<Value>) {
        match destination {
            Location::Variable(id) => {
                facts.remove(id);
                if let Some(value) = value {
                    facts.insert(*id, value);
                }
            }
            Location::Field(base, field) => {
                let mut record = facts.get(&base.root()).cloned();
                if let (Some(Value::Struct { fields, .. }), Some(value)) = (&mut record, value) {
                    if matches!(base.as_ref(), Location::Variable(_)) {
                        fields.insert(*field, value);
                        facts.insert(base.root(), record.unwrap());
                        return;
                    }
                }
                facts.remove(&base.root());
            }
            Location::Dereference(_) => {
                for id in self.globals {
                    facts.remove(id);
                }
            }
        }
    }

    fn primitive(&self, id: Symbol) -> Option<Primitive> {
        if self.continuations.contains_key(&id) {
            return None;
        }
        Primitive::resolve(
            self.source
                .externals
                .get(&id)
                .map(|external| external.primitive.as_str())
                .unwrap_or_else(|| self.source.name(id)),
        )
    }

    fn concrete_call(
        &mut self,
        target: Symbol,
        arguments: &[Option<Value>],
        ty: &Type,
    ) -> Option<Value> {
        let args = arguments.iter().cloned().collect::<Option<Vec<_>>>()?;
        let effect = self.effects.effects.get(&target)?;
        if !abstract_domain::constant_effects(effect) {
            return None;
        }
        self.reference.limits.instructions = 100_000;
        abstract_domain::call(self.reference, target, args, ty)
            .ok()
            .filter(abstract_domain::fully_known)
    }

    fn fetch(&mut self, target: Symbol, args: &[Option<Value>], ty: &Type) -> Option<Value> {
        if self.primitive(target) != Some(Primitive::ReadMemory) {
            return None;
        }
        let Value::Enum { member, .. } = args.first()?.as_ref()? else {
            return None;
        };
        if self.source.decoded_name(*member) != "Read_ifetch" {
            return None;
        }
        let address = args.get(2)?.as_ref()?.bits().ok()?.value.to_u64()?;
        let length = args.get(3)?.as_ref()?.integer().ok()?.to_usize()?;
        if length > 15 {
            return None;
        }
        let mut value = num_bigint::BigUint::from(0u8);
        let mut bytes = Vec::new();
        for offset in 0..length {
            let current = address.checked_add(offset as u64)?;
            let byte = *self.code.get(&current)?;
            bytes.push((current, byte));
            value |= num_bigint::BigUint::from(byte) << (offset * 8);
        }
        self.fetches.extend(bytes);
        Value::Bits(Bits::new((length * 8) as u32, value))
            .coerce(ty, self.source)
            .ok()
    }

    fn function(
        &mut self,
        symbol: Symbol,
        args: Vec<Option<Value>>,
        known: &Facts,
    ) -> Result<Symbol> {
        let reads = &self
            .effect(symbol)
            .expect("Missing function effect summary")
            .reads_state;
        let globals: Facts = reads
            .iter()
            .filter_map(|id| known.get(id).map(|v| (*id, v.clone())))
            .collect();
        let key = Instance {
            symbol,
            arguments: args,
            globals,
        };
        if let Some(id) = self.instances.get(&key) {
            return Ok(*id);
        }
        let (function, body) = if let Some(f) = self.continuations.get(&symbol) {
            (f, Rc::new(Body::lower(f)?))
        } else {
            let f = self
                .source
                .functions
                .get(&symbol)
                .ok_or("Missing model function")?;
            let cached = match self.model_code.entry(symbol) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(Rc::new(Body::lower(f)?)),
            };
            (f, cached.clone())
        };
        if self.instances.len() >= self.function_limit {
            return Err(Limit("functions").into());
        }
        if self.depth >= 128 || self.instances.len() >= 8192 {
            return Err(Limit("entry functions or depth").into());
        }
        let id = Symbol(self.result.symbols.len() as u32);
        self.result
            .symbols
            .push(isla_lib::zencode::encode(&format!("specialized_{}", id.0)));
        self.result.signatures.insert(
            id,
            Signature {
                parameters: function
                    .parameters
                    .iter()
                    .map(|(_, ty)| ty.clone())
                    .collect(),
                result: function.result.clone(),
            },
        );
        let args = key.arguments.clone();
        let globals = key.globals.clone();
        self.instances.insert(key, id);
        self.depth += 1;
        #[cfg(feature = "loop-peeling")]
        let trial = crate::peel::trial(
            function,
            self.remaining_slots
                .min(self.step_limit.saturating_sub(*self.steps)),
        );
        #[cfg(feature = "loop-peeling")]
        let peeled = trial.as_ref().map(Body::lower).transpose()?;
        #[cfg(feature = "loop-peeling")]
        let (function, body) = (
            trial.as_ref().unwrap_or(function),
            peeled.as_ref().unwrap_or(&body),
        );
        let result = self.body(function, &body, args, globals, id);
        self.depth -= 1;
        result?;
        Ok(id)
    }

    fn body(
        &mut self,
        function: &Function,
        code: &Body<'_>,
        args: Vec<Option<Value>>,
        mut facts: Facts,
        id: Symbol,
    ) -> Result<()> {
        for ((parameter, ty), value) in function.parameters.iter().zip(args) {
            if let Some(value) = value {
                facts.insert(*parameter, value.coerce(ty, self.source)?);
            }
        }
        let mut incoming = vec![None; code.ops.len()];
        incoming[0] = Some(facts);
        let mut work = VecDeque::from([0]);
        let mut rewritten = BTreeMap::new();
        let mut exits = BTreeMap::new();
        let mut global_exits = BTreeMap::new();
        while let Some(pc) = work.pop_front() {
            if *self.steps >= self.step_limit {
                return Err(Limit("steps").into());
            }
            *self.steps += 1;
            if !rewritten.contains_key(&pc) {
                self.remaining_slots = self.remaining_slots.checked_sub(1).ok_or(Limit("slots"))?;
            }
            let mut facts = if code.targets[pc] {
                incoming[pc].as_ref().unwrap().clone()
            } else {
                incoming[pc].take().unwrap()
            };
            let mut successors = vec![pc + 1];
            let instruction = match code.ops[pc] {
                Op::Declare(local) => {
                    facts.remove(&local);
                    I::Declare(local, code.types[&local].clone())
                }
                Op::Bind(local, operand) => {
                    let ty = &code.types[&local];
                    let value = code.operand(operand);
                    let constant = self
                        .value(value, &facts)
                        .and_then(|v| v.coerce(ty, self.source).ok());
                    let expr = residual(value, ty, constant.as_ref());
                    self.assign(&mut facts, &Location::Variable(local), constant);
                    I::Initialize(local, ty.clone(), expr)
                }
                Op::Store(place, operand) => {
                    let destination = code.place(place);
                    let ty = self.location_type(destination, &code.types)?;
                    let value = code.operand(operand);
                    let constant = self
                        .value(value, &facts)
                        .and_then(|v| v.coerce(&ty, self.source).ok());
                    let expr = residual(value, &ty, constant.as_ref());
                    self.assign(&mut facts, destination, constant);
                    I::Copy(destination.clone(), expr)
                }
                Op::Call(index) => {
                    let call = &code.calls[index as usize];
                    let original = call.function;
                    let destination = code.place(call.destination);
                    let ty = self.location_type(destination, &code.types)?;
                    let arguments = &code.arguments[call.arguments.clone()];
                    let diagnostic = !self.trace
                        && ty == Type::Unit
                        && self
                            .effect(original)
                            .is_some_and(|effect| effect.diagnostic_only());
                    let values: Vec<_> = arguments
                        .iter()
                        .map(|&arg| self.value(code.operand(arg), &facts))
                        .collect();
                    let constant = if diagnostic {
                        Some(Value::Unit)
                    } else {
                        self.fetch(original, &values, &ty)
                            .or_else(|| self.concrete_call(original, &values, &ty))
                    };
                    if let Some(value) = constant {
                        self.assign(&mut facts, destination, Some(value.clone()));
                        I::Copy(destination.clone(), E::Constant(ty, value))
                    } else {
                        let target = if self.source.functions.contains_key(&original)
                            || self.continuations.contains_key(&original)
                        {
                            self.function(original, values, &facts)?
                        } else {
                            original
                        };
                        let signature = self.source.signatures.get(&original);
                        let arguments = arguments
                            .iter()
                            .enumerate()
                            .map(|(i, &arg)| {
                                let value = code.operand(arg);
                                if let Some(ty) = signature.and_then(|s| s.parameters.get(i)) {
                                    self.expression(value, &facts, ty)
                                } else {
                                    value.clone()
                                }
                            })
                            .collect();
                        if let Some(effect) = self.effect(original) {
                            for global in &effect.writes_state {
                                facts.remove(global);
                            }
                            if effect.takes_state_reference {
                                for global in self.globals {
                                    facts.remove(global);
                                }
                            }
                        }
                        if let Some(output) = self.outputs.get(&target) {
                            facts.extend(output.clone());
                        }
                        self.assign(
                            &mut facts,
                            destination,
                            self.returns.get(&target).cloned().flatten(),
                        );
                        I::Call {
                            destination: destination.clone(),
                            function: target,
                            arguments,
                            external: call.external,
                        }
                    }
                }
                Op::Branch(operand, target) => {
                    let condition = code.operand(operand);
                    let target = target as usize;
                    match self.value(condition, &facts) {
                        Some(Value::Bool(true)) => {
                            successors = vec![target];
                            I::Jump(target)
                        }
                        Some(Value::Bool(false)) => I::Jump(pc + 1),
                        _ => {
                            successors.push(target);
                            I::Branch(condition.clone(), target)
                        }
                    }
                }
                Op::Jump(target) => {
                    successors = vec![target as usize];
                    I::Jump(target as usize)
                }
                Op::Return => {
                    exits.insert(pc, facts.get(&RETURN).cloned());
                    global_exits.insert(pc, facts.clone());
                    successors.clear();
                    I::Return
                }
                Op::Arbitrary | Op::Exit(_) => {
                    exits.insert(pc, None);
                    global_exits.insert(pc, Facts::new());
                    successors.clear();
                    if let Op::Exit(cause) = code.ops[pc] {
                        I::Exit(cause)
                    } else {
                        I::Arbitrary
                    }
                }
                Op::Nop => I::Jump(pc + 1),
            };
            rewritten.insert(pc, instruction);
            let mut outgoing = Some(facts);
            while let Some(next) = successors.pop() {
                if next >= incoming.len() {
                    return Err("Specialized model control fell past function".into());
                }
                match &mut incoming[next] {
                    None => {
                        incoming[next] = if successors.is_empty() {
                            outgoing.take()
                        } else {
                            outgoing.clone()
                        };
                        work.push_back(next);
                    }
                    Some(previous) => {
                        let facts = outgoing.as_ref().unwrap();
                        let before = previous.len();
                        previous.retain(|key, value| facts.get(key) == Some(value));
                        if previous.len() != before {
                            work.push_back(next);
                        }
                    }
                }
            }
        }
        let mut return_value = exits.values().next().cloned().flatten();
        if exits.values().any(|value| *value != return_value) {
            return_value = None;
        }
        self.returns.insert(id, return_value);
        let mut output = global_exits.values().next().cloned().unwrap_or_default();
        output.retain(|symbol, value| {
            self.globals.contains(symbol)
                && global_exits
                    .values()
                    .all(|facts| facts.get(symbol) == Some(value))
        });
        self.outputs.insert(id, output);
        let indices: BTreeMap<_, _> = rewritten
            .keys()
            .enumerate()
            .map(|(index, pc)| (*pc, index))
            .collect();
        let body = rewritten
            .into_iter()
            .map(|(pc, mut kind)| {
                if let I::Jump(target) | I::Branch(_, target) = &mut kind {
                    *target = indices[target];
                }
                crate::model::Instruction {
                    kind,
                    origin: function.body[pc].origin,
                }
            })
            .collect();
        self.result.functions.insert(
            id,
            Function {
                name: id,
                parameters: function.parameters.clone(),
                result: function.result.clone(),
                body,
            },
        );
        Ok(())
    }
}

impl Batch<'_> {
    fn specialize(
        &mut self,
        entry: &crate::stage::Entry,
        slots: usize,
        functions: usize,
        steps: usize,
        shape: Option<&Shape>,
    ) -> Result<(Symbol, BTreeMap<u64, u8>)> {
        let program = self.reference.program;
        let mut continuations = BTreeMap::new();
        let mut summaries = BTreeMap::new();
        // Pass each decoded value down to the frame that uses it. Local
        // identifiers can repeat across frames, so each slot gets its own ID.
        let mut parameters = Vec::new();
        if shape.is_some() {
            for local in entry
                .frames
                .iter()
                .flat_map(|frame| &frame.locals)
                .filter(|local| crate::template::parameter(local))
            {
                let id = Symbol(self.program.symbols.len() as u32);
                self.program
                    .symbols
                    .push(isla_lib::zencode::encode(&format!("operand_{}", id.0)));
                parameters.push((id, local.ty.clone()));
            }
        }
        let mut first = parameters.len();
        let read = shape.and_then(|key| key.read.as_ref());
        if let Some(read) = read {
            let id = Symbol(self.program.symbols.len() as u32);
            self.program
                .symbols
                .push(isla_lib::zencode::encode(&format!("operand_{}", id.0)));
            parameters.push((id, Type::Bits(read.width)));
        }
        let mut child = None;
        for frame in entry.frames.iter().rev() {
            let original = &program.functions[&frame.function];
            let id = Symbol((program.symbols.len() + continuations.len()) as u32);
            let input = read.filter(|_| child.is_none());
            let resume = input.map_or(frame.pc, |read| read.resume);
            let mut function = Function {
                name: id,
                parameters: vec![],
                result: original.result.clone(),
                body: crate::cfg::continuation(&original.body, resume, child)?,
            };
            if child.is_some() {
                let I::Call { arguments, .. } = &mut function.body[0].kind else {
                    unreachable!()
                };
                arguments.extend(parameters[first..].iter().map(|(id, _)| E::Read(*id)));
            }
            let mut header = Vec::new();
            if shape.is_some() {
                first -= frame
                    .locals
                    .iter()
                    .filter(|local| crate::template::parameter(local))
                    .count();
                function.parameters.extend_from_slice(&parameters[first..]);
            }
            let mut operand = first;
            for local in &frame.locals {
                header.push(crate::model::Instruction {
                    kind: if matches!(local.value, Value::Uninitialized(_)) {
                        I::Declare(local.symbol, local.ty.clone())
                    } else if shape.is_some() && crate::template::parameter(local) {
                        let id = parameters[operand].0;
                        operand += 1;
                        I::Initialize(local.symbol, local.ty.clone(), E::Read(id))
                    } else {
                        I::Initialize(
                            local.symbol,
                            local.ty.clone(),
                            E::Constant(local.ty.clone(), local.value.clone()),
                        )
                    },
                    origin: isla_lib::source_loc::SourceLoc::unknown(),
                });
            }
            if let Some(input) = input {
                header.push(crate::model::Instruction {
                    kind: I::Copy(
                        Location::Variable(input.destination),
                        E::Read(parameters.last().unwrap().0),
                    ),
                    origin: original.body[frame.pc].origin,
                });
            }
            let offset = header.len();
            for instruction in &mut function.body {
                if let I::Jump(target) | I::Branch(_, target) = &mut instruction.kind {
                    *target += offset;
                }
            }
            header.extend(function.body);
            function.body = header;
            let (mut effects, calls) = crate::effects::local_summary(&function, &self.globals);
            for target in calls {
                effects.merge(
                    summaries
                        .get(&target)
                        .unwrap_or_else(|| &self.effects.effects[&target]),
                );
            }
            summaries.insert(id, effects);
            continuations.insert(id, function);
            child = Some(id);
        }
        // A template never folds a fetch outside the staged prefix.
        // Residual fetches use the actual runtime address and permissions.
        let dynamic_code = BTreeMap::new();
        let mut compiler = Compiler {
            source: program,
            result: &mut self.program,
            reference: &mut self.reference,
            effects: self.effects,
            globals: &self.globals,
            model_code: &mut self.code,
            continuations: &continuations,
            summaries: &summaries,
            instances: HashMap::new(),
            returns: BTreeMap::new(),
            outputs: BTreeMap::new(),
            code: if shape.is_some() {
                &dynamic_code
            } else {
                &entry.code
            },
            fetches: BTreeMap::new(),
            remaining_slots: slots,
            function_limit: functions,
            step_limit: self.steps.saturating_add(2_000_000).min(steps),
            steps: &mut self.steps,
            depth: 0,
            trace: self.trace,
        };
        let mut known = entry.configuration.clone();
        known.extend(entry.inputs.clone());
        known.extend(entry.writes.clone());
        let root = if let Some(root) = child {
            compiler.function(
                root,
                vec![None; parameters.len()],
                shape.map_or(&known, |key| &key.known),
            )?
        } else {
            if functions == 0 {
                return Err(Limit("functions").into());
            }
            if slots == 0 {
                return Err(Limit("slots").into());
            }
            let id = Symbol(compiler.result.symbols.len() as u32);
            compiler
                .result
                .symbols
                .push(isla_lib::zencode::encode(&format!("completed_{}", id.0)));
            compiler.result.functions.insert(
                id,
                Function {
                    name: id,
                    parameters: vec![],
                    result: Type::Unit,
                    body: vec![crate::model::Instruction {
                        kind: I::Return,
                        origin: isla_lib::source_loc::SourceLoc::unknown(),
                    }],
                },
            );
            compiler.result.signatures.insert(
                id,
                Signature {
                    parameters: vec![],
                    result: Type::Unit,
                },
            );
            id
        };
        Ok((root, compiler.fetches))
    }
}
