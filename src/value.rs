//! Exact values for evaluation and partial evaluation of the Sail model.

use std::collections::BTreeMap;
use std::fmt;

use num_bigint::{BigInt, BigUint, Sign};
use num_traits::{One, Zero};
use serde::{Deserialize, Serialize};

use crate::model::{Program, Symbol, Type};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Bits {
    pub width: u32,
    pub value: BigUint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValueError {
    Type(String),
    Bounds(String),
    Unsupported(String),
}

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Type(message) | Self::Bounds(message) | Self::Unsupported(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for ValueError {}

impl Bits {
    pub fn new(width: u32, value: BigUint) -> Self {
        Self {
            width,
            value: value & Self::mask(width),
        }
    }

    pub fn from_integer(width: u32, value: &BigInt) -> Self {
        if width == 0 {
            return Self::new(0, BigUint::zero());
        }
        let modulus = BigInt::one() << width;
        let residue = ((value % &modulus) + &modulus) % &modulus;
        Self {
            width,
            value: residue.to_biguint().unwrap(),
        }
    }

    pub fn mask(width: u32) -> BigUint {
        (BigUint::one() << width) - BigUint::one()
    }

    pub fn unsigned(&self) -> BigInt {
        BigInt::from_biguint(Sign::Plus, self.value.clone())
    }

    pub fn signed(&self) -> BigInt {
        let value = self.unsigned();
        if self.width > 0 && self.value.bit(u64::from(self.width - 1)) {
            value - (BigInt::one() << self.width)
        } else {
            value
        }
    }

    pub fn slice(&self, low: u32, width: u32) -> Result<Self, ValueError> {
        if low.checked_add(width).is_none_or(|end| end > self.width) {
            return Err(ValueError::Bounds(format!(
                "slice [{low} + {width}] exceeds {} bits",
                self.width
            )));
        }
        Ok(Self::new(width, &self.value >> low))
    }

    pub fn update(&self, low: u32, update: &Self) -> Result<Self, ValueError> {
        if low
            .checked_add(update.width)
            .is_none_or(|end| end > self.width)
        {
            return Err(ValueError::Bounds(
                "bitvector update exceeds its destination".into(),
            ));
        }
        let mask = Self::mask(update.width) << low;
        Ok(Self::new(
            self.width,
            (&self.value & (Self::mask(self.width) ^ mask)) | (&update.value << low),
        ))
    }

    pub fn require_same_width(&self, other: &Self) -> Result<(), ValueError> {
        if self.width == other.width {
            Ok(())
        } else {
            Err(ValueError::Type(format!(
                "bitvector widths differ: {} and {}",
                self.width, other.width
            )))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Value {
    Uninitialized(Type),
    Unit,
    Bool(bool),
    Integer(BigInt),
    Bits(Bits),
    String(String),
    Enum {
        ty: Symbol,
        member: Symbol,
    },
    Struct {
        ty: Symbol,
        fields: BTreeMap<Symbol, Value>,
    },
    Union {
        ty: Symbol,
        constructor: Symbol,
        payload: Box<Value>,
    },
    Vector(Vec<Value>),
    List(Vec<Value>),
    Reference(Symbol),
}

impl Value {
    pub fn integer(&self) -> Result<&BigInt, ValueError> {
        match self {
            Self::Integer(value) => Ok(value),
            _ => Err(ValueError::Type("expected a mathematical integer".into())),
        }
    }

    pub fn bits(&self) -> Result<&Bits, ValueError> {
        match self {
            Self::Bits(value) => Ok(value),
            _ => Err(ValueError::Type("expected a bitvector".into())),
        }
    }

    pub fn boolean(&self) -> Result<bool, ValueError> {
        match self {
            Self::Bool(value) => Ok(*value),
            _ => Err(ValueError::Type("expected a Boolean".into())),
        }
    }

    pub fn string(&self) -> Result<&str, ValueError> {
        match self {
            Self::String(value) => Ok(value),
            _ => Err(ValueError::Type("expected a string".into())),
        }
    }

    pub fn zero(ty: &Type, program: &Program) -> Result<Self, ValueError> {
        Ok(match ty {
            Type::Integer | Type::MachineInteger => Self::Integer(BigInt::zero()),
            Type::Bits(width) => Self::Bits(Bits::new(*width, BigUint::zero())),
            Type::DynamicBits => Self::Bits(Bits::new(0, BigUint::zero())),
            Type::Unit => Self::Unit,
            Type::Bool => Self::Bool(false),
            Type::String => Self::String(String::new()),
            Type::Struct(id) => Self::Struct {
                ty: *id,
                fields: program.structs[id]
                    .iter()
                    .map(|(field, ty)| Ok((*field, Self::zero(ty, program)?)))
                    .collect::<Result<_, ValueError>>()?,
            },
            Type::Union(id) => {
                let (constructor, payload) = program.unions[id]
                    .first()
                    .ok_or_else(|| ValueError::Type("empty union".into()))?;
                Self::Union {
                    ty: *id,
                    constructor: *constructor,
                    payload: Box::new(Self::zero(payload, program)?),
                }
            }
            Type::Enum(id) => Self::Enum {
                ty: *id,
                member: *program.enums[id]
                    .first()
                    .ok_or_else(|| ValueError::Type("empty enumeration".into()))?,
            },
            Type::Vector(_) => Self::Vector(Vec::new()),
            Type::FixedVector(length, ty) => {
                Self::Vector(vec![Self::zero(ty, program)?; *length as usize])
            }
            Type::List(_) => Self::List(Vec::new()),
            other => {
                return Err(ValueError::Unsupported(format!(
                    "undefined-value policy for {other:?}"
                )));
            }
        })
    }

    pub fn coerce(self, ty: &Type, program: &Program) -> Result<Self, ValueError> {
        match (self, ty) {
            (Self::Uninitialized(source), target) if source == *target => {
                Ok(Self::Uninitialized(source))
            }
            (value @ Self::Integer(_), Type::Integer) => Ok(value),
            (Self::Integer(value), Type::MachineInteger) => {
                if value >= BigInt::from(i64::MIN) && value <= BigInt::from(i64::MAX) {
                    Ok(Self::Integer(value))
                } else {
                    Err(ValueError::Bounds(
                        "Sail integer does not fit the declared %i64 range".into(),
                    ))
                }
            }
            (Self::Bits(bits), Type::Bits(width)) if bits.width == *width => Ok(Self::Bits(bits)),
            (value @ Self::Bits(_), Type::DynamicBits) => Ok(value),
            (Self::Struct { ty: source, fields }, Type::Struct(target)) => {
                if source == *target {
                    return Ok(Self::Struct { ty: source, fields });
                }
                let source_fields = program.tuple_fields.get(&source);
                let target_fields = program.tuple_fields.get(target);
                match (source_fields, target_fields) {
                    (Some(source_fields), Some(target_fields))
                        if source_fields.len() == target_fields.len() =>
                    {
                        let target_types: BTreeMap<_, _> =
                            program.structs[target].iter().cloned().collect();
                        let fields = source_fields
                            .iter()
                            .zip(target_fields)
                            .map(|(from, to)| {
                                Ok((
                                    *to,
                                    fields[from].clone().coerce(&target_types[to], program)?,
                                ))
                            })
                            .collect::<Result<_, ValueError>>()?;
                        Ok(Self::Struct {
                            ty: *target,
                            fields,
                        })
                    }
                    _ => Err(ValueError::Type(
                        "a record coercion needs matching tuple metadata".into(),
                    )),
                }
            }
            (value @ Self::Unit, Type::Unit)
            | (value @ Self::Bool(_), Type::Bool)
            | (value @ Self::String(_), Type::String)
            | (value @ Self::Reference(_), Type::Reference(_)) => Ok(value),
            (value @ Self::Enum { ty: source, .. }, Type::Enum(target)) if source == *target => {
                Ok(value)
            }
            (value @ Self::Union { ty: source, .. }, Type::Union(target)) if source == *target => {
                Ok(value)
            }
            (Self::Vector(values), Type::Vector(element)) => Ok(Self::Vector(
                values
                    .into_iter()
                    .map(|value| value.coerce(element, program))
                    .collect::<Result<_, _>>()?,
            )),
            (Self::Vector(values), Type::FixedVector(length, element))
                if values.len() == *length as usize =>
            {
                Ok(Self::Vector(
                    values
                        .into_iter()
                        .map(|value| value.coerce(element, program))
                        .collect::<Result<_, _>>()?,
                ))
            }
            (Self::List(values), Type::List(element)) => Ok(Self::List(
                values
                    .into_iter()
                    .map(|value| value.coerce(element, program))
                    .collect::<Result<_, _>>()?,
            )),
            (value, target) => Err(ValueError::Type(format!(
                "cannot assign {value:?} to {target:?}"
            ))),
        }
    }

    pub fn to_json(&self, program: &Program) -> serde_json::Value {
        use serde_json::json;
        match self {
            Self::Unit => serde_json::Value::Null,
            Self::Bool(value) => json!(value),
            Self::Integer(value) => json!({ "integer": value.to_string() }),
            Self::Bits(bits) => {
                json!({ "width": bits.width, "bits": format!("0x{:0width$x}", bits.value, width = bits.width.div_ceil(4) as usize) })
            }
            Self::String(value) => json!(value),
            Self::Enum { member, .. } => json!({ "enum": program.decoded_name(*member) }),
            Self::Struct { ty, fields } => {
                json!({ "type": program.decoded_name(*ty), "fields": fields.iter()
                .map(|(field, value)| (program.decoded_name(*field), value.to_json(program))).collect::<serde_json::Map<_, _>>() })
            }
            Self::Union {
                constructor,
                payload,
                ..
            } => {
                json!({ "constructor": program.decoded_name(*constructor), "payload": payload.to_json(program) })
            }
            Self::Vector(values) | Self::List(values) => json!(
                values
                    .iter()
                    .map(|value| value.to_json(program))
                    .collect::<Vec<_>>()
            ),
            Self::Reference(id) => json!({ "reference": program.decoded_name(*id) }),
            Self::Uninitialized(ty) => json!({ "uninitialized": format!("{ty:?}") }),
        }
    }
}
