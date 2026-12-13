//! Conservative effects, propagated through the model call graph.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::model::{Expression, HAVE_EXCEPTION, InstructionKind, Location, Program, Symbol};
use crate::primitive::Primitive;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effects {
    pub reads_state: BTreeSet<Symbol>,
    pub writes_state: BTreeSet<Symbol>,
    pub takes_state_reference: bool,
    pub reads_memory: bool,
    pub announces_write: bool,
    pub writes_memory: bool,
    pub emits_event: bool,
    pub chooses_undefined: bool,
    pub may_raise: bool,
    pub may_fail: bool,
    pub unknown: BTreeSet<String>,
}

impl Effects {
    pub fn diagnostic_only(&self) -> bool {
        self.emits_event
            && self.writes_state.is_empty()
            && !self.takes_state_reference
            && !self.reads_memory
            && !self.writes_memory
            && !self.announces_write
            && !self.may_raise
            && !self.may_fail
            && !self.chooses_undefined
            && self.unknown.is_empty()
    }

    pub fn merge(&mut self, other: &Self) {
        self.reads_state.extend(&other.reads_state);
        self.writes_state.extend(&other.writes_state);
        self.takes_state_reference |= other.takes_state_reference;
        self.reads_memory |= other.reads_memory;
        self.announces_write |= other.announces_write;
        self.writes_memory |= other.writes_memory;
        self.emits_event |= other.emits_event;
        self.chooses_undefined |= other.chooses_undefined;
        self.may_raise |= other.may_raise;
        self.may_fail |= other.may_fail;
        self.unknown.extend(other.unknown.iter().cloned());
    }

    pub fn is_pure(&self) -> bool {
        self.reads_state.is_empty()
            && self.writes_state.is_empty()
            && !self.takes_state_reference
            && !self.reads_memory
            && !self.announces_write
            && !self.writes_memory
            && !self.emits_event
            && !self.chooses_undefined
            && !self.may_raise
            && !self.may_fail
            && self.unknown.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Analysis {
    pub effects: BTreeMap<Symbol, Effects>,
    pub calls: BTreeMap<Symbol, BTreeSet<Symbol>>,
}

impl Analysis {
    pub fn compute(program: &Program) -> Self {
        let globals: BTreeSet<_> = program.globals().keys().copied().collect();
        let mut effects = BTreeMap::new();
        let mut calls = BTreeMap::new();
        for (name, external) in &program.externals {
            let mut effect = primitive_effects(&external.primitive);
            // Widening a machine integer is total. A narrowing conversion can
            // still fail and must keep its surrounding call observable.
            if external.primitive == "%i64->%i" {
                effect.may_fail = false;
            }
            effects.insert(*name, effect);
        }
        for (index, name) in program.symbols.iter().enumerate() {
            if let Some(primitive) = Primitive::resolve(name) {
                effects
                    .entry(Symbol(index as u32))
                    .or_insert_with(|| classified_effects(primitive));
            }
        }
        for fields in program.unions.values() {
            for (constructor, _) in fields {
                effects.insert(*constructor, Effects::default());
            }
        }
        for (name, function) in &program.functions {
            let (local_effects, callees) = local_summary(function, &globals);
            effects.insert(*name, local_effects);
            calls.insert(*name, callees);
        }

        let mut callers: BTreeMap<Symbol, BTreeSet<Symbol>> = BTreeMap::new();
        for (caller, callees) in &calls {
            for callee in callees {
                callers.entry(*callee).or_default().insert(*caller);
                effects.entry(*callee).or_insert_with(|| Effects {
                    unknown: BTreeSet::from([program.name(*callee).to_owned()]),
                    ..Effects::default()
                });
            }
        }
        let mut work: VecDeque<_> = effects.keys().copied().collect();
        let mut pending: BTreeSet<_> = effects.keys().copied().collect();
        while let Some(callee) = work.pop_front() {
            pending.remove(&callee);
            let callee_effects = effects[&callee].clone();
            for caller in callers.get(&callee).into_iter().flatten() {
                let previous = effects[caller].clone();
                effects.get_mut(caller).unwrap().merge(&callee_effects);
                if effects[caller] != previous && pending.insert(*caller) {
                    work.push_back(*caller);
                }
            }
        }
        Self { effects, calls }
    }

    pub fn reachable(&self, entry: Symbol) -> BTreeSet<Symbol> {
        let mut result = BTreeSet::new();
        let mut work = VecDeque::from([entry]);
        while let Some(symbol) = work.pop_front() {
            if result.insert(symbol) {
                work.extend(self.calls.get(&symbol).into_iter().flatten());
            }
        }
        result
    }
}

pub(crate) fn local_summary(
    function: &crate::model::Function,
    globals: &BTreeSet<Symbol>,
) -> (Effects, BTreeSet<Symbol>) {
    let mut local_effects = Effects::default();
    let mut callees = BTreeSet::new();
    let mut locals: BTreeSet<_> = function.parameters.iter().map(|(id, _)| *id).collect();
    for instruction in &function.body {
        match &instruction.kind {
            InstructionKind::Declare(id, _) | InstructionKind::Initialize(id, _, _) => {
                locals.insert(*id);
            }
            _ => {}
        }
    }
    for instruction in &function.body {
        match &instruction.kind {
            InstructionKind::Initialize(_, _, value) | InstructionKind::Branch(value, _) => {
                read_expression(value, globals, &locals, &mut local_effects);
            }
            InstructionKind::Copy(location, value) => {
                read_expression(value, globals, &locals, &mut local_effects);
                write_location(location, globals, &locals, &mut local_effects);
            }
            InstructionKind::Call {
                destination,
                function,
                arguments,
                ..
            } => {
                callees.insert(*function);
                for argument in arguments {
                    read_expression(argument, globals, &locals, &mut local_effects);
                }
                write_location(destination, globals, &locals, &mut local_effects);
            }
            InstructionKind::Exit(_) => local_effects.may_fail = true,
            InstructionKind::Arbitrary => local_effects.chooses_undefined = true,
            _ => {}
        }
    }
    local_effects.may_raise |= local_effects.writes_state.contains(&HAVE_EXCEPTION);
    (local_effects, callees)
}

fn read_expression(
    value: &Expression,
    globals: &BTreeSet<Symbol>,
    locals: &BTreeSet<Symbol>,
    effects: &mut Effects,
) {
    match value {
        Expression::Read(id) if globals.contains(id) && !locals.contains(id) => {
            effects.reads_state.insert(*id);
        }
        Expression::Reference(id) if globals.contains(id) => effects.takes_state_reference = true,
        Expression::Struct(_, fields) => {
            for (_, value) in fields {
                read_expression(value, globals, locals, effects);
            }
        }
        Expression::ConstructorMismatch(_, value)
        | Expression::Unwrap(_, value)
        | Expression::Field(value, _) => {
            read_expression(value, globals, locals, effects);
        }
        Expression::Operation(_, arguments) => {
            for argument in arguments {
                read_expression(argument, globals, locals, effects);
            }
        }
        Expression::Undefined(_) => effects.chooses_undefined = true,
        _ => {}
    }
}

fn write_location(
    location: &Location,
    globals: &BTreeSet<Symbol>,
    locals: &BTreeSet<Symbol>,
    effects: &mut Effects,
) {
    let id = location.root();
    match location {
        Location::Dereference(_) => {
            effects.reads_state.extend(globals);
            effects.writes_state.extend(globals);
            effects.takes_state_reference = true;
        }
        _ if globals.contains(&id) && !locals.contains(&id) => {
            effects.writes_state.insert(id);
            if matches!(location, Location::Field(..)) {
                effects.reads_state.insert(id);
            }
        }
        Location::Field(location, _) => write_location(location, globals, locals, effects),
        _ => {}
    }
}

fn primitive_effects(name: &str) -> Effects {
    match Primitive::resolve(name) {
        Some(primitive) => classified_effects(primitive),
        None => Effects {
            unknown: BTreeSet::from([name.to_owned()]),
            ..Effects::default()
        },
    }
}

fn classified_effects(primitive: Primitive) -> Effects {
    use Primitive::*;
    let mut effects = Effects::default();
    match primitive {
        ReadMemory => {
            effects.reads_memory = true;
            effects.may_fail = true;
        }
        AtomicFetchAdd => {
            effects.reads_memory = true;
            effects.writes_memory = true;
            effects.may_fail = true;
        }
        AnnounceWrite => effects.announces_write = true,
        WriteMemory => {
            effects.writes_memory = true;
            effects.may_fail = true;
        }
        PrintInteger | PrintBits | PrintLine => effects.emits_event = true,
        UndefinedBool | UndefinedNatural | UndefinedVector | UndefinedBits => {
            effects.chooses_undefined = true
        }
        Assert | Assume | Coerce => effects.may_fail = true,
        RegisterDereference => {
            effects.takes_state_reference = true;
            effects.may_fail = true;
        }
        _ => {}
    }
    effects
}
