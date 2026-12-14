//! A single admission budget covers the executable, supplied DLLs and thunks.
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufWriter, Write};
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
    pub unit_entries: usize,
    pub unit_slots: usize,
    pub fuse: bool,
    pub fuse_memory: bool,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            entries: 128,
            slots: 131_072,
            functions: 4096,
            steps: 2_000_000,
            unit_entries: 32,
            unit_slots: 65536,
            fuse: false,
            fuse_memory: false,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Unit {
    entries: usize,
    handlers: usize,
    batch_entries: usize,
    slots_before_sharing: usize,
    slots: usize,
    functions: usize,
    zig_bytes: u64,
}

#[derive(Default, Serialize)]
pub(crate) struct Metrics {
    budget: Budget,
    attempted: usize,
    staged: usize,
    accepted: usize,
    imports: usize,
    model_steps: u64,
    fused_regions: usize,
    data_only_batches: usize,
    payload_bytes: u32,
    dispatch_bytes: u64,
    suspended: usize,
    frames: usize,
    frame_locals: usize,
    dataflow_steps: usize,
    template_hits: usize,
    replay_hits: usize,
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
    pub units: Vec<Unit>,
    pub dag_functions: usize,
    pub effect_dag_functions: usize,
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

struct Output<'a> {
    directory: &'a std::path::Path,
    trace: bool,
    owners: BTreeMap<u64, (u32, u32)>,
    flushed_slots: usize,
    index: crate::unit::Index,
    bits: u32,
    map: crate::guest_map::Index,
    sites: BufWriter<std::fs::File>,
}

impl Output<'_> {
    fn flush(&mut self, batch: &mut Batch<'_>, metrics: &mut Metrics) -> Result<()> {
        if batch.entries.is_empty() {
            return Ok(());
        }
        let start = Instant::now();
        let mut layout = self
            .index
            .layout(batch.unit, &batch.program, &batch.entries)?;
        if metrics.budget.fuse && !self.trace {
            layout.regions =
                crate::region::plan(&batch.entries, self.bits, metrics.budget.fuse_memory);
            metrics.fused_regions += layout.regions.len();
        }
        metrics.lowering_us += start.elapsed().as_micros();
        let start = Instant::now();
        let base = metrics.payload_bytes;
        metrics.payload_bytes = base
            .checked_add(u32::try_from(layout.bytes.len())?)
            .ok_or("AOT site data exceeds 32-bit offsets")?;
        self.sites.write_all(&layout.bytes)?;
        metrics.printing_us += start.elapsed().as_micros();

        self.map
            .batch(&batch.program, &batch.entries, Some((&layout, base)))?;
        if layout.handlers.is_empty() {
            // No new template or adapter. The next batch can use this unit number.
            debug_assert!(batch.program.functions.is_empty());
            metrics.data_only_batches += 1;
            batch.entries.clear();
        } else {
            self.write_unit(batch, metrics, &layout)?;
        }
        for (pc, owner, offset) in layout.owners {
            metrics.units[owner as usize].entries += 1;
            self.owners.insert(pc, (owner, base + offset));
        }
        Ok(())
    }

    fn write_unit(
        &mut self,
        batch: &mut Batch<'_>,
        metrics: &mut Metrics,
        layout: &crate::unit::Layout,
    ) -> Result<()> {
        let functions = &batch.program.functions;
        let slots = functions.values().map(|f| f.body.len()).sum();
        metrics.functions += functions.len();
        metrics.slots += slots;
        metrics.exit_slots += functions
            .values()
            .flat_map(|f| &f.body)
            .filter(|i| matches!(i.kind, crate::model::InstructionKind::Exit(_)))
            .count();
        for function in functions.values() {
            metrics.largest_function_slots =
                metrics.largest_function_slots.max(function.body.len());
        }
        metrics.specialization_peak_rss_kib = peak_rss_kib();
        let start = Instant::now();
        let module = crate::direct::generate(
            &batch.program,
            &batch.entries,
            self.trace,
            metrics,
            Some(layout),
        )?;
        metrics.lowering_us += start.elapsed().as_micros();
        metrics.lowering_peak_rss_kib = peak_rss_kib();
        let start = Instant::now();
        let path = self.directory.join(format!("unit_{}.zig", batch.unit));
        crate::zig::write_module(&path, &module)?;
        let bytes = std::fs::metadata(path)?.len();
        metrics.printing_us += start.elapsed().as_micros();
        metrics.zig_bytes += bytes;
        metrics.units.push(Unit {
            entries: 0,
            handlers: layout.handlers.len(),
            batch_entries: batch.entries.len(),
            slots_before_sharing: batch.slots - self.flushed_slots,
            functions: functions.len(),
            slots,
            zig_bytes: bytes,
        });
        self.flushed_slots = batch.slots;
        batch.finish_unit();
        Ok(())
    }
}

pub(crate) fn compile(
    program: &Program,
    images: &[LoadedImage],
    bound: &Bound,
    thread_base: u64,
    directory: &std::path::Path,
    options: &crate::backend::EmitOptions<'_>,
) -> Result<(crate::zig::Module, Metrics)> {
    let (trace, hints, budget) = (options.trace, options.hints, options.budget);
    if budget.unit_entries == 0 || budget.unit_slots == 0 {
        return Err("Unit limits must be positive".into());
    }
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
    let mut environment = crate::stage::Environment::for_translation(cpu, &effects, trace);
    metrics.analysis_us = start.elapsed().as_micros();
    metrics.analysis_peak_rss_kib = peak_rss_kib();
    let mut root = crate::direct::compile_with_entries(&batch.program, &batch.entries, trace)?;
    let mut output = Output {
        directory,
        trace,
        owners: BTreeMap::new(),
        flushed_slots: 0,
        index: Default::default(),
        bits: if guest64 { 64 } else { 32 },
        map: crate::guest_map::Index::new(
            directory,
            program,
            if guest64 { 64 } else { 32 },
            options.profile,
            serde_json::json!({"kind":"aot","images":images.iter().map(|i|serde_json::json!({
                "base":format!("{:#x}",i.base),"length":i.bytes.len(),"sha256":crate::guest_map::hash(&i.bytes)
            })).collect::<Vec<_>>() }),
        )?,
        sites: BufWriter::new(std::fs::File::create(directory.join("sites.bin"))?),
    };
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
        if batch.entries.len() >= budget.unit_entries {
            output.flush(&mut batch, &mut metrics)?;
        }
        loop {
            let available = budget.slots - batch.slots;
            let unit_free = budget.unit_slots - (batch.slots - output.flushed_slots);
            let start = Instant::now();
            let result = batch.try_add(
                &entry,
                available.min(unit_free),
                budget.functions - batch.functions,
                budget.steps,
                !(budget.fuse
                    && !trace
                    && (hints.regions.is_empty()
                        || hints.regions.iter().flatten().any(|&rva| {
                            images[0].base.checked_add(rva.into()) == Some(entry.address)
                        }))
                    && crate::region::private(&entry, output.bits, budget.fuse_memory)),
            );
            specialization += start.elapsed();
            let Err(error) = result else { break };
            let Some(limit) = error.downcast_ref::<Limit>() else {
                return Err(error);
            };
            if limit.0 == "slots" && unit_free < available {
                if !batch.entries.is_empty() {
                    output.flush(&mut batch, &mut metrics)?;
                    continue;
                }
                metrics.stop = Some("unit_slots");
            } else {
                metrics.stop = Some(limit.0);
            }
            break;
        }
        if metrics.stop.is_some() {
            break;
        }
        if let Some(site) = batch
            .entries
            .get_mut(&entry.address)
            .filter(|s| s.template.is_none())
        {
            crate::region::guard(site, &entry, output.bits, budget.fuse_memory);
        }
        metrics.imports += usize::from(import);
    }
    output.flush(&mut batch, &mut metrics)?;
    output.sites.flush()?;
    metrics.accepted = output.owners.len();
    metrics.template_hits = batch.hits;
    metrics.replay_hits = environment.replay_hits;
    metrics.discovery_us = discovery.as_micros();
    metrics.functions_before_sharing = batch.functions;
    metrics.slots_before_sharing = batch.slots;
    metrics.dataflow_steps = batch.steps;
    metrics.sharing_us = batch.sharing_time.as_micros();
    metrics.specialization_us = (specialization - batch.sharing_time).as_micros();
    crate::unit::imports(&mut root, metrics.units.len());
    let groups = hints.groups(images[0].base, output.owners.keys().copied())?;
    let file = std::fs::File::create(directory.join("dispatch.bin"))?;
    let mut writer = std::io::BufWriter::new(file);
    crate::flow::write_index(&mut writer, &output.owners, &groups)?;
    writer.flush()?;
    metrics.dispatch_bytes = writer.get_ref().metadata()?.len();
    Ok((root, metrics))
}
