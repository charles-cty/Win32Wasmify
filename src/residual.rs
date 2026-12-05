//! Constant evaluation inside explicit model blocks. The original model remains
//! the semantic source; failed evaluations keep their original operations.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use crate::cfg::ControlFlow;
use crate::effects::{Analysis, Effects};
use crate::execute::Machine;
use crate::model::{
    Expression, Function, InstructionKind, Location, Program, RETURN, Symbol, Type,
};
use crate::value::Value;

#[derive(Clone, Debug, Serialize)]
pub enum Literal {
    Uninitialized(Type),
    Unit,
    Bool(bool),
    Integer(String),
    Bits {
        width: u32,
        value: String,
    },
    String(String),
    Enum {
        ty: Symbol,
        member: Symbol,
    },
    Struct {
        ty: Symbol,
        fields: Vec<(Symbol, Literal)>,
    },
    Union {
        ty: Symbol,
        constructor: Symbol,
        payload: Box<Literal>,
    },
    Vector(Vec<Literal>),
    List(Vec<Literal>),
    Reference(Symbol),
}

impl From<&Value> for Literal {
    fn from(value: &Value) -> Self {
        match value {
            Value::Uninitialized(ty) => Self::Uninitialized(ty.clone()),
            Value::Unit => Self::Unit,
            Value::Bool(value) => Self::Bool(*value),
            Value::Integer(value) => Self::Integer(value.to_string()),
            Value::Bits(bits) => Self::Bits {
                width: bits.width,
                value: bits.value.to_string(),
            },
            Value::String(value) => Self::String(value.clone()),
            Value::Enum { ty, member } => Self::Enum {
                ty: *ty,
                member: *member,
            },
            Value::Struct { ty, fields } => Self::Struct {
                ty: *ty,
                fields: fields
                    .iter()
                    .map(|(symbol, value)| (*symbol, Self::from(value)))
                    .collect(),
            },
            Value::Union {
                ty,
                constructor,
                payload,
            } => Self::Union {
                ty: *ty,
                constructor: *constructor,
                payload: Box::new(Self::from(payload.as_ref())),
            },
            Value::Vector(values) => Self::Vector(values.iter().map(Self::from).collect()),
            Value::List(values) => Self::List(values.iter().map(Self::from).collect()),
            Value::Reference(symbol) => Self::Reference(*symbol),
        }
    }
}

impl Literal {
    pub fn value(&self) -> Result<Value, crate::value::ValueError> {
        use crate::value::{Bits, ValueError};
        Ok(match self {
            Self::Uninitialized(ty) => Value::Uninitialized(ty.clone()),
            Self::Unit => Value::Unit,
            Self::Bool(value) => Value::Bool(*value),
            Self::Integer(value) => Value::Integer(
                value
                    .parse()
                    .map_err(|_| ValueError::Type("invalid literal integer".into()))?,
            ),
            Self::Bits { width, value } => Value::Bits(Bits::from_integer(
                *width,
                &value
                    .parse()
                    .map_err(|_| ValueError::Type("invalid literal bitvector".into()))?,
            )),
            Self::String(value) => Value::String(value.clone()),
            Self::Enum { ty, member } => Value::Enum {
                ty: *ty,
                member: *member,
            },
            Self::Struct { ty, fields } => Value::Struct {
                ty: *ty,
                fields: fields
                    .iter()
                    .map(|(symbol, value)| Ok((*symbol, value.value()?)))
                    .collect::<Result<_, ValueError>>()?,
            },
            Self::Union {
                ty,
                constructor,
                payload,
            } => Value::Union {
                ty: *ty,
                constructor: *constructor,
                payload: Box::new(payload.value()?),
            },
            Self::Vector(values) => {
                Value::Vector(values.iter().map(Self::value).collect::<Result<_, _>>()?)
            }
            Self::List(values) => {
                Value::List(values.iter().map(Self::value).collect::<Result<_, _>>()?)
            }
            Self::Reference(symbol) => Value::Reference(*symbol),
        })
    }
}

#[derive(Clone, Debug, Serialize)]
pub enum Folded {
    Constant(Location, Literal),
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Kind {
    Model(InstructionKind),
    Folded(Folded),
}

#[derive(Clone, Debug, Serialize)]
pub struct Instruction {
    pub kind: Kind,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub folded_calls: usize,
    pub removed_instructions: usize,
    pub model_steps: u64,
    #[serde(skip)]
    pub positions: Vec<usize>,
}

fn independent(effect: &Effects) -> bool {
    effect.reads_state.is_empty()
        && effect.writes_state.is_empty()
        && !effect.takes_state_reference
        && !effect.reads_memory
        && !effect.announces_write
        && !effect.writes_memory
        && !effect.emits_event
        && !effect.chooses_undefined
        && !effect.may_raise
        && effect.unknown.is_empty()
}

fn known(expression: &Expression, bindings: &HashMap<Symbol, Value>) -> bool {
    match expression {
        Expression::Read(symbol) => bindings.contains_key(symbol),
        Expression::Reference(_) | Expression::Undefined(_) => false,
        Expression::Struct(_, fields) => fields.iter().all(|(_, value)| known(value, bindings)),
        Expression::ConstructorMismatch(_, value)
        | Expression::Unwrap(_, value)
        | Expression::Field(value, _) => known(value, bindings),
        Expression::Operation(_, values) => values.iter().all(|value| known(value, bindings)),
        _ => true,
    }
}

pub fn function(
    program: &Program,
    function: &Function,
    analysis: &Analysis,
    evaluator: &mut Machine<'_>,
    preserved: &BTreeSet<usize>,
) -> Result<(Vec<Instruction>, Report), crate::model::ModelError> {
    let cfg = ControlFlow::build(&function.body)?;
    if analysis.effects[&function.name].takes_state_reference {
        return Ok((
            function
                .body
                .iter()
                .map(|instruction| Instruction {
                    kind: Kind::Model(instruction.kind.clone()),
                })
                .collect(),
            Report {
                positions: (0..=function.body.len()).collect(),
                ..Report::default()
            },
        ));
    }
    let mut types = BTreeMap::from([(RETURN, function.result.clone())]);
    types.extend(function.parameters.iter().cloned());
    let mut ambiguous = BTreeSet::new();
    for instruction in &function.body {
        if let InstructionKind::Declare(symbol, ty) | InstructionKind::Initialize(symbol, ty, _) =
            &instruction.kind
        {
            if types
                .insert(*symbol, ty.clone())
                .is_some_and(|previous| previous != *ty)
            {
                ambiguous.insert(*symbol);
            }
        }
    }
    for symbol in ambiguous {
        types.remove(&symbol);
    }
    let mut code: Vec<_> = function
        .body
        .iter()
        .map(|instruction| Instruction {
            kind: Kind::Model(instruction.kind.clone()),
        })
        .collect();
    let start = evaluator.instructions_executed;
    let mut report = Report::default();
    let mut attempts = 0;
    for block in cfg.blocks.values() {
        let mut bindings = HashMap::new();
        for (index, original) in function
            .body
            .iter()
            .enumerate()
            .take(block.end)
            .skip(block.start)
        {
            if preserved.contains(&index) {
                // Active snapshot frames must return through their original
                // operation, including when its ordinary result is static.
                bindings.clear();
                continue;
            }
            let (destination, result) = match &original.kind {
                InstructionKind::Declare(symbol, _) => {
                    bindings.remove(symbol);
                    continue;
                }
                InstructionKind::Initialize(symbol, ty, expression) => {
                    bindings.remove(symbol);
                    if known(expression, &bindings) {
                        if let Ok(value) = evaluator
                            .evaluate_expression(expression, &bindings)
                            .and_then(|value| value.coerce(ty, program).map_err(Into::into))
                        {
                            bindings.insert(*symbol, value);
                        }
                    }
                    continue;
                }
                InstructionKind::Copy(Location::Variable(symbol), expression)
                    if types.contains_key(symbol) =>
                {
                    let result = known(expression, &bindings)
                        .then(|| evaluator.evaluate_expression(expression, &bindings))
                        .transpose()
                        .ok()
                        .flatten();
                    (*symbol, result)
                }
                InstructionKind::Call {
                    destination: Location::Variable(symbol),
                    function,
                    arguments,
                    ..
                } if types.contains_key(symbol)
                    && analysis.effects.get(function).is_some_and(independent)
                    && attempts < 100_000
                    && evaluator.instructions_executed - start < 10_000_000
                    && arguments.iter().all(|argument| known(argument, &bindings)) =>
                {
                    attempts += 1;
                    let arguments = arguments
                        .iter()
                        .map(|expression| evaluator.evaluate_expression(expression, &bindings))
                        .collect::<Result<Vec<_>, _>>();
                    let result = arguments.ok().and_then(|arguments| {
                        evaluator
                            .evaluate_call(*function, arguments, &types[symbol])
                            .ok()
                    });
                    if result.is_some() {
                        report.folded_calls += 1;
                    }
                    (*symbol, result)
                }
                InstructionKind::Copy(destination, _)
                | InstructionKind::Call { destination, .. } => {
                    bindings.remove(&destination.root());
                    // A reference-taking operation can invalidate an earlier binding.
                    if let InstructionKind::Call { function, .. } = original.kind {
                        if analysis
                            .effects
                            .get(&function)
                            .is_none_or(|effect| effect.takes_state_reference)
                        {
                            bindings.clear();
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            bindings.remove(&destination);
            if let Some(value) =
                result.and_then(|value| value.coerce(&types[&destination], program).ok())
            {
                code[index].kind = Kind::Folded(Folded::Constant(
                    Location::Variable(destination),
                    Literal::from(&value),
                ));
                bindings.insert(destination, value);
            }
        }
    }
    report.model_steps = evaluator.instructions_executed - start;
    let (code, positions) = eliminate(code, &cfg, &types, &function.result);
    report.positions = positions;
    report.removed_instructions = function.body.len() - code.len();
    Ok((code, report))
}

fn reads(expression: &Expression, result: &mut BTreeSet<Symbol>) {
    match expression {
        Expression::Read(symbol) | Expression::Reference(symbol) => {
            result.insert(*symbol);
        }
        Expression::Struct(_, fields) => {
            for (_, value) in fields {
                reads(value, result);
            }
        }
        Expression::ConstructorMismatch(_, value)
        | Expression::Unwrap(_, value)
        | Expression::Field(value, _) => reads(value, result),
        Expression::Operation(_, values) => {
            for value in values {
                reads(value, result);
            }
        }
        _ => {}
    }
}

fn write(location: &Location, uses: &mut BTreeSet<Symbol>, definitions: &mut BTreeSet<Symbol>) {
    match location {
        Location::Variable(symbol) => {
            definitions.insert(*symbol);
        }
        Location::Field(parent, _) => {
            uses.insert(parent.root());
        }
        Location::Dereference(parent) => {
            uses.insert(parent.root());
        }
    }
}

fn uses_and_definitions(
    instruction: &Instruction,
    result_type: &Type,
) -> (BTreeSet<Symbol>, BTreeSet<Symbol>) {
    let mut uses = BTreeSet::new();
    let mut definitions = BTreeSet::new();
    match &instruction.kind {
        Kind::Folded(Folded::Constant(destination, _)) => {
            write(destination, &mut uses, &mut definitions)
        }
        Kind::Model(kind) => match kind {
            InstructionKind::Declare(symbol, _) => {
                definitions.insert(*symbol);
            }
            InstructionKind::Initialize(symbol, _, value) => {
                definitions.insert(*symbol);
                reads(value, &mut uses);
            }
            InstructionKind::Copy(destination, value) => {
                write(destination, &mut uses, &mut definitions);
                reads(value, &mut uses);
            }
            InstructionKind::Call {
                destination,
                arguments,
                ..
            } => {
                write(destination, &mut uses, &mut definitions);
                for value in arguments {
                    reads(value, &mut uses);
                }
            }
            InstructionKind::Branch(value, _) => reads(value, &mut uses),
            InstructionKind::Return if *result_type != Type::Unit => {
                uses.insert(RETURN);
            }
            _ => {}
        },
    }
    (uses, definitions)
}

fn eliminate(
    mut code: Vec<Instruction>,
    cfg: &ControlFlow,
    locals: &BTreeMap<Symbol, Type>,
    result: &Type,
) -> (Vec<Instruction>, Vec<usize>) {
    let dependencies: Vec<_> = code
        .iter()
        .map(|instruction| uses_and_definitions(instruction, result))
        .collect();
    let mut incoming: BTreeMap<usize, BTreeSet<Symbol>> = cfg
        .blocks
        .keys()
        .map(|start| (*start, BTreeSet::new()))
        .collect();
    loop {
        let mut changed = false;
        for block in cfg.blocks.values().rev() {
            let mut live: BTreeSet<_> = block
                .successors
                .iter()
                .flat_map(|successor| incoming[successor].iter().copied())
                .collect();
            for (uses, definitions) in dependencies[block.start..block.end].iter().rev() {
                live.retain(|symbol| !definitions.contains(symbol));
                live.extend(uses);
            }
            if incoming[&block.start] != live {
                incoming.insert(block.start, live);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut keep = vec![true; code.len()];
    for block in cfg.blocks.values() {
        let mut live: BTreeSet<_> = block
            .successors
            .iter()
            .flat_map(|successor| incoming[successor].iter().copied())
            .collect();
        for index in (block.start..block.end).rev() {
            let (uses, definitions) = &dependencies[index];
            if matches!(code[index].kind, Kind::Folded(_))
                && definitions
                    .iter()
                    .all(|symbol| locals.contains_key(symbol) && !live.contains(symbol))
            {
                keep[index] = false;
                continue;
            }
            live.retain(|symbol| !definitions.contains(symbol));
            live.extend(uses);
        }
    }
    let needed: BTreeSet<_> = dependencies
        .iter()
        .zip(&code)
        .zip(&keep)
        .filter(|((_, instruction), keep)| {
            **keep && !matches!(instruction.kind, Kind::Model(InstructionKind::Declare(..)))
        })
        .flat_map(|(((uses, definitions), _), _)| uses.union(definitions).copied())
        .collect();
    for (index, instruction) in code.iter().enumerate() {
        match instruction.kind {
            Kind::Model(InstructionKind::Declare(symbol, _)) if !needed.contains(&symbol) => {
                keep[index] = false
            }
            Kind::Model(InstructionKind::Monomorphize(..)) => keep[index] = false,
            _ => {}
        }
    }
    let mut offsets = Vec::with_capacity(code.len() + 1);
    let mut next = 0;
    for retained in &keep {
        offsets.push(next);
        next += usize::from(*retained);
    }
    offsets.push(next);
    for instruction in &mut code {
        if let Kind::Model(InstructionKind::Branch(_, target) | InstructionKind::Jump(target)) =
            &mut instruction.kind
        {
            *target = offsets[*target];
        }
    }
    let retained = code
        .into_iter()
        .zip(keep)
        .filter_map(|(instruction, retained)| retained.then_some(instruction))
        .collect();
    (retained, offsets)
}
