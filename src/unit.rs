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

/// Each unit contributes one address-independent function pointer.
pub(crate) fn imports(module: &mut Module, count: usize) {
    let mut entries = Vec::with_capacity(count);
    for unit in 0..count {
        let external = dispatcher(unit);
        entries.push(E::AddressOf(Box::new(id(&external.name))));
        module.external_functions.push(external);
    }
    let value = if let Some(first) = entries.first() {
        module.bindings.push(Binding {
            name: "Unit".into(),
            public: false,
            value: E::Builtin("TypeOf", vec![first.clone()]),
        });
        E::Tuple(entries).as_type(T::Array(count, Box::new(T::Named(vec!["Unit".into()]))))
    } else {
        E::Tuple(entries)
    };
    module.bindings.push(Binding {
        name: "units".into(),
        public: true,
        value,
    });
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
