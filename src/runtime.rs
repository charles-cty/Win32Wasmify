//! Architectural entry state and dispatch through the model's own decoder.

use num_bigint::BigInt;
use num_traits::ToPrimitive;

use crate::execute::{Failure, FailureKind, Machine};
use crate::model::Program;
use crate::value::{Bits, Value};

#[derive(Clone)]
pub struct X86<'a> {
    pub machine: Machine<'a>,
    pub guest_instructions: u64,
    pub model_steps: u64,
}

impl<'a> X86<'a> {
    pub fn user32(program: &'a Program) -> Result<Self, Failure> {
        let mut runtime = Self {
            machine: Machine::new(program)?,
            guest_instructions: 0,
            model_steps: 0,
        };
        // The application profile uses flat 32-bit code and data segments.
        let attributes = program.find("seg_hidden_attrs").ok_or_else(|| Failure {
            kind: FailureKind::Capability("segment attributes are absent".into()),
            trace: vec![],
        })?;
        let limits = program.find("seg_hidden_limits").ok_or_else(|| Failure {
            kind: FailureKind::Capability("segment limits are absent".into()),
            trace: vec![],
        })?;
        let selectors = program.find("seg_visibles").ok_or_else(|| Failure {
            kind: FailureKind::Capability("segment selectors are absent".into()),
            trace: vec![],
        })?;
        let Value::Vector(mut values) = runtime.machine.globals[&attributes].clone() else {
            return Err(Failure {
                kind: FailureKind::InvalidModel("segment attribute vector type".into()),
                trace: vec![],
            });
        };
        for value in &mut values {
            *value = Value::Bits(Bits::new(16, 0xcf3u32.into()));
        }
        values[1] = Value::Bits(Bits::new(16, 0xcfbu32.into()));
        runtime
            .machine
            .globals
            .insert(attributes, Value::Vector(values));
        runtime.machine.globals.insert(
            selectors,
            Value::Vector(vec![Value::Bits(Bits::new(16, 0x23u32.into())); 6]),
        );
        runtime.machine.globals.insert(
            limits,
            Value::Vector(vec![Value::Bits(Bits::new(32, u32::MAX.into())); 6]),
        );
        runtime.initialize_application()?;
        Ok(runtime)
    }

    pub fn user64(program: &'a Program) -> Result<Self, Failure> {
        let mut runtime = Self {
            machine: Machine::new(program)?,
            guest_instructions: 0,
            model_steps: 0,
        };
        runtime.configure("set64bit", 1.into())?;
        runtime.initialize_application()?;
        Ok(runtime)
    }

    fn initialize_application(&mut self) -> Result<(), Failure> {
        self.configure("app_view", 1.into())?;
        self.configure("rflags", 2.into())?;
        self.configure("cr4", 0x600u32.into())
    }

    pub fn configure(&mut self, name: &str, value: BigInt) -> Result<(), Failure> {
        self.machine.call_checked(
            "__SetConfig",
            vec![Value::String(name.into()), Value::Integer(value)],
        )?;
        Ok(())
    }

    pub fn thread_base(&mut self, guest64: bool, address: u64) -> Result<(), Failure> {
        for (name, index) in if guest64 {
            vec![("seg_hidden_bases", 5), ("msrs", 2)]
        } else {
            vec![("seg_hidden_bases", 4)]
        } {
            let symbol = self.machine.program.find(name).ok_or_else(|| Failure {
                kind: FailureKind::InvalidModel(format!("missing {name}")),
                trace: vec![],
            })?;
            let Value::Vector(mut values) = self.register(name)?.clone() else {
                return Err(Failure {
                    kind: FailureKind::InvalidModel(format!("{name} is not a vector")),
                    trace: vec![],
                });
            };
            values[index] = Value::Bits(Bits::new(64, address.into()));
            self.machine.globals.insert(symbol, Value::Vector(values));
        }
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
        self.model_steps += 1;
        if self
            .register("repeat_pending")?
            .bits()
            .ok()
            .and_then(|b| b.value.to_u8())
            == Some(0)
        {
            self.guest_instructions += 1;
        }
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
            kind: FailureKind::Limit("model step budget exhausted".into()),
            trace: vec![],
        })
    }
}
