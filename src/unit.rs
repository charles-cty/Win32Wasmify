//! Link independent instruction units with a pointer to the canonical context,
//! scalar payloads and explicit status codes. Zig error numbers stay private.
use crate::model::{Program, Symbol, Type};
use crate::translate::Entry;
use crate::value::Value;
use crate::zig::{Binding, Expression as E, Function, Module, Statement as S, Type as T};
use num_traits::ToPrimitive;
use std::collections::{BTreeMap, BTreeSet, HashMap};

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
        vec![
            context(),
            ("address".into(), T::Unsigned(64)),
            ("offset".into(), T::Unsigned(32)),
        ],
    )
}

pub(crate) fn export(module: &mut Module, unit: usize) {
    let mut function = dispatcher(unit);
    function.exported = true;
    function.body.push(S::Return(runtime(
        "entryStatus",
        call(
            "execute",
            vec![
                id("ctx"),
                E::Call(
                    Box::new(E::Member(
                        Box::new(E::Member(Box::new(id("rt")), "Site".into())),
                        "init".into(),
                    )),
                    vec![
                        id("address"),
                        E::Builtin("embedFile", vec![E::String(format!("unit_{unit}.bin"))]),
                        id("offset"),
                    ],
                ),
            ],
        ),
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

pub(crate) struct Handler {
    pub tag: u32,
    pub packed: bool,
}

/// A unit emits one wrapper per compatible guard and write layout. The
/// dispatch record supplies a byte offset into this unit's payload.
pub(crate) struct Layout {
    pub unit: usize,
    pub handlers: BTreeMap<u64, Handler>,
    pub offsets: BTreeMap<u64, u32>,
    pub bytes: Vec<u8>,
}

#[derive(PartialEq, Eq, Hash)]
struct Key<'a> {
    template: usize,
    inputs: Vec<(Symbol, &'a Value)>,
    writes: Vec<Symbol>,
    register: Option<Symbol>,
    length: usize,
}

impl<'a> Key<'a> {
    fn packed(entry: &'a Entry, program: &Program, rip: Option<Symbol>) -> Option<Self> {
        let rip = rip?;
        if !entry.events.is_empty()
            || entry.inputs.get(&rip)?.bits().ok()?.value.to_u64()? != entry.address
            || entry.fetches.is_empty()
            || !entry
                .fetches
                .keys()
                .enumerate()
                .all(|(i, &pc)| entry.address.checked_add(i as u64) == Some(pc))
            || !entry
                .writes
                .keys()
                .all(|symbol| matches!(program.registers.get(symbol), Some(Type::Bits(1..=64))))
        {
            return None;
        }
        Some(Self {
            template: entry.template?.index,
            inputs: entry
                .inputs
                .iter()
                .filter(|(symbol, _)| **symbol != rip)
                .map(|(&id, value)| (id, value))
                .collect(),
            writes: entry.writes.keys().copied().collect(),
            register: entry.register,
            length: entry.fetches.len(),
        })
    }
}

impl Layout {
    pub fn new(
        unit: usize,
        program: &Program,
        entries: &BTreeMap<u64, Entry>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut handlers = BTreeMap::new();
        let mut offsets = BTreeMap::new();
        let mut bytes = Vec::new();
        let mut tags = HashMap::new();
        let rip = program.find("rip");
        for (&pc, entry) in entries {
            let next = u32::try_from(handlers.len())?;
            let key = Key::packed(entry, program, rip);
            let packed = key.is_some();
            let tag = key.map_or(next, |key| *tags.entry(key).or_insert(next));
            if tag == next {
                handlers.insert(pc, Handler { tag, packed });
            }
            offsets.insert(pc, u32::try_from(bytes.len())?);
            bytes.extend_from_slice(&tag.to_le_bytes());
            if packed {
                for word in entry.writes.values().chain(&entry.operands) {
                    let value = word
                        .bits()?
                        .value
                        .to_u64()
                        .ok_or("AOT operand exceeds 64 bits")?;
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                bytes.extend(entry.fetches.values().copied());
            }
        }
        Ok(Self {
            unit,
            handlers,
            offsets,
            bytes,
        })
    }
}
