//! The continuation stack is the decoded operation. Every static fact used
//! by specialization belongs to the key. Guards and payloads stay per PC.
use crate::abstract_domain::Facts;
use crate::model::{Expression, InstructionKind, Location, Program, Symbol, Type};
use crate::stage;
use crate::value::Value;

#[derive(Hash, Eq, PartialEq)]
struct Frame {
    function: Symbol,
    pc: usize,
    locals: Vec<(Symbol, Type, Option<Value>)>,
}

#[derive(Hash, Eq, PartialEq)]
pub(crate) struct Shape {
    stack: Vec<Frame>,
    pub known: Facts,
    pub read: Option<Read>,
}

#[derive(Clone, Copy)]
pub(crate) struct Template {
    pub function: Symbol,
    pub unit: usize,
    pub index: usize,
}

pub(crate) fn parameter(local: &stage::Local) -> bool {
    matches!(local.ty, Type::Bits(16..=64)) && matches!(local.value, Value::Bits(_))
}

/// A suspended register read precedes all residual effects. If several
/// branches only select a source register and then join at the same PC,
/// the adapter can supply the selected value to the shared continuation.
#[derive(Hash, Eq, PartialEq)]
pub(crate) struct Read {
    pub destination: Symbol,
    pub width: u32,
    pub resume: usize,
}

fn register_input(program: &Program, entry: &stage::Entry) -> Option<(Read, Symbol)> {
    let leaf = entry.frames.last()?;
    let body = &program.functions[&leaf.function].body;
    let InstructionKind::Copy(Location::Variable(destination), Expression::Read(source)) =
        body[leaf.pc].kind
    else {
        return None;
    };
    if Some(source) != entry.dynamic_input
        || !leaf.locals.iter().any(|local| local.symbol == destination)
    {
        return None;
    }
    let &Type::Bits(width @ 1..=64) = program.registers.get(&source)? else {
        return None;
    };
    let InstructionKind::Jump(resume) = body.get(leaf.pc + 1)?.kind else {
        return None;
    };
    Some((
        Read {
            destination,
            width,
            resume,
        },
        source,
    ))
}

impl Shape {
    pub fn decode(
        program: &Program,
        entry: &stage::Entry,
        rip: Option<Symbol>,
    ) -> (Self, Vec<Value>, Option<Symbol>) {
        let mut known = Facts::new();
        if !entry.frames.is_empty() {
            known.extend(entry.configuration.clone());
            known.extend(entry.inputs.clone());
            known.extend(entry.writes.clone());
            if let Some(pc) = rip {
                known.remove(&pc);
            }
        }
        let mut stack = Vec::new();
        let mut operands = Vec::new();
        for frame in &entry.frames {
            let mut locals = Vec::new();
            for local in &frame.locals {
                let value = if parameter(local) {
                    operands.push(local.value.clone());
                    None
                } else {
                    Some(local.value.clone())
                };
                locals.push((local.symbol, local.ty.clone(), value));
            }
            stack.push(Frame {
                function: frame.function,
                pc: frame.pc,
                locals,
            });
        }
        let (read, register) = match register_input(program, entry) {
            Some((read, register)) => {
                stack.last_mut().unwrap().pc = read.resume;
                (Some(read), Some(register))
            }
            None => (None, None),
        };
        (Self { stack, known, read }, operands, register)
    }
}
