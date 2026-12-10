//! Structured Zig control transfers. Guest destinations always come from the
//! model's canonical PC, and an undiscovered destination requests host code.
use crate::zig::{Binding, Expression as E, Function, Module, Statement as S, Type};

fn generate(groups: Vec<Vec<u64>>, regions: bool) -> Module {
    let context = || E::Identifier("context".into());
    let mut module = Module::default();
    module.bindings.push(Binding {
        name: "model".into(),
        public: false,
        value: E::Builtin("import", vec![E::String("semantics.zig".into())]),
    });
    module.bindings.push(Binding {
        name: "runtime".into(),
        public: false,
        value: E::Builtin("import", vec![E::String("flow.zig".into())]),
    });
    module.bindings.push(Binding {
        name: "run".into(),
        public: true,
        value: E::Identifier("dispatch".into()),
    });
    let function = |name: String, body| Function {
        name,
        exported: false,
        c_calling_convention: true,
        parameters: vec![(
            "context".into(),
            Type::Pointer(Box::new(Type::Named(vec![
                "runtime".into(),
                "Context".into(),
            ]))),
        )],
        result: Type::Void,
        body,
    };
    let call = |name: String| S::Evaluate(E::Call(Box::new(E::Identifier(name)), vec![context()]));
    let ready = || S::If {
        condition: E::BoolNot(Box::new(E::Call(
            Box::new(E::Member(
                Box::new(E::Identifier("runtime".into())),
                "ready".into(),
            )),
            vec![context()],
        ))),
        body: vec![S::ReturnVoid],
    };
    let mut arms = Vec::new();
    for (index, group) in groups.into_iter().enumerate() {
        let name = format!("entry_{index}");
        let mut region_arms = Vec::new();
        for address in group {
            arms.push((Some(E::Integer(address.into())), vec![call(name.clone())]));
            let mut body = vec![S::Evaluate(E::Call(
                Box::new(E::Member(
                    Box::new(E::Identifier("runtime".into())),
                    "staged".into(),
                )),
                vec![
                    context(),
                    E::Integer(address.into()),
                    E::Member(
                        Box::new(E::Identifier("model".into())),
                        format!("entry_{address:x}"),
                    ),
                ],
            ))];
            if regions {
                body.push(ready());
                body.push(S::Continue {
                    label: "flow".into(),
                    value: E::Member(Box::new(context()), "pc".into()),
                });
                region_arms.push((Some(E::Integer(address.into())), body));
            } else {
                module.functions.push(function(name.clone(), body));
            }
        }
        if regions {
            region_arms.push((None, vec![S::ReturnVoid]));
            module.functions.push(function(
                name,
                vec![S::LabelledSwitch {
                    label: "flow".into(),
                    value: E::Member(Box::new(context()), "pc".into()),
                    arms: region_arms,
                }],
            ));
        }
    }
    arms.push((None, vec![call("generic".into())]));
    module.functions.push(function(
        "generic".into(),
        vec![S::Evaluate(E::Call(
            Box::new(E::Member(
                Box::new(E::Identifier("runtime".into())),
                "generic".into(),
            )),
            vec![context()],
        ))],
    ));
    module.functions.push(function(
        "dispatch".into(),
        vec![S::While {
            condition: E::Call(
                Box::new(E::Member(
                    Box::new(E::Identifier("runtime".into())),
                    "ready".into(),
                )),
                vec![context()],
            ),
            body: vec![S::Switch {
                value: E::Member(Box::new(context()), "pc".into()),
                arms,
            }],
        }],
    ));
    module
}

pub fn blocks(addresses: impl Iterator<Item = u64>) -> Module {
    generate(addresses.map(|address| vec![address]).collect(), false)
}

pub fn regions(addresses: impl Iterator<Item = u64>) -> Module {
    let addresses: Vec<_> = addresses.collect();
    generate(addresses.chunks(32).map(<[u64]>::to_vec).collect(), true)
}

pub fn grouped_regions(groups: Vec<Vec<u64>>) -> Module {
    generate(groups, true)
}
