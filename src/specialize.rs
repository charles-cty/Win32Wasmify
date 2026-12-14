//! Bounded partial evaluation of model functions into a typed expression DAG.
//!
//! All dynamic branches are retained. Integer bounds justify each finite Zig
//! integer type. An unproved precondition or exhausted budget rejects this
//! specialization so that callers can select residual model execution.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use num_bigint::BigInt;
use num_traits::{One, Signed, ToPrimitive, Zero};
use serde::Serialize;

use crate::effects::Analysis;
use crate::execute::Machine;
use crate::model::{
    Expression, InstructionKind, Location, Operation, Program, RETURN, Symbol, Type,
};
use crate::primitive::Primitive;
use crate::value::{Bits, Value};
use crate::zig::{self, Expression as Z};

type NodeId = usize;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ScalarKind {
    Bool,
    Integer,
    Bits(u32),
}

use crate::abstract_domain::{self, Bounds};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Binary {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    And,
    Or,
    Xor,
    Equal,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    BoolAnd,
    BoolOr,
    ShiftLeft,
    ShiftRight,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Term {
    Input(usize),
    Constant(BigInt),
    Binary(Binary, NodeId, NodeId),
    BoolNot(NodeId),
    BitsNot(NodeId),
    Unsigned(NodeId),
    Signed(NodeId),
    ToBits(NodeId, u32),
    Slice(NodeId, u32, u32),
    Select(NodeId, NodeId, NodeId),
    Lookup(NodeId, Vec<NodeId>),
}

#[derive(Clone, Debug)]
struct Node {
    #[cfg(feature = "known-bits")]
    facts: crate::facts::Bits,
    kind: ScalarKind,
    bounds: Bounds,
    term: Term,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Abstract {
    // An input precondition sends this path back to the original model.
    Excluded,
    Scalar(NodeId),
    Unit,
    String(String),
    Choice(NodeId, Box<Abstract>, Box<Abstract>),
    Struct(Symbol, Vec<(Symbol, Abstract)>),
    Enum(Symbol, Symbol),
    Union(Symbol, Symbol, Box<Abstract>),
    Vector(Vec<Abstract>),
    List(Vec<Abstract>),
    Reference(Symbol),
    Uninitialized(TypeKey),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TypeKey(String);

#[derive(Clone, Debug, Serialize)]
pub struct Port {
    pub name: String,
    pub path: Vec<String>,
    pub bits: u32,
    pub signed: bool,
    pub boolean: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Manifest {
    pub model_function: String,
    pub static_parameters: BTreeMap<usize, serde_json::Value>,
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    pub residual_nodes: usize,
    pub model_steps: u64,
    pub ordered_effects: usize,
}

pub struct Generated {
    pub module: zig::Module,
    pub manifest: Manifest,
}

#[derive(Clone, Debug)]
pub enum Argument {
    Dynamic,
    Known(Value),
}

#[derive(Clone, Copy)]
pub struct Budget {
    pub model_steps: u64,
    pub nodes: usize,
    pub frames: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            model_steps: 1_000_000,
            nodes: 100_000,
            frames: 128,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SpecializationError(pub String);
impl fmt::Display for SpecializationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for SpecializationError {}
type Result<T> = std::result::Result<T, SpecializationError>;
fn unsupported(message: impl Into<String>) -> SpecializationError {
    SpecializationError(message.into())
}

pub fn function(program: &Program, name: &str, budget: Budget) -> Result<Generated> {
    function_with_arguments(program, name, None, budget)
}

/// Lower a proved finite computation at the original typed model ABI.
pub(crate) fn lower_function<'a>(
    program: &'a Program,
    symbol: Symbol,
    analysis: &Analysis,
    reference: &mut Machine<'a>,
    budget: Budget,
    used_steps: &mut u64,
) -> Result<Vec<zig::Statement>> {
    if budget.model_steps == 0 {
        return Err(unsupported("specialization budget exhausted"));
    }
    let mut compiler = Compiler::new(program, reference, budget);
    compiler.analysis = Some(analysis);
    let result = compiler.entry(analysis, symbol, None);
    *used_steps += compiler.steps;
    let (value, _) = result?;
    let function = &program.functions[&symbol];
    let mut outputs = Vec::new();
    compiler.flatten(value.clone(), vec![], &mut outputs)?;
    let mut needed = BTreeSet::new();
    for &node in &compiler.effect_roots {
        compiler.dependencies(node, &mut needed);
    }
    for (_, node) in outputs {
        compiler.dependencies(node, &mut needed);
    }
    let mut body = vec![zig::Statement::Discard(Z::AddressOf(Box::new(
        Z::Identifier("ctx".into()),
    )))];
    for (parameter, _) in &function.parameters {
        body.push(zig::Statement::Discard(Z::AddressOf(Box::new(
            Z::Identifier(format!("a{}", parameter.0)),
        ))));
    }
    for (port, node) in &compiler.inputs {
        if port.path.is_empty() || !needed.contains(node) {
            continue;
        }
        let index: usize = port.path[0]
            .strip_prefix("parameter_")
            .ok_or_else(|| unsupported("invalid input path"))?
            .parse()
            .map_err(|_| unsupported("invalid parameter index"))?;
        let (symbol, mut ty) = (function.parameters[index].0, &function.parameters[index].1);
        let mut source = Z::Identifier(format!("a{}", symbol.0));
        for component in &port.path[1..] {
            let Type::Struct(record) = ty else {
                return Err(unsupported("input path crosses a non-record"));
            };
            let (field, child) = program.structs[record]
                .iter()
                .find(|(field, _)| program.decoded_name(*field) == *component)
                .ok_or_else(|| unsupported("input field is absent"))?;
            source = Z::Member(Box::new(source), format!("m{}", field.0));
            ty = child;
        }
        let representation = compiler.representation(*node);
        body.push(zig::Statement::Constant {
            name: port.name.clone(),
            ty: representation.clone(),
            value: if representation == zig::Type::Bool {
                source
            } else {
                source.cast(representation)
            },
        });
    }
    // The frontier records which nodes existed at each effect. Evaluate
    // those dependencies first, including effects whose results are dead.
    let mut events = std::mem::take(&mut compiler.events).into_iter().peekable();
    for node in &needed {
        while events.peek().is_some_and(|(at, _)| at <= node) {
            body.push(events.next().unwrap().1);
        }
        if !matches!(
            compiler.nodes[*node].term,
            Term::Input(_) | Term::Constant(_)
        ) {
            body.push(zig::Statement::Constant {
                name: format!("n{node}"),
                ty: compiler.representation(*node),
                value: compiler.zig_expression(*node),
            });
        }
    }
    body.extend(events.map(|(_, statement)| statement));
    if function.result == Type::Unit {
        body.push(zig::Statement::ReturnVoid);
    } else {
        body.push(zig::Statement::Return(
            compiler.typed_result(&value, &function.result)?,
        ));
    }
    Ok(body)
}

pub fn function_with_arguments(
    program: &Program,
    name: &str,
    arguments: Option<&[Argument]>,
    budget: Budget,
) -> Result<Generated> {
    fn exported_type(ty: zig::Type) -> zig::Type {
        match ty {
            zig::Type::Unsigned(width) => zig::Type::Unsigned(width.max(8).next_power_of_two()),
            zig::Type::Signed(width) => zig::Type::Signed(width.max(8).next_power_of_two()),
            ty => ty,
        }
    }
    let symbol = program
        .find(name)
        .ok_or_else(|| unsupported(format!("model function {name} is absent")))?;
    let analysis = Analysis::compute(program);
    let mut reference = Machine::new(program).map_err(|error| unsupported(error.to_string()))?;
    let mut compiler = Compiler::new(program, &mut reference, budget);
    let (value, static_parameters) = compiler.entry(&analysis, symbol, arguments)?;
    let mut outputs = Vec::new();
    compiler.flatten(value, vec![], &mut outputs)?;
    let mut module = zig::Module::default();
    let parameters: Vec<_> = compiler
        .inputs
        .iter()
        .map(|(port, id)| {
            (
                port.name.clone(),
                exported_type(compiler.representation(*id)),
            )
        })
        .collect();
    let mut ports = Vec::new();
    for (index, (path, id)) in outputs.into_iter().enumerate() {
        let ty = exported_type(compiler.representation(id));
        let port = port(format!("result_{index}"), path, &ty);
        if port.bits > 64 {
            return Err(unsupported(
                "export of a scalar wider than 64 bits requires a memory result ABI",
            ));
        }
        let mut needed = BTreeSet::new();
        compiler.dependencies(id, &mut needed);
        let mut body = Vec::new();
        for (input, input_id) in &compiler.inputs {
            if !needed.contains(input_id) {
                body.push(zig::Statement::Discard(Z::Identifier(input.name.clone())));
            }
        }
        for needed_id in &needed {
            if matches!(
                compiler.nodes[*needed_id].term,
                Term::Input(_) | Term::Constant(_)
            ) {
                continue;
            }
            body.push(zig::Statement::Constant {
                name: format!("n{needed_id}"),
                ty: compiler.representation(*needed_id),
                value: compiler.zig_expression(*needed_id),
            });
        }
        body.push(zig::Statement::Return(compiler.zig_reference(id)));
        module.functions.push(zig::Function {
            name: port.name.clone(),
            exported: true,
            c_calling_convention: false,
            parameters: parameters.clone(),
            result: ty,
            body,
        });
        ports.push(port);
    }
    Ok(Generated {
        module,
        manifest: Manifest {
            model_function: name.into(),
            static_parameters,
            inputs: compiler.inputs.into_iter().map(|(port, _)| port).collect(),
            outputs: ports,
            residual_nodes: compiler.nodes.len(),
            model_steps: compiler.steps,
            ordered_effects: 0,
        },
    })
}

fn port(name: String, path: Vec<String>, ty: &zig::Type) -> Port {
    let (bits, signed, boolean) = match ty {
        zig::Type::Bool => (1, false, true),
        zig::Type::Signed(bits) => (*bits, true, false),
        zig::Type::Unsigned(bits) => (*bits, false, false),
        _ => unreachable!("specialization ports have scalar types"),
    };
    Port {
        name,
        path,
        bits,
        signed,
        boolean,
    }
}

fn state_field(symbol: Symbol) -> Z {
    let state = Z::Member(Box::new(Z::Identifier("ctx".into())), "state".into());
    Z::Member(Box::new(state), format!("g{}", symbol.0))
}

fn runtime_call(name: &str, arguments: Vec<Z>) -> Z {
    let function = Z::Member(Box::new(Z::Identifier("rt".into())), name.into());
    Z::Call(Box::new(function), arguments)
}

struct Cached {
    value: Abstract,
    cost: u64,
}

struct Compiler<'a, 'r> {
    program: &'a Program,
    reference: &'r mut Machine<'a>,
    analysis: Option<&'r Analysis>,
    events: Vec<(usize, zig::Statement)>,
    effect_roots: Vec<NodeId>,
    forks: usize,
    nodes: Vec<Node>,
    interned: HashMap<(ScalarKind, Term), NodeId>,
    cache: HashMap<(Symbol, Vec<Abstract>), Cached>,
    inputs: Vec<(Port, NodeId)>,
    budget: Budget,
    steps: u64,
    cost: u64,
    depth: usize,
    excluded: bool,
}

#[derive(Clone)]
struct Frame {
    variables: HashMap<Symbol, Abstract>,
    types: HashMap<Symbol, Type>,
    assumptions: BTreeMap<NodeId, bool>,
    pc: usize,
}

impl<'a, 'r> Compiler<'a, 'r> {
    fn typed_result(&self, value: &Abstract, ty: &Type) -> Result<Z> {
        let context = || Z::Identifier("ctx".into());
        let runtime = |name: &str, args| {
            Z::Try(Box::new(Z::Call(
                Box::new(Z::Member(Box::new(Z::Identifier("rt".into())), name.into())),
                args,
            )))
        };
        Ok(match (value, ty) {
            (Abstract::Scalar(node), Type::Integer) => {
                if let Some(value) = self.known(*node) {
                    crate::direct::integer_constant(value)
                } else {
                    runtime(
                        "coerce",
                        vec![
                            Z::Type(crate::direct::typed(ty)),
                            context(),
                            self.zig_reference(*node),
                        ],
                    )
                }
            }
            (Abstract::Scalar(node), Type::DynamicBits) => {
                let ScalarKind::Bits(width) = self.nodes[*node].kind else {
                    return Err(unsupported("dynamic bitvector result lacks a known width"));
                };
                runtime(
                    "makeBits",
                    vec![
                        context(),
                        Z::Integer(width.into()),
                        runtime(
                            "coerce",
                            vec![
                                Z::Type(crate::direct::typed(&Type::Integer)),
                                context(),
                                self.zig_reference(*node),
                            ],
                        ),
                    ],
                )
            }
            (Abstract::Scalar(node), Type::Bits(_) | Type::MachineInteger) => {
                self.zig_reference(*node).cast(crate::direct::typed(ty))
            }
            (Abstract::Scalar(node), Type::Bool) => self.zig_reference(*node),
            (Abstract::Struct(_, fields), Type::Struct(record)) => Z::Struct(
                self.program.structs[record]
                    .iter()
                    .map(|(symbol, child_type)| {
                        let child = &fields
                            .iter()
                            .find(|(field, _)| field == symbol)
                            .ok_or_else(|| unsupported("missing result field"))?
                            .1;
                        Ok((
                            format!("m{}", symbol.0),
                            self.typed_result(child, child_type)?,
                        ))
                    })
                    .collect::<Result<_>>()?,
            )
            .as_type(crate::direct::typed(ty)),
            (Abstract::Enum(_, member), Type::Enum(_)) => {
                Z::EnumLiteral(self.program.decoded_name(*member))
            }
            (Abstract::Union(union, constructor, payload), Type::Union(_)) => {
                let child = &self.program.unions[union]
                    .iter()
                    .find(|(field, _)| field == constructor)
                    .ok_or_else(|| unsupported("missing union constructor"))?
                    .1;
                Z::Struct(vec![(
                    format!("c{}", constructor.0),
                    self.typed_result(payload, child)?,
                )])
                .as_type(crate::direct::typed(ty))
            }
            (Abstract::String(value), Type::String) => Z::String(value.clone()),
            (Abstract::Unit, Type::Unit) => {
                Z::Member(Box::new(Z::Identifier("rt".into())), "unit".into())
            }
            _ => return Err(unsupported("result requires general typed model lowering")),
        })
    }
    fn new(program: &'a Program, reference: &'r mut Machine<'a>, budget: Budget) -> Self {
        Self {
            program,
            reference,
            analysis: None,
            events: Vec::new(),
            effect_roots: Vec::new(),
            forks: 0,
            nodes: vec![],
            interned: HashMap::new(),
            cache: HashMap::new(),
            inputs: vec![],
            budget,
            steps: 0,
            cost: 0,
            depth: 0,
            excluded: false,
        }
    }

    fn entry(
        &mut self,
        analysis: &Analysis,
        symbol: Symbol,
        arguments: Option<&[Argument]>,
    ) -> Result<(Abstract, BTreeMap<usize, serde_json::Value>)> {
        let effect = analysis
            .effects
            .get(&symbol)
            .ok_or_else(|| unsupported("missing effect summary"))?;
        if (self.analysis.is_none()
            && (!effect.reads_state.is_empty()
                || !effect.writes_state.is_empty()
                || effect.reads_memory
                || effect.writes_memory
                || effect.announces_write))
            || effect.takes_state_reference
            || effect.emits_event
            || effect.chooses_undefined
            || effect.may_raise
            || !effect.unknown.is_empty()
        {
            return Err(unsupported(
                "function effects require general typed lowering",
            ));
        }
        let parameters = &self
            .program
            .signatures
            .get(&symbol)
            .ok_or_else(|| unsupported("missing model signature"))?
            .parameters;
        if arguments.is_some_and(|arguments| arguments.len() != parameters.len()) {
            return Err(unsupported(
                "specialization argument count does not match the model signature",
            ));
        }
        let mut static_parameters = BTreeMap::new();
        let mut values = Vec::new();
        for (index, ty) in parameters.iter().enumerate() {
            values.push(match arguments.map(|arguments| &arguments[index]) {
                Some(Argument::Known(value)) => {
                    let value = value
                        .clone()
                        .coerce(ty, self.program)
                        .map_err(|error| unsupported(error.to_string()))?;
                    static_parameters.insert(index, value.to_json(self.program));
                    self.abstract_value(value)?
                }
                Some(Argument::Dynamic) | None => {
                    self.input(ty, vec![format!("parameter_{index}")])?
                }
            });
        }
        Ok((self.call(symbol, values)?, static_parameters))
    }

    #[cfg(feature = "known-bits")]
    fn infer(&self, kind: &ScalarKind, term: &Term, bounds: &Bounds) -> crate::facts::Bits {
        use crate::facts::{Bits, mask};
        let width = match kind {
            ScalarKind::Bits(w @ 1..=64) => *w,
            ScalarKind::Bool => 1,
            _ => return Bits::default(),
        };
        if bounds.low == bounds.high {
            return bounds
                .low
                .to_u64()
                .map(|v| Bits::constant(width, v))
                .unwrap_or_default();
        }
        let get = |i: usize| &self.nodes[i].facts;
        let same = |i: usize| self.nodes[i].kind == *kind;
        match *term {
            Term::Binary(Binary::Equal, a, b)
                if self.nodes[a].kind == self.nodes[b].kind && get(a).disjoint(get(b)) =>
            {
                Bits::constant(1, 0)
            }
            Term::Binary(op, a, b) if same(a) && same(b) => match op {
                Binary::And => get(a).and(get(b)),
                Binary::Or => get(a).or(get(b)),
                Binary::Xor => get(a).xor(get(b)),
                _ => Bits::default(),
            },
            Term::BitsNot(a) if same(a) => get(a).not(),
            Term::Select(_, a, b) if same(a) && same(b) => get(a).join(get(b)),
            Term::Slice(a, lo, _) => get(a).slice(lo, width),
            Term::ToBits(a, _) => {
                let mut bits = get(a).slice(0, width);
                if let ScalarKind::Bits(w @ 1..=64) = self.nodes[a].kind {
                    bits.zero |= mask(width) & !mask(w);
                }
                bits
            }
            _ => Bits::default(),
        }
    }

    fn node(&mut self, kind: ScalarKind, bounds: Bounds, term: Term) -> Result<NodeId> {
        #[cfg(feature = "known-bits")]
        let facts = self.infer(&kind, &term, &bounds);
        #[cfg(feature = "known-bits")]
        let bounds = match kind {
            ScalarKind::Bits(w @ 1..=64) if facts.zero | facts.one == crate::facts::mask(w) => {
                Bounds::point(facts.one.into())
            }
            ScalarKind::Bool if facts.zero | facts.one == 1 => Bounds::point(facts.one.into()),
            _ => bounds,
        };
        let term = if bounds.low == bounds.high {
            Term::Constant(bounds.low.clone())
        } else {
            term
        };
        let key = (kind.clone(), term.clone());
        if let Some(id) = self.interned.get(&key) {
            return Ok(*id);
        }
        if self.nodes.len() >= self.budget.nodes {
            return Err(unsupported("specialization expression budget exhausted"));
        }
        if bounds.low > bounds.high {
            return Err(unsupported("invalid interval in partial evaluator"));
        }
        let ty = bounds.representation();
        let bits = match ty {
            zig::Type::Signed(width) | zig::Type::Unsigned(width) => width,
            _ => 1,
        };
        if bits > 65535 {
            return Err(unsupported(
                "proved integer range exceeds Zig's integer width limit",
            ));
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            kind,
            bounds,
            term,
            #[cfg(feature = "known-bits")]
            facts,
        });
        self.interned.insert(key, id);
        Ok(id)
    }

    fn constant(&mut self, kind: ScalarKind, value: BigInt) -> Result<Abstract> {
        Ok(Abstract::Scalar(self.node(
            kind,
            Bounds::point(value.clone()),
            Term::Constant(value),
        )?))
    }

    fn input(&mut self, ty: &Type, path: Vec<String>) -> Result<Abstract> {
        let (kind, bounds) = match ty {
            Type::Bits(width) if *width <= 64 => {
                (ScalarKind::Bits(*width), Bounds::unsigned(*width))
            }
            Type::Bool => (ScalarKind::Bool, Bounds::unsigned(1)),
            Type::MachineInteger => (ScalarKind::Integer, Bounds::signed(64)),
            Type::Struct(id) => {
                let mut fields = Vec::new();
                for (field, ty) in &self.program.structs[id] {
                    let mut child_path = path.clone();
                    child_path.push(self.program.decoded_name(*field));
                    fields.push((*field, self.input(ty, child_path)?));
                }
                return Ok(Abstract::Struct(*id, fields));
            }
            Type::Unit => return Ok(Abstract::Unit),
            _ => {
                return Err(unsupported(format!(
                    "entry parameter needs a finite scalar shape: {ty:?}"
                )));
            }
        };
        let index = self.inputs.len();
        let id = self.node(kind, bounds, Term::Input(index))?;
        let ty = self.representation(id);
        self.inputs
            .push((port(format!("arg_{index}"), path, &ty), id));
        Ok(Abstract::Scalar(id))
    }

    fn call(&mut self, symbol: Symbol, args: Vec<Abstract>) -> Result<Abstract> {
        let key = (symbol, args.clone());
        let independent = self.independent(symbol);
        if let Some(value) = self.cache.get(&key).filter(|_| independent) {
            self.cost = self
                .cost
                .checked_add(value.cost)
                .ok_or_else(|| unsupported("residual model cost exceeds u64"))?;
            return Ok(value.value.clone());
        }
        if self.depth >= self.budget.frames {
            return Err(unsupported("specialization model frame budget exhausted"));
        }
        self.depth += 1;
        let start = self.cost;
        let result = self.call_inner(symbol, &args);
        self.depth -= 1;
        let result = result.map_err(|error| {
            unsupported(format!("{}: {error}", self.program.decoded_name(symbol)))
        })?;
        if independent && !self.excluded {
            self.cache.insert(
                key,
                Cached {
                    value: result.clone(),
                    cost: self.cost - start,
                },
            );
        }
        Ok(result)
    }

    fn independent(&self, symbol: Symbol) -> bool {
        self.analysis.is_none_or(|analysis| {
            analysis
                .effects
                .get(&symbol)
                .is_some_and(abstract_domain::constant_effects)
        })
    }

    fn call_inner(&mut self, symbol: Symbol, args: &[Abstract]) -> Result<Abstract> {
        if let Some(arguments) = args
            .iter()
            .map(|arg| self.concrete(arg))
            .collect::<Option<Vec<_>>>()
        {
            if self.program.signatures.contains_key(&symbol) && self.independent(symbol) {
                let before = self.reference.instructions_executed;
                self.reference.limits.instructions =
                    self.budget.model_steps.saturating_sub(self.steps);
                self.reference.limits.bit_width = 65535;
                self.reference.limits.frames = self.budget.frames;
                let value = abstract_domain::call(
                    self.reference,
                    symbol,
                    arguments,
                    &self.program.signatures[&symbol].result,
                );
                self.steps += self.reference.instructions_executed - before;
                self.cost = self
                    .cost
                    .checked_add(self.reference.instructions_executed - before)
                    .ok_or_else(|| unsupported("residual model cost exceeds u64"))?;
                if self.steps > self.budget.model_steps {
                    return Err(unsupported("specialization model step budget exhausted"));
                }
                return self.abstract_value(value.map_err(|error| unsupported(error.to_string()))?);
            }
        }
        if let Some(function) = self.program.functions.get(&symbol) {
            if args.len() != function.parameters.len() {
                return Err(unsupported("model function arity mismatch"));
            }
            let mut frame = Frame {
                variables: HashMap::new(),
                types: function.parameters.iter().cloned().collect(),
                assumptions: BTreeMap::new(),
                pc: 0,
            };
            frame.types.insert(RETURN, function.result.clone());
            for ((id, ty), argument) in function.parameters.iter().zip(args) {
                let value = self.coerce(argument.clone(), ty)?;
                frame.variables.insert(*id, value);
            }
            let value = self.path(symbol, frame)?;
            return self.coerce(value, &function.result);
        }
        for (ty, constructors) in &self.program.unions {
            if let Some((_, payload)) = constructors
                .iter()
                .find(|(constructor, _)| *constructor == symbol)
            {
                if args.len() != 1 {
                    return Err(unsupported("constructor arity mismatch"));
                }
                return Ok(Abstract::Union(
                    *ty,
                    symbol,
                    Box::new(self.coerce(args[0].clone(), payload)?),
                ));
            }
        }
        let external = self.program.externals.get(&symbol);
        if external.is_some_and(|external| external.abstract_) {
            return Err(unsupported(
                "abstract external has no executable definition",
            ));
        }
        let name = external
            .map(|external| external.primitive.as_str())
            .unwrap_or_else(|| self.program.name(symbol));
        let primitive = Primitive::resolve(name)
            .ok_or_else(|| unsupported(format!("residual external {name}")))?;
        self.primitive(
            primitive,
            args,
            external.map(|external| &external.signature.result),
        )
    }

    fn path(&mut self, function: Symbol, mut frame: Frame) -> Result<Abstract> {
        let body = &self.program.functions[&function].body;
        loop {
            if self.excluded {
                return Ok(Abstract::Excluded);
            }
            self.steps += 1;
            self.cost = self
                .cost
                .checked_add(1)
                .ok_or_else(|| unsupported("residual model cost exceeds u64"))?;
            if self.steps > self.budget.model_steps {
                return Err(unsupported("specialization model step budget exhausted"));
            }
            let instruction = body
                .get(frame.pc)
                .ok_or_else(|| unsupported("model path fell past its function"))?;
            match &instruction.kind {
                InstructionKind::Declare(id, ty) => {
                    frame.types.insert(*id, ty.clone());
                    frame
                        .variables
                        .insert(*id, Abstract::Uninitialized(TypeKey(format!("{ty:?}"))));
                }
                InstructionKind::Initialize(id, ty, expression) => {
                    let value = self.expression(&frame, expression)?;
                    frame.types.insert(*id, ty.clone());
                    frame.variables.insert(*id, self.coerce(value, ty)?);
                }
                InstructionKind::Copy(destination, expression) => {
                    let value = self.expression(&frame, expression)?;
                    self.assign(&mut frame, destination, value)?;
                }
                InstructionKind::Call {
                    destination,
                    function,
                    arguments,
                    ..
                } => {
                    let arguments = arguments
                        .iter()
                        .map(|argument| self.expression(&frame, argument))
                        .collect::<Result<Vec<_>>>()?;
                    let value = if Primitive::resolve(self.program.name(*function))
                        == Some(Primitive::VectorInitialize)
                    {
                        let Location::Variable(local) = destination else {
                            return Err(unsupported(
                                "vector initialization destination needs a local type",
                            ));
                        };
                        let ty = frame
                            .types
                            .get(local)
                            .ok_or_else(|| unsupported("untyped vector initialization"))?;
                        self.primitive(Primitive::VectorInitialize, &arguments, Some(ty))?
                    } else {
                        self.call(*function, arguments)?
                    };
                    if self.excluded {
                        return Ok(Abstract::Excluded);
                    }
                    self.assign(&mut frame, destination, value)?;
                }
                InstructionKind::Branch(condition, target) => {
                    let condition = self.expression(&frame, condition)?;
                    let id = self.scalar(&condition)?;
                    if self.nodes[id].kind != ScalarKind::Bool {
                        return Err(unsupported("branch condition is not Boolean"));
                    }
                    if let Some(value) = self.truth(id, &frame.assumptions) {
                        if value {
                            frame.pc = *target;
                            continue;
                        }
                    } else {
                        if self.depth >= self.budget.frames {
                            return Err(unsupported("specialization path depth budget exhausted"));
                        }
                        let mut taken = frame.clone();
                        taken.pc = *target;
                        frame.pc += 1;
                        self.assume(id, true, &mut taken.assumptions);
                        self.assume(id, false, &mut frame.assumptions);
                        self.depth += 1;
                        self.forks += 1;
                        let paths: Result<_> = (|| {
                            let left = self.path(function, taken)?;
                            let right = self.path(function, frame)?;
                            Ok((left, right))
                        })();
                        self.depth -= 1;
                        self.forks -= 1;
                        let (when_true, when_false) = paths?;
                        return self.select(id, when_true, when_false);
                    }
                }
                InstructionKind::Jump(target) => {
                    frame.pc = *target;
                    continue;
                }
                InstructionKind::Return => {
                    return frame
                        .variables
                        .get(&RETURN)
                        .cloned()
                        .or_else(|| {
                            (self.program.functions[&function].result == Type::Unit)
                                .then_some(Abstract::Unit)
                        })
                        .ok_or_else(|| unsupported("uninitialized model return value"));
                }
                InstructionKind::Arbitrary => {
                    return Err(unsupported(
                        "arbitrary model result requires compiled execution",
                    ));
                }
                InstructionKind::Exit(_) => {
                    return Err(unsupported("a dynamic path can exit the model"));
                }
                InstructionKind::Monomorphize(..) => {}
            }
            frame.pc += 1;
        }
    }

    fn expression(&mut self, frame: &Frame, expression: &Expression) -> Result<Abstract> {
        match expression {
            Expression::Constant(_, value) => self.abstract_value(value.clone()),
            Expression::Read(id) => {
                if let Some(value) = frame.variables.get(id) {
                    return Ok(self.refine(value.clone(), &frame.assumptions));
                }
                if let Some(ty) = self.reference.global_type(*id).cloned() {
                    return self.effect_input(&ty, state_field(*id));
                }
                for (ty, members) in &self.program.enums {
                    if members.contains(id) {
                        return Ok(Abstract::Enum(*ty, *id));
                    }
                }
                Err(unsupported(format!(
                    "unbound residual variable {}",
                    self.program.name(*id)
                )))
            }
            Expression::ConstructorMismatch(constructor, value) => {
                let value = self.expression(frame, value)?;
                self.constructor_mismatch(*constructor, value)
            }
            Expression::Unwrap(constructor, value) => {
                let value = self.expression(frame, value)?;
                self.unwrap(*constructor, value)
            }
            Expression::Bool(value) => self.constant(ScalarKind::Bool, u32::from(*value).into()),
            Expression::Bits { width, value } => {
                self.constant(ScalarKind::Bits(*width), (*value).into())
            }
            Expression::Integer(value) => self.constant(ScalarKind::Integer, value.clone()),
            Expression::String(value) => Ok(Abstract::String(value.clone())),
            Expression::Unit => Ok(Abstract::Unit),
            Expression::Struct(ty, fields) => Ok(Abstract::Struct(
                *ty,
                fields
                    .iter()
                    .map(|(field, value)| Ok((*field, self.expression(frame, value)?)))
                    .collect::<Result<_>>()?,
            )),
            Expression::Field(value, field) => {
                let Abstract::Struct(_, fields) = self.expression(frame, value)? else {
                    return Err(unsupported("residual field on a non-record"));
                };
                fields
                    .into_iter()
                    .find(|(id, _)| id == field)
                    .map(|(_, value)| value)
                    .ok_or_else(|| unsupported("missing residual record field"))
            }
            Expression::Operation(op, arguments) => {
                let arguments = arguments
                    .iter()
                    .map(|arg| self.expression(frame, arg))
                    .collect::<Result<Vec<_>>>()?;
                self.operation(*op, &arguments)
            }
            _ => Err(unsupported(
                "expression requires the generic semantic backend",
            )),
        }
    }

    fn assign(&mut self, frame: &mut Frame, destination: &Location, value: Abstract) -> Result<()> {
        let value = self.refine(value, &frame.assumptions);
        match destination {
            Location::Variable(id) if !frame.types.contains_key(id) => {
                let ty = self
                    .reference
                    .global_type(*id)
                    .ok_or_else(|| unsupported("untyped state write"))?;
                let value = self.coerce(value, ty)?;
                let node = self.scalar(&value)?;
                if !matches!(ty, Type::Bits(1..=64) | Type::Bool | Type::MachineInteger) {
                    return Err(unsupported("non-scalar state write"));
                }
                self.effect_roots.push(node);
                self.event(zig::Statement::Store {
                    target: state_field(*id),
                    value: self.typed_result(&value, ty)?,
                })?;
                self.event(zig::Statement::Evaluate(runtime_call(
                    "changed",
                    vec![Z::Identifier("ctx".into()), Z::String(format!("g{}", id.0))],
                )))?;
            }
            Location::Variable(id) => {
                let ty = frame
                    .types
                    .get(id)
                    .ok_or_else(|| unsupported("untyped residual destination"))?;
                let value = self.coerce(value, ty)?;
                frame.variables.insert(*id, value);
            }
            Location::Field(base, field) => {
                let Location::Variable(id) = base.as_ref() else {
                    return Err(unsupported(
                        "nested record assignment needs residual lowering",
                    ));
                };
                let ty = frame
                    .types
                    .get(id)
                    .ok_or_else(|| unsupported("untyped record"))?;
                let Type::Struct(record) = ty else {
                    return Err(unsupported("record assignment type mismatch"));
                };
                let mut fields = match frame.variables.get(id) {
                    Some(Abstract::Struct(_, fields)) => fields.clone(),
                    Some(Abstract::Uninitialized(_)) => self.program.structs[record]
                        .iter()
                        .map(|(id, ty)| (*id, Abstract::Uninitialized(TypeKey(format!("{ty:?}")))))
                        .collect(),
                    _ => return Err(unsupported("record assignment shape")),
                };
                let field_type = self.program.structs[record]
                    .iter()
                    .find(|(id, _)| id == field)
                    .ok_or_else(|| unsupported("unknown residual field"))?;
                let destination = fields
                    .iter_mut()
                    .find(|(id, _)| id == field)
                    .ok_or_else(|| unsupported("missing residual field"))?;
                destination.1 = self.coerce(value, &field_type.1)?;
                frame
                    .variables
                    .insert(*id, Abstract::Struct(*record, fields));
            }
            _ => return Err(unsupported("residual pointer assignment")),
        }
        Ok(())
    }

    fn coerce(&self, value: Abstract, ty: &Type) -> Result<Abstract> {
        if value == Abstract::Excluded {
            return Ok(value);
        }
        if let Abstract::Choice(condition, left, right) = value {
            return Ok(Abstract::Choice(
                condition,
                Box::new(self.coerce(*left, ty)?),
                Box::new(self.coerce(*right, ty)?),
            ));
        }
        match (&value, ty) {
            (Abstract::Scalar(id), Type::Integer)
                if self.nodes[*id].kind == ScalarKind::Integer =>
            {
                Ok(value)
            }
            (Abstract::Scalar(id), Type::MachineInteger)
                if self.nodes[*id].kind == ScalarKind::Integer =>
            {
                let bounds = &self.nodes[*id].bounds;
                if bounds.low < BigInt::from(i64::MIN) || bounds.high > BigInt::from(i64::MAX) {
                    return Err(unsupported("%i64 conversion range is not proved"));
                }
                Ok(value)
            }
            (Abstract::Scalar(id), Type::Bits(width))
                if self.nodes[*id].kind == ScalarKind::Bits(*width) =>
            {
                Ok(value)
            }
            (Abstract::Scalar(id), Type::DynamicBits)
                if matches!(self.nodes[*id].kind, ScalarKind::Bits(_)) =>
            {
                Ok(value)
            }
            (Abstract::Scalar(id), Type::Bool) if self.nodes[*id].kind == ScalarKind::Bool => {
                Ok(value)
            }
            (Abstract::Struct(source, _), Type::Struct(target)) if source == target => Ok(value),
            (Abstract::Struct(source, fields), Type::Struct(target)) => {
                let from = self
                    .program
                    .tuple_fields
                    .get(source)
                    .ok_or_else(|| unsupported("source record has no tuple metadata"))?;
                let to = self
                    .program
                    .tuple_fields
                    .get(target)
                    .ok_or_else(|| unsupported("target record has no tuple metadata"))?;
                if from.len() != to.len() {
                    return Err(unsupported("tuple coercion length mismatch"));
                }
                let converted = from
                    .iter()
                    .zip(to)
                    .map(|(from, to)| {
                        let value = fields
                            .iter()
                            .find(|(symbol, _)| symbol == from)
                            .ok_or_else(|| unsupported("missing tuple source field"))?;
                        let ty = &self.program.structs[target]
                            .iter()
                            .find(|(symbol, _)| symbol == to)
                            .ok_or_else(|| unsupported("missing tuple target field"))?
                            .1;
                        Ok((*to, self.coerce(value.1.clone(), ty)?))
                    })
                    .collect::<Result<_>>()?;
                Ok(Abstract::Struct(*target, converted))
            }
            (Abstract::Enum(source, _), Type::Enum(target)) if source == target => Ok(value),
            (Abstract::Union(source, _, _), Type::Union(target)) if source == target => Ok(value),
            (Abstract::Reference(_), Type::Reference(_)) => Ok(value),
            (Abstract::Vector(values), Type::Vector(element))
            | (Abstract::Vector(values), Type::FixedVector(_, element)) => {
                if let Type::FixedVector(length, _) = ty {
                    if *length as usize != values.len() {
                        return Err(unsupported("vector coercion length"));
                    }
                }
                Ok(Abstract::Vector(
                    values
                        .iter()
                        .cloned()
                        .map(|value| self.coerce(value, element))
                        .collect::<Result<_>>()?,
                ))
            }
            (Abstract::List(values), Type::List(element)) => Ok(Abstract::List(
                values
                    .iter()
                    .cloned()
                    .map(|value| self.coerce(value, element))
                    .collect::<Result<_>>()?,
            )),
            (Abstract::Uninitialized(source), ty) if *source == TypeKey(format!("{ty:?}")) => {
                Ok(value)
            }
            (Abstract::Unit, Type::Unit) | (Abstract::String(_), Type::String) => Ok(value),
            _ => Err(unsupported(format!(
                "residual coercion to {ty:?} is not justified"
            ))),
        }
    }

    fn scalar(&self, value: &Abstract) -> Result<NodeId> {
        if let Abstract::Scalar(id) = value {
            Ok(*id)
        } else {
            Err(unsupported("operation requires a scalar"))
        }
    }

    fn refine(&self, value: Abstract, assumptions: &BTreeMap<NodeId, bool>) -> Abstract {
        match value {
            Abstract::Choice(condition, left, right) => match self.truth(condition, assumptions) {
                Some(true) => self.refine(*left, assumptions),
                Some(false) => self.refine(*right, assumptions),
                None => Abstract::Choice(
                    condition,
                    Box::new(self.refine(*left, assumptions)),
                    Box::new(self.refine(*right, assumptions)),
                ),
            },
            Abstract::Struct(ty, fields) => Abstract::Struct(
                ty,
                fields
                    .into_iter()
                    .map(|(symbol, value)| (symbol, self.refine(value, assumptions)))
                    .collect(),
            ),
            Abstract::Union(ty, constructor, value) => {
                Abstract::Union(ty, constructor, Box::new(self.refine(*value, assumptions)))
            }
            Abstract::Vector(values) => Abstract::Vector(
                values
                    .into_iter()
                    .map(|value| self.refine(value, assumptions))
                    .collect(),
            ),
            Abstract::List(values) => Abstract::List(
                values
                    .into_iter()
                    .map(|value| self.refine(value, assumptions))
                    .collect(),
            ),
            value => value,
        }
    }

    fn constructor_mismatch(&mut self, constructor: Symbol, value: Abstract) -> Result<Abstract> {
        match value {
            Abstract::Union(_, actual, _) => {
                self.constant(ScalarKind::Bool, u32::from(actual != constructor).into())
            }
            Abstract::Choice(condition, left, right) => {
                let left = self.constructor_mismatch(constructor, *left)?;
                let right = self.constructor_mismatch(constructor, *right)?;
                self.select(condition, left, right)
            }
            _ => Err(unsupported("constructor test on non-union")),
        }
    }

    fn unwrap(&mut self, constructor: Symbol, value: Abstract) -> Result<Abstract> {
        match value {
            Abstract::Union(_, actual, payload) if actual == constructor => Ok(*payload),
            Abstract::Choice(condition, left, right) => {
                let left = self.unwrap(constructor, *left)?;
                let right = self.unwrap(constructor, *right)?;
                self.select(condition, left, right)
            }
            _ => Err(unsupported("union constructor mismatch")),
        }
    }
    fn known(&self, id: NodeId) -> Option<&BigInt> {
        let bounds = &self.nodes[id].bounds;
        (bounds.low == bounds.high).then_some(&bounds.low)
    }
    fn truth(&self, id: NodeId, assumptions: &BTreeMap<NodeId, bool>) -> Option<bool> {
        if let Some(value) = self.known(id) {
            return Some(!value.is_zero());
        }
        if let Some(value) = assumptions.get(&id) {
            return Some(*value);
        }
        match self.nodes[id].term {
            Term::Select(condition, left, right) => match self.truth(condition, assumptions) {
                Some(true) => self.truth(left, assumptions),
                Some(false) => self.truth(right, assumptions),
                None => {
                    let left = self.truth(left, assumptions)?;
                    (self.truth(right, assumptions)? == left).then_some(left)
                }
            },
            Term::BoolNot(input) => self.truth(input, assumptions).map(|value| !value),
            Term::Binary(Binary::Equal, left, right)
                if self.nodes[left].kind == ScalarKind::Bool =>
            {
                Some(self.truth(left, assumptions)? == self.truth(right, assumptions)?)
            }
            Term::Binary(Binary::BoolAnd, left, right) => {
                match (
                    self.truth(left, assumptions),
                    self.truth(right, assumptions),
                ) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                }
            }
            Term::Binary(Binary::BoolOr, left, right) => {
                match (
                    self.truth(left, assumptions),
                    self.truth(right, assumptions),
                ) {
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn assume(&self, id: NodeId, value: bool, assumptions: &mut BTreeMap<NodeId, bool>) {
        assumptions.insert(id, value);
        match self.nodes[id].term {
            Term::BoolNot(input) => self.assume(input, !value, assumptions),
            Term::Binary(Binary::Equal, left, right)
                if self.nodes[left].kind == ScalarKind::Bool =>
            {
                if let Some(known) = self.truth(left, assumptions) {
                    self.assume(right, known == value, assumptions);
                } else if let Some(known) = self.truth(right, assumptions) {
                    self.assume(left, known == value, assumptions);
                }
            }
            Term::Binary(Binary::BoolAnd, left, right) if value => {
                self.assume(left, true, assumptions);
                self.assume(right, true, assumptions);
            }
            Term::Binary(Binary::BoolOr, left, right) if !value => {
                self.assume(left, false, assumptions);
                self.assume(right, false, assumptions);
            }
            _ => {}
        }
    }
    fn number(&self, value: &Abstract) -> Result<u32> {
        self.known(self.scalar(value)?)
            .and_then(ToPrimitive::to_u32)
            .ok_or_else(|| unsupported("operation needs a known nonnegative width or index"))
    }

    fn abstract_value(&mut self, value: Value) -> Result<Abstract> {
        match value {
            Value::Integer(value) => self.constant(ScalarKind::Integer, value),
            Value::Bits(bits) => self.constant(ScalarKind::Bits(bits.width), bits.unsigned()),
            Value::Bool(value) => self.constant(ScalarKind::Bool, u32::from(value).into()),
            Value::Unit => Ok(Abstract::Unit),
            Value::String(value) => Ok(Abstract::String(value)),
            Value::Struct { ty, fields } => Ok(Abstract::Struct(
                ty,
                fields
                    .into_iter()
                    .map(|(field, value)| Ok((field, self.abstract_value(value)?)))
                    .collect::<Result<_>>()?,
            )),
            Value::Enum { ty, member } => Ok(Abstract::Enum(ty, member)),
            Value::Union {
                ty,
                constructor,
                payload,
            } => Ok(Abstract::Union(
                ty,
                constructor,
                Box::new(self.abstract_value(*payload)?),
            )),
            Value::Vector(values) => Ok(Abstract::Vector(
                values
                    .into_iter()
                    .map(|value| self.abstract_value(value))
                    .collect::<Result<_>>()?,
            )),
            Value::List(values) => Ok(Abstract::List(
                values
                    .into_iter()
                    .map(|value| self.abstract_value(value))
                    .collect::<Result<_>>()?,
            )),
            Value::Reference(symbol) => Ok(Abstract::Reference(symbol)),
            Value::Uninitialized(ty) => Ok(Abstract::Uninitialized(TypeKey(format!("{ty:?}")))),
        }
    }

    fn concrete(&self, value: &Abstract) -> Option<Value> {
        Some(match value {
            Abstract::Scalar(id) => {
                let value = self.known(*id)?.clone();
                match self.nodes[*id].kind {
                    ScalarKind::Bool => Value::Bool(!value.is_zero()),
                    ScalarKind::Integer => Value::Integer(value),
                    ScalarKind::Bits(width) => Value::Bits(Bits::from_integer(width, &value)),
                }
            }
            Abstract::Struct(ty, fields) => Value::Struct {
                ty: *ty,
                fields: fields
                    .iter()
                    .map(|(id, value)| Some((*id, self.concrete(value)?)))
                    .collect::<Option<_>>()?,
            },
            Abstract::Unit => Value::Unit,
            Abstract::String(value) => Value::String(value.clone()),
            Abstract::Enum(ty, member) => Value::Enum {
                ty: *ty,
                member: *member,
            },
            Abstract::Union(ty, constructor, payload) => Value::Union {
                ty: *ty,
                constructor: *constructor,
                payload: Box::new(self.concrete(payload)?),
            },
            Abstract::Vector(values) => Value::Vector(
                values
                    .iter()
                    .map(|value| self.concrete(value))
                    .collect::<Option<_>>()?,
            ),
            Abstract::List(values) => Value::List(
                values
                    .iter()
                    .map(|value| self.concrete(value))
                    .collect::<Option<_>>()?,
            ),
            Abstract::Reference(symbol) => Value::Reference(*symbol),
            Abstract::Uninitialized(_) | Abstract::Excluded | Abstract::Choice(..) => {
                return None;
            }
        })
    }

    fn select(&mut self, condition: NodeId, left: Abstract, right: Abstract) -> Result<Abstract> {
        if left == right {
            return Ok(left);
        }
        match (left, right) {
            (Abstract::Scalar(left), Abstract::Scalar(right)) => {
                let kind = self.nodes[left].kind.clone();
                if kind == ScalarKind::Bool {
                    if let (Some(left), Some(right)) = (self.known(left), self.known(right)) {
                        if left.is_one() && right.is_zero() {
                            return Ok(Abstract::Scalar(condition));
                        }
                        if left.is_zero() && right.is_one() {
                            return self.primitive(
                                Primitive::Not,
                                &[Abstract::Scalar(condition)],
                                None,
                            );
                        }
                    }
                }
                if kind != self.nodes[right].kind {
                    return Err(unsupported("branch result scalar shapes differ"));
                }
                let bounds = self.nodes[left].bounds.union(&self.nodes[right].bounds);
                Ok(Abstract::Scalar(self.node(
                    kind,
                    bounds,
                    Term::Select(condition, left, right),
                )?))
            }
            (Abstract::Struct(ty, left), Abstract::Struct(other, right)) if ty == other => {
                let right: BTreeMap<_, _> = right.into_iter().collect();
                let fields = left
                    .into_iter()
                    .map(|(id, value)| Ok((id, self.select(condition, value, right[&id].clone())?)))
                    .collect::<Result<_>>()?;
                Ok(Abstract::Struct(ty, fields))
            }
            _ => Err(unsupported("branch results need generic residual lowering")),
        }
    }

    fn binary(
        &mut self,
        op: Binary,
        left: &Abstract,
        right: &Abstract,
        kind: ScalarKind,
    ) -> Result<Abstract> {
        let left = self.scalar(left)?;
        let right = self.scalar(right)?;
        let (a, b) = (&self.nodes[left].bounds, &self.nodes[right].bounds);
        let bounds = match op {
            Binary::Add => Bounds {
                low: &a.low + &b.low,
                high: &a.high + &b.high,
            },
            Binary::Subtract => Bounds {
                low: &a.low - &b.high,
                high: &a.high - &b.low,
            },
            Binary::Multiply => {
                let values = [
                    &a.low * &b.low,
                    &a.low * &b.high,
                    &a.high * &b.low,
                    &a.high * &b.high,
                ];
                Bounds {
                    low: values.iter().min().unwrap().clone(),
                    high: values.iter().max().unwrap().clone(),
                }
            }
            Binary::Divide | Binary::Remainder => {
                let divisor = self.known(right).ok_or_else(|| {
                    unsupported("dynamic divisor needs a guarded residual operation")
                })?;
                if divisor.is_zero() {
                    return Err(unsupported("zero divisor on a specialization path"));
                }
                if op == Binary::Divide {
                    let x = &a.low / divisor;
                    let y = &a.high / divisor;
                    Bounds {
                        low: x.clone().min(y.clone()),
                        high: x.max(y),
                    }
                } else {
                    let max = divisor.abs() - BigInt::one();
                    Bounds {
                        low: if a.low.is_negative() {
                            -max.clone()
                        } else {
                            BigInt::zero()
                        },
                        high: if a.high.is_positive() {
                            max
                        } else {
                            BigInt::zero()
                        },
                    }
                }
            }
            Binary::And | Binary::Or | Binary::Xor => {
                if a.low.is_negative() || b.low.is_negative() {
                    return Err(unsupported(
                        "negative bitwise operands need generic integer lowering",
                    ));
                }
                Bounds::unsigned(a.high.bits().max(b.high.bits()) as u32)
            }
            Binary::Equal => {
                if left == right || (a.low == a.high && b.low == b.high && a.low == b.low) {
                    Bounds::point(1.into())
                } else if a.high < b.low || b.high < a.low {
                    Bounds::point(0.into())
                } else {
                    Bounds::unsigned(1)
                }
            }
            Binary::Less | Binary::LessEqual | Binary::Greater | Binary::GreaterEqual => {
                let (always, never) = match op {
                    Binary::Less => (a.high < b.low, a.low >= b.high),
                    Binary::LessEqual => (a.high <= b.low, a.low > b.high),
                    Binary::Greater => (a.low > b.high, a.high <= b.low),
                    _ => (a.low >= b.high, a.high < b.low),
                };
                if always {
                    Bounds::point(1.into())
                } else if never {
                    Bounds::point(0.into())
                } else {
                    Bounds::unsigned(1)
                }
            }
            Binary::BoolAnd | Binary::BoolOr => {
                if let (Some(left), Some(right)) = (self.known(left), self.known(right)) {
                    Bounds::point(
                        u32::from(if op == Binary::BoolAnd {
                            !left.is_zero() && !right.is_zero()
                        } else {
                            !left.is_zero() || !right.is_zero()
                        })
                        .into(),
                    )
                } else {
                    Bounds::unsigned(1)
                }
            }
            Binary::ShiftLeft | Binary::ShiftRight => {
                let amount = self
                    .known(right)
                    .and_then(ToPrimitive::to_u32)
                    .ok_or_else(|| unsupported("dynamic shift needs residual lowering"))?;
                if amount >= 65535 {
                    return Err(unsupported("shift exceeds specialization width budget"));
                }
                if op == Binary::ShiftLeft {
                    Bounds {
                        low: &a.low << amount,
                        high: &a.high << amount,
                    }
                } else {
                    Bounds {
                        low: &a.low >> amount,
                        high: &a.high >> amount,
                    }
                }
            }
        };
        Ok(Abstract::Scalar(self.node(
            kind,
            bounds,
            Term::Binary(op, left, right),
        )?))
    }

    fn lower_bits(&mut self, value: &Abstract, width: u32) -> Result<Abstract> {
        if width > 65535 {
            return Err(unsupported("bitvector exceeds Zig's integer width limit"));
        }
        let id = self.scalar(value)?;
        if self.nodes[id].kind == ScalarKind::Bits(width) {
            return Ok(value.clone());
        }
        let bounds = match self.known(id) {
            Some(value) => Bounds::point(Bits::from_integer(width, value).unsigned()),
            None => Bounds::unsigned(width),
        };
        Ok(Abstract::Scalar(self.node(
            ScalarKind::Bits(width),
            bounds,
            Term::ToBits(id, width),
        )?))
    }

    fn unsigned(&mut self, value: &Abstract) -> Result<Abstract> {
        let id = self.scalar(value)?;
        if !matches!(self.nodes[id].kind, ScalarKind::Bits(_)) {
            return Err(unsupported("unsigned conversion requires bitvector"));
        }
        Ok(Abstract::Scalar(self.node(
            ScalarKind::Integer,
            self.nodes[id].bounds.clone(),
            Term::Unsigned(id),
        )?))
    }

    fn signed(&mut self, value: &Abstract) -> Result<Abstract> {
        let id = self.scalar(value)?;
        let ScalarKind::Bits(width) = self.nodes[id].kind else {
            return Err(unsupported("signed conversion requires bitvector"));
        };
        if width == 0 {
            return self.constant(ScalarKind::Integer, 0.into());
        }
        let bounds = if let Some(value) = self.known(id) {
            Bounds::point(Bits::from_integer(width, value).signed())
        } else {
            Bounds::signed(width)
        };
        Ok(Abstract::Scalar(self.node(
            ScalarKind::Integer,
            bounds,
            Term::Signed(id),
        )?))
    }

    fn slice(&mut self, value: &Abstract, low: u32, width: u32) -> Result<Abstract> {
        if low.checked_add(width.max(1)).is_none_or(|end| end > 65535) {
            return Err(unsupported("slice exceeds specialization width budget"));
        }
        let id = self.scalar(value)?;
        if let ScalarKind::Bits(source) = self.nodes[id].kind {
            if low.checked_add(width).is_none_or(|end| end > source) {
                return Err(unsupported("slice exceeds source bitvector"));
            }
        }
        let bounds = if let Some(value) = self.known(id) {
            Bounds::point(Bits::from_integer(width, &(value >> low)).unsigned())
        } else {
            Bounds::unsigned(width)
        };
        Ok(Abstract::Scalar(self.node(
            ScalarKind::Bits(width),
            bounds,
            Term::Slice(id, low, width),
        )?))
    }

    fn event(&mut self, statement: zig::Statement) -> Result<()> {
        if self.analysis.is_none() || self.forks != 0 {
            return Err(unsupported("effect requires ordered control flow"));
        }
        self.events.push((self.nodes.len(), statement));
        Ok(())
    }

    fn effect_input(&mut self, ty: &Type, source: Z) -> Result<Abstract> {
        if !matches!(ty, Type::Bits(1..=64) | Type::Bool | Type::MachineInteger) {
            return Err(unsupported("effect result lacks a scalar shape"));
        }
        let value = self.input(ty, Vec::new())?;
        let name = self.inputs.last().unwrap().0.name.clone();
        self.event(zig::Statement::Constant {
            name: name.clone(),
            ty: crate::direct::typed(ty),
            value: source,
        })?;
        self.event(zig::Statement::Discard(Z::AddressOf(Box::new(
            Z::Identifier(name),
        ))))?;
        Ok(value)
    }

    fn memory(&mut self, primitive: Primitive, args: &[Abstract]) -> Result<Abstract> {
        let Abstract::Enum(_, kind) = args[0] else {
            return Err(unsupported("unknown memory access kind"));
        };
        let address_width = self.scalar(&args[1])?;
        let address = self.scalar(&args[2])?;
        let length = self.number(&args[3])?;
        if !matches!(self.nodes[address].kind, ScalarKind::Bits(1..=64))
            || !(1..=8).contains(&length)
        {
            return Err(unsupported("unproved memory address or size"));
        }
        let width = length * 8;
        let ty = match primitive {
            Primitive::ReadMemory => Type::Bits(width),
            Primitive::WriteMemory => Type::Bool,
            Primitive::AnnounceWrite => Type::Unit,
            _ => unreachable!(),
        };
        self.effect_roots.extend([address_width, address]);
        let mut operands = vec![
            Z::EnumLiteral(self.program.decoded_name(kind)),
            self.zig_reference(address_width),
            self.zig_reference(address),
            Z::Integer(length.into()).as_type(zig::Type::Unsigned(32)),
        ];
        if primitive == Primitive::WriteMemory {
            let bits = self.scalar(&args[4])?;
            if self.nodes[bits].kind != ScalarKind::Bits(width) {
                return Err(unsupported("memory write width mismatch"));
            }
            self.effect_roots.push(bits);
            operands.push(self.zig_reference(bits));
        }
        let operation = Z::Try(Box::new(runtime_call(
            "primitive",
            vec![
                Z::EnumLiteral(format!("{primitive:?}")),
                Z::Type(crate::direct::typed(&ty)),
                Z::Identifier("ctx".into()),
                Z::Tuple(operands),
            ],
        )));
        if ty == Type::Unit {
            self.event(zig::Statement::Evaluate(operation))?;
            Ok(Abstract::Unit)
        } else {
            self.effect_input(&ty, operation)
        }
    }

    fn primitive(
        &mut self,
        primitive: Primitive,
        args: &[Abstract],
        result: Option<&Type>,
    ) -> Result<Abstract> {
        use Primitive::*;
        match primitive {
            ReadMemory | WriteMemory | AnnounceWrite => self.memory(primitive, args),
            Assert | Assume => {
                let condition = self.scalar(&args[0])?;
                if self.nodes[condition].kind != ScalarKind::Bool
                    || self.known(condition).is_none_or(Zero::is_zero)
                {
                    return Err(unsupported(
                        "model assertion is not proved for every specialization input",
                    ));
                }
                Ok(Abstract::Unit)
            }
            Coerce => self.coerce(
                args[0].clone(),
                result.ok_or_else(|| unsupported("coercion has no result type"))?,
            ),
            AddInteger | SubtractInteger | MultiplyInteger | DivideTruncated
            | RemainderTruncated | Less | LessEqual | Greater | GreaterEqual | EqualInteger
            | EqualBits | EqualBool | And | Or => {
                let op = match primitive {
                    AddInteger => Binary::Add,
                    SubtractInteger => Binary::Subtract,
                    MultiplyInteger => Binary::Multiply,
                    DivideTruncated => Binary::Divide,
                    RemainderTruncated => Binary::Remainder,
                    Less => Binary::Less,
                    LessEqual => Binary::LessEqual,
                    Greater => Binary::Greater,
                    GreaterEqual => Binary::GreaterEqual,
                    EqualInteger | EqualBits | EqualBool => Binary::Equal,
                    And => Binary::BoolAnd,
                    Or => Binary::BoolOr,
                    _ => unreachable!(),
                };
                let kind = if matches!(
                    primitive,
                    AddInteger
                        | SubtractInteger
                        | MultiplyInteger
                        | DivideTruncated
                        | RemainderTruncated
                ) {
                    ScalarKind::Integer
                } else {
                    ScalarKind::Bool
                };
                self.binary(op, &args[0], &args[1], kind)
            }
            Not => {
                let id = self.scalar(&args[0])?;
                let bounds = self
                    .known(id)
                    .map(|value| Bounds::point(u32::from(value.is_zero()).into()))
                    .unwrap_or_else(|| Bounds::unsigned(1));
                Ok(Abstract::Scalar(self.node(
                    ScalarKind::Bool,
                    bounds,
                    Term::BoolNot(id),
                )?))
            }
            NegateInteger => {
                let zero = self.constant(ScalarKind::Integer, 0.into())?;
                self.binary(Binary::Subtract, &zero, &args[0], ScalarKind::Integer)
            }
            ShiftLeftInteger | ShiftRightInteger => self.binary(
                if primitive == ShiftLeftInteger {
                    Binary::ShiftLeft
                } else {
                    Binary::ShiftRight
                },
                &args[0],
                &args[1],
                ScalarKind::Integer,
            ),
            Unsigned => self.unsigned(&args[0]),
            Signed => self.signed(&args[0]),
            Truncate | ZeroExtend | SignExtend => {
                if let Abstract::Choice(condition, left, right) = &args[0] {
                    let mut left_args = args.to_vec();
                    let mut right_args = args.to_vec();
                    left_args[0] = *left.clone();
                    right_args[0] = *right.clone();
                    let left = self.primitive(primitive, &left_args, result)?;
                    let right = self.primitive(primitive, &right_args, result)?;
                    return self.select(*condition, left, right);
                }
                let width = self.number(&args[1])?;
                let source = self.scalar(&args[0])?;
                let ScalarKind::Bits(source_width) = self.nodes[source].kind else {
                    return Err(unsupported("extension requires a bitvector"));
                };
                if primitive == Truncate && width > source_width
                    || primitive != Truncate && width < source_width
                {
                    return Err(unsupported("invalid truncate or extension widths"));
                }
                let value = if primitive == SignExtend {
                    self.signed(&args[0])?
                } else {
                    self.unsigned(&args[0])?
                };
                self.lower_bits(&value, width)
            }
            Subrange => {
                let high = self.number(&args[1])?;
                let low = self.number(&args[2])?;
                let width = high
                    .checked_sub(low)
                    .and_then(|width| width.checked_add(1))
                    .ok_or_else(|| unsupported("invalid bit subrange"))?;
                self.slice(&args[0], low, width)
            }
            GetIntegerSlice => {
                let width = self.number(&args[0])?;
                let low = self.number(&args[2])?;
                self.slice(&args[1], low, width)
            }
            Access => {
                if let Abstract::Vector(values) = &args[0] {
                    if let Ok(index) = self.number(&args[1]) {
                        return values
                            .get(index as usize)
                            .cloned()
                            .ok_or_else(|| unsupported("vector access outside bounds"));
                    }
                    let index = self.scalar(&args[1])?;
                    let range = &self.nodes[index].bounds;
                    if range.low < BigInt::zero() || range.high >= BigInt::from(values.len()) {
                        return Err(unsupported("vector index is not proved in bounds"));
                    }
                    let elements = values
                        .iter()
                        .map(|value| self.scalar(value))
                        .collect::<Result<Vec<_>>>()?;
                    let first = *elements
                        .first()
                        .ok_or_else(|| unsupported("empty lookup table"))?;
                    let kind = self.nodes[first].kind.clone();
                    let mut bounds = self.nodes[first].bounds.clone();
                    for element in &elements {
                        if self.nodes[*element].kind != kind {
                            return Err(unsupported("lookup table element kinds differ"));
                        }
                        bounds = bounds.union(&self.nodes[*element].bounds);
                    }
                    return Ok(Abstract::Scalar(self.node(
                        kind,
                        bounds,
                        Term::Lookup(index, elements),
                    )?));
                }
                let index = self.number(&args[1])?;
                let id = self.scalar(&args[0])?;
                if !matches!(self.nodes[id].kind, ScalarKind::Bits(_)) {
                    return Err(unsupported("residual access requires a fixed bitvector"));
                }
                self.slice(&args[0], index, 1)
            }
            VectorInitialize => {
                let length = self.number(&args[0])? as usize;
                if length > self.budget.nodes {
                    return Err(unsupported("vector exceeds specialization size budget"));
                }
                let element = match result {
                    Some(Type::Vector(element) | Type::FixedVector(_, element)) => element,
                    _ => return Err(unsupported("vector initialization needs an element type")),
                };
                Ok(Abstract::Vector(vec![
                    Abstract::Uninitialized(TypeKey(
                        format!("{element:?}")
                    ));
                    length
                ]))
            }
            Update | VectorInitializeUpdate => {
                let Abstract::Vector(mut values) = args[0].clone() else {
                    return Err(unsupported("vector update requires a finite vector"));
                };
                let index = self.number(&args[1])? as usize;
                *values
                    .get_mut(index)
                    .ok_or_else(|| unsupported("vector update outside bounds"))? = args[2].clone();
                Ok(Abstract::Vector(values))
            }
            UpdateBits => {
                let low = self.number(&args[1])?;
                let update = self.scalar(&args[2])?;
                let ScalarKind::Bits(width) = self.nodes[update].kind else {
                    return Err(unsupported("bitvector update requires a fixed bitvector"));
                };
                let high = low
                    .checked_add(width)
                    .and_then(|end| end.checked_sub(1))
                    .ok_or_else(|| unsupported("bitvector update extent"))?;
                let high = self.constant(ScalarKind::Integer, high.into())?;
                self.primitive(
                    UpdateSubrange,
                    &[args[0].clone(), high, args[1].clone(), args[2].clone()],
                    None,
                )
            }
            Length => {
                if let Abstract::Vector(values) = &args[0] {
                    return self.constant(ScalarKind::Integer, values.len().into());
                }
                let id = self.scalar(&args[0])?;
                let ScalarKind::Bits(width) = self.nodes[id].kind else {
                    return Err(unsupported("length requires a fixed bitvector"));
                };
                self.constant(ScalarKind::Integer, width.into())
            }
            AndBits | OrBits | XorBits => {
                let left = self.scalar(&args[0])?;
                let right = self.scalar(&args[1])?;
                let kind = self.nodes[left].kind.clone();
                if kind != self.nodes[right].kind {
                    return Err(unsupported("bitwise width mismatch"));
                }
                self.binary(
                    match primitive {
                        AndBits => Binary::And,
                        OrBits => Binary::Or,
                        _ => Binary::Xor,
                    },
                    &args[0],
                    &args[1],
                    kind,
                )
            }
            NotBits => {
                let id = self.scalar(&args[0])?;
                let ScalarKind::Bits(width) = self.nodes[id].kind else {
                    return Err(unsupported("not requires a bitvector"));
                };
                let bounds = self
                    .known(id)
                    .map(|value| Bounds::point(BigInt::from(Bits::mask(width)) ^ value))
                    .unwrap_or_else(|| Bounds::unsigned(width));
                Ok(Abstract::Scalar(self.node(
                    ScalarKind::Bits(width),
                    bounds,
                    Term::BitsNot(id),
                )?))
            }
            UpdateSubrange => {
                let high = self.number(&args[1])?;
                let low = self.number(&args[2])?;
                let source = self.scalar(&args[0])?;
                let update = self.scalar(&args[3])?;
                let (ScalarKind::Bits(width), ScalarKind::Bits(update_width)) =
                    (&self.nodes[source].kind, &self.nodes[update].kind)
                else {
                    return Err(unsupported("update requires fixed bitvectors"));
                };
                let (width, update_width) = (*width, *update_width);
                if high >= width
                    || high.checked_sub(low).and_then(|n| n.checked_add(1)) != Some(update_width)
                {
                    return Err(unsupported("subrange update widths"));
                }
                let mask = (BigInt::from(Bits::mask(width)))
                    ^ (BigInt::from(Bits::mask(update_width)) << low);
                let mask = self.constant(ScalarKind::Bits(width), mask)?;
                let cleared = self.binary(Binary::And, &args[0], &mask, ScalarKind::Bits(width))?;
                let extended = self.unsigned(&args[3])?;
                let amount = self.constant(ScalarKind::Integer, low.into())?;
                let shifted =
                    self.binary(Binary::ShiftLeft, &extended, &amount, ScalarKind::Integer)?;
                let shifted = self.lower_bits(&shifted, width)?;
                self.binary(Binary::Or, &cleared, &shifted, ScalarKind::Bits(width))
            }
            AddBitsInteger => {
                let id = self.scalar(&args[0])?;
                let ScalarKind::Bits(width) = self.nodes[id].kind else {
                    return Err(unsupported("bitvector addition requires a fixed width"));
                };
                let left = self.unsigned(&args[0])?;
                let sum = self.binary(Binary::Add, &left, &args[1], ScalarKind::Integer)?;
                self.lower_bits(&sum, width)
            }
            _ => Err(unsupported(format!(
                "primitive {primitive:?} needs generic residual lowering"
            ))),
        }
    }

    fn operation(&mut self, op: Operation, args: &[Abstract]) -> Result<Abstract> {
        use Operation::*;
        match op {
            Not => self.primitive(Primitive::Not, args, None),
            Add => self.primitive(Primitive::AddInteger, args, None),
            Subtract => self.primitive(Primitive::SubtractInteger, args, None),
            Equal => self.binary(Binary::Equal, &args[0], &args[1], ScalarKind::Bool),
            NotEqual => {
                let value = self.binary(Binary::Equal, &args[0], &args[1], ScalarKind::Bool)?;
                self.primitive(Primitive::Not, &[value], None)
            }
            Less => self.primitive(Primitive::Less, args, None),
            LessEqual => self.primitive(Primitive::LessEqual, args, None),
            Greater => self.primitive(Primitive::Greater, args, None),
            GreaterEqual => self.primitive(Primitive::GreaterEqual, args, None),
            And => self.primitive(Primitive::And, args, None),
            Or => self.primitive(Primitive::Or, args, None),
            Unsigned(_) => self.unsigned(&args[0]),
            Signed(_) => self.signed(&args[0]),
            Slice(width) => {
                let low = self.number(&args[1])?;
                self.slice(&args[0], low, width)
            }
            ZeroExtend(width) => {
                let n = self.constant(ScalarKind::Integer, width.into())?;
                self.primitive(Primitive::ZeroExtend, &[args[0].clone(), n], None)
            }
            BitsAnd => self.primitive(Primitive::AndBits, args, None),
            BitsOr => self.primitive(Primitive::OrBits, args, None),
            BitsXor => self.primitive(Primitive::XorBits, args, None),
            BitsNot => self.primitive(Primitive::NotBits, args, None),
            _ => Err(unsupported(format!(
                "model operation {op:?} needs generic residual lowering"
            ))),
        }
    }

    fn flatten(
        &self,
        value: Abstract,
        path: Vec<String>,
        outputs: &mut Vec<(Vec<String>, NodeId)>,
    ) -> Result<()> {
        match value {
            Abstract::Scalar(id) => outputs.push((path, id)),
            Abstract::Struct(_, fields) => {
                for (field, value) in fields {
                    let mut path = path.clone();
                    path.push(self.program.decoded_name(field));
                    self.flatten(value, path, outputs)?;
                }
            }
            Abstract::Unit => {}
            _ => {
                return Err(unsupported(
                    "entry result requires a scalar or record result ABI",
                ));
            }
        }
        Ok(())
    }

    fn dependencies(&self, id: NodeId, result: &mut BTreeSet<NodeId>) {
        let mut pending = vec![id];
        while let Some(id) = pending.pop() {
            if !result.insert(id) {
                continue;
            }
            match self.nodes[id].term {
                Term::Binary(_, left, right) => pending.extend([left, right]),
                Term::BoolNot(input)
                | Term::BitsNot(input)
                | Term::Unsigned(input)
                | Term::Signed(input)
                | Term::ToBits(input, _)
                | Term::Slice(input, _, _) => pending.push(input),
                Term::Select(condition, left, right) => pending.extend([condition, left, right]),
                Term::Lookup(index, ref elements) => {
                    pending.push(index);
                    pending.extend(elements);
                }
                _ => {}
            }
        }
    }

    fn representation(&self, id: NodeId) -> zig::Type {
        match self.nodes[id].kind {
            ScalarKind::Bool => zig::Type::Bool,
            ScalarKind::Bits(width) => zig::Type::Unsigned(width.max(1)),
            ScalarKind::Integer => self.nodes[id].bounds.representation(),
        }
    }

    fn zig_reference(&self, id: NodeId) -> Z {
        match &self.nodes[id].term {
            Term::Input(index) => Z::Identifier(self.inputs[*index].0.name.clone()),
            Term::Constant(value) if self.nodes[id].kind == ScalarKind::Bool => {
                Z::Bool(!value.is_zero())
            }
            Term::Constant(value) => Z::Integer(value.clone()).as_type(self.representation(id)),
            _ => Z::Identifier(format!("n{id}")),
        }
    }

    fn zig_expression(&self, id: NodeId) -> Z {
        let ty = self.representation(id);
        match &self.nodes[id].term {
            Term::Lookup(index, elements) => Z::Index(
                Box::new(
                    Z::Tuple(
                        elements
                            .iter()
                            .map(|element| {
                                if ty == zig::Type::Bool {
                                    self.zig_reference(*element)
                                } else {
                                    self.zig_reference(*element).cast(ty.clone())
                                }
                            })
                            .collect(),
                    )
                    .as_type(zig::Type::Array(elements.len(), Box::new(ty))),
                ),
                Box::new(
                    self.zig_reference(*index)
                        .cast(zig::Type::Named(vec!["usize".into()])),
                ),
            ),
            Term::Binary(op, left, right) => {
                let (left, right) = (*left, *right);
                let bounds = self.nodes[left]
                    .bounds
                    .union(&self.nodes[right].bounds)
                    .union(&self.nodes[id].bounds);
                let operand_ty = if matches!(op, Binary::BoolAnd | Binary::BoolOr)
                    || self.nodes[left].kind == ScalarKind::Bool
                {
                    zig::Type::Bool
                } else if matches!(op, Binary::ShiftLeft | Binary::ShiftRight) {
                    let minimum = self.known(right).and_then(ToPrimitive::to_u32).unwrap() + 1;
                    match bounds.representation() {
                        zig::Type::Signed(width) => zig::Type::Signed(width.max(minimum)),
                        zig::Type::Unsigned(width) => zig::Type::Unsigned(width.max(minimum)),
                        _ => unreachable!(),
                    }
                } else {
                    bounds.representation()
                };
                let a = if operand_ty == zig::Type::Bool {
                    self.zig_reference(left)
                } else {
                    self.zig_reference(left).cast(operand_ty.clone())
                };
                let b = if matches!(op, Binary::ShiftLeft | Binary::ShiftRight) {
                    Z::Integer(self.known(right).unwrap().clone())
                } else if operand_ty == zig::Type::Bool {
                    self.zig_reference(right)
                } else {
                    self.zig_reference(right).cast(operand_ty.clone())
                };
                let expression = match op {
                    Binary::Divide => Z::Builtin("divTrunc", vec![a, b]),
                    Binary::Remainder => Z::Builtin("rem", vec![a, b]),
                    _ => Z::binary(
                        match op {
                            Binary::Add => zig::Binary::Add,
                            Binary::Subtract => zig::Binary::Subtract,
                            Binary::Multiply => zig::Binary::Multiply,
                            Binary::And => zig::Binary::And,
                            Binary::Or => zig::Binary::Or,
                            Binary::Xor => zig::Binary::Xor,
                            Binary::Equal => zig::Binary::Equal,
                            Binary::Less => zig::Binary::Less,
                            Binary::LessEqual => zig::Binary::LessEqual,
                            Binary::Greater => zig::Binary::Greater,
                            Binary::GreaterEqual => zig::Binary::GreaterEqual,
                            Binary::BoolAnd => zig::Binary::BoolAnd,
                            Binary::BoolOr => zig::Binary::BoolOr,
                            Binary::ShiftLeft => zig::Binary::ShiftLeft,
                            Binary::ShiftRight => zig::Binary::ShiftRight,
                            _ => unreachable!(),
                        },
                        a,
                        b,
                    ),
                };
                if ty == zig::Type::Bool {
                    expression
                } else {
                    expression.cast(ty)
                }
            }
            Term::BoolNot(input) => Z::BoolNot(Box::new(self.zig_reference(*input))),
            Term::BitsNot(input) => Z::BitNot(Box::new(self.zig_reference(*input).cast(ty))),
            Term::Unsigned(input) => self.zig_reference(*input).cast(ty),
            Term::Signed(input) => {
                let ScalarKind::Bits(width) = self.nodes[*input].kind else {
                    unreachable!()
                };
                Z::Builtin(
                    "bitCast",
                    vec![self.zig_reference(*input).cast(zig::Type::Unsigned(width))],
                )
                .as_type(zig::Type::Signed(width))
                .cast(ty)
            }
            Term::ToBits(input, width) => self.zig_bits(*input, *width),
            Term::Slice(input, low, width) => {
                let source_ty = self.representation(*input);
                let intermediate = match source_ty {
                    zig::Type::Signed(n) => zig::Type::Signed(n.max(low + 1).max(width + low)),
                    zig::Type::Unsigned(n) => zig::Type::Unsigned(n.max(low + 1).max(width + low)),
                    _ => unreachable!(),
                };
                let shifted = Z::binary(
                    zig::Binary::ShiftRight,
                    self.zig_reference(*input).cast(intermediate.clone()),
                    Z::Integer((*low).into()),
                );
                let unsigned = match intermediate {
                    zig::Type::Signed(n) => {
                        Z::Builtin("bitCast", vec![shifted]).as_type(zig::Type::Unsigned(n))
                    }
                    _ => shifted,
                };
                Z::Builtin("truncate", vec![unsigned]).as_type(zig::Type::Unsigned((*width).max(1)))
            }
            Term::Select(condition, left, right) => {
                let left = if ty == zig::Type::Bool {
                    self.zig_reference(*left)
                } else {
                    self.zig_reference(*left).cast(ty.clone())
                };
                let right = if ty == zig::Type::Bool {
                    self.zig_reference(*right)
                } else {
                    self.zig_reference(*right).cast(ty.clone())
                };
                Z::Select(
                    Box::new(self.zig_reference(*condition)),
                    Box::new(left),
                    Box::new(right),
                )
            }
            _ => self.zig_reference(id),
        }
    }

    fn zig_bits(&self, input: NodeId, width: u32) -> Z {
        let source_ty = self.representation(input);
        let source_width = match source_ty {
            zig::Type::Signed(width) | zig::Type::Unsigned(width) => width,
            _ => 1,
        };
        let intermediate = if matches!(source_ty, zig::Type::Signed(_)) {
            zig::Type::Signed(source_width.max(width).max(1))
        } else {
            zig::Type::Unsigned(source_width.max(width).max(1))
        };
        let value = self.zig_reference(input).cast(intermediate.clone());
        let unsigned = match intermediate {
            zig::Type::Signed(n) => {
                Z::Builtin("bitCast", vec![value]).as_type(zig::Type::Unsigned(n))
            }
            _ => value,
        };
        Z::Builtin("truncate", vec![unsigned]).as_type(zig::Type::Unsigned(width.max(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_memory_lowers_and_unproved_narrowing_stays_checked() {
        let program = Program::parse(include_str!("../tests/direct/fixed-state.ir")).unwrap();
        let mut reference = Machine::new(&program).unwrap();
        let analysis = Analysis::compute(&program);
        let mut lower = |name| {
            lower_function(
                &program,
                program.find(name).unwrap(),
                &analysis,
                &mut reference,
                Budget::default(),
                &mut 0,
            )
        };
        lower("memory").unwrap();
        assert!(lower("mismatch").is_err());
        assert!(lower("mathematical").is_err());
    }
}
