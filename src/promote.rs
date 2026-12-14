//! Clone the closed Zig call graph of private sites, redirecting architectural
//! scalar fields into a stack frame. Never change the shared single-step ABI.
use crate::zig::{
    Binding, Container, Expression as E, Function, Module, Statement as S, Type as T,
};
use std::collections::{BTreeMap, BTreeSet};

fn id(s: &str) -> E {
    E::Identifier(s.into())
}

struct Copies {
    fields: BTreeSet<String>,
    functions: BTreeMap<String, usize>,
    pending: Vec<usize>,
}

impl Copies {
    fn invoke(&mut self, target: &mut E, args: &mut Vec<E>) {
        if let E::Identifier(name) = target {
            if let Some(index) = self.functions.get(name) {
                self.pending.push(*index);
                *name = format!("local_{name}");
                args.push(id("frame"));
            }
        }
    }

    fn expr(&mut self, e: &mut E) {
        match e {
            E::Member(base, field)
                if self.fields.contains(field)
                    && matches!(base.as_ref(), E::Member(ctx, state) if state=="state" && matches!(ctx.as_ref(),E::Identifier(v) if v=="ctx")) =>
            {
                **base = id("frame");
            }
            E::Member(x, _)
            | E::AddressOf(x)
            | E::Dereference(x)
            | E::BitNot(x)
            | E::BoolNot(x)
            | E::Try(x) => self.expr(x),
            E::Index(x, y) | E::Binary(_, x, y) => {
                self.expr(x);
                self.expr(y);
            }
            E::Block { body, result, .. } => {
                self.body(body);
                self.expr(result);
            }
            E::Tuple(xs) => {
                for x in xs {
                    self.expr(x)
                }
            }
            E::Builtin(name, xs) => {
                for x in xs.iter_mut() {
                    self.expr(x)
                }
                if *name == "call" {
                    let [modifier, target, E::Tuple(args)] = xs.as_mut_slice() else {
                        unreachable!()
                    };
                    self.invoke(target, args);
                    *modifier = E::EnumLiteral("auto".into());
                }
            }
            E::Struct(xs) => {
                for (_, x) in xs {
                    self.expr(x)
                }
            }
            E::Call(target, args) => {
                for arg in args.iter_mut() {
                    self.expr(arg)
                }
                self.expr(target);
                self.invoke(target, args);
            }
            E::Select(x, y, z) => {
                self.expr(x);
                self.expr(y);
                self.expr(z);
            }
            E::Container(..)
            | E::Undefined
            | E::Null
            | E::Identifier(_)
            | E::String(_)
            | E::Integer(_)
            | E::Bool(_)
            | E::Type(_)
            | E::EnumLiteral(_) => {}
        }
    }
    fn body(&mut self, body: &mut [S]) {
        for stmt in body {
            match stmt {
                S::Store { target, value } => {
                    self.expr(target);
                    self.expr(value)
                }
                S::Assign { value, .. }
                | S::Constant { value, .. }
                | S::Variable { value, .. }
                | S::Continue { value, .. }
                | S::Discard(value)
                | S::Return(value)
                | S::Evaluate(value) => self.expr(value),
                S::If { condition, body } | S::While { condition, body } => {
                    self.expr(condition);
                    self.body(body)
                }
                S::Switch { value, arms } | S::LabelledSwitch { value, arms, .. } => {
                    self.expr(value);
                    for (_, body) in arms {
                        self.body(body)
                    }
                }
                S::Fail(_) | S::Unreachable | S::ReturnVoid => {}
            }
        }
    }
}

pub fn apply(
    module: &mut Module,
    program: &crate::model::Program,
    regions: &BTreeMap<u64, Vec<u64>>,
) {
    if regions.is_empty() {
        return;
    }
    let functions: BTreeMap<_, _> = module
        .functions
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.exported)
        .map(|(i, f)| (f.name.clone(), i))
        .collect();
    let pending = regions
        .values()
        .flatten()
        .map(|pc| functions[&format!("instruction_{pc:x}")])
        .collect();
    let mut fields = BTreeMap::new();
    for reg in [
        "rip", "rflags", "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rsp", "rbp", "r8", "r9", "r10",
        "r11", "r12", "r13", "r14", "r15",
    ] {
        if let Some(sym) = program.find(reg)
            && let Some(ty) = program.registers.get(&sym)
        {
            fields.insert(format!("g{}", sym.0), Some(crate::direct::typed(ty)));
        }
    }
    let mut copies = Copies {
        fields: fields.keys().cloned().collect(),
        functions,
        pending,
    };
    module.bindings.push(Binding {
        name: "RegionFrame".into(),
        public: false,
        value: E::Container(Container::Struct, fields.into_iter().collect()),
    });
    let mut done = BTreeSet::new();
    while let Some(i) = copies.pending.pop() {
        if !done.insert(i) {
            continue;
        }
        let mut f: Function = module.functions[i].clone();
        f.name = format!("local_{}", f.name);
        f.parameters.push((
            "frame".into(),
            T::Pointer(Box::new(T::Named(vec!["RegionFrame".into()]))),
        ));
        copies.body(&mut f.body);
        f.body
            .insert(0, S::Discard(E::AddressOf(Box::new(id("frame")))));
        module.functions.push(f);
    }
}
