//! Automatic, bounded selection of typed Sail functions for the model runtime.
use std::collections::BTreeMap;

use serde::Serialize;

use crate::effects::Analysis;
use crate::execute::Machine;
use crate::model::Program;
use crate::specialize::{self, Budget, Manifest, Usage};
use crate::zig::{Binding, Expression, Module, Statement};

#[derive(Default, Serialize)]
pub struct Report {
    pub accepted: BTreeMap<String, Manifest>,
    pub rejected: BTreeMap<String, String>,
    usage: Usage,
}

pub struct Generated {
    pub module: Module,
    pub report: Report,
}

pub struct Instructions {
    pub functions: Vec<crate::zig::Function>,
    pub binding: Binding,
    pub report: Report,
}

pub fn instructions<'a>(
    program: &'a Program,
    analysis: &Analysis,
    reference: &mut Machine<'a>,
    stages: &mut BTreeMap<u64, crate::stage::Entry>,
) -> Instructions {
    let mut report = Report::default();
    let mut functions = Vec::new();
    let mut entries = Vec::new();
    for (address, stage) in stages {
        let budget = Budget {
            model_steps: 2_000_000_u64
                .saturating_sub(report.usage.steps)
                .min(100_000),
            nodes: 100_000_usize.saturating_sub(report.usage.nodes).min(20_000),
            frames: 128,
        };
        match specialize::instruction(
            program,
            stage,
            analysis,
            reference,
            budget,
            &mut report.usage,
        ) {
            Ok(generated) => {
                if let Some(guard) = generated.guard {
                    functions.push(guard);
                }
                functions.push(generated.function);
                entries.push(generated.entry);
                stage.inputs.extend(generated.guards);
                stage.fetches.extend(generated.fetches);
                report
                    .accepted
                    .insert(address.to_string(), generated.manifest);
            }
            Err(error) => {
                report
                    .rejected
                    .insert(address.to_string(), error.to_string());
            }
        }
    }
    Instructions {
        functions,
        report,
        binding: Binding {
            name: "instruction_set".into(),
            public: true,
            value: Expression::Block {
                label: "instructions".into(),
                body: vec![Statement::Evaluate(Expression::Builtin(
                    "setEvalBranchQuota",
                    vec![Expression::Integer(1_000_000.into())],
                ))],
                result: Box::new(Expression::Call(
                    Box::new(Expression::Member(
                        Box::new(Expression::Identifier("abi".into())),
                        "instructionSet".into(),
                    )),
                    vec![Expression::Tuple(entries)],
                )),
            },
        },
    }
}

pub fn runtime<'a>(
    program: &'a Program,
    analysis: &Analysis,
    reference: &mut Machine<'a>,
) -> Generated {
    let mut report = Report::default();
    let mut module = Module::default();
    let mut entries = Vec::new();
    for symbol in program.functions.keys() {
        let steps = 4_000_000_u64.saturating_sub(report.usage.steps).min(50_000);
        let nodes = 200_000_usize.saturating_sub(report.usage.nodes).min(10_000);
        let name = program.decoded_name(*symbol);
        if steps == 0 || nodes == 0 {
            report
                .rejected
                .insert(name, "runtime specialization budget exhausted".into());
            continue;
        }
        match specialize::internal(
            program,
            *symbol,
            analysis,
            reference,
            Budget {
                model_steps: steps,
                nodes,
                frames: 64,
            },
            &mut report.usage,
        ) {
            Ok(generated) => {
                entries.push(generated.entry);
                module.functions.push(generated.function);
                report.accepted.insert(name, generated.manifest);
            }
            Err(error) => {
                report.rejected.insert(name, error.to_string());
            }
        }
    }
    module.bindings.push(Binding {
        name: "abi".into(),
        public: false,
        value: Expression::Builtin("import", vec![Expression::String("compiled.zig".into())]),
    });
    module.bindings.push(Binding {
        name: "data".into(),
        public: true,
        value: Expression::Builtin("embedFile", vec![Expression::String("model.bin".into())]),
    });
    module.bindings.push(Binding {
        name: "dispatch".into(),
        public: true,
        value: Expression::Block {
            label: "table".into(),
            body: vec![Statement::Evaluate(Expression::Builtin(
                "setEvalBranchQuota",
                vec![Expression::Integer(1_000_000.into())],
            ))],
            result: Box::new(Expression::Call(
                Box::new(Expression::Member(
                    Box::new(Expression::Identifier("abi".into())),
                    "table".into(),
                )),
                vec![
                    Expression::Integer(program.symbols.len().into()),
                    Expression::Tuple(entries),
                ],
            )),
        },
    });
    Generated { module, report }
}
