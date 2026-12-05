//! Architectural entry state and dispatch through the model's own decoder.

use num_bigint::BigInt;
use num_traits::ToPrimitive;

use crate::execute::{Failure, FailureKind, Machine};
use crate::model::Program;
use crate::value::Value;

pub struct X86<'a> {
    pub machine: Machine<'a>,
    pub guest_instructions: u64,
}

impl<'a> X86<'a> {
    pub fn user64(program: &'a Program) -> Result<Self, Failure> {
        let mut runtime = Self {
            machine: Machine::new(program)?,
            guest_instructions: 0,
        };
        runtime.configure("set64bit", 1.into())?;
        runtime.configure("app_view", 1.into())?;
        runtime.configure("rflags", 2.into())?;
        Ok(runtime)
    }

    pub fn configure(&mut self, name: &str, value: BigInt) -> Result<(), Failure> {
        self.machine.call_checked(
            "__SetConfig",
            vec![Value::String(name.into()), Value::Integer(value)],
        )?;
        Ok(())
    }

    pub fn register(&self, name: &str) -> Result<&Value, Failure> {
        let symbol = self.machine.program.find(name).ok_or_else(|| Failure {
            kind: FailureKind::Capability(format!("register {name} is absent")),
            trace: vec![],
        })?;
        self.machine.globals.get(&symbol).ok_or_else(|| Failure {
            kind: FailureKind::InvalidModel(format!(
                "{name} is not initialized architectural state"
            )),
            trace: vec![],
        })
    }

    pub fn pc(&self) -> Result<u64, Failure> {
        self.register("rip")?
            .bits()
            .ok()
            .and_then(|bits| bits.value.to_u64())
            .ok_or_else(|| Failure {
                kind: FailureKind::InvalidModel("RIP does not fit the guest address width".into()),
                trace: vec![],
            })
    }

    pub fn step(&mut self) -> Result<(), Failure> {
        self.machine
            .call_checked("x86_fetch_decode_execute", vec![Value::Unit])?;
        self.guest_instructions += 1;
        Ok(())
    }

    pub fn run_until(&mut self, stop: u64, budget: u64) -> Result<(), Failure> {
        for _ in 0..budget {
            if self.pc()? == stop {
                return Ok(());
            }
            self.step()?;
        }
        if self.pc()? == stop {
            return Ok(());
        }
        Err(Failure {
            kind: FailureKind::Limit("guest instruction budget exhausted".into()),
            trace: vec![],
        })
    }
}
