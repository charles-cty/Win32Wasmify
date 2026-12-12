//! A single admission budget covers the executable, supplied DLLs and thunks.
use std::collections::BTreeSet;
use std::time::Instant;

use serde::Serialize;

use crate::api::Bound;
use crate::discovery::Candidates;
use crate::effects::Analysis;
use crate::hints::Hints;
use crate::memory::Permissions;
use crate::model::Program;
use crate::pe::{Architecture, LoadedImage};
use crate::runtime::X86;
use crate::translate::{Batch, Limit};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Budget {
    pub entries: usize,
    pub slots: usize,
    pub functions: usize,
    pub steps: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            entries: 128,
            slots: 131_072,
            functions: 4096,
            steps: 2_000_000,
        }
    }
}

#[derive(Default, Serialize)]
pub(crate) struct Metrics {
    budget: Budget,
    attempted: usize,
    staged: usize,
    accepted: usize,
    imports: usize,
    model_steps: u64,
    suspended: usize,
    frames: usize,
    frame_locals: usize,
    dataflow_steps: usize,
    functions_before_sharing: usize,
    slots_before_sharing: usize,
    functions: usize,
    slots: usize,
    exit_slots: usize,
    stop: Option<&'static str>,
    analysis_us: u128,
    discovery_us: u128,
    staging_us: u128,
    specialization_us: u128,
    sharing_us: u128,
    largest_function_slots: usize,
    analysis_peak_rss_kib: Option<u64>,
    specialization_peak_rss_kib: Option<u64>,
    lowering_peak_rss_kib: Option<u64>,
    pub lowering_us: u128,
    pub printing_us: u128,
    pub zig_bytes: u64,
    pub dag_functions: usize,
    pub dag_steps: u64,
    pub peak_rss_kib: Option<u64>,
}

pub(crate) fn peak_rss_kib() -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn plan<'a>(
    images: &'a [LoadedImage],
    bound: &Bound,
    hints: &Hints,
    limit: usize,
) -> impl Iterator<Item = (u64, bool)> + 'a {
    let mut seeded = BTreeSet::new();
    let roots: Vec<_> = images
        .iter()
        .map(|i| i.entry)
        .chain(
            images
                .iter()
                .filter_map(|i| i.tls.as_ref())
                .flat_map(|tls| tls.callbacks.iter().copied()),
        )
        .chain(hints.addresses(images[0].base))
        .filter(|pc| {
            images.iter().any(|i| {
                pc.checked_sub(i.base)
                    .and_then(|offset| u32::try_from(offset).ok())
                    .is_some_and(|offset| {
                        i.protections
                            .iter()
                            .any(|(range, p)| p.execute && range.contains(&offset))
                    })
            })
        })
        .filter(|pc| seeded.insert(*pc))
        .take(limit)
        .collect();
    // Registry binding selects the last alias for each static IAT target.
    // All other aliases remain visible to the loader and the host compiler.
    let mut selected = BTreeSet::new();
    let imports: Vec<_> = bound
        .entries
        .iter()
        .rev()
        .filter(|b| bound.static_apis.contains(&b.api) && selected.insert(b.api))
        .take(limit)
        .map(|b| (b.address, true))
        .collect();
    let successors = Candidates::new(images, roots.iter().copied());
    let mut seen = BTreeSet::new();
    roots
        .into_iter()
        .map(|pc| (pc, false))
        .chain(imports)
        .chain(successors.map(|pc| (pc, false)))
        .filter(move |(pc, _)| seen.insert(*pc))
}

pub(crate) fn compile(
    program: &Program,
    images: &[LoadedImage],
    bound: &Bound,
    hints: &Hints,
    thread_base: u64,
    trace: bool,
    budget: Budget,
) -> Result<(crate::zig::Module, Vec<u64>, Metrics)> {
    let start = Instant::now();
    let guest64 = images[0].architecture == Architecture::X64;
    let mut cpu = if guest64 {
        X86::user64(program)?
    } else {
        X86::user32(program)?
    };
    let effects = Analysis::compute(program);
    let mut batch = Batch::new(program, &effects, trace)?;
    batch.program.initializers = vec![crate::translate::initializer(
        &program.globals(),
        &cpu.machine.globals,
    )];
    cpu.thread_base(guest64, thread_base)?;
    let mut metrics = Metrics {
        budget,
        ..Default::default()
    };
    if budget.entries > 0 && budget.slots > 0 && budget.functions > 0 && budget.steps > 0 {
        for image in images {
            image.install(&mut cpu.machine.memory)?;
        }
        if !bound.bytes.is_empty() {
            cpu.machine
                .memory
                .map(bound.base, bound.bytes.clone(), Permissions::READ_EXECUTE)?;
        }
    }
    let environment = crate::stage::Environment::for_translation(cpu, &effects, trace);
    metrics.analysis_us = start.elapsed().as_micros();
    metrics.analysis_peak_rss_kib = peak_rss_kib();
    let mut specialization = std::time::Duration::ZERO;
    let start = Instant::now();
    let mut candidates = plan(images, bound, hints, budget.entries);
    let mut discovery = start.elapsed();
    loop {
        metrics.stop = if metrics.attempted >= budget.entries {
            Some("entries")
        } else if batch.slots >= budget.slots {
            Some("slots")
        } else if batch.functions >= budget.functions {
            Some("functions")
        } else if batch.steps >= budget.steps {
            Some("steps")
        } else {
            None
        };
        if metrics.stop.is_some() {
            break;
        }
        let start = Instant::now();
        let candidate = candidates.next();
        discovery += start.elapsed();
        let Some((pc, import)) = candidate else {
            break;
        };
        metrics.attempted += 1;
        let start = Instant::now();
        let staged = environment.instruction(pc)?;
        metrics.staging_us += start.elapsed().as_micros();
        let Some(entry) = staged else {
            continue;
        };
        metrics.staged += 1;
        metrics.model_steps += entry.model_steps;
        metrics.suspended += usize::from(!entry.frames.is_empty());
        metrics.frames += entry.frames.len();
        metrics.frame_locals += entry
            .frames
            .iter()
            .map(|frame| frame.locals.len())
            .sum::<usize>();
        let start = Instant::now();
        let result = batch.try_add(
            &entry,
            budget.slots - batch.slots,
            budget.functions - batch.functions,
            budget.steps,
        );
        specialization += start.elapsed();
        if let Err(error) = result {
            if let Some(limit) = error.downcast_ref::<Limit>() {
                metrics.stop = Some(limit.0);
                break;
            }
            return Err(error);
        }
        metrics.imports += usize::from(import);
    }
    metrics.accepted = batch.entries.len();
    metrics.discovery_us = discovery.as_micros();
    metrics.functions_before_sharing = batch.functions;
    metrics.slots_before_sharing = batch.slots;
    metrics.dataflow_steps = batch.steps;
    metrics.functions = batch.program.functions.len();
    metrics.slots = batch.program.functions.values().map(|f| f.body.len()).sum();
    metrics.exit_slots = batch
        .program
        .functions
        .values()
        .flat_map(|f| &f.body)
        .filter(|i| matches!(i.kind, crate::model::InstructionKind::Exit(_)))
        .count();
    let addresses = batch.entries.keys().copied().collect();
    metrics.largest_function_slots = batch
        .program
        .functions
        .values()
        .map(|f| f.body.len())
        .max()
        .unwrap_or(0);
    metrics.sharing_us = batch.sharing_time.as_micros();
    metrics.specialization_us = (specialization - batch.sharing_time).as_micros();
    metrics.specialization_peak_rss_kib = peak_rss_kib();
    drop(environment);
    let start = Instant::now();
    let module = crate::direct::generate(&batch.program, &batch.entries, trace, &mut metrics)?;
    metrics.lowering_us = start.elapsed().as_micros();
    metrics.lowering_peak_rss_kib = peak_rss_kib();
    Ok((module, addresses, metrics))
}
