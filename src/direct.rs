//! Compile Sail IR to typed Zig declarations and direct control transfers.
use std::collections::{BTreeMap, BTreeSet};

use crate::cfg::ControlFlow;
use crate::model::{self, Expression, InstructionKind, Location, Operation, Program, Symbol, Type};
use crate::primitive::Primitive;
use crate::value::Value;
use crate::zig::{
    self, Binding, Container, Expression as E, Function, Module, Statement as S, Type as T,
};

type Result<A> = std::result::Result<A, Box<dyn std::error::Error>>;

fn name(prefix: &str, symbol: Symbol) -> String {
    let prefix = if prefix == "f" { "model_fn_" } else { prefix };
    format!("{prefix}{}", symbol.0)
}
fn id(value: &str) -> E {
    E::Identifier(value.into())
}
fn member(base: E, field: &str) -> E {
    E::Member(Box::new(base), field.into())
}
fn call(function: E, args: Vec<E>) -> E {
    E::Call(Box::new(function), args)
}
fn rt(function: &str, args: Vec<E>) -> E {
    call(member(id("rt"), function), args)
}
fn attempt(value: E) -> E {
    E::Try(Box::new(value))
}
fn context() -> E {
    id("ctx")
}
fn natural(value: usize) -> E {
    E::Integer(value.into())
}
pub(crate) fn integer_constant(value: &num_bigint::BigInt) -> E {
    let (sign, words) = value.to_u32_digits();
    rt(
        "literal",
        vec![
            E::Bool(sign != num_bigint::Sign::Minus),
            E::Tuple(
                words
                    .into_iter()
                    .map(|word| E::Integer(word.into()))
                    .collect(),
            ),
        ],
    )
}
pub(crate) fn typed(ty: &Type) -> T {
    match ty {
        Type::Unit => T::Void,
        Type::Bool => T::Bool,
        Type::Integer => T::Named(vec!["rt".into(), "Integer".into()]),
        Type::MachineInteger => T::Signed(64),
        Type::Bits(width) => T::Unsigned(*width),
        Type::DynamicBits => T::Named(vec!["rt".into(), "Bits".into()]),
        Type::String => T::Slice(Box::new(T::Unsigned(8))),
        Type::Enum(symbol) | Type::Struct(symbol) | Type::Union(symbol) => {
            T::Named(vec![name("t", *symbol)])
        }
        Type::FixedVector(length, element) => T::Array(*length as usize, Box::new(typed(element))),
        Type::Vector(element) | Type::List(element) => T::Slice(Box::new(typed(element))),
        Type::Reference(element) => T::Pointer(Box::new(typed(element))),
        Type::Real | Type::Float { .. } | Type::RoundingMode => {
            T::Named(vec!["rt".into(), "Unsupported".into()])
        }
    }
}
fn coerce(ty: &Type, value: E) -> E {
    attempt(rt("coerce", vec![E::Type(typed(ty)), context(), value]))
}

const MODEL_GROUP_SIZE: usize = 256;

fn outline_transfers(statements: Vec<S>, group: usize) -> Vec<S> {
    statements
        .into_iter()
        .map(|statement| match statement {
            S::Continue {
                label,
                value: E::Integer(target),
            } => {
                if &target / MODEL_GROUP_SIZE == group.into() {
                    S::Continue {
                        label,
                        value: E::Integer(target),
                    }
                } else {
                    S::Return(E::Integer(target))
                }
            }
            S::If { condition, body } => S::If {
                condition,
                body: outline_transfers(body, group),
            },
            statement => statement,
        })
        .collect()
}

fn model_switch(value: E, arms: Vec<(Option<E>, Vec<S>)>) -> S {
    fn transfers(statements: &[S]) -> bool {
        statements.iter().any(|statement| match statement {
            S::Continue { .. } => true,
            S::If { body, .. } => transfers(body),
            _ => false,
        })
    }
    if arms.iter().any(|(_, body)| transfers(body)) {
        S::LabelledSwitch {
            label: "flow".into(),
            value,
            arms,
        }
    } else {
        S::Switch { value, arms }
    }
}

struct Compiler<'a> {
    program: &'a Program,
    globals: BTreeMap<Symbol, Type>,
    locals: BTreeMap<Symbol, Type>,
    seeds: BTreeMap<Symbol, Value>,
    local_storage: Option<String>,
    extra_functions: Vec<Function>,
    extra_bindings: Vec<Binding>,
    sequence: usize,
    specialized: BTreeSet<Symbol>,
}

impl Compiler<'_> {
    fn variable(&self, symbol: Symbol) -> E {
        if self.locals.contains_key(&symbol) {
            return if let Some(storage) = &self.local_storage {
                member(id(storage), &name("v", symbol))
            } else {
                id(&name("v", symbol))
            };
        }
        if self.globals.contains_key(&symbol) {
            return member(member(context(), "state"), &name("g", symbol));
        }
        E::EnumLiteral(self.program.decoded_name(symbol))
    }

    fn type_of_symbol(&self, symbol: Symbol) -> Result<Type> {
        self.locals
            .get(&symbol)
            .or_else(|| self.globals.get(&symbol))
            .cloned()
            .or_else(|| {
                self.program
                    .enums
                    .iter()
                    .find(|(_, members)| members.contains(&symbol))
                    .map(|(ty, _)| Type::Enum(*ty))
            })
            .ok_or_else(|| format!("No type for {}", self.program.decoded_name(symbol)).into())
    }

    fn location(&self, value: &Location) -> Result<(E, Type)> {
        match value {
            Location::Variable(symbol) => {
                Ok((self.variable(*symbol), self.type_of_symbol(*symbol)?))
            }
            Location::Field(base, field) => {
                let (target, ty) = self.location(base)?;
                let Type::Struct(record) = ty else {
                    return Err("Field target is not a record".into());
                };
                let ty = self.program.structs[&record]
                    .iter()
                    .find(|(id, _)| id == field)
                    .ok_or("Missing record field")?
                    .1
                    .clone();
                Ok((member(target, &name("m", *field)), ty))
            }
            Location::Dereference(base) => {
                let (target, ty) = self.location(base)?;
                let Type::Reference(ty) = ty else {
                    return Err("Dereference target is not a reference".into());
                };
                Ok((E::Dereference(Box::new(target)), *ty))
            }
        }
    }

    fn expression(&self, value: &Expression, expected: Option<&Type>) -> Result<E> {
        Ok(match value {
            Expression::Constant(ty, value) => self.literal(ty, value)?,
            Expression::Read(symbol) if *symbol == model::NULL => E::Tuple(vec![]),
            Expression::Read(symbol) => self.variable(*symbol),
            Expression::Reference(symbol) => E::AddressOf(Box::new(self.variable(*symbol))),
            Expression::Unit => member(id("rt"), "unit"),
            Expression::Bool(value) => E::Bool(*value),
            Expression::Bits { width, value } => {
                E::Integer((*value).into()).as_type(T::Unsigned(*width))
            }
            Expression::Integer(value) => integer_constant(value),
            Expression::String(value) => E::String(value.clone()),
            Expression::Undefined(ty) => attempt(rt("zero", vec![E::Type(typed(ty)), context()])),
            Expression::Struct(record, fields) => E::Struct(
                fields
                    .iter()
                    .map(|(symbol, expression)| {
                        let ty = &self.program.structs[record]
                            .iter()
                            .find(|(id, _)| id == symbol)
                            .ok_or("Unknown struct field")?
                            .1;
                        Ok((
                            name("m", *symbol),
                            coerce(ty, self.expression(expression, Some(ty))?),
                        ))
                    })
                    .collect::<Result<_>>()?,
            )
            .as_type(typed(&Type::Struct(*record))),
            Expression::Field(base, field) => {
                member(self.expression(base, None)?, &name("m", *field))
            }
            Expression::ConstructorMismatch(constructor, value) => E::binary(
                zig::Binary::Equal,
                attempt(rt(
                    "isVariant",
                    vec![
                        self.expression(value, None)?,
                        E::EnumLiteral(name("c", *constructor)),
                    ],
                )),
                E::Bool(false),
            ),
            Expression::Unwrap(constructor, value) => {
                member(self.expression(value, None)?, &name("c", *constructor))
            }
            Expression::Operation(operation, args) => {
                let kind = match operation {
                    Operation::Slice(_) => "Slice".into(),
                    Operation::Signed(_) => "Signed".into(),
                    Operation::Unsigned(_) => "Unsigned".into(),
                    Operation::ZeroExtend(_) => "ZeroExtend".into(),
                    operation => format!("{operation:?}"),
                };
                let result = expected.cloned().unwrap_or(match operation {
                    Operation::Not
                    | Operation::Or
                    | Operation::And
                    | Operation::Equal
                    | Operation::NotEqual
                    | Operation::LessEqual
                    | Operation::Less
                    | Operation::GreaterEqual
                    | Operation::Greater
                    | Operation::IsEmpty => Type::Bool,
                    Operation::Signed(_)
                    | Operation::Unsigned(_)
                    | Operation::Add
                    | Operation::Subtract => Type::Integer,
                    Operation::Slice(width) | Operation::ZeroExtend(width) => Type::Bits(*width),
                    Operation::BitAccess => Type::Bits(1),
                    _ => Type::DynamicBits,
                });
                let extra = match operation {
                    Operation::Slice(width) | Operation::ZeroExtend(width) => *width,
                    _ => 0,
                };
                attempt(rt(
                    "operation",
                    vec![
                        E::EnumLiteral(kind),
                        E::Type(typed(&result)),
                        context(),
                        E::Tuple(
                            args.iter()
                                .map(|arg| self.expression(arg, None))
                                .collect::<Result<_>>()?,
                        ),
                        E::Integer(extra.into()),
                    ],
                ))
            }
        })
    }

    fn store(&self, destination: &Location, value: E) -> Result<Vec<S>> {
        let (target, ty) = self.location(destination)?;
        let mut body = vec![S::Store {
            target,
            value: coerce(&ty, value),
        }];
        fn indirect(location: &Location) -> bool {
            match location {
                Location::Variable(_) => false,
                Location::Field(base, _) => indirect(base),
                Location::Dereference(_) => true,
            }
        }
        if indirect(destination) {
            body.push(S::Evaluate(rt("changedAll", vec![context()])));
        } else if self.globals.contains_key(&destination.root())
            && !self.locals.contains_key(&destination.root())
        {
            body.push(S::Evaluate(rt(
                "changed",
                vec![context(), E::String(name("g", destination.root()))],
            )));
        }
        Ok(body)
    }

    fn function(&mut self, function: &model::Function) -> Result<Function> {
        self.locals = function.parameters.iter().cloned().collect();
        self.locals.insert(model::RETURN, function.result.clone());
        for instruction in &function.body {
            if let InstructionKind::Declare(symbol, ty)
            | InstructionKind::Initialize(symbol, ty, _) = &instruction.kind
            {
                self.locals.insert(*symbol, ty.clone());
            }
        }
        let cfg = ControlFlow::build(&function.body)?;
        let outlined = self.locals.len() > 256 && cfg.reachable.len() > 8;
        self.local_storage = outlined.then(|| "locals".into());
        let mut body = vec![S::Discard(E::AddressOf(Box::new(context())))];
        let mut initial = Vec::new();
        for (symbol, ty) in &self.locals {
            let value = if function.parameters.iter().any(|(id, _)| id == symbol) {
                id(&name("a", *symbol))
            } else if let Some(seed) = self.seeds.get(symbol) {
                match seed {
                    Value::Uninitialized(_) => E::Undefined,
                    seed => self.literal(ty, seed)?,
                }
            } else {
                E::Undefined
            };
            if outlined {
                if !matches!(value, E::Undefined) {
                    initial.push((name("v", *symbol), value));
                }
            } else {
                body.push(S::Variable {
                    name: name("v", *symbol),
                    ty: typed(ty),
                    value,
                });
                body.push(S::Discard(E::AddressOf(Box::new(id(&name("v", *symbol))))));
            }
        }
        let mut arms = Vec::new();
        for start in &cfg.reachable {
            let block = &cfg.blocks[start];
            let mut statements = Vec::new();
            for instruction in &function.body[block.start..block.end] {
                match &instruction.kind {
                    InstructionKind::Declare(_, _) | InstructionKind::Monomorphize(_, _) => {}
                    InstructionKind::Initialize(symbol, ty, expression) => {
                        statements.extend(self.store(
                            &Location::Variable(*symbol),
                            self.expression(expression, Some(ty))?,
                        )?)
                    }
                    InstructionKind::Copy(destination, expression) => {
                        let ty = self.location(destination)?.1;
                        statements.extend(
                            self.store(destination, self.expression(expression, Some(&ty))?)?,
                        );
                    }
                    InstructionKind::Call {
                        destination,
                        function: target,
                        arguments,
                        ..
                    } => {
                        let mut args = vec![context()];
                        if let Some(signature) = self.program.signatures.get(target) {
                            for (argument, ty) in arguments.iter().zip(&signature.parameters) {
                                args.push(coerce(ty, self.expression(argument, Some(ty))?));
                            }
                        } else {
                            for argument in arguments {
                                args.push(self.expression(argument, None)?);
                            }
                        }
                        let value = if self.program.functions.contains_key(target) {
                            let function = id(&name("f", *target));
                            if !self.specialized.contains(target) {
                                // General model functions remain shared.
                                // Proved finite functions can inline directly.
                                attempt(E::Builtin(
                                    "call",
                                    vec![
                                        E::EnumLiteral("never_inline".into()),
                                        function,
                                        E::Tuple(args),
                                    ],
                                ))
                            } else {
                                attempt(call(function, args))
                            }
                        } else if let Some((ty, payload)) =
                            self.program.unions.iter().find_map(|(ty, fields)| {
                                fields
                                    .iter()
                                    .find(|(id, _)| id == target)
                                    .map(|(_, payload)| (*ty, payload))
                            })
                        {
                            E::Struct(vec![(
                                name("c", *target),
                                coerce(payload, self.expression(&arguments[0], Some(payload))?),
                            )])
                            .as_type(typed(&Type::Union(ty)))
                        } else {
                            let external = self.program.externals.get(target);
                            let primitive = Primitive::resolve(
                                external
                                    .map(|value| value.primitive.as_str())
                                    .unwrap_or(self.program.name(*target)),
                            );
                            let ty = self.location(destination)?.1;
                            match primitive {
                                Some(primitive) => attempt(rt(
                                    "primitive",
                                    vec![
                                        E::EnumLiteral(format!("{primitive:?}")),
                                        E::Type(typed(&ty)),
                                        context(),
                                        E::Tuple(args.into_iter().skip(1).collect()),
                                    ],
                                )),
                                None => attempt(rt(
                                    "unsupported",
                                    vec![
                                        E::Type(typed(&ty)),
                                        context(),
                                        E::String(self.program.decoded_name(*target)),
                                    ],
                                )),
                            }
                        };
                        statements.extend(self.store(destination, value)?);
                    }
                    InstructionKind::Branch(condition, target) => statements.push(S::If {
                        condition: self.expression(condition, Some(&Type::Bool))?,
                        body: vec![S::Continue {
                            label: "flow".into(),
                            value: natural(*target),
                        }],
                    }),
                    InstructionKind::Jump(target) => statements.push(S::Continue {
                        label: "flow".into(),
                        value: natural(*target),
                    }),
                    InstructionKind::Exit(_) => statements.push(S::Fail("ModelExit".into())),
                    InstructionKind::Return => statements.push(if outlined {
                        S::Return(natural(u32::MAX as usize))
                    } else if function.result == Type::Unit {
                        S::ReturnVoid
                    } else {
                        S::Return(self.variable(model::RETURN))
                    }),
                    InstructionKind::Arbitrary => {
                        statements.push(if outlined {
                            S::Store {
                                target: self.variable(model::RETURN),
                                value: attempt(rt(
                                    "zero",
                                    vec![E::Type(typed(&function.result)), context()],
                                )),
                            }
                        } else if function.result == Type::Unit {
                            S::ReturnVoid
                        } else {
                            S::Return(attempt(rt(
                                "zero",
                                vec![E::Type(typed(&function.result)), context()],
                            )))
                        });
                        if outlined {
                            statements.push(S::Return(natural(u32::MAX as usize)));
                        }
                    }
                }
            }
            if matches!(
                function.body[block.end - 1].kind,
                InstructionKind::Branch(..)
            ) || !matches!(
                function.body[block.end - 1].kind,
                InstructionKind::Jump(_)
                    | InstructionKind::Return
                    | InstructionKind::Arbitrary
                    | InstructionKind::Exit(_)
            ) {
                statements.push(S::Continue {
                    label: "flow".into(),
                    value: natural(block.end),
                });
            }
            arms.push((Some(natural(*start)), statements));
        }
        if outlined {
            let sequence = self.sequence;
            self.sequence += 1;
            let activation = format!("Locals_{sequence}");
            self.extra_bindings.push(Binding {
                name: activation.clone(),
                public: false,
                value: E::Container(
                    Container::Struct,
                    self.locals
                        .iter()
                        .map(|(symbol, ty)| (name("v", *symbol), Some(typed(ty))))
                        .collect(),
                ),
            });
            let activation_type = T::Named(vec![activation]);
            body.push(S::Constant {
                name: "locals".into(),
                ty: T::Pointer(Box::new(activation_type.clone())),
                value: attempt(call(
                    member(
                        call(member(member(context(), "work"), "allocator"), vec![]),
                        "create",
                    ),
                    vec![E::Type(activation_type)],
                )),
            });
            // Initialize live inputs directly. A whole activation literal with
            // thousands of undefined fields creates a large LLVM aggregate.
            for (field, value) in initial {
                body.push(S::Store {
                    target: member(id("locals"), &field),
                    value,
                });
            }
            let mut groups: BTreeMap<usize, Vec<_>> = BTreeMap::new();
            for (key, statements) in arms {
                let Some(E::Integer(start)) = &key else {
                    unreachable!()
                };
                let group = usize::try_from(start / MODEL_GROUP_SIZE)?;
                groups
                    .entry(group)
                    .or_default()
                    .push((key, outline_transfers(statements, group)));
            }
            body.push(S::Variable {
                name: "pc".into(),
                ty: T::Unsigned(32),
                value: natural(0),
            });
            let mut dispatch = Vec::new();
            for (group, mut blocks) in groups {
                let block_name = format!("model_group_{sequence}_{group}");
                blocks.push((None, vec![S::Unreachable]));
                self.extra_functions.push(Function {
                    name: block_name.clone(),
                    exported: false,
                    c_calling_convention: false,
                    parameters: vec![
                        (
                            "ctx".into(),
                            T::Pointer(Box::new(T::Named(vec!["Context".into()]))),
                        ),
                        (
                            "locals".into(),
                            T::Pointer(Box::new(T::Named(vec![format!("Locals_{sequence}")]))),
                        ),
                        ("entry".into(), T::Unsigned(32)),
                    ],
                    result: T::ErrorUnion(
                        Box::new(T::Named(vec!["rt".into(), "Error".into()])),
                        Box::new(T::Unsigned(32)),
                    ),
                    body: vec![
                        S::Discard(E::AddressOf(Box::new(context()))),
                        S::Discard(E::AddressOf(Box::new(id("locals")))),
                        model_switch(id("entry"), blocks),
                    ],
                });
                dispatch.push((
                    Some(natural(group)),
                    vec![S::Assign {
                        name: "pc".into(),
                        value: attempt(E::Builtin(
                            "call",
                            vec![
                                E::EnumLiteral("never_inline".into()),
                                id(&block_name),
                                E::Tuple(vec![context(), id("locals"), id("pc")]),
                            ],
                        )),
                    }],
                ));
            }
            dispatch.push((None, vec![S::Unreachable]));
            // Share one dynamic dispatch site. Repeating a labelled-switch
            // dispatch at each group exit gives LLVM a quadratic edge set.
            body.push(S::While {
                condition: E::Bool(true),
                body: vec![
                    S::Switch {
                        value: E::Builtin("divTrunc", vec![id("pc"), natural(MODEL_GROUP_SIZE)]),
                        arms: dispatch,
                    },
                    S::If {
                        condition: E::binary(
                            zig::Binary::Equal,
                            id("pc"),
                            natural(u32::MAX as usize),
                        ),
                        body: vec![if function.result == Type::Unit {
                            S::ReturnVoid
                        } else {
                            S::Return(self.variable(model::RETURN))
                        }],
                    },
                ],
            });
        } else if cfg.reachable.len() == 1 && cfg.blocks[&0].successors.is_empty() {
            body.extend(arms.remove(0).1);
        } else {
            arms.push((None, vec![S::Unreachable]));
            body.push(S::LabelledSwitch {
                label: "flow".into(),
                value: natural(0).as_type(T::Unsigned(32)),
                arms,
            });
        }
        self.local_storage = None;
        let mut parameters = vec![(
            "ctx".into(),
            T::Pointer(Box::new(T::Named(vec!["Context".into()]))),
        )];
        parameters.extend(
            function
                .parameters
                .iter()
                .map(|(id, ty)| (name("a", *id), typed(ty))),
        );
        Ok(Function {
            name: name("f", function.name),
            exported: false,
            c_calling_convention: false,
            parameters,
            result: T::ErrorUnion(
                Box::new(T::Named(vec!["rt".into(), "Error".into()])),
                Box::new(typed(&function.result)),
            ),
            body,
        })
    }

    fn literal(&self, ty: &Type, value: &Value) -> Result<E> {
        Ok(match value {
            Value::Unit => member(id("rt"), "unit"),
            Value::Bool(value) => E::Bool(*value),
            Value::Bits(bits) => {
                if matches!(ty, Type::Bits(_)) {
                    E::Integer(bits.value.clone().into()).as_type(typed(ty))
                } else {
                    E::Struct(vec![
                        ("width".into(), E::Integer(bits.width.into())),
                        ("data".into(), integer_constant(&bits.value.clone().into())),
                    ])
                    .as_type(typed(&Type::DynamicBits))
                }
            }
            Value::Integer(value) => {
                if *ty == Type::MachineInteger {
                    E::Integer(value.clone()).as_type(T::Signed(64))
                } else {
                    integer_constant(value)
                }
            }
            Value::String(value) => E::String(value.clone()),
            Value::Enum { member, .. } => E::EnumLiteral(self.program.decoded_name(*member)),
            Value::Struct { ty: record, fields } => E::Struct(
                fields
                    .iter()
                    .map(|(field, value)| {
                        let ty = &self.program.structs[record]
                            .iter()
                            .find(|(id, _)| id == field)
                            .ok_or("Unknown field")?
                            .1;
                        Ok((name("m", *field), self.literal(ty, value)?))
                    })
                    .collect::<Result<_>>()?,
            )
            .as_type(typed(ty)),
            Value::Union {
                ty: union,
                constructor,
                payload,
            } => {
                let child = &self.program.unions[union]
                    .iter()
                    .find(|(id, _)| id == constructor)
                    .ok_or("Unknown constructor")?
                    .1;
                E::Struct(vec![(
                    name("c", *constructor),
                    self.literal(child, payload)?,
                )])
                .as_type(typed(ty))
            }
            Value::Vector(values) | Value::List(values) => {
                let child = match ty {
                    Type::Vector(child) | Type::FixedVector(_, child) | Type::List(child) => {
                        child.as_ref()
                    }
                    _ => return Err("Invalid vector literal type".into()),
                };
                let result = E::Tuple(
                    values
                        .iter()
                        .map(|value| self.literal(child, value))
                        .collect::<Result<_>>()?,
                )
                .as_type(T::Array(values.len(), Box::new(typed(child))));
                if matches!(ty, Type::FixedVector(..)) {
                    result
                } else {
                    E::AddressOf(Box::new(result))
                }
            }
            Value::Uninitialized(_) => attempt(rt("zero", vec![E::Type(typed(ty)), context()])),
            Value::Reference(symbol) => E::AddressOf(Box::new(self.variable(*symbol))),
        })
    }
}

pub fn compile(program: &Program) -> Result<Module> {
    compile_with_entries(program, &BTreeMap::new())
}

/// Compile one host-specialized instruction with its original validity guards.
pub fn compile_translation(
    translation: &crate::translate::Translation,
    original: &crate::stage::Entry,
) -> Result<Module> {
    let mut entry = original.clone();
    entry.inputs.extend(original.configuration.clone());
    entry.frames = vec![crate::stage::Frame {
        function: translation.entry,
        pc: 0,
        locals: vec![],
        destination: None,
    }];
    entry.fetches = translation
        .fetches
        .iter()
        .map(|(address, byte)| crate::stage::Fetch {
            address: *address,
            bytes: vec![*byte],
        })
        .collect();
    let mut module = compile_with_entries(
        &translation.program,
        &BTreeMap::from([(entry.address, entry)]),
    )?;
    let compiler = Compiler {
        program: &translation.program,
        globals: translation.program.globals(),
        locals: BTreeMap::new(),
        seeds: BTreeMap::new(),
        local_storage: None,
        extra_functions: vec![],
        extra_bindings: vec![],
        sequence: 0,
        specialized: BTreeSet::new(),
    };
    let initializer = module
        .functions
        .iter_mut()
        .find(|function| function.name == "initializeState")
        .unwrap();
    let insertion = initializer.body.len() - 2;
    let mut initial = original.configuration.clone();
    initial.extend(original.inputs.clone());
    for (symbol, value) in initial {
        initializer.body.insert(
            insertion,
            S::Store {
                target: member(member(context(), "state"), &name("g", symbol)),
                value: compiler.literal(&compiler.globals[&symbol], &value)?,
            },
        );
    }
    Ok(module)
}

pub fn compile_application(
    program: &Program,
    entries: &BTreeMap<u64, crate::stage::Entry>,
    guest64: bool,
) -> Result<BTreeMap<String, Module>> {
    let (mut specialized, entries) = crate::translate::batch(program, entries)?;
    let initial = if guest64 {
        crate::runtime::X86::user64(program)?
    } else {
        crate::runtime::X86::user32(program)?
    };
    specialized.initializers = vec![model::Initializer {
        bindings: program.globals().into_iter().collect(),
        body: initial
            .machine
            .globals
            .iter()
            .filter(|(symbol, _)| **symbol != model::NULL)
            .map(|(symbol, value)| model::Instruction {
                kind: InstructionKind::Copy(
                    Location::Variable(*symbol),
                    Expression::Constant(program.globals()[symbol].clone(), value.clone()),
                ),
                origin: isla_lib::source_loc::SourceLoc::unknown(),
            })
            .chain(std::iter::once(model::Instruction {
                kind: InstructionKind::Return,
                origin: isla_lib::source_loc::SourceLoc::unknown(),
            }))
            .collect(),
    }];
    let program = specialized;
    let module = compile_with_entries(&program, &entries)?;
    let mut roots = Module::default();
    roots.bindings.push(Binding {
        name: "roots".into(),
        public: true,
        value: E::AddressOf(Box::new(E::Tuple(vec![])))
            .as_type(T::Slice(Box::new(T::Slice(Box::new(T::Unsigned(8)))))),
    });
    let mut alias = Module::default();
    alias.bindings.push(Binding {
        name: "registers".into(),
        public: true,
        value: member(
            E::Builtin("import", vec![E::String("semantics.zig".into())]),
            "registers",
        ),
    });
    Ok(BTreeMap::from([
        ("semantics.zig".into(), module),
        ("model-units.zig".into(), roots),
        ("isa.zig".into(), alias),
    ]))
}

pub fn compile_with_entries(
    program: &Program,
    entries: &BTreeMap<u64, crate::stage::Entry>,
) -> Result<Module> {
    Ok(generate(program, entries)?.module)
}

struct Generated {
    module: Module,
    general: BTreeSet<String>,
}

fn generate(program: &Program, entries: &BTreeMap<u64, crate::stage::Entry>) -> Result<Generated> {
    let mut compiler = Compiler {
        program,
        globals: program.globals(),
        locals: BTreeMap::new(),
        seeds: BTreeMap::new(),
        local_storage: None,
        extra_functions: Vec::new(),
        extra_bindings: Vec::new(),
        sequence: 0,
        specialized: BTreeSet::new(),
    };
    let mut module = Module::default();
    module.bindings.push(Binding {
        name: "model_identity".into(),
        public: true,
        value: E::String(program.identity.clone()),
    });
    module.bindings.push(Binding {
        name: "rt".into(),
        public: true,
        value: E::Builtin("import", vec![E::String("support.zig".into())]),
    });
    for (symbol, fields) in &program.structs {
        module.bindings.push(Binding {
            name: name("t", *symbol),
            public: true,
            value: E::Container(
                Container::Struct,
                fields
                    .iter()
                    .map(|(id, ty)| (name("m", *id), Some(typed(ty))))
                    .collect(),
            ),
        });
    }
    for (symbol, fields) in &program.unions {
        module.bindings.push(Binding {
            name: name("t", *symbol),
            public: true,
            value: E::Container(
                Container::Union,
                fields
                    .iter()
                    .map(|(id, ty)| (name("c", *id), Some(typed(ty))))
                    .collect(),
            ),
        });
    }
    for (symbol, members) in &program.enums {
        module.bindings.push(Binding {
            name: name("t", *symbol),
            public: true,
            value: E::Container(
                Container::Enum,
                members
                    .iter()
                    .map(|id| (program.decoded_name(*id), None))
                    .collect(),
            ),
        });
    }
    module.bindings.push(Binding {
        name: "State".into(),
        public: true,
        value: E::Container(
            Container::Struct,
            compiler
                .globals
                .iter()
                .map(|(id, ty)| (name("g", *id), Some(typed(ty))))
                .collect(),
        ),
    });
    module.bindings.push(Binding {
        name: "Context".into(),
        public: true,
        value: rt("Context", vec![E::Type(T::Named(vec!["State".into()]))]),
    });
    module.bindings.push(Binding {
        name: "registers".into(),
        public: true,
        value: E::Struct(
            program
                .registers
                .keys()
                .map(|id| (program.decoded_name(*id), E::String(name("g", *id))))
                .collect(),
        ),
    });
    module.bindings.push(Binding {
        name: "functions".into(),
        public: true,
        value: E::Struct(
            program
                .functions
                .keys()
                .map(|symbol| (program.decoded_name(*symbol), id(&name("f", *symbol))))
                .collect(),
        ),
    });
    let analysis = crate::effects::Analysis::compute(program);
    let mut reference = crate::execute::Machine::new(program)?;
    let mut specialization_steps = 0;
    for function in program.functions.values() {
        let remaining = 4_000_000_u64.saturating_sub(specialization_steps);
        let lowered = crate::specialize::lower_function(
            program,
            function.name,
            &analysis,
            &mut reference,
            crate::specialize::Budget {
                model_steps: remaining.min(50_000),
                nodes: 10_000,
                frames: 64,
            },
            &mut specialization_steps,
        );
        let generated = if let Ok(body) = lowered {
            compiler.specialized.insert(function.name);
            let mut parameters = vec![(
                "ctx".into(),
                T::Pointer(Box::new(T::Named(vec!["Context".into()]))),
            )];
            parameters.extend(
                function
                    .parameters
                    .iter()
                    .map(|(symbol, ty)| (name("a", *symbol), typed(ty))),
            );
            Function {
                name: name("f", function.name),
                exported: false,
                c_calling_convention: false,
                parameters,
                result: T::ErrorUnion(
                    Box::new(T::Named(vec!["rt".into(), "Error".into()])),
                    Box::new(typed(&function.result)),
                ),
                body,
            }
        } else {
            compiler.function(function)?
        };
        module.functions.push(generated);
    }
    let mut dispatch = vec![S::Discard(E::AddressOf(Box::new(context())))];
    let mut dispatch_arms = Vec::new();
    for entry in entries.values() {
        let wrapper_name = format!("instruction_{:x}", entry.address);
        let mut body = Vec::new();
        compiler.locals.clear();
        for (symbol, literal) in &entry.inputs {
            let ty = &compiler.globals[symbol];
            body.push(S::If {
                condition: E::BoolNot(Box::new(rt(
                    "equal",
                    vec![compiler.variable(*symbol), compiler.literal(ty, literal)?],
                ))),
                body: vec![S::Return(E::Bool(false))],
            });
        }
        for fetch in &entry.fetches {
            body.push(S::If {
                condition: E::BoolNot(Box::new(call(
                    member(member(context(), "memory"), "matches"),
                    vec![
                        E::Integer(fetch.address.into()),
                        E::AddressOf(Box::new(E::Tuple(
                            fetch
                                .bytes
                                .iter()
                                .map(|byte| E::Integer((*byte).into()))
                                .collect(),
                        ))),
                    ],
                ))),
                body: vec![S::Return(E::Bool(false))],
            });
        }
        for (symbol, literal) in &entry.writes {
            body.extend(compiler.store(
                &Location::Variable(*symbol),
                compiler.literal(&compiler.globals[symbol], literal)?,
            )?);
        }
        for event in &entry.events {
            body.push(S::Evaluate(attempt(call(
                member(context(), "log"),
                vec![E::String(event.clone())],
            ))));
        }
        let mut continuation: Option<E> = None;
        for (index, frame) in entry.frames.iter().enumerate().rev() {
            let mut function = program.functions[&frame.function].clone();
            let function_name = format!("continuation_{:x}_{index}", entry.address);
            let mut arguments = vec![context()];
            function.parameters.clear();
            if let Some(child) = continuation {
                let child_frame = &entry.frames[index + 1];
                let result_type = program.functions[&child_frame.function].result.clone();
                let destination = child_frame
                    .destination
                    .as_ref()
                    .ok_or("A child continuation has no destination")?
                    .clone();
                let temporary = Symbol(program.symbols.len() as u32);
                function.parameters.push((temporary, result_type));
                function.body[frame.pc].kind =
                    InstructionKind::Copy(destination, Expression::Read(temporary));
                arguments.push(child);
            }
            // A compiler-created jump selects the residual entry. Original
            // back edges remain available and retain their model behavior.
            for instruction in &mut function.body {
                match &mut instruction.kind {
                    InstructionKind::Jump(target) | InstructionKind::Branch(_, target) => {
                        *target += 1
                    }
                    _ => {}
                }
            }
            function.body.insert(
                0,
                model::Instruction {
                    kind: InstructionKind::Jump(frame.pc + 1),
                    origin: isla_lib::source_loc::SourceLoc::unknown(),
                },
            );
            compiler.seeds = frame
                .locals
                .iter()
                .map(|local| (local.symbol, local.value.clone()))
                .collect();
            // Parameters from suspended frames become ordinary initialized
            // locals. This is source generation, not runtime frame restoration.
            for local in &frame.locals {
                function.body.insert(
                    0,
                    model::Instruction {
                        kind: InstructionKind::Declare(local.symbol, local.ty.clone()),
                        origin: isla_lib::source_loc::SourceLoc::unknown(),
                    },
                );
                for instruction in &mut function.body[1..] {
                    match &mut instruction.kind {
                        InstructionKind::Jump(target) | InstructionKind::Branch(_, target) => {
                            *target += 1
                        }
                        _ => {}
                    }
                }
            }
            let mut generated = compiler.function(&function)?;
            generated.name = function_name.clone();
            module.functions.push(generated);
            continuation = Some(attempt(call(id(&function_name), arguments)));
        }
        compiler.seeds.clear();
        if let Some(continuation) = continuation {
            body.push(S::Evaluate(continuation));
        }
        body.push(S::Return(E::Bool(true)));
        module.functions.push(Function {
            name: wrapper_name.clone(),
            exported: false,
            c_calling_convention: false,
            parameters: vec![(
                "ctx".into(),
                T::Pointer(Box::new(T::Named(vec!["Context".into()]))),
            )],
            result: T::ErrorUnion(
                Box::new(T::Named(vec!["rt".into(), "Error".into()])),
                Box::new(T::Bool),
            ),
            body,
        });
        dispatch_arms.push((
            Some(E::Integer(entry.address.into())),
            vec![S::Return(attempt(call(id(&wrapper_name), vec![context()])))],
        ));
    }
    dispatch_arms.push((None, vec![S::Return(E::Bool(false))]));
    dispatch.push(S::Switch {
        value: id("address"),
        arms: dispatch_arms,
    });
    module.functions.push(Function {
        name: "executeKnown".into(),
        exported: false,
        c_calling_convention: false,
        parameters: vec![
            (
                "ctx".into(),
                T::Pointer(Box::new(T::Named(vec!["Context".into()]))),
            ),
            ("address".into(), T::Unsigned(64)),
        ],
        result: T::ErrorUnion(
            Box::new(T::Named(vec!["rt".into(), "Error".into()])),
            Box::new(T::Bool),
        ),
        body: dispatch,
    });
    module.bindings.push(Binding {
        name: "execute".into(),
        public: true,
        value: id("executeKnown"),
    });
    compiler.locals.clear();
    let mut body = vec![];
    for (symbol, ty) in &compiler.globals {
        body.push(S::Store {
            target: member(member(context(), "state"), &name("g", *symbol)),
            value: compiler.literal(ty, &reference.globals[symbol])?,
        });
    }
    body.push(S::Evaluate(attempt(rt(
        "commit",
        vec![context(), E::Bool(true)],
    ))));
    body.push(S::ReturnVoid);
    module.functions.push(Function {
        name: "initializeState".into(),
        exported: false,
        c_calling_convention: false,
        parameters: vec![(
            "ctx".into(),
            T::Pointer(Box::new(T::Named(vec!["Context".into()]))),
        )],
        result: T::ErrorUnion(
            Box::new(T::Named(vec!["rt".into(), "Error".into()])),
            Box::new(T::Void),
        ),
        body,
    });
    module.bindings.push(Binding {
        name: "initialize".into(),
        public: true,
        value: id("initializeState"),
    });
    let general = program
        .functions
        .keys()
        .filter(|symbol| !compiler.specialized.contains(symbol))
        .map(|symbol| name("f", *symbol))
        .collect();
    module.bindings.extend(compiler.extra_bindings);
    module.functions.extend(compiler.extra_functions);
    Ok(Generated { module, general })
}

fn identifiers(expression: &E, found: &mut BTreeSet<String>) {
    match expression {
        E::Identifier(name) => {
            found.insert(name.clone());
        }
        E::Call(function, args) => {
            identifiers(function, found);
            for arg in args {
                identifiers(arg, found);
            }
        }
        E::Builtin(_, args) | E::Tuple(args) => {
            for arg in args {
                identifiers(arg, found);
            }
        }
        E::Member(base, _)
        | E::Try(base)
        | E::BoolNot(base)
        | E::BitNot(base)
        | E::AddressOf(base)
        | E::Dereference(base) => identifiers(base, found),
        E::Binary(_, left, right) | E::Index(left, right) => {
            identifiers(left, found);
            identifiers(right, found);
        }
        E::Struct(fields) => {
            for (_, value) in fields {
                identifiers(value, found);
            }
        }
        E::Select(condition, left, right) => {
            identifiers(condition, found);
            identifiers(left, found);
            identifiers(right, found);
        }
        E::Block { body, result, .. } => {
            statement_identifiers(body, found);
            identifiers(result, found);
        }
        _ => {}
    }
}

fn statement_identifiers(body: &[S], found: &mut BTreeSet<String>) {
    for statement in body {
        match statement {
            S::Constant { value, .. }
            | S::Variable { value, .. }
            | S::Assign { value, .. }
            | S::Discard(value)
            | S::Return(value)
            | S::Evaluate(value)
            | S::Continue { value, .. } => identifiers(value, found),
            S::Store { target, value } => {
                identifiers(target, found);
                identifiers(value, found);
            }
            S::If { condition, body } | S::While { condition, body } => {
                identifiers(condition, found);
                statement_identifiers(body, found);
            }
            S::Switch { value, arms } | S::LabelledSwitch { value, arms, .. } => {
                identifiers(value, found);
                for (_, body) in arms {
                    statement_identifiers(body, found);
                }
            }
            S::TailCall {
                function,
                arguments,
            } => {
                found.insert(function.clone());
                for argument in arguments {
                    identifiers(argument, found);
                }
            }
            _ => {}
        }
    }
}

fn import(name: &str, path: &str) -> Binding {
    Binding {
        name: name.into(),
        public: false,
        value: E::Builtin("import", vec![E::String(path.into())]),
    }
}

/// Emit independently compiled typed model units and a specialization unit.
pub fn compile_units(
    program: &Program,
    entries: &BTreeMap<u64, crate::stage::Entry>,
) -> Result<BTreeMap<String, Module>> {
    let Generated {
        module,
        mut general,
    } = generate(program, entries)?;
    let mut owned_groups = BTreeSet::new();
    let mut schema_locals = BTreeSet::new();
    for function in module
        .functions
        .iter()
        .filter(|function| general.contains(&function.name))
    {
        let mut ids = BTreeSet::new();
        statement_identifiers(&function.body, &mut ids);
        let groups: BTreeSet<_> = ids
            .into_iter()
            .filter(|name| name.starts_with("model_group_"))
            .collect();
        for group in &groups {
            let sequence = group
                .strip_prefix("model_group_")
                .unwrap()
                .split('_')
                .next()
                .unwrap();
            schema_locals.insert(format!("Locals_{sequence}"));
        }
        owned_groups.extend(groups.clone());
    }
    general.extend(owned_groups.iter().cloned());
    let mut schema = Module::default();
    let mut isa = Module::default();
    let mut semantics = Module::default();
    for binding in module.bindings {
        match binding.name.as_str() {
            "functions" | "initialize" => isa.bindings.push(binding),
            "execute" => semantics.bindings.push(binding),
            name if name.starts_with("Locals_") && !schema_locals.contains(name) => {
                semantics.bindings.push(binding)
            }
            _ => schema.bindings.push(Binding {
                public: true,
                ..binding
            }),
        }
    }
    let mut functions: BTreeMap<_, _> = module
        .functions
        .into_iter()
        .map(|function| (function.name.clone(), function))
        .collect();
    let mut units = BTreeMap::new();
    let mut parts = Vec::new();
    for (index, group) in general.iter().collect::<Vec<_>>().chunks(8).enumerate() {
        let mut part = Module::default();
        let filename = format!("isa-part-{index}.zig");
        for function_name in group {
            let mut implementation = functions
                .remove(*function_name)
                .expect("general model function exists");
            let suffix = function_name
                .strip_prefix("model_fn_")
                .unwrap_or(function_name);
            let args_name = format!("Arguments_{suffix}");
            let result_name = format!("Result_{suffix}");
            let result = match &implementation.result {
                T::ErrorUnion(_, payload) => payload.as_ref().clone(),
                _ => unreachable!(),
            };
            schema.bindings.push(Binding {
                name: args_name.clone(),
                public: true,
                value: E::Container(
                    Container::Struct,
                    implementation
                        .parameters
                        .iter()
                        .skip(1)
                        .enumerate()
                        .map(|(index, (_, ty))| (format!("a{index}"), Some(ty.clone())))
                        .collect(),
                ),
            });
            schema.bindings.push(Binding {
                name: result_name.clone(),
                public: true,
                value: E::Type(result),
            });
            let external_name = format!("w32w_model_{suffix}");
            let exported_name = format!("entry_{suffix}");
            let prototype = Function {
                name: external_name.clone(),
                exported: false,
                c_calling_convention: true,
                parameters: vec![
                    (
                        "ctx".into(),
                        T::Pointer(Box::new(T::Named(vec!["Context".into()]))),
                    ),
                    (
                        "arguments".into(),
                        T::ConstPointer(Box::new(T::Named(vec![args_name]))),
                    ),
                    (
                        "result".into(),
                        T::Pointer(Box::new(T::Named(vec![result_name]))),
                    ),
                ],
                result: T::Unsigned(32),
                body: vec![],
            };
            isa.external_functions.push(prototype.clone());
            let wrapper = Function {
                body: vec![S::Return(rt(
                    "callModel",
                    vec![
                        id(&external_name),
                        context(),
                        E::Tuple(
                            implementation
                                .parameters
                                .iter()
                                .skip(1)
                                .map(|(parameter, _)| id(parameter))
                                .collect(),
                        ),
                    ],
                ))],
                ..implementation.clone()
            };
            isa.functions.push(wrapper);
            implementation.name = format!("implementation_{suffix}");
            part.functions.push(Function {
                name: exported_name.clone(),
                body: vec![S::Return(rt(
                    "enterModel",
                    vec![
                        id(&implementation.name),
                        context(),
                        id("arguments"),
                        id("result"),
                    ],
                ))],
                ..prototype
            });
            part.comptime.push(S::Evaluate(E::Builtin(
                "export",
                vec![
                    E::AddressOf(Box::new(id(&exported_name))),
                    E::Struct(vec![
                        ("name".into(), E::String(external_name)),
                        ("visibility".into(), E::EnumLiteral("hidden".into())),
                    ]),
                ],
            )));
            part.functions.push(implementation);
        }
        parts.push(filename.clone());
        units.insert(filename, part);
    }
    isa.bindings.push(Binding {
        name: "groups".into(),
        public: true,
        value: E::Struct(
            owned_groups
                .iter()
                .map(|name| (name.clone(), id(name)))
                .collect(),
        ),
    });
    for (_, function) in functions {
        if function.name.starts_with("model_fn_") || function.name == "initializeState" {
            isa.functions.push(function);
        } else {
            semantics.functions.push(function);
        }
    }
    let aliases: Vec<_> = schema
        .bindings
        .iter()
        .map(|binding| binding.name.clone())
        .collect();
    for target in [&mut isa, &mut semantics]
        .into_iter()
        .chain(units.values_mut())
    {
        target.bindings.insert(0, import("schema", "schema.zig"));
        for name in &aliases {
            target.bindings.push(Binding {
                name: name.clone(),
                public: true,
                value: member(id("schema"), name),
            });
        }
    }
    for part in units.values_mut() {
        part.bindings.insert(0, import("isa", "isa.zig"));
        for symbol in program.functions.keys() {
            part.bindings.push(Binding {
                name: name("f", *symbol),
                public: false,
                value: member(
                    member(id("isa"), "functions"),
                    &program.decoded_name(*symbol),
                ),
            });
        }
        for group in &owned_groups {
            part.bindings.push(Binding {
                name: group.clone(),
                public: false,
                value: member(member(id("isa"), "groups"), group),
            });
        }
    }
    semantics.bindings.insert(0, import("isa", "isa.zig"));
    for symbol in program.functions.keys() {
        semantics.bindings.push(Binding {
            name: name("f", *symbol),
            public: false,
            value: member(
                member(id("isa"), "functions"),
                &program.decoded_name(*symbol),
            ),
        });
    }
    for name in ["functions", "initialize"] {
        semantics.bindings.push(Binding {
            name: name.into(),
            public: true,
            value: member(id("isa"), name),
        });
    }
    let mut build = Module::default();
    build.bindings.push(Binding {
        name: "roots".into(),
        public: true,
        value: E::AddressOf(Box::new(E::Tuple(
            parts.into_iter().map(E::String).collect(),
        )))
        .as_type(T::Slice(Box::new(T::Slice(Box::new(T::Unsigned(8)))))),
    });
    units.insert("schema.zig".into(), schema);
    units.insert("isa.zig".into(), isa);
    units.insert("semantics.zig".into(), semantics);
    units.insert("model-units.zig".into(), build);
    Ok(units)
}
