//! Shared abstract domains and concrete evaluation for both compiler passes.
use crate::{
    effects::Effects,
    execute::{Failure, Machine},
    model::{Expression, Symbol, Type},
    value::Value,
    zig,
};
use num_bigint::BigInt;
use num_traits::{One, Zero};
use std::collections::BTreeMap;

pub(crate) type Facts = BTreeMap<Symbol, Value>;

pub(crate) fn fully_known(value: &Value) -> bool {
    match value {
        Value::Uninitialized(_) | Value::Reference(_) => false,
        Value::Vector(values) | Value::List(values) => values.iter().all(fully_known),
        Value::Struct { fields, .. } => fields.values().all(fully_known),
        Value::Union { payload, .. } => fully_known(payload),
        _ => true,
    }
}

pub(crate) fn constant_effects(effect: &Effects) -> bool {
    effect.reads_state.is_empty()
        && effect.writes_state.is_empty()
        && !effect.takes_state_reference
        && !effect.reads_memory
        && !effect.writes_memory
        && !effect.announces_write
        && !effect.emits_event
        && !effect.may_raise
        && !effect.chooses_undefined
        && effect.unknown.is_empty()
}

pub(crate) fn call(
    machine: &mut Machine<'_>,
    target: Symbol,
    arguments: Vec<Value>,
    ty: &Type,
) -> Result<Value, Failure> {
    let result = machine.call_checked(&machine.program.decoded_name(target), arguments)?;
    result.coerce(ty, machine.program).map_err(|error| Failure {
        kind: error.into(),
        trace: vec![],
    })
}

pub(crate) fn value(
    machine: &Machine<'_>,
    expression: &Expression,
    facts: &Facts,
) -> Option<Value> {
    fn known(machine: &Machine<'_>, expression: &Expression, facts: &Facts) -> bool {
        match expression {
            Expression::Read(id) => {
                facts
                    .get(id)
                    .is_some_and(|v| !matches!(v, Value::Uninitialized(_) | Value::Reference(_)))
                    || *id == crate::model::NULL
                    || machine
                        .program
                        .enums
                        .values()
                        .any(|members| members.contains(id))
            }
            Expression::Reference(_) => false,
            Expression::Struct(_, fields) => fields.iter().all(|(_, v)| known(machine, v, facts)),
            Expression::ConstructorMismatch(_, v)
            | Expression::Unwrap(_, v)
            | Expression::Field(v, _) => known(machine, v, facts),
            Expression::Operation(_, args) => args.iter().all(|v| known(machine, v, facts)),
            Expression::Constant(_, v) => {
                !matches!(v, Value::Uninitialized(_) | Value::Reference(_))
            }
            _ => true,
        }
    }
    known(machine, expression, facts)
        .then(|| machine.constant_expression(expression, facts).ok())
        .flatten()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bounds {
    pub low: BigInt,
    pub high: BigInt,
}

impl Bounds {
    pub fn point(value: BigInt) -> Self {
        Self {
            low: value.clone(),
            high: value,
        }
    }
    pub fn unsigned(width: u32) -> Self {
        Self {
            low: BigInt::zero(),
            high: (BigInt::one() << width) - 1,
        }
    }
    pub fn signed(width: u32) -> Self {
        let half = BigInt::one() << (width - 1);
        Self {
            low: -half.clone(),
            high: half - 1,
        }
    }
    pub fn union(&self, other: &Self) -> Self {
        Self {
            low: self.low.clone().min(other.low.clone()),
            high: self.high.clone().max(other.high.clone()),
        }
    }
    pub fn representation(&self) -> zig::Type {
        if self.low >= BigInt::zero() {
            zig::Type::Unsigned(self.high.bits().max(1) as u32)
        } else {
            let negative = (-self.low.clone() - BigInt::one()).bits() + 1;
            let positive = self.high.bits() + 1;
            zig::Type::Signed(negative.max(positive).max(1) as u32)
        }
    }
}
