//! Lossless normalization of the pinned Sail/Isla export.
//!
//! The Isla parser calls Sail's unbounded integer type `I128`. The normalized
//! representation preserves it as `Integer`; execution must not narrow it.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use isla_lib::bitvector::{BV, b64::B64};
use isla_lib::ir as sail;
use isla_lib::ir_lexer::new_ir_lexer;
use isla_lib::ir_parser::IrParser;
use isla_lib::source_loc::SourceLoc;
use num_bigint::BigInt;
use serde::{Deserialize, Serialize};

mod decimal_integer {
    use num_bigint::BigInt;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &BigInt, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<BigInt, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Symbol(pub u32);

pub const RETURN: Symbol = Symbol(0);
pub const CURRENT_EXCEPTION: Symbol = Symbol(3);
pub const HAVE_EXCEPTION: Symbol = Symbol(4);
pub const THROW_LOCATION: Symbol = Symbol(5);
pub const NULL: Symbol = Symbol(9);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Type {
    Integer,
    MachineInteger,
    Bits(u32),
    DynamicBits,
    Unit,
    Bool,
    String,
    Real,
    Enum(Symbol),
    Struct(Symbol),
    Union(Symbol),
    Vector(Box<Type>),
    FixedVector(u32, Box<Type>),
    List(Box<Type>),
    Reference(Box<Type>),
    Float { exponent: u32, significand: u32 },
    RoundingMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Expression {
    Constant(Type, crate::value::Value),
    Read(Symbol),
    Reference(Symbol),
    Bool(bool),
    Bits { width: u32, value: u64 },
    String(String),
    Unit,
    Integer(#[serde(with = "decimal_integer")] BigInt),
    Undefined(Type),
    Struct(Symbol, Vec<(Symbol, Expression)>),
    ConstructorMismatch(Symbol, Box<Expression>),
    Unwrap(Symbol, Box<Expression>),
    Field(Box<Expression>, Symbol),
    Operation(Operation, Vec<Expression>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Operation {
    Not,
    Or,
    And,
    Equal,
    NotEqual,
    LessEqual,
    Less,
    GreaterEqual,
    Greater,
    Add,
    Subtract,
    Slice(u32),
    SetSlice,
    Signed(u32),
    Unsigned(u32),
    ZeroExtend(u32),
    BitsNot,
    BitsOr,
    BitsXor,
    BitsAnd,
    BitsAdd,
    BitsSubtract,
    BitAccess,
    Concat,
    Head,
    Tail,
    IsEmpty,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Location {
    Variable(Symbol),
    Field(Box<Location>, Symbol),
    Dereference(Box<Location>),
}

impl Location {
    pub fn root(&self) -> Symbol {
        match self {
            Self::Variable(symbol) => *symbol,
            Self::Field(location, _) | Self::Dereference(location) => location.root(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExitCause {
    MatchFailure,
    AssertionFailure,
    Explicit,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InstructionKind {
    Declare(Symbol, Type),
    Initialize(Symbol, Type, Expression),
    Branch(Expression, usize),
    Jump(usize),
    Copy(Location, Expression),
    Monomorphize(Symbol, Type),
    Call {
        destination: Location,
        function: Symbol,
        arguments: Vec<Expression>,
        external: bool,
    },
    Exit(ExitCause),
    Arbitrary,
    Return,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instruction {
    pub kind: InstructionKind,
    pub origin: SourceLoc,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub parameters: Vec<Type>,
    pub result: Type,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Function {
    pub name: Symbol,
    pub parameters: Vec<(Symbol, Type)>,
    pub result: Type,
    pub body: Vec<Instruction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct External {
    pub primitive: String,
    pub signature: Signature,
    pub abstract_: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Initializer {
    pub bindings: Vec<(Symbol, Type)>,
    pub body: Vec<Instruction>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Program {
    pub identity: String,
    pub symbols: Vec<String>,
    pub source_files: Vec<String>,
    pub signatures: BTreeMap<Symbol, Signature>,
    pub functions: BTreeMap<Symbol, Function>,
    pub externals: BTreeMap<Symbol, External>,
    pub registers: BTreeMap<Symbol, Type>,
    pub initializers: Vec<Initializer>,
    pub structs: BTreeMap<Symbol, Vec<(Symbol, Type)>>,
    pub unions: BTreeMap<Symbol, Vec<(Symbol, Type)>>,
    pub enums: BTreeMap<Symbol, Vec<Symbol>>,
    pub tuple_fields: BTreeMap<Symbol, Vec<Symbol>>,
}

#[derive(Debug)]
pub struct ModelError(pub String);

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ModelError {}

impl Program {
    pub fn name(&self, symbol: Symbol) -> &str {
        &self.symbols[symbol.0 as usize]
    }

    pub fn decoded_name(&self, symbol: Symbol) -> String {
        isla_lib::zencode::decode(self.name(symbol))
    }

    pub fn find(&self, name: &str) -> Option<Symbol> {
        let encoded = isla_lib::zencode::encode(name);
        self.symbols
            .iter()
            .position(|entry| entry == &encoded || entry == name)
            .map(|index| Symbol(index as u32))
    }

    pub fn globals(&self) -> BTreeMap<Symbol, Type> {
        let mut globals = self.registers.clone();
        for initializer in &self.initializers {
            globals.extend(initializer.bindings.iter().cloned());
        }
        globals.insert(HAVE_EXCEPTION, Type::Bool);
        globals.insert(THROW_LOCATION, Type::String);
        if let Some(exception) = self
            .find("exception")
            .filter(|id| self.unions.contains_key(id))
        {
            globals.insert(CURRENT_EXCEPTION, Type::Union(exception));
        }
        globals
    }

    pub fn parse(contents: &str) -> Result<Self, ModelError> {
        let mut symbols = sail::Symtab::new();
        let definitions: Vec<sail::Def<sail::Name, B64>> = IrParser::new()
            .parse(&mut symbols, new_ir_lexer(contents))
            .map_err(|error| ModelError(format!("invalid Sail IR: {error}")))?;
        let (names, source_files) = symbols.to_raw_table();
        let ids: HashMap<_, _> = (0..names.len() as u32)
            .map(|index| (sail::Name::from_u32(index), Symbol(index)))
            .collect();
        let adapter = Adapter { ids: &ids };
        let mut program = Self {
            identity: {
                use sha2::Digest;
                format!("{:x}", sha2::Sha256::digest(contents.as_bytes()))
            },
            symbols: names,
            source_files,
            signatures: BTreeMap::new(),
            functions: BTreeMap::new(),
            externals: BTreeMap::new(),
            registers: BTreeMap::new(),
            initializers: Vec::new(),
            structs: BTreeMap::new(),
            unions: BTreeMap::new(),
            enums: BTreeMap::new(),
            tuple_fields: symbols
                .tuple_structs
                .iter()
                .map(|(name, fields)| {
                    (
                        adapter.id(*name),
                        fields.iter().map(|field| adapter.id(*field)).collect(),
                    )
                })
                .collect(),
        };

        for definition in &definitions {
            match definition {
                sail::Def::Val(name, parameters, result)
                | sail::Def::Extern(name, _, _, parameters, result) => {
                    let name = adapter.id(*name);
                    let signature = Signature {
                        parameters: parameters.iter().map(|ty| adapter.ty(ty)).collect(),
                        result: adapter.ty(result),
                    };
                    if let Some(previous) = program.signatures.insert(name, signature.clone()) {
                        if previous != signature {
                            return Err(ModelError(format!(
                                "conflicting signatures for {}",
                                program.name(name)
                            )));
                        }
                    }
                }
                _ => {}
            }
        }

        for definition in definitions {
            match definition {
                sail::Def::Register(name, ty, body) => {
                    let binding = (adapter.id(name), adapter.ty(&ty));
                    if program
                        .registers
                        .insert(binding.0, binding.1.clone())
                        .is_some()
                    {
                        return Err(ModelError(format!(
                            "duplicate register {}",
                            program.name(binding.0)
                        )));
                    }
                    if !body.is_empty() {
                        program.initializers.push(Initializer {
                            bindings: vec![binding],
                            body: adapter.body(body)?,
                        });
                    }
                }
                sail::Def::Let(bindings, body) => program.initializers.push(Initializer {
                    bindings: adapter.bindings(bindings),
                    body: adapter.body(body)?,
                }),
                sail::Def::Enum(name, members) => {
                    program.enums.insert(
                        adapter.id(name),
                        members.into_iter().map(|id| adapter.id(id)).collect(),
                    );
                }
                sail::Def::Struct(name, fields) => {
                    program
                        .structs
                        .insert(adapter.id(name), adapter.bindings(fields));
                }
                sail::Def::Union(name, fields) => {
                    program
                        .unions
                        .insert(adapter.id(name), adapter.bindings(fields));
                }
                sail::Def::Extern(name, abstract_, primitive, _, _) => {
                    let name = adapter.id(name);
                    let external = External {
                        primitive,
                        signature: program.signatures[&name].clone(),
                        abstract_,
                    };
                    if let Some(previous) = program.externals.insert(name, external.clone()) {
                        if previous != external {
                            return Err(ModelError(format!(
                                "conflicting external definitions for {}",
                                program.name(name)
                            )));
                        }
                    }
                }
                sail::Def::Fn(name, parameters, body) => {
                    let name = adapter.id(name);
                    let signature = program.signatures.get(&name).ok_or_else(|| {
                        ModelError(format!("missing signature for {}", program.name(name)))
                    })?;
                    if parameters.len() != signature.parameters.len() {
                        return Err(ModelError(format!(
                            "parameter count mismatch for {}",
                            program.name(name)
                        )));
                    }
                    let function = Function {
                        name,
                        parameters: parameters
                            .into_iter()
                            .zip(&signature.parameters)
                            .map(|(id, ty)| (adapter.id(id), ty.clone()))
                            .collect(),
                        result: signature.result.clone(),
                        body: adapter.body(body)?,
                    };
                    if program.functions.insert(name, function).is_some() {
                        return Err(ModelError(format!(
                            "duplicate function {}",
                            program.name(name)
                        )));
                    }
                }
                sail::Def::Val(..) | sail::Def::Files(_) | sail::Def::Pragma(..) => {}
            }
        }
        Ok(program)
    }
}

struct Adapter<'a> {
    ids: &'a HashMap<sail::Name, Symbol>,
}

impl Adapter<'_> {
    fn id(&self, id: sail::Name) -> Symbol {
        self.ids[&id]
    }

    fn ty(&self, ty: &sail::Ty<sail::Name>) -> Type {
        use sail::Ty;
        match ty {
            Ty::I128 => Type::Integer,
            Ty::I64 => Type::MachineInteger,
            Ty::Bits(width) => Type::Bits(*width),
            Ty::AnyBits => Type::DynamicBits,
            Ty::Unit => Type::Unit,
            Ty::Bool => Type::Bool,
            Ty::Bit => Type::Bits(1),
            Ty::String => Type::String,
            Ty::Real => Type::Real,
            Ty::Enum(id) => Type::Enum(self.id(*id)),
            Ty::Struct(id) => Type::Struct(self.id(*id)),
            Ty::Union(id) => Type::Union(self.id(*id)),
            Ty::Vector(ty) => Type::Vector(Box::new(self.ty(ty))),
            Ty::FixedVector(length, ty) => Type::FixedVector(*length, Box::new(self.ty(ty))),
            Ty::List(ty) => Type::List(Box::new(self.ty(ty))),
            Ty::Ref(ty) => Type::Reference(Box::new(self.ty(ty))),
            Ty::Float(ty) => Type::Float {
                exponent: ty.exponent_width(),
                significand: ty.significand_width(),
            },
            Ty::RoundingMode => Type::RoundingMode,
        }
    }

    fn bindings(&self, bindings: Vec<(sail::Name, sail::Ty<sail::Name>)>) -> Vec<(Symbol, Type)> {
        bindings
            .into_iter()
            .map(|(id, ty)| (self.id(id), self.ty(&ty)))
            .collect()
    }

    fn expression(&self, expression: sail::Exp<sail::Name>) -> Expression {
        use sail::Exp;
        match expression {
            Exp::Id(id) => Expression::Read(self.id(id)),
            Exp::Ref(id) => Expression::Reference(self.id(id)),
            Exp::Bool(value) => Expression::Bool(value),
            Exp::Bits(value) => Expression::Bits {
                width: value.len(),
                value: value.lower_u64(),
            },
            Exp::String(value) => Expression::String(value),
            Exp::Unit => Expression::Unit,
            Exp::I64(value) => Expression::Integer(value.into()),
            Exp::I128(value) => Expression::Integer(value.into()),
            Exp::Undefined(ty) => Expression::Undefined(self.ty(&ty)),
            Exp::Struct(id, fields) => Expression::Struct(
                self.id(id),
                fields
                    .into_iter()
                    .map(|(field, value)| (self.id(field), self.expression(value)))
                    .collect(),
            ),
            // Jib's `value is Constructor` is a constructor mismatch predicate.
            Exp::Kind(id, value) => {
                Expression::ConstructorMismatch(self.id(id), Box::new(self.expression(*value)))
            }
            Exp::Unwrap(id, value) => {
                Expression::Unwrap(self.id(id), Box::new(self.expression(*value)))
            }
            Exp::Field(value, id) => {
                Expression::Field(Box::new(self.expression(*value)), self.id(id))
            }
            Exp::Call(op, arguments) => Expression::Operation(
                operation(op),
                arguments
                    .into_iter()
                    .map(|argument| self.expression(argument))
                    .collect(),
            ),
        }
    }

    fn location(&self, location: sail::Loc<sail::Name>) -> Location {
        match location {
            sail::Loc::Id(id) => Location::Variable(self.id(id)),
            sail::Loc::Field(location, id) => {
                Location::Field(Box::new(self.location(*location)), self.id(id))
            }
            sail::Loc::Addr(location) => Location::Dereference(Box::new(self.location(*location))),
        }
    }

    fn body(
        &self,
        body: Vec<sail::Instr<sail::Name, B64>>,
    ) -> Result<Vec<Instruction>, ModelError> {
        use sail::Instr;
        body.into_iter()
            .map(|instruction| {
                let (kind, origin) = match instruction {
                    Instr::Decl(id, ty, loc) => {
                        let ty = self.ty(&ty);
                        // Jib list storage is created as nil by the C backend.
                        // Literal construction then conses onto that same variable.
                        let kind = if matches!(ty, Type::List(_)) {
                            InstructionKind::Initialize(
                                self.id(id),
                                ty.clone(),
                                Expression::Constant(ty.clone(), crate::value::Value::List(vec![])),
                            )
                        } else {
                            InstructionKind::Declare(self.id(id), ty)
                        };
                        (kind, loc)
                    }
                    Instr::Init(id, ty, value, loc) => (
                        InstructionKind::Initialize(
                            self.id(id),
                            self.ty(&ty),
                            self.expression(value),
                        ),
                        loc,
                    ),
                    Instr::Jump(condition, target, loc) => (
                        InstructionKind::Branch(self.expression(condition), target),
                        loc,
                    ),
                    Instr::Goto(target) => (InstructionKind::Jump(target), SourceLoc::unknown()),
                    Instr::Copy(location, value, loc) => (
                        InstructionKind::Copy(self.location(location), self.expression(value)),
                        loc,
                    ),
                    Instr::Monomorphize(id, ty, loc) => (
                        InstructionKind::Monomorphize(self.id(id), self.ty(&ty)),
                        loc,
                    ),
                    Instr::Call(location, external, function, arguments, loc) => (
                        InstructionKind::Call {
                            destination: self.location(location),
                            function: self.id(function),
                            arguments: arguments
                                .into_iter()
                                .map(|argument| self.expression(argument))
                                .collect(),
                            external,
                        },
                        loc,
                    ),
                    Instr::Exit(cause, loc) => (
                        InstructionKind::Exit(match cause {
                            sail::ExitCause::MatchFailure => ExitCause::MatchFailure,
                            sail::ExitCause::AssertionFailure => ExitCause::AssertionFailure,
                            sail::ExitCause::Explicit => ExitCause::Explicit,
                        }),
                        loc,
                    ),
                    Instr::Arbitrary => (InstructionKind::Arbitrary, SourceLoc::unknown()),
                    Instr::End => (InstructionKind::Return, SourceLoc::unknown()),
                    Instr::PrimopUnary(..)
                    | Instr::PrimopBinary(..)
                    | Instr::PrimopVariadic(..)
                    | Instr::PrimopReset(..) => {
                        return Err(ModelError(
                            "compiled Isla callbacks are not portable model IR".into(),
                        ));
                    }
                };
                Ok(Instruction { kind, origin })
            })
            .collect()
    }
}

fn operation(op: sail::Op) -> Operation {
    use sail::Op;
    match op {
        Op::Not => Operation::Not,
        Op::Or => Operation::Or,
        Op::And => Operation::And,
        Op::Eq => Operation::Equal,
        Op::Neq => Operation::NotEqual,
        Op::Lteq => Operation::LessEqual,
        Op::Lt => Operation::Less,
        Op::Gteq => Operation::GreaterEqual,
        Op::Gt => Operation::Greater,
        Op::Add => Operation::Add,
        Op::Sub => Operation::Subtract,
        Op::Slice(width) => Operation::Slice(width),
        Op::SetSlice => Operation::SetSlice,
        Op::Signed(width) => Operation::Signed(width),
        Op::Unsigned(width) => Operation::Unsigned(width),
        Op::ZeroExtend(width) => Operation::ZeroExtend(width),
        Op::Bvnot => Operation::BitsNot,
        Op::Bvor => Operation::BitsOr,
        Op::Bvxor => Operation::BitsXor,
        Op::Bvand => Operation::BitsAnd,
        Op::Bvadd => Operation::BitsAdd,
        Op::Bvsub => Operation::BitsSubtract,
        Op::Bvaccess => Operation::BitAccess,
        Op::Concat => Operation::Concat,
        Op::Head => Operation::Head,
        Op::Tail => Operation::Tail,
        Op::IsEmpty => Operation::IsEmpty,
    }
}
