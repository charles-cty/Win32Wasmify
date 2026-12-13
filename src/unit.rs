//! Link independent instruction units with a pointer to the canonical context,
//! scalar payloads and explicit status codes. Zig error numbers stay private.
use crate::model::Type;
use crate::translate::Entry;
use crate::zig::{Binding, Expression as E, Function, Module, Statement as S, Type as T};
use std::collections::BTreeSet;

fn id(name: &str) -> E {
    E::Identifier(name.into())
}

fn call(name: &str, arguments: Vec<E>) -> E {
    E::Call(Box::new(id(name)), arguments)
}

fn runtime(name: &str, argument: E) -> E {
    E::Call(
        Box::new(E::Member(Box::new(id("rt")), name.into())),
        vec![argument],
    )
}

fn context() -> (String, T) {
    (
        "ctx".into(),
        T::Pointer(Box::new(T::Named(vec!["Context".into()]))),
    )
}

fn interface(name: String, parameters: Vec<(String, T)>) -> Function {
    Function {
        name,
        exported: false,
        c_calling_convention: true,
        parameters,
        result: T::Unsigned(32),
        body: vec![],
    }
}

fn dispatcher(unit: usize) -> Function {
    interface(
        format!("w32w_unit_{unit}"),
        vec![context(), ("address".into(), T::Unsigned(64))],
    )
}

pub(crate) fn export(module: &mut Module, unit: usize) {
    let mut function = dispatcher(unit);
    function.exported = true;
    function.body.push(S::Return(runtime(
        "entryStatus",
        call("execute", vec![id("ctx"), id("address")]),
    )));
    module.functions.push(function);
}

pub(crate) fn import(module: &mut Module, unit: usize, addresses: &[u64]) {
    let external = dispatcher(unit);
    let name = format!("enter_{unit}");
    let pc = E::Builtin(
        "field",
        vec![
            E::Member(Box::new(id("ctx")), "state".into()),
            E::Member(Box::new(id("registers")), "rip".into()),
        ],
    );
    let status = call(&external.name, vec![id("ctx"), pc]);
    module.external_functions.push(external);
    module.functions.push(Function {
        name: name.clone(),
        exported: false,
        c_calling_convention: false,
        parameters: vec![context()],
        result: T::ErrorUnion(
            Box::new(T::Named(vec!["rt".into(), "Error".into()])),
            Box::new(T::Bool),
        ),
        body: vec![S::Return(runtime("entryResult", status))],
    });
    for pc in addresses {
        module.bindings.push(Binding {
            name: format!("entry_{pc:x}"),
            public: true,
            value: id(&name),
        });
    }
}

/// The owning object emits one typed adapter. Other units import the same
/// symbol. A payload word always carries the exact unsigned bit pattern.
pub(crate) fn invoke(
    module: &mut Module,
    emitted: &mut BTreeSet<usize>,
    unit: usize,
    entry: &Entry,
    register: Option<&Type>,
    local: String,
    arguments: Vec<E>,
) -> S {
    let template = entry.template.expect("AOT entry without a template");
    let name = format!("w32w_template_{}", template.index);
    if emitted.insert(template.index) {
        let mut parameters = vec![context()];
        let mut values = vec![id("ctx")];
        let operands = entry
            .operands
            .iter()
            .map(|value| Type::Bits(value.bits().unwrap().width));
        for (i, ty) in operands.chain(register.cloned()).enumerate() {
            let parameter = format!("p{i}");
            values.push(id(&parameter).cast(crate::direct::typed(&ty)));
            parameters.push((parameter, T::Unsigned(64)));
        }
        let mut adapter = interface(name.clone(), parameters);
        if template.unit == unit {
            adapter.exported = true;
            adapter
                .body
                .push(S::Return(runtime("templateStatus", call(&local, values))));
            module.functions.push(adapter);
        } else {
            module.external_functions.push(adapter);
        }
    }
    let status = E::Builtin(
        "call",
        vec![
            E::EnumLiteral("never_inline".into()),
            id(&name),
            E::Tuple(arguments),
        ],
    );
    S::Evaluate(E::Try(Box::new(runtime("templateResult", status))))
}
