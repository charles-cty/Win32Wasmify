//! One record per published site. A decoder can suggest edges but cannot prove
//! them. Retain the residual control flow independently of those suggestions.
use crate::{
    effects::{Analysis, Effects},
    model::Program,
    translate::Entry,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub(crate) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) struct Index {
    output: BufWriter<File>,
    bits: u32,
    templates: BTreeMap<usize, Effects>,
    images: Vec<(u64, u64)>,
}

impl Index {
    pub fn new(
        dir: &Path,
        model: &Program,
        bits: u32,
        profile: crate::backend::Profile,
        origin: Value,
    ) -> Result<Self> {
        let images = origin["images"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|image| {
                let base = u64::from_str_radix(
                    image["base"].as_str().unwrap().trim_start_matches("0x"),
                    16,
                )
                .unwrap();
                (base, image["length"].as_u64().unwrap())
            })
            .collect();
        let mut output = BufWriter::new(File::create(dir.join("guest-map.jsonl"))?);
        writeln!(
            output,
            "{}",
            json!({"schema":1,"kind":"header","profile":profile,
            "registers":model.registers,"structs":model.structs,"guest_bits":bits,"origin":origin,"model":model.identity,"compiler":env!("W32W_COMPILER_ID")})
        )?;
        output.flush()?;
        Ok(Self {
            output,
            bits,
            templates: BTreeMap::new(),
            images,
        })
    }

    pub fn batch(
        &mut self,
        p: &Program,
        entries: &BTreeMap<u64, Entry>,
        layout: Option<(&crate::unit::Layout, u32)>,
    ) -> Result<()> {
        let analysis = Analysis::compute(p);
        let unit = layout.map(|(l, _)| l.unit);
        let locations: BTreeMap<_, _> = layout
            .into_iter()
            .flat_map(|(l, base)| {
                l.owners.iter().map(move |&(pc, owner, off)| {
                    let tag = u32::from_le_bytes(l.bytes[off as usize..][..4].try_into().unwrap());
                    (pc, json!({"unit":owner,"site":base+off,"handler":tag}))
                })
            })
            .collect();
        if let Some((layout, _)) = layout {
            for (start, pcs) in &layout.regions {
                let boundaries: Vec<_>=pcs.iter().enumerate().map(|(n,pc)|json!({"pc":format!("{pc:#x}"),"completed":n,"state":"canonical"})).collect();
                writeln!(
                    self.output,
                    "{}",
                    json!({"kind":"region","unit":unit,"start":format!("{start:#x}"),"boundaries":boundaries})
                )?;
            }
        }
        let mut factory = iced_x86::InstructionInfoFactory::new();
        for entry in entries.values() {
            let template = entry.template.map(|t| t.index);
            let effect = if let Some(t) = template {
                self.templates
                    .entry(t)
                    .or_insert_with(|| analysis.effects[&entry.function].clone())
                    .clone()
            } else {
                analysis.effects[&entry.function].clone()
            };
            let pc = entry.address;
            let image = self
                .images
                .iter()
                .enumerate()
                .find_map(|(i, &(base, length))| {
                    let rva = pc.checked_sub(base)?;
                    (rva < length).then(|| json!({"index":i,"rva":format!("{rva:#x}")}))
                });
            let mut reads = effect.reads_state.clone();
            reads.extend(entry.register);
            let mut writes = effect.writes_state.clone();
            writes.extend(entry.writes.keys().copied());
            let names = |ids: &std::collections::BTreeSet<_>| {
                ids.iter()
                    .map(|&id| {
                        if p.name(id).starts_with('z') {
                            p.decoded_name(id)
                        } else {
                            p.name(id).to_owned()
                        }
                    })
                    .collect::<Vec<_>>()
            };
            let guard = entry
                .fetches
                .iter()
                .map(|(a, b)| json!([format!("{a:#x}"), b]))
                .collect::<Vec<_>>();
            let prefix: Vec<_> = (0..15)
                .map_while(|i| entry.fetches.get(&pc.checked_add(i)?).copied())
                .collect();
            let operands = entry
                .operands
                .iter()
                .map(|v| v.to_json(p))
                .collect::<Vec<_>>();
            let anchor = unit.map(|u| entry.template.map_or(u, |t| t.unit));
            let record = json!({"kind":"site","image":image,"pc":format!("{pc:#x}"),"implementation":locations.get(&pc).cloned().unwrap_or_else(||json!({"export":"w32w_code_enter"})),
                "ir":{"unit":anchor,"function":entry.function.0},"template":template,
                "operands":operands,"register":entry.register.map(|r|p.decoded_name(r)),
                "guard":{"execute":guard,"inputs":entry.inputs},"staged_writes":entry.writes,
                "reads":names(&reads),"writes":names(&writes),"residual_effects":effect,
                "decoded":decoded(self.bits,pc,&prefix,&mut factory),
                "successors":edges(self.bits,pc,&prefix),"recovery":{"before":format!("{pc:#x}"),"state":"canonical"}});
            writeln!(self.output, "{record}")?;
        }
        // Save typed expressions, ordered calls and branch targets once per
        // body, before the unit releases its temporary symbol space.
        for f in p.functions.values() {
            let body = f.body.iter().map(|i| &i.kind).collect::<Vec<_>>();
            let calls: BTreeMap<_, _> = analysis.calls[&f.name]
                .iter()
                .filter(|id| !p.functions.contains_key(id))
                .map(|&id| (id.0, p.decoded_name(id)))
                .collect();
            writeln!(
                self.output,
                "{}",
                json!({"kind":"ir","unit":unit,"function":f.name.0,"parameters":f.parameters,
                "externals":calls,"body":body})
            )?;
        }
        self.output.flush()?;
        Ok(())
    }
}

// iced-x86 uses its own flag numbering, distinct from architectural masks.
// Publish names and keep FPU condition codes distinguishable from RFLAGS.
fn flag_names(bits: u32) -> Vec<&'static str> {
    use iced_x86::RflagsBits as F;
    [
        (F::CF, "CF"),
        (F::PF, "PF"),
        (F::AF, "AF"),
        (F::ZF, "ZF"),
        (F::SF, "SF"),
        (F::IF, "IF"),
        (F::DF, "DF"),
        (F::OF, "OF"),
        (F::AC, "AC"),
        (F::UIF, "UIF"),
        (F::C0, "C0"),
        (F::C1, "C1"),
        (F::C2, "C2"),
        (F::C3, "C3"),
    ]
    .into_iter()
    .filter_map(|(mask, name)| (bits & mask != 0).then_some(name))
    .collect()
}

// This view is advisory. Decode only contiguous guarded bytes, never data
// from the rest of a snapshot that can change without rejecting this entry.
fn decoded(
    bits: u32,
    pc: u64,
    bytes: &[u8],
    factory: &mut iced_x86::InstructionInfoFactory,
) -> Value {
    use iced_x86::{Decoder, DecoderOptions, OpKind};
    let i = Decoder::with_ip(bits, bytes, pc, DecoderOptions::NONE).decode();
    if i.is_invalid() {
        return Value::Null;
    }
    let info = factory.info(&i);
    let operands = (0..i.op_count())
        .map(|n| {
            let kind = i.op_kind(n);
            let mut op =
                json!({"kind":format!("{kind:?}"),"access":format!("{:?}",info.op_access(n))});
            if kind == OpKind::Register {
                op["register"] = json!(format!("{:?}", i.op_register(n)));
            } else if let Ok(value) = i.try_immediate(n) {
                op["immediate"] = json!(format!("{value:#x}"));
            }
            op
        })
        .collect::<Vec<_>>();
    let registers = info
        .used_registers()
        .iter()
        .map(|r| {
            json!({
                "name":format!("{:?}",r.register()),"access":format!("{:?}",r.access())
            })
        })
        .collect::<Vec<_>>();
    let memory = info
        .used_memory()
        .iter()
        .map(|m| {
            let size = m.memory_size().size();
            json!({"access":format!("{:?}",m.access()),"bytes":(size != 0).then_some(size),
            "address_size":format!("{:?}",m.address_size()),"segment":format!("{:?}",m.segment()),
            "base":format!("{:?}",m.base()),"index":format!("{:?}",m.index()),"scale":m.scale(),
            "displacement":format!("{:#x}",m.displacement()),"fault_pc":format!("{pc:#x}")})
        })
        .collect::<Vec<_>>();
    json!({"evidence":"suggested","source":"iced-x86","mnemonic":format!("{:?}",i.mnemonic()),
        "bytes":&bytes[..i.len()],"operands":operands,"registers":registers,"memory":memory,
        "flags":{"read":flag_names(i.rflags_read()),"written":flag_names(i.rflags_written()),
            "cleared":flag_names(i.rflags_cleared()),"set":flag_names(i.rflags_set()),
            "undefined":flag_names(i.rflags_undefined())}})
}

fn edges(bits: u32, pc: u64, bytes: &[u8]) -> Value {
    use iced_x86::{Decoder, DecoderOptions, FlowControl::*};
    let i = Decoder::with_ip(bits, bytes, pc, DecoderOptions::NONE).decode();
    let mut edges = vec![];
    if !i.is_invalid() {
        if matches!(
            i.flow_control(),
            Next | ConditionalBranch | Call | IndirectCall
        ) {
            edges.push(json!({"kind":"fallthrough","to":format!("{:#x}",i.next_ip()),"evidence":"suggested"}));
        }
        if matches!(
            i.flow_control(),
            ConditionalBranch | UnconditionalBranch | Call
        ) && matches!(
            i.op0_kind(),
            iced_x86::OpKind::NearBranch16
                | iced_x86::OpKind::NearBranch32
                | iced_x86::OpKind::NearBranch64
        ) {
            edges.push(json!({"kind":"taken","to":format!("{:#x}",i.near_branch_target()),"condition":format!("{:?}",i.condition_code()),"evidence":"suggested"}));
        }
    }
    // Independent ISA check for unprefixed JB rel8 on normal completion.
    // Restrict both results to the flat, non-wrapping low address range.
    // This certificate concerns architectural successors only. It never
    // selects executable semantics or permits elimination of another exit.
    let certified = (|| {
        let [0x72, displacement, ..] = bytes else {
            return None;
        };
        let code = match bits {
            32 => iced_x86::Code::Jb_rel8_32,
            64 => iced_x86::Code::Jb_rel8_64,
            _ => return None,
        };
        let next = u32::try_from(pc).ok()?.checked_add(2)?;
        let taken = next.checked_add_signed(*displacement as i8 as i32)?;
        (i.code() == code
            && i.next_ip() == u64::from(next)
            && i.near_branch_target() == u64::from(taken)
            && edges.len() == 2)
            .then_some(*displacement as i8)
    })();
    if let Some(displacement) = certified {
        for (edge, condition) in edges.iter_mut().zip(["CF == 0", "CF == 1"]) {
            edge["when"] = json!(condition);
            edge["evidence"] = json!("proven");
            edge["proof"] = json!({"rule":"Intel SDM Jcc JB rel8","scope":"flat-normal-completion",
                "next":format!("{:#x}",pc+2),"displacement":displacement});
        }
    }
    let target = (!i.is_invalid()
        && matches!(i.flow_control(), IndirectBranch | IndirectCall)
        && i.op0_kind() == iced_x86::OpKind::Register)
        .then(|| format!("{:?}", i.op0_register()));
    edges.push(json!({"kind":"unknown","register":target}));
    Value::Array(edges)
}

#[cfg(test)]
mod tests {
    use super::edges;

    #[test]
    fn short_branch_certificates_require_complete_nonwrapping_guards() {
        for bits in [32, 64] {
            let branch = edges(bits, 0x1000, &[0x72, 0xfe]);
            assert_eq!(branch[1]["to"], "0x1000");
            assert_eq!(branch[1]["evidence"], "proven");
            assert_eq!(branch[2]["kind"], "unknown");
            for (pc, bytes) in [
                (0, &[0x72, 0x80][..]),
                (0, &[0x72]),
                (0, &[0x66, 0x72, 0]),
                (0xffff_fffe, &[0x72, 1]),
            ] {
                assert!(
                    edges(bits, pc, bytes)
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|e| e["evidence"] != "proven")
                );
            }
        }
    }
}
