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
