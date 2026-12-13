//! Indexed model code for partial evaluation. Source positions stay in the
//! original function. An instruction has the same index in both forms.
use std::collections::{BTreeMap, HashMap};

use crate::model::{
    ExitCause, Expression, Function, InstructionKind as I, Location, ModelError, RETURN, Symbol,
    Type,
};

#[derive(Clone, Copy)]
pub(crate) enum Op {
    Declare(Symbol),
    Bind(Symbol, u32),
    Store(u32, u32),
    Call(u32),
    Branch(u32, u32),
    Jump(u32),
    Return,
    Exit(ExitCause),
    Arbitrary,
    Nop,
}

pub(crate) struct Call {
    pub destination: u32,
    pub function: Symbol,
    pub external: bool,
    pub arguments: std::ops::Range<usize>,
}

#[derive(Default)]
struct Pool<'a, T> {
    values: Vec<&'a T>,
    indices: HashMap<&'a T, u32>,
}

impl<'a, T: Eq + std::hash::Hash> Pool<'a, T> {
    fn index(&mut self, value: &'a T) -> u32 {
        *self.indices.entry(value).or_insert_with(|| {
            let index = self.values.len() as u32;
            self.values.push(value);
            index
        })
    }
}

pub(crate) struct Body<'a> {
    pub ops: Vec<Op>,
    pub types: BTreeMap<Symbol, Type>,
    pub targets: Vec<bool>,
    pub calls: Vec<Call>,
    pub arguments: Vec<u32>,
    pub operands: Vec<&'a Expression>,
    pub locations: Vec<&'a Location>,
}

impl<'a> Body<'a> {
    pub fn lower(function: &'a Function) -> Result<Self, ModelError> {
        let len = function.body.len();
        let mut targets = vec![false; len];
        let mut target = |pc: usize| -> Result<u32, ModelError> {
            *targets
                .get_mut(pc)
                .ok_or_else(|| ModelError("Invalid model transfer target".into()))? = true;
            Ok(pc as u32)
        };
        let mut types: BTreeMap<_, _> = function.parameters.iter().cloned().collect();
        types.insert(RETURN, function.result.clone());
        let mut expressions = Pool {
            values: vec![],
            indices: HashMap::new(),
        };
        let mut places = Pool {
            values: vec![],
            indices: HashMap::new(),
        };
        let mut ops = Vec::with_capacity(len);
        let mut calls = Vec::new();
        let mut arguments = Vec::new();
        for instruction in &function.body {
            ops.push(match &instruction.kind {
                I::Declare(id, ty) => {
                    types.insert(*id, ty.clone());
                    Op::Declare(*id)
                }
                I::Initialize(id, ty, value) => {
                    types.insert(*id, ty.clone());
                    Op::Bind(*id, expressions.index(value))
                }
                I::Copy(place, value) => Op::Store(places.index(place), expressions.index(value)),
                I::Call {
                    destination,
                    function,
                    arguments: args,
                    external,
                } => {
                    let first = arguments.len();
                    arguments.extend(args.iter().map(|arg| expressions.index(arg)));
                    let index = calls.len();
                    calls.push(Call {
                        destination: places.index(destination),
                        function: *function,
                        external: *external,
                        arguments: first..arguments.len(),
                    });
                    Op::Call(index as u32)
                }
                I::Branch(condition, pc) => Op::Branch(expressions.index(condition), target(*pc)?),
                I::Jump(pc) => Op::Jump(target(*pc)?),
                I::Exit(cause) => Op::Exit(*cause),
                I::Return => Op::Return,
                I::Arbitrary => Op::Arbitrary,
                I::Monomorphize(..) => Op::Nop,
            });
        }
        Ok(Self {
            ops,
            types,
            targets,
            calls,
            arguments,
            operands: expressions.values,
            locations: places.values,
        })
    }

    pub fn operand(&self, id: u32) -> &Expression {
        self.operands[id as usize]
    }

    pub fn place(&self, id: u32) -> &Location {
        self.locations[id as usize]
    }
}

const _: () = assert!(std::mem::size_of::<Op>() <= 12);
