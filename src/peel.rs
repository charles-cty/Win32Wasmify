//! Bounded peeling of one contiguous, single-entry model SCC. Leave the
//! original loop after the copies, so unknown trip counts remain dynamic.
use crate::{
    cfg::ControlFlow,
    model::{Function, InstructionKind as I},
};
use std::collections::{BTreeMap, BTreeSet};

fn components(cfg: &ControlFlow) -> Vec<BTreeSet<usize>> {
    let mut reverse = BTreeMap::<usize, Vec<usize>>::new();
    let mut visited = BTreeSet::new();
    let mut order = vec![];
    let mut work = vec![(0, false)];
    while let Some((b, post)) = work.pop() {
        if post {
            order.push(b);
            continue;
        }
        if !visited.insert(b) {
            continue;
        }
        work.push((b, true));
        for &s in &cfg.blocks[&b].successors {
            reverse.entry(s).or_default().push(b);
            work.push((s, false));
        }
    }
    let mut result = vec![];
    while let Some(root) = order.pop() {
        if !visited.contains(&root) {
            continue;
        }
        let mut component = BTreeSet::new();
        let mut stack = vec![root];
        while let Some(b) = stack.pop() {
            if visited.remove(&b) {
                component.insert(b);
                stack.extend(reverse.get(&b).into_iter().flatten().copied());
            }
        }
        if component.len() > 1 || cfg.blocks[&root].successors.contains(&root) {
            result.push(component);
        }
    }
    result
}

pub fn trial(f: &Function, free: usize) -> Option<Function> {
    let n = f.body.len();
    if n > 4096
        || free < n + 8
        || !f
            .body
            .iter()
            .enumerate()
            .any(|(pc, i)| matches!(i.kind,I::Jump(t)|I::Branch(_,t) if t<=pc))
    {
        return None;
    }
    let cfg = ControlFlow::build(&f.body).ok()?;
    for c in components(&cfg) {
        let start = *c.first()?;
        let end = cfg.blocks[c.last()?].end;
        let len = end - start;
        if len > 32
            || free - n < len * 8
            || cfg.blocks.range(start..end).any(|(b, _)| !c.contains(b))
            || cfg.blocks.iter().any(|(b, block)| {
                !c.contains(b)
                    && block
                        .successors
                        .iter()
                        .any(|s| c.contains(s) && *s != start)
            })
        {
            continue;
        }
        // Copies must have explicit transfers at the bottom. This also
        // excludes loops which only fall through into a later block.
        if !matches!(f.body[end-1].kind,I::Jump(t) if t==start) {
            continue;
        }
        if !f.body[start..end]
            .iter()
            .any(|i| matches!(i.kind,I::Branch(_,t) if t<start||t>=end))
        {
            continue;
        }
        let mut result = f.clone();
        result.body.clear();
        let extra = len * 8;
        for pc in 0..n + extra {
            let inside = (start..end + extra).contains(&pc);
            let source = if inside {
                start + (pc - start) % len
            } else if pc >= end + extra {
                pc - extra
            } else {
                pc
            };
            let mut inst = f.body[source].clone();
            if let I::Jump(t) | I::Branch(_, t) = &mut inst.kind {
                if *t >= end {
                    *t += extra;
                } else if inside && *t >= start {
                    let base = pc - source;
                    *t += base;
                    if *t == start + base && base < extra {
                        *t += len;
                    }
                }
            }
            result.body.push(inst);
        }
        ControlFlow::build(&result.body).ok()?;
        return Some(result);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Expression, Instruction, Symbol, Type};
    #[test]
    fn exits_skip_all_copies_and_last_backedge_remains() {
        let branch = |t| I::Branch(Expression::Read(Symbol(42)), t);
        let mut f = Function {
            name: Symbol(2),
            parameters: vec![],
            result: Type::Unit,
            body: vec![I::Jump(1), branch(3), I::Jump(1), I::Return]
                .into_iter()
                .map(|kind| Instruction {
                    kind,
                    origin: isla_lib::source_loc::SourceLoc::unknown(),
                })
                .collect(),
        };
        assert!(trial(&f, 19).is_none());
        let peeled = trial(&f, 20).unwrap();
        for i in 0..9 {
            assert!(matches!(peeled.body[1 + 2 * i].kind, I::Branch(_, 19)));
            assert_eq!(peeled.body[2 + 2 * i].kind, I::Jump((3 + 2 * i).min(17)));
        }
        f.body[0].kind = branch(2);
        assert!(trial(&f, 100).is_none());
    }
}
