//! Basic blocks for the model IR. These boundaries come from explicit Jib
//! transfers; they do not depend on x86 function recovery.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::model::{Instruction, InstructionKind, ModelError};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Block {
    pub start: usize,
    pub end: usize,
    pub successors: Vec<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlFlow {
    pub blocks: BTreeMap<usize, Block>,
    pub reachable: BTreeSet<usize>,
}

impl ControlFlow {
    pub fn build(body: &[Instruction]) -> Result<Self, ModelError> {
        if body.is_empty() {
            return Err(ModelError("a model function has an empty body".into()));
        }
        let mut entries = BTreeSet::from([0]);
        for (index, instruction) in body.iter().enumerate() {
            let terminal = match &instruction.kind {
                InstructionKind::Branch(_, target) | InstructionKind::Jump(target) => {
                    if *target >= body.len() {
                        return Err(ModelError(format!(
                            "jump at {index} targets {target}, outside {} instructions",
                            body.len()
                        )));
                    }
                    entries.insert(*target);
                    true
                }
                InstructionKind::Return | InstructionKind::Exit(_) | InstructionKind::Arbitrary => {
                    true
                }
                _ => false,
            };
            if terminal && index + 1 < body.len() {
                entries.insert(index + 1);
            }
        }
        let starts: Vec<_> = entries.into_iter().collect();
        let mut blocks = BTreeMap::new();
        for (index, start) in starts.iter().copied().enumerate() {
            let end = starts.get(index + 1).copied().unwrap_or(body.len());
            let mut successors = match &body[end - 1].kind {
                InstructionKind::Branch(_, target) => vec![*target, end],
                InstructionKind::Jump(target) => vec![*target],
                InstructionKind::Return | InstructionKind::Exit(_) | InstructionKind::Arbitrary => {
                    vec![]
                }
                _ => vec![end],
            };
            if successors.contains(&body.len()) {
                return Err(ModelError(format!(
                    "model block at {start} falls past its function"
                )));
            }
            successors.sort_unstable();
            successors.dedup();
            blocks.insert(
                start,
                Block {
                    start,
                    end,
                    successors,
                },
            );
        }
        let mut reachable = BTreeSet::new();
        let mut work = VecDeque::from([0]);
        while let Some(start) = work.pop_front() {
            if reachable.insert(start) {
                work.extend(&blocks[&start].successors);
            }
        }
        Ok(Self { blocks, reachable })
    }
}

/// Copy only the suffix reachable from a suspended model instruction. A parent
/// resumes its child once. A later loop iteration must call the original body.
pub(crate) fn continuation(
    body: &[Instruction],
    pc: usize,
    child: Option<crate::model::Symbol>,
) -> Result<Vec<Instruction>, ModelError> {
    use InstructionKind as I;
    let mut result = Vec::new();
    let mut first = pc;
    if let Some(callee) = child {
        let mut call = body[pc].clone();
        let I::Call {
            function,
            arguments,
            ..
        } = &mut call.kind
        else {
            return Err(ModelError("Suspended parent frame is not a call".into()));
        };
        *function = callee;
        arguments.clear();
        result.push(call);
        first += 1;
    }
    let mut reachable = BTreeSet::new();
    let mut pending = vec![first];
    while let Some(index) = pending.pop() {
        if !reachable.insert(index) {
            continue;
        }
        let instruction = body
            .get(index)
            .ok_or_else(|| ModelError("Invalid continuation target".into()))?;
        match instruction.kind {
            I::Jump(target) => pending.push(target),
            I::Branch(_, target) => pending.extend([target, index + 1]),
            I::Return | I::Arbitrary | I::Exit(_) => {}
            _ => pending.push(index + 1),
        }
    }
    if reachable.first() != Some(&first) {
        result.push(Instruction {
            kind: I::Jump(first),
            origin: body[first].origin,
        });
    }
    let offset = result.len();
    let indices: BTreeMap<_, _> = reachable
        .iter()
        .enumerate()
        .map(|(i, pc)| (*pc, i + offset))
        .collect();
    result.extend(reachable.into_iter().map(|index| body[index].clone()));
    for instruction in &mut result {
        if let I::Jump(target) | I::Branch(_, target) = &mut instruction.kind {
            *target = indices[target];
        }
    }
    Ok(result)
}

/// A local needs storage if the suffix uses its old declaration. It needs
/// its captured value only if a path can read it before a full assignment.
pub(crate) fn capture(
    body: &[Instruction],
) -> Result<BTreeMap<crate::model::Symbol, bool>, ModelError> {
    use crate::model::{Expression as E, InstructionKind as I, Location, RETURN, Symbol};
    fn reads(expr: &E, used: &mut BTreeSet<Symbol>) {
        match expr {
            E::Read(id) | E::Reference(id) => {
                used.insert(*id);
            }
            E::Field(e, _) | E::Unwrap(_, e) | E::ConstructorMismatch(_, e) => reads(e, used),
            E::Struct(_, fields) => {
                for (_, e) in fields {
                    reads(e, used);
                }
            }
            E::Operation(_, args) => {
                for e in args {
                    reads(e, used);
                }
            }
            _ => {}
        }
    }
    let flow = ControlFlow::build(body)?;
    let mut incoming = BTreeMap::from([(0, BTreeSet::new())]);
    let mut pending = VecDeque::from([0]);
    let mut locals = BTreeMap::new();
    while let Some(start) = pending.pop_front() {
        let block = &flow.blocks[&start];
        let mut defined = incoming[&start].clone();
        for instruction in &body[start..block.end] {
            let mut used = BTreeSet::new();
            let mut written = None;
            match &instruction.kind {
                I::Declare(id, _) => written = Some(*id),
                I::Initialize(id, _, e) => {
                    reads(e, &mut used);
                    written = Some(*id);
                }
                I::Copy(dst, _)
                | I::Call {
                    destination: dst, ..
                } => {
                    if let I::Copy(_, e) = &instruction.kind {
                        reads(e, &mut used);
                    }
                    if let I::Call { arguments, .. } = &instruction.kind {
                        for e in arguments {
                            reads(e, &mut used);
                        }
                    }
                    match dst {
                        Location::Variable(id) => {
                            locals.entry(*id).or_insert(false);
                            written = Some(*id);
                        }
                        _ => {
                            used.insert(dst.root());
                        }
                    }
                }
                I::Branch(e, _) => reads(e, &mut used),
                I::Return => {
                    used.insert(RETURN);
                }
                _ => {}
            }
            for id in used.difference(&defined) {
                locals.insert(*id, true);
            }
            if let Some(id) = written {
                defined.insert(id);
            }
        }
        for &next in &block.successors {
            if let Some(previous) = incoming.get_mut(&next) {
                let old = previous.len();
                previous.retain(|id| defined.contains(id));
                if old == previous.len() {
                    continue;
                }
            } else {
                incoming.insert(next, defined.clone());
            }
            pending.push_back(next);
        }
    }
    Ok(locals)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Expression as E, InstructionKind as I, Location as L, Symbol};

    fn body(kinds: Vec<I>) -> Vec<Instruction> {
        kinds
            .into_iter()
            .map(|kind| Instruction {
                kind,
                origin: isla_lib::source_loc::SourceLoc::unknown(),
            })
            .collect()
    }

    #[test]
    fn capture_retains_partial_writes_and_values_needed_on_one_path() {
        let (flag, old, overwritten, record) = (Symbol(20), Symbol(21), Symbol(22), Symbol(23));
        let code = body(vec![
            I::Branch(E::Read(flag), 3),
            I::Copy(L::Variable(old), E::Bool(false)),
            I::Jump(3),
            I::Copy(L::Variable(overwritten), E::Read(old)),
            I::Copy(
                L::Field(Box::new(L::Variable(record)), Symbol(24)),
                E::Read(overwritten),
            ),
            I::Return,
        ]);
        let locals = capture(&code).unwrap();
        assert!(locals[&old] && locals[&flag] && locals[&record]);
        assert!(!locals[&overwritten]);
    }

    #[test]
    fn loop_backedge_reenters_the_original_call_after_resumption() {
        let (function, child, input, output) = (Symbol(20), Symbol(21), Symbol(22), Symbol(23));
        let code = body(vec![
            I::Call {
                function,
                destination: L::Variable(output),
                arguments: vec![E::Read(input)],
                external: false,
            },
            I::Branch(E::Read(output), 0),
            I::Return,
        ]);
        let resumed = continuation(&code, 0, Some(child)).unwrap();
        let mut pc = 0;
        let mut calls = vec![];
        for _ in 0..10 {
            match &resumed[pc].kind {
                I::Jump(target) => {
                    pc = *target;
                    continue;
                }
                I::Call {
                    function,
                    arguments,
                    ..
                } => calls.push((*function, arguments.len())),
                I::Branch(_, target) if calls.len() == 1 => {
                    pc = *target;
                    continue;
                }
                I::Return => break,
                _ => {}
            }
            pc += 1;
        }
        assert_eq!(calls, [(child, 0), (function, 1)]);
        let locals = capture(&resumed).unwrap();
        assert!(locals[&input]);
        assert!(!locals[&output]);
    }
}
