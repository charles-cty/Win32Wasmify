//! The continuation stack is the decoded operation. Every static fact used
//! by specialization belongs to the key. Guards and payloads stay per PC.
use crate::abstract_domain::Facts;
use crate::model::{Symbol, Type};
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

impl Shape {
    pub fn decode(entry: &stage::Entry, rip: Option<Symbol>) -> (Self, Vec<Value>) {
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
        (Self { stack, known }, operands)
    }
}
