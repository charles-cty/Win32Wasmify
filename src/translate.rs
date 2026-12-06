//! Context-sensitive model specialization for AOT and host compilation.
//!
//! Static facts select model paths. Dynamic architectural effects remain IR
//! operations and are compiled to Zig. There is no interpreted execution exit.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use num_traits::ToPrimitive;

use crate::effects::Analysis;
use crate::execute::Machine;
use crate::model::{
    Expression as E, Function, InstructionKind as I, Location, Program, RETURN, Signature, Symbol,
    Type,
};
use crate::primitive::Primitive;
use crate::value::{Bits, Value};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Facts = BTreeMap<Symbol, Value>;

pub struct Translation {
    pub program: Program,
    pub entry: Symbol,
    pub fetches: BTreeMap<u64, u8>,
}

/// Use one semantic operation for application entries and later code misses.
pub fn batch(
    program: &Program,
    entries: &BTreeMap<u64, crate::stage::Entry>,
) -> Result<(Program, BTreeMap<u64, crate::stage::Entry>)> {
    let mut namespace = program.clone();
    let mut combined = program.clone();
    combined.functions.clear();
    let mut compiled_entries = BTreeMap::new();
    for (address, entry) in entries {
        let translation = instruction(&namespace, entry)?;
        namespace.symbols = translation.program.symbols.clone();
        combined.symbols = translation.program.symbols;
        combined.signatures.extend(translation.program.signatures);
        combined.functions.extend(translation.program.functions);
        combined.initializers = translation.program.initializers;
        let mut entry = entry.clone();
        entry.inputs.extend(entry.configuration.clone());
        entry.frames = vec![crate::stage::Frame {
            function: translation.entry,
            pc: 0,
            locals: vec![],
            destination: None,
        }];
        entry.fetches = translation
            .fetches
            .into_iter()
            .map(|(address, byte)| crate::stage::Fetch {
                address,
                bytes: vec![byte],
            })
            .collect();
        compiled_entries.insert(*address, entry);
    }
    let aliases = share_functions(&mut combined)?;
    for entry in compiled_entries.values_mut() {
        for frame in &mut entry.frames {
            frame.function = aliases[&frame.function];
        }
    }
    Ok((combined, compiled_entries))
}

/// Share identical typed bodies after their callees have canonical identities.
/// Recursive edges keep their identities and remain ordinary compiled calls.
fn share_functions(program: &mut Program) -> Result<BTreeMap<Symbol, Symbol>> {
    fn visit(
        id: Symbol,
        program: &mut Program,
        active: &mut BTreeSet<Symbol>,
        aliases: &mut BTreeMap<Symbol, Symbol>,
        bodies: &mut BTreeMap<Vec<u8>, Symbol>,
    ) -> Result<Symbol> {
        if let Some(canonical) = aliases.get(&id) {
            return Ok(*canonical);
        }
        if !active.insert(id) {
            return Ok(id);
        }
        let mut function = program.functions[&id].clone();
        for instruction in &mut function.body {
            if let I::Call {
                function: target, ..
            } = &mut instruction.kind
            {
                if program.functions.contains_key(target) {
                    *target = visit(*target, program, active, aliases, bodies)?;
                }
            }
        }
        let key = serde_json::to_vec(&(
            &function.parameters,
            &function.result,
            function
                .body
                .iter()
                .map(|instruction| &instruction.kind)
                .collect::<Vec<_>>(),
        ))?;
        let canonical = *bodies.entry(key).or_insert(id);
        program.functions.insert(id, function);
        aliases.insert(id, canonical);
        active.remove(&id);
        Ok(canonical)
    }
    let mut aliases = BTreeMap::new();
    let mut active = BTreeSet::new();
    let mut bodies = BTreeMap::new();
    for id in program.functions.keys().copied().collect::<Vec<_>>() {
        visit(id, program, &mut active, &mut aliases, &mut bodies)?;
    }
    program.functions.retain(|id, _| aliases[id] == *id);
    for function in program.functions.values_mut() {
        for instruction in &mut function.body {
            if let I::Call {
                function: target, ..
            } = &mut instruction.kind
            {
                if let Some(canonical) = aliases.get(target) {
                    *target = *canonical;
                }
            }
        }
    }
    Ok(aliases)
}

struct Compiler<'a> {
    source: &'a Program,
    result: Program,
    reference: Machine<'a>,
    effects: Analysis,
    instances: BTreeMap<String, Symbol>,
    returns: BTreeMap<Symbol, Option<Value>>,
    outputs: BTreeMap<Symbol, Facts>,
    code: &'a BTreeMap<u64, u8>,
    fetches: BTreeMap<u64, u8>,
    steps: usize,
    depth: usize,
}

impl Compiler<'_> {
    fn known(&self, value: &E, facts: &Facts) -> bool {
        match value {
            E::Read(id) => {
                facts.get(id).is_some_and(|value| {
                    !matches!(value, Value::Uninitialized(_) | Value::Reference(_))
                }) || *id == crate::model::NULL
                    || self
                        .source
                        .enums
                        .values()
                        .any(|members| members.contains(id))
            }
            E::Reference(_) => false,
            E::Struct(_, fields) => fields.iter().all(|(_, value)| self.known(value, facts)),
            E::ConstructorMismatch(_, value) | E::Unwrap(_, value) | E::Field(value, _) => {
                self.known(value, facts)
            }
            E::Operation(_, args) => args.iter().all(|value| self.known(value, facts)),
            E::Constant(_, value) => {
                !matches!(value, Value::Uninitialized(_) | Value::Reference(_))
            }
            _ => true,
        }
    }

    fn value(&self, expression: &E, facts: &Facts) -> Option<Value> {
        self.known(expression, facts)
            .then(|| self.reference.constant_expression(expression, facts).ok())
            .flatten()
    }

    fn expression(&self, expression: &E, facts: &Facts, expected: &Type) -> E {
        if let Some(value) = self
            .value(expression, facts)
            .and_then(|value| value.coerce(expected, self.source).ok())
        {
            return E::Constant(expected.clone(), value);
        }
        expression.clone()
    }

    fn location_type(&self, location: &Location, types: &BTreeMap<Symbol, Type>) -> Result<Type> {
        match location {
            Location::Variable(id) => types
                .get(id)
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
                for id in self.source.globals().keys() {
                    facts.remove(id);
                }
            }
        }
    }

    fn primitive(&self, id: Symbol) -> Option<Primitive> {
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
        if !effect.reads_state.is_empty()
            || !effect.writes_state.is_empty()
            || effect.takes_state_reference
            || effect.reads_memory
            || effect.writes_memory
            || effect.announces_write
            || effect.emits_event
            || !effect.unknown.is_empty()
        {
            return None;
        }
        // Internal vector initialization intentionally contains uninitialized
        // elements. Subsequent compile-time updates can complete the vector.
        if self.source.functions.contains_key(&target) {
            self.reference.limits.instructions = 100_000;
            self.reference
                .call(&self.source.decoded_name(target), args)
                .ok()
        } else {
            self.reference.constant_external(target, args, ty).ok()
        }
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
        globals: Facts,
    ) -> Result<Symbol> {
        let function = self
            .source
            .functions
            .get(&symbol)
            .ok_or("Missing model function")?
            .clone();
        let reads = &self.effects.effects[&symbol].reads_state;
        let globals: Facts = globals
            .into_iter()
            .filter(|(id, _)| reads.contains(id))
            .collect();
        let key = serde_json::to_string(&(symbol, &args, &globals))?;
        if let Some(id) = self.instances.get(&key) {
            return Ok(*id);
        }
        if self.depth >= 128 || self.instances.len() >= 8192 {
            return Err("Host translation function budget exhausted".into());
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
        self.instances.insert(key, id);
        self.depth += 1;
        let result = self.body(function, args, globals, id);
        self.depth -= 1;
        result?;
        Ok(id)
    }

    fn body(
        &mut self,
        mut function: Function,
        args: Vec<Option<Value>>,
        mut facts: Facts,
        id: Symbol,
    ) -> Result<()> {
        let mut types = self.source.globals();
        types.insert(RETURN, function.result.clone());
        for ((parameter, ty), value) in function.parameters.iter().zip(args) {
            types.insert(*parameter, ty.clone());
            if let Some(value) = value {
                facts.insert(*parameter, value.coerce(ty, self.source)?);
            }
        }
        for instruction in &function.body {
            if let I::Declare(local, ty) | I::Initialize(local, ty, _) = &instruction.kind {
                types.insert(*local, ty.clone());
            }
        }
        let mut incoming = vec![None; function.body.len()];
        incoming[0] = Some(facts);
        let mut work = VecDeque::from([0]);
        let mut rewritten = BTreeMap::new();
        let mut exits = BTreeMap::new();
        let mut global_exits = BTreeMap::new();
        while let Some(pc) = work.pop_front() {
            self.steps += 1;
            if self.steps > 2_000_000 {
                return Err("Host translation dataflow budget exhausted".into());
            }
            let mut facts = incoming[pc].as_ref().unwrap().clone();
            let mut instruction = function.body[pc].kind.clone();
            let mut successors = vec![pc + 1];
            match &mut instruction {
                I::Declare(local, _) => {
                    facts.remove(local);
                }
                I::Initialize(local, ty, value) => {
                    let constant = self
                        .value(value, &facts)
                        .and_then(|value| value.coerce(ty, self.source).ok());
                    *value = self.expression(value, &facts, ty);
                    self.assign(&mut facts, &Location::Variable(*local), constant);
                }
                I::Copy(destination, value) => {
                    let ty = self.location_type(destination, &types)?;
                    let constant = self
                        .value(value, &facts)
                        .and_then(|value| value.coerce(&ty, self.source).ok());
                    *value = self.expression(value, &facts, &ty);
                    self.assign(&mut facts, destination, constant);
                }
                I::Call {
                    destination,
                    function: target,
                    arguments,
                    ..
                } => {
                    let ty = self.location_type(destination, &types)?;
                    let values: Vec<_> = arguments
                        .iter()
                        .map(|argument| self.value(argument, &facts))
                        .collect();
                    let constant = self
                        .fetch(*target, &values, &ty)
                        .or_else(|| self.concrete_call(*target, &values, &ty));
                    if let Some(value) = constant {
                        self.assign(&mut facts, destination, Some(value.clone()));
                        instruction = I::Copy(destination.clone(), E::Constant(ty, value));
                    } else {
                        let original = *target;
                        if self.source.functions.contains_key(&original) {
                            *target = self.function(original, values, facts.clone())?;
                        }
                        if let Some(signature) = self.source.signatures.get(&original) {
                            for (argument, parameter_type) in
                                arguments.iter_mut().zip(&signature.parameters)
                            {
                                *argument = self.expression(argument, &facts, parameter_type);
                            }
                        }
                        if let Some(effect) = self.effects.effects.get(&original) {
                            for global in &effect.writes_state {
                                facts.remove(global);
                            }
                            if effect.takes_state_reference {
                                for global in self.source.globals().keys() {
                                    facts.remove(global);
                                }
                            }
                        }
                        if let Some(output) = self.outputs.get(target) {
                            facts.extend(output.clone());
                        }
                        self.assign(
                            &mut facts,
                            destination,
                            self.returns.get(target).cloned().flatten(),
                        );
                    }
                }
                I::Branch(condition, target) => match self.value(condition, &facts) {
                    Some(Value::Bool(true)) => {
                        successors = vec![*target];
                        instruction = I::Jump(*target);
                    }
                    Some(Value::Bool(false)) => {
                        instruction = I::Jump(pc + 1);
                    }
                    _ => successors.push(*target),
                },
                I::Jump(target) => successors = vec![*target],
                I::Return => {
                    exits.insert(pc, facts.get(&RETURN).cloned());
                    global_exits.insert(pc, facts.clone());
                    successors.clear();
                }
                I::Arbitrary | I::Exit(_) => {
                    exits.insert(pc, None);
                    global_exits.insert(pc, Facts::new());
                    successors.clear();
                }
                I::Monomorphize(_, _) => {}
            }
            rewritten.insert(pc, instruction);
            for next in successors {
                if next >= incoming.len() {
                    return Err("Specialized model control fell past function".into());
                }
                match &mut incoming[next] {
                    None => {
                        incoming[next] = Some(facts.clone());
                        work.push_back(next);
                    }
                    Some(previous) => {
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
        let globals = self.source.globals();
        let mut output = global_exits.values().next().cloned().unwrap_or_default();
        output.retain(|symbol, value| {
            globals.contains_key(symbol)
                && global_exits
                    .values()
                    .all(|facts| facts.get(symbol) == Some(value))
        });
        self.outputs.insert(id, output);
        // Retain instruction numbering until CFG formation. Unreachable slots
        // are terminal and cannot retain references to the original decoder.
        for (pc, instruction) in function.body.iter_mut().enumerate() {
            instruction.kind = rewritten
                .remove(&pc)
                .unwrap_or(I::Exit(crate::model::ExitCause::Explicit));
        }
        function.name = id;
        self.result.functions.insert(id, function);
        Ok(())
    }
}

pub fn instruction(program: &Program, entry: &crate::stage::Entry) -> Result<Translation> {
    let mut continuation_program = program.clone();
    let mut child = None;
    for frame in entry.frames.iter().rev() {
        let mut function = program.functions[&frame.function].clone();
        let id = Symbol(continuation_program.symbols.len() as u32);
        continuation_program
            .symbols
            .push(isla_lib::zencode::encode(&format!("continuation_{}", id.0)));
        if let Some(callee) = child {
            let I::Call {
                function,
                arguments,
                ..
            } = &mut function.body[frame.pc].kind
            else {
                return Err("Suspended parent frame is not a call".into());
            };
            *function = callee;
            arguments.clear();
        }
        let mut header = Vec::new();
        for local in &frame.locals {
            header.push(crate::model::Instruction {
                kind: if matches!(local.value, Value::Uninitialized(_)) {
                    I::Declare(local.symbol, local.ty.clone())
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
        let offset = header.len() + 1;
        header.push(crate::model::Instruction {
            kind: I::Jump(offset + frame.pc),
            origin: isla_lib::source_loc::SourceLoc::unknown(),
        });
        for instruction in &mut function.body {
            if let I::Jump(target) | I::Branch(_, target) = &mut instruction.kind {
                *target += offset;
            }
        }
        header.extend(function.body);
        function.body = header;
        function.name = id;
        function.parameters.clear();
        continuation_program.signatures.insert(
            id,
            Signature {
                parameters: vec![],
                result: function.result.clone(),
            },
        );
        continuation_program.functions.insert(id, function);
        child = Some(id);
    }
    let source = &continuation_program;
    let reference = Machine::new(program)?;
    let mut result = source.clone();
    result.functions.clear();
    result.initializers = vec![crate::model::Initializer {
        bindings: program.globals().into_iter().collect(),
        body: reference
            .globals
            .iter()
            .filter(|(id, _)| **id != crate::model::NULL)
            .map(|(id, value)| crate::model::Instruction {
                kind: I::Copy(
                    Location::Variable(*id),
                    E::Constant(program.globals()[id].clone(), value.clone()),
                ),
                origin: isla_lib::source_loc::SourceLoc::unknown(),
            })
            .chain(std::iter::once(crate::model::Instruction {
                kind: I::Return,
                origin: isla_lib::source_loc::SourceLoc::unknown(),
            }))
            .collect(),
    }];
    let mut compiler = Compiler {
        source,
        result,
        reference: Machine::new(source)?,
        effects: Analysis::compute(source),
        instances: BTreeMap::new(),
        returns: BTreeMap::new(),
        outputs: BTreeMap::new(),
        code: &entry.code,
        fetches: BTreeMap::new(),
        steps: 0,
        depth: 0,
    };
    let mut known = entry.configuration.clone();
    known.extend(entry.inputs.clone());
    known.extend(entry.writes.clone());
    let root = if let Some(root) = child {
        compiler.function(root, vec![], known)?
    } else {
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
    for fetch in &entry.fetches {
        compiler.fetches.extend(
            fetch
                .bytes
                .iter()
                .enumerate()
                .map(|(offset, byte)| (fetch.address + offset as u64, *byte)),
        );
    }
    let reachable = Analysis::compute(&compiler.result).reachable(root);
    compiler
        .result
        .functions
        .retain(|id, _| reachable.contains(id));
    Ok(Translation {
        program: compiler.result,
        entry: root,
        fetches: compiler.fetches,
    })
}
