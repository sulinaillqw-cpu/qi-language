//! Source-oriented testing, editor diagnostics and instruction inspection.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::Instant;

use lyi_bytecode::Instruction;
use lyi_diagnostics::{Diagnostic, SourceId, SourceMap};
use lyi_vm::{
    run_checked_function_with_observer, DebugAction, DebugState, ExecutionObserver, ListPolicy,
};
use qi_frontend::{analyze_with_dce, lexer, parser, DcePolicy, QiSourceFile};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{artifact, project, CliError, LoadedProject};

pub(crate) fn run_metrics(options: crate::RunOptions) -> Result<String, CliError> {
    run_metrics_loaded(crate::load_current_project()?, options)
}

pub(crate) fn run_metrics_file(
    path: &Path,
    options: crate::RunOptions,
) -> Result<String, CliError> {
    run_metrics_loaded(crate::load_single_file(path)?, options)
}

fn run_metrics_loaded(
    loaded: LoadedProject,
    options: crate::RunOptions,
) -> Result<String, CliError> {
    let analyzed = crate::analyze_loaded_project(loaded)?;
    let prepared = artifact::prepare(&analyzed)?;
    let limits = crate::checked_limits_for(options);
    let result = crate::execute_checked(&prepared, &limits);
    let (outcome, stdout, error, execution, values) = match &result {
        Ok(execution) => (
            "ok",
            execution.stdout.as_str(),
            None,
            execution.execution_usage,
            execution.value_usage,
        ),
        Err(error) => (
            "runtime_error",
            "",
            Some(crate::checked_error(&analyzed.map, error).render()),
            error.execution_usage,
            error.value_usage,
        ),
    };
    let record = json!({"metrics_format_version": 1, "outcome": outcome, "stdout": stdout, "error": error,
        "usage": {
            "instructions": execution.instructions, "execution_work": execution.work,
            "workspace_bytes": execution.workspace_bytes, "peak_operand_slots": execution.peak_operand_slots,
            "peak_frames": execution.peak_frames, "peak_frame_slots": execution.peak_frame_slots,
            "stdout_bytes": execution.stdout_bytes, "value_work": values.work,
            "stored_nodes": values.stored_nodes, "stored_slots": values.stored_slots,
            "stored_string_bytes": values.stored_string_bytes, "reference_copies": values.reference_copies,
        }}).to_string();
    if result.is_ok() {
        Ok(record)
    } else {
        Err(CliError::Runtime { rendered: record })
    }
}

pub(crate) struct ProfileObserver {
    pub(crate) self_instructions: Vec<u64>,
    pub(crate) inclusive_instructions: Vec<u64>,
    pub(crate) calls: Vec<u64>,
    seen_stamp: Vec<u64>,
    tick: u64,
    prev_depth: usize,
}

impl ProfileObserver {
    pub(crate) fn new(function_count: usize) -> Self {
        Self {
            self_instructions: vec![0; function_count],
            inclusive_instructions: vec![0; function_count],
            calls: vec![0; function_count],
            seen_stamp: vec![0; function_count],
            tick: 0,
            prev_depth: 0,
        }
    }

    pub(crate) fn total_observed(&self) -> u64 {
        self.self_instructions.iter().copied().sum()
    }

    pub(crate) fn sorted_entries(&self, function_names: &[String]) -> Vec<(String, u64, u64, u64)> {
        let mut entries: Vec<(String, u64, u64, u64)> = function_names
            .iter()
            .enumerate()
            .filter_map(|(idx, name)| {
                let self_instr = self.self_instructions.get(idx).copied().unwrap_or(0);
                let incl_instr = self.inclusive_instructions.get(idx).copied().unwrap_or(0);
                let calls = self.calls.get(idx).copied().unwrap_or(0);
                if self_instr == 0 && calls == 0 {
                    None
                } else {
                    Some((name.clone(), calls, self_instr, incl_instr))
                }
            })
            .collect();
        entries.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then_with(|| b.3.cmp(&a.3))
                .then_with(|| a.0.cmp(&b.0))
        });
        entries
    }

    pub(crate) fn functions_json(&self, function_names: &[String], total_instructions: u64) -> Vec<Value> {
        self.sorted_entries(function_names)
            .into_iter()
            .map(|(name, calls, self_instr, incl_instr)| {
                let self_pct = if total_instructions > 0 {
                    (self_instr as f64 / total_instructions as f64) * 100.0
                } else {
                    0.0
                };
                let incl_pct = if total_instructions > 0 {
                    (incl_instr as f64 / total_instructions as f64) * 100.0
                } else {
                    0.0
                };
                json!({
                    "name": name,
                    "calls": calls,
                    "self_instructions": self_instr,
                    "self_percent": (self_pct * 100.0).round() / 100.0,
                    "inclusive_instructions": incl_instr,
                    "inclusive_percent": (incl_pct * 100.0).round() / 100.0,
                })
            })
            .collect()
    }
}

impl ExecutionObserver for ProfileObserver {
    fn before_instruction(&mut self, state: &DebugState<'_>) -> DebugAction {
        let depth = state.frames.len();
        if let Some(top) = state.frames.last() {
            let top_id = top.function.raw() as usize;
            if let Some(slot) = self.self_instructions.get_mut(top_id) {
                *slot = slot.saturating_add(1);
            }
            if depth > self.prev_depth {
                if let Some(slot) = self.calls.get_mut(top_id) {
                    *slot = slot.saturating_add(1);
                }
            }
            self.tick = self.tick.saturating_add(1);
            let stamp = self.tick;
            for frame in state.frames {
                let fid = frame.function.raw() as usize;
                if let Some(seen) = self.seen_stamp.get_mut(fid) {
                    if *seen != stamp {
                        *seen = stamp;
                        if let Some(slot) = self.inclusive_instructions.get_mut(fid) {
                            *slot = slot.saturating_add(1);
                        }
                    }
                }
            }
        }
        self.prev_depth = depth;
        DebugAction::Continue
    }
}

pub(crate) fn run_profile(
    file: Option<&Path>,
    as_json: bool,
    max_instructions: Option<u64>,
) -> Result<String, CliError> {
    let loaded = match file {
        Some(path) => crate::load_single_file(path)?,
        None => crate::load_current_project()?,
    };
    let analyzed = crate::analyze_loaded_project(loaded)?;
    let prepared = artifact::prepare(&analyzed)?;
    let mut limits = crate::checked_limits();
    if let Some(max_instr) = max_instructions {
        limits.execution.max_instructions = max_instr;
        limits.execution.deadline = None;
    }
    let has_lists = prepared
        .program()
        .schema()
        .is_some_and(|schema| schema.list_type_count() > 0);
    let policy = ListPolicy {
        max_list_elements: 100_000,
        max_array_request_bytes: 67_108_864,
        checkpoint_batch_elements: 256,
    };
    let fn_count = prepared.program().functions.len();
    let mut observer = ProfileObserver::new(fn_count);
    let started = Instant::now();
    let result = run_checked_function_with_observer(
        &prepared,
        prepared.program().entry,
        &[],
        &limits,
        if has_lists { Some(&policy) } else { None },
        &mut observer,
    );
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

    let (outcome, stdout, error_text, execution, values) = match &result {
        Ok(execution) => (
            "ok",
            execution.stdout.as_str(),
            None,
            execution.execution_usage,
            execution.value_usage,
        ),
        Err(error) => (
            "runtime_error",
            "",
            Some(crate::checked_error(&analyzed.map, error).render()),
            error.execution_usage,
            error.value_usage,
        ),
    };

    let observed_total: u64 = observer.self_instructions.iter().copied().sum();
    let total_instructions = if observed_total > 0 {
        observed_total
    } else {
        execution.instructions
    };

    let mut entries: Vec<(String, u64, u64, u64)> = prepared
        .program()
        .functions
        .iter()
        .enumerate()
        .filter_map(|(idx, func)| {
            let self_instr = observer.self_instructions[idx];
            let incl_instr = observer.inclusive_instructions[idx];
            let calls = observer.calls[idx];
            if self_instr == 0 && calls == 0 {
                None
            } else {
                Some((func.name.clone(), calls, self_instr, incl_instr))
            }
        })
        .collect();
    entries.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| b.3.cmp(&a.3))
            .then_with(|| a.0.cmp(&b.0))
    });

    if as_json {
        let functions_json: Vec<Value> = entries
            .iter()
            .map(|(name, calls, self_instr, incl_instr)| {
                let self_pct = if total_instructions > 0 {
                    (*self_instr as f64 / total_instructions as f64) * 100.0
                } else {
                    0.0
                };
                let incl_pct = if total_instructions > 0 {
                    (*incl_instr as f64 / total_instructions as f64) * 100.0
                } else {
                    0.0
                };
                json!({
                    "name": name,
                    "calls": calls,
                    "self_instructions": self_instr,
                    "self_percent": (self_pct * 100.0).round() / 100.0,
                    "inclusive_instructions": incl_instr,
                    "inclusive_percent": (incl_pct * 100.0).round() / 100.0,
                })
            })
            .collect();
        let record = json!({
            "profile_format_version": 1,
            "outcome": outcome,
            "stdout": stdout,
            "error": error_text,
            "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
            "total_instructions": total_instructions,
            "usage": {
                "instructions": execution.instructions,
                "execution_work": execution.work,
                "workspace_bytes": execution.workspace_bytes,
                "peak_operand_slots": execution.peak_operand_slots,
                "peak_frames": execution.peak_frames,
                "peak_frame_slots": execution.peak_frame_slots,
                "stdout_bytes": execution.stdout_bytes,
                "value_work": values.work,
                "stored_nodes": values.stored_nodes,
                "stored_slots": values.stored_slots,
                "stored_string_bytes": values.stored_string_bytes,
                "reference_copies": values.reference_copies,
            },
            "functions": functions_json,
        })
        .to_string();
        return if result.is_ok() {
            Ok(record)
        } else {
            Err(CliError::Runtime { rendered: record })
        };
    }

    let mut lines = Vec::new();
    if !stdout.is_empty() {
        lines.push(stdout.trim_end_matches(&['\r', '\n'][..]).to_owned());
        lines.push(String::new());
    }
    lines.push("=== Qi Instruction Profile ===".to_owned());
    lines.push(format!(
        "Total instructions: {total_instructions}  |  Elapsed: {elapsed_ms:.2} ms  |  Peak frames: {}  |  Value work: {}",
        execution.peak_frames, values.work
    ));
    lines.push(format!(
        "{:<40} {:>8} {:>12} {:>7} {:>12}  HOTSPOT",
        "FUNCTION", "CALLS", "SELF INSTR", "SELF %", "INCL INSTR"
    ));
    lines.push("-".repeat(95));
    for (name, calls, self_instr, incl_instr) in &entries {
        let self_pct = if total_instructions > 0 {
            (*self_instr as f64 / total_instructions as f64) * 100.0
        } else {
            0.0
        };
        let bar_len = ((self_pct / 5.0).round() as usize).clamp(0, 20);
        let bar = "#".repeat(bar_len);
        let display_name = if name.len() > 40 {
            format!("...{}", &name[name.len() - 37..])
        } else {
            name.clone()
        };
        lines.push(format!(
            "{display_name:<40} {calls:>8} {self_instr:>12} {self_pct:>6.1}% {incl_instr:>12}  {bar}"
        ));
    }
    if let Some(err) = error_text {
        lines.push(String::new());
        lines.push(err);
        Err(CliError::Runtime {
            rendered: lines.join("\n"),
        })
    } else {
        Ok(lines.join("\n"))
    }
}

struct TraceSpanRecord {
    span_id: String,
    parent_span_id: Option<String>,
    name: String,
    depth: usize,
    start_instruction: u64,
    end_instruction: u64,
    self_instructions: u64,
    source_file: Option<String>,
    line: Option<usize>,
}

struct OpenTraceSpan {
    record_index: usize,
    function_index: usize,
}

struct TraceObserver<'a> {
    fn_names: Vec<String>,
    map: &'a SourceMap,
    spans: Vec<TraceSpanRecord>,
    stack: Vec<OpenTraceSpan>,
    instruction_seq: u64,
    next_span_seq: u64,
    total_calls: u64,
    truncated_spans: u64,
}

const MAX_TRACE_SPANS: usize = 256;

impl<'a> TraceObserver<'a> {
    fn new(fn_names: Vec<String>, map: &'a SourceMap) -> Self {
        Self {
            fn_names,
            map,
            spans: Vec::new(),
            stack: Vec::new(),
            instruction_seq: 0,
            next_span_seq: 1,
            total_calls: 0,
            truncated_spans: 0,
        }
    }

    fn finish_open(&mut self) {
        while let Some(open) = self.stack.pop() {
            if let Some(rec) = self.spans.get_mut(open.record_index) {
                rec.end_instruction = self.instruction_seq;
            }
        }
    }
}

impl ExecutionObserver for TraceObserver<'_> {
    fn before_instruction(&mut self, state: &DebugState<'_>) -> DebugAction {
        let depth = state.frames.len();
        if depth == 0 {
            return DebugAction::Continue;
        }
        // Close any spans that returned since the last instruction.
        while self.stack.len() > depth {
            if let Some(open) = self.stack.pop() {
                if let Some(rec) = self.spans.get_mut(open.record_index) {
                    rec.end_instruction = self.instruction_seq;
                }
            }
        }
        // Detect tail-replacement at the same depth if function identity changed.
        if let Some(top_open) = self.stack.last() {
            let cur_fn = state.frames[depth - 1].function.index();
            if top_open.function_index != cur_fn {
                if let Some(open) = self.stack.pop() {
                    if let Some(rec) = self.spans.get_mut(open.record_index) {
                        rec.end_instruction = self.instruction_seq;
                    }
                }
            }
        }
        // Push newly entered frames.
        while self.stack.len() < depth {
            let level = self.stack.len();
            let frame = &state.frames[level];
            let fn_idx = frame.function.index();
            let name = self
                .fn_names
                .get(fn_idx)
                .cloned()
                .unwrap_or_else(|| format!("fn_{fn_idx}"));
            let parent_span_id = self
                .stack
                .last()
                .and_then(|p| self.spans.get(p.record_index))
                .map(|r| r.span_id.clone());
            self.total_calls += 1;
            if self.spans.len() < MAX_TRACE_SPANS {
                let span_id = format!("{:016x}", self.next_span_seq);
                self.next_span_seq += 1;
                let (source_file, line) = if level + 1 == depth {
                    (
                        self.map
                            .source(state.span.source_id())
                            .map(|s| s.name().to_owned()),
                        self.map.span_start(state.span).map(|p| p.line),
                    )
                } else {
                    (None, None)
                };
                let rec_idx = self.spans.len();
                self.spans.push(TraceSpanRecord {
                    span_id,
                    parent_span_id,
                    name,
                    depth: level,
                    start_instruction: self.instruction_seq,
                    end_instruction: self.instruction_seq,
                    self_instructions: 0,
                    source_file,
                    line,
                });
                self.stack.push(OpenTraceSpan {
                    record_index: rec_idx,
                    function_index: fn_idx,
                });
            } else {
                self.truncated_spans += 1;
                self.stack.push(OpenTraceSpan {
                    record_index: usize::MAX,
                    function_index: fn_idx,
                });
            }
        }
        self.instruction_seq += 1;
        if let Some(top) = self.stack.last() {
            if let Some(rec) = self.spans.get_mut(top.record_index) {
                rec.self_instructions += 1;
                rec.end_instruction = self.instruction_seq;
            }
        }
        DebugAction::Continue
    }
}

/// `qi run [FILE.qi] --trace [--json] [--max-instructions N]`
/// Emits a deterministic call-tree Decision Trace + OpenTelemetry OTLP-compatible span JSON.
pub(crate) fn run_trace(
    file: Option<&Path>,
    as_json: bool,
    max_instructions: Option<u64>,
) -> Result<String, CliError> {
    let loaded = match file {
        Some(path) => crate::load_single_file(path)?,
        None => crate::load_current_project()?,
    };
    let mut hasher = Sha256::new();
    for s in &loaded.sources {
        hasher.update(s.file.name.as_bytes());
        hasher.update(b"\0");
        hasher.update(s.file.text.as_bytes());
        hasher.update(b"\0");
    }
    let source_sha256 = format!("{:x}", hasher.finalize());

    let analyzed = crate::analyze_loaded_project(loaded)?;
    let prepared = artifact::prepare(&analyzed)?;
    let mut limits = crate::checked_limits();
    if let Some(max_instr) = max_instructions {
        limits.execution.max_instructions = max_instr;
        limits.execution.deadline = None;
    }
    let has_lists = prepared
        .program()
        .schema()
        .is_some_and(|schema| schema.list_type_count() > 0);
    let policy = ListPolicy {
        max_list_elements: 100_000,
        max_array_request_bytes: 67_108_864,
        checkpoint_batch_elements: 256,
    };
    let fn_names: Vec<String> = prepared
        .program()
        .functions
        .iter()
        .map(|f| f.name.clone())
        .collect();
    let mut observer = TraceObserver::new(fn_names, &analyzed.map);
    let started = Instant::now();
    let result = run_checked_function_with_observer(
        &prepared,
        prepared.program().entry,
        &[],
        &limits,
        if has_lists { Some(&policy) } else { None },
        &mut observer,
    );
    observer.finish_open();
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

    let (outcome, stdout, error_text, total_instructions) = match &result {
        Ok(exec) => (
            "ok",
            exec.stdout.as_str(),
            None,
            observer
                .instruction_seq
                .max(exec.execution_usage.instructions),
        ),
        Err(err) => (
            "runtime_error",
            "",
            Some(crate::checked_error(&analyzed.map, err).render()),
            observer
                .instruction_seq
                .max(err.execution_usage.instructions),
        ),
    };
    let trace_id = source_sha256[..32].to_owned();

    if as_json {
        let otlp_spans: Vec<Value> = observer
            .spans
            .iter()
            .map(|s| {
                let incl = s.end_instruction.saturating_sub(s.start_instruction);
                let mut attrs = vec![
                    json!({"key": "qi.start_instruction", "value": {"intValue": s.start_instruction.to_string()}}),
                    json!({"key": "qi.end_instruction", "value": {"intValue": s.end_instruction.to_string()}}),
                    json!({"key": "qi.instructions.inclusive", "value": {"intValue": incl.to_string()}}),
                    json!({"key": "qi.instructions.self", "value": {"intValue": s.self_instructions.to_string()}}),
                    json!({"key": "qi.call.depth", "value": {"intValue": s.depth.to_string()}}),
                ];
                if let Some(src) = &s.source_file {
                    attrs.push(json!({"key": "code.filepath", "value": {"stringValue": src}}));
                }
                if let Some(ln) = s.line {
                    attrs.push(json!({"key": "code.lineno", "value": {"intValue": ln.to_string()}}));
                }
                // Deterministic monotonic timestamps derived from instruction sequence so OTLP
                // protobuf-JSON receivers accept the spans cleanly while preserving repeatability.
                let start_ns = s.start_instruction.saturating_mul(1_000);
                let end_ns = s.end_instruction.max(s.start_instruction).saturating_mul(1_000);
                json!({
                    "traceId": trace_id,
                    "spanId": s.span_id,
                    "parentSpanId": s.parent_span_id.clone().unwrap_or_default(),
                    "name": s.name,
                    "kind": "SPAN_KIND_INTERNAL",
                    "startTimeUnixNano": start_ns.to_string(),
                    "endTimeUnixNano": end_ns.to_string(),
                    "attributes": attrs,
                })
            })
            .collect();
        let record = json!({
            "trace_format_version": 1,
            "trace_id": trace_id,
            "source_sha256": source_sha256,
            "outcome": outcome,
            "stdout": stdout,
            "error": error_text,
            "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
            "total_instructions": total_instructions,
            "total_calls": observer.total_calls,
            "truncated_spans": observer.truncated_spans,
            "resourceSpans": [{
                "resource": {
                    "attributes": [
                        {"key": "service.name", "value": {"stringValue": "qi-runtime"}},
                        {"key": "qi.version", "value": {"stringValue": env!("CARGO_PKG_VERSION")}},
                        {"key": "qi.source.sha256", "value": {"stringValue": source_sha256}},
                    ]
                },
                "scopeSpans": [{
                    "scope": {"name": "qi.decision_trace", "version": env!("CARGO_PKG_VERSION")},
                    "spans": otlp_spans,
                }]
            }],
        })
        .to_string();
        return if result.is_ok() {
            Ok(record)
        } else {
            Err(CliError::Runtime { rendered: record })
        };
    }

    let mut lines = Vec::new();
    if !stdout.is_empty() {
        lines.push(stdout.trim_end_matches(&['\r', '\n'][..]).to_owned());
        lines.push(String::new());
    }
    lines.push(format!("=== Qi Decision Trace (trace_id={trace_id}) ==="));
    lines.push(format!(
        "Outcome: {outcome} | Total instructions: {total_instructions} | Calls: {} | Elapsed: {elapsed_ms:.2} ms",
        observer.total_calls
    ));
    for s in &observer.spans {
        let indent = "  ".repeat(s.depth);
        let incl = s.end_instruction.saturating_sub(s.start_instruction);
        let loc = match (&s.source_file, s.line) {
            (Some(f), Some(l)) => format!(" ({f}:{l})"),
            _ => String::new(),
        };
        lines.push(format!(
            "{indent}[{}] {}  incl={} self={}{}",
            s.span_id, s.name, incl, s.self_instructions, loc
        ));
    }
    if observer.truncated_spans > 0 {
        lines.push(format!("... ({} additional spans truncated)", observer.truncated_spans));
    }
    if let Some(err) = error_text {
        lines.push(String::new());
        lines.push(err);
        Err(CliError::Runtime {
            rendered: lines.join("\n"),
        })
    } else {
        Ok(lines.join("\n"))
    }
}

struct CoverageAccumulator {
    coverable_lines: BTreeMap<String, BTreeSet<usize>>,
    covered_lines: BTreeMap<String, BTreeSet<usize>>,
    /// Key: (file_name, line, col, fn_name, pc) -> (true/fallthrough_hit, false/branch_hit)
    /// Using (fn_name, pc) prevents branch collisions across same-line closures, if/match
    /// expressions, and generic monomorphizations.
    branches: BTreeMap<(String, usize, usize, String, usize), (bool, bool)>,
}

impl CoverageAccumulator {
    fn new() -> Self {
        Self {
            coverable_lines: BTreeMap::new(),
            covered_lines: BTreeMap::new(),
            branches: BTreeMap::new(),
        }
    }

    fn summary_json(&self) -> Value {
        let mut total_lines = 0usize;
        let mut hit_lines = 0usize;
        let mut total_branches = 0usize;
        let mut hit_branches = 0usize;
        let mut files_json = Vec::new();

        for (file, lines) in &self.coverable_lines {
            let covered = self.covered_lines.get(file);
            let f_total = lines.len();
            let f_hit = lines
                .iter()
                .filter(|l| covered.is_some_and(|set| set.contains(l)))
                .count();
            let uncovered: Vec<usize> = lines
                .iter()
                .copied()
                .filter(|l| !covered.is_some_and(|set| set.contains(l)))
                .collect();
            let mut b_total = 0usize;
            let mut b_hit = 0usize;
            for ((bf, _, _, _, _), &(t_hit, f_h)) in &self.branches {
                if bf == file {
                    b_total += 2;
                    if t_hit {
                        b_hit += 1;
                    }
                    if f_h {
                        b_hit += 1;
                    }
                }
            }
            total_lines += f_total;
            hit_lines += f_hit;
            total_branches += b_total;
            hit_branches += b_hit;
            let line_pct = if f_total > 0 {
                ((f_hit as f64 / f_total as f64) * 10000.0).round() / 100.0
            } else {
                0.0
            };
            let branch_pct = if b_total > 0 {
                ((b_hit as f64 / b_total as f64) * 10000.0).round() / 100.0
            } else {
                0.0
            };
            files_json.push(json!({
                "file": file,
                "total_lines": f_total,
                "covered_lines": f_hit,
                "line_coverage_pct": line_pct,
                "total_branches": b_total,
                "covered_branches": b_hit,
                "branch_coverage_pct": branch_pct,
                "uncovered_lines": uncovered,
            }));
        }

        let overall_line_pct = if total_lines > 0 {
            ((hit_lines as f64 / total_lines as f64) * 10000.0).round() / 100.0
        } else {
            0.0
        };
        let overall_branch_pct = if total_branches > 0 {
            ((hit_branches as f64 / total_branches as f64) * 10000.0).round() / 100.0
        } else {
            0.0
        };
        json!({
            "total_lines": total_lines,
            "covered_lines": hit_lines,
            "line_coverage_pct": overall_line_pct,
            "total_branches": total_branches,
            "covered_branches": hit_branches,
            "branch_coverage_pct": overall_branch_pct,
            "files": files_json,
        })
    }

    fn format_table(&self) -> String {
        let summary = self.summary_json();
        let mut lines = vec![
            String::new(),
            "=== Qi Deterministic Coverage Report ===".to_owned(),
            format!(
                "{:<36} {:>10} {:>8} {:>10} {:>9}  UNCOVERED LINES",
                "FILE", "LINES", "LINE %", "BRANCHES", "BRANCH %"
            ),
            "-".repeat(92),
        ];
        if let Some(files) = summary["files"].as_array() {
            for f in files {
                let name = f["file"].as_str().unwrap_or("");
                let l_cov = f["covered_lines"].as_u64().unwrap_or(0);
                let l_tot = f["total_lines"].as_u64().unwrap_or(0);
                let l_pct = f["line_coverage_pct"].as_f64().unwrap_or(100.0);
                let b_cov = f["covered_branches"].as_u64().unwrap_or(0);
                let b_tot = f["total_branches"].as_u64().unwrap_or(0);
                let b_pct = f["branch_coverage_pct"].as_f64().unwrap_or(100.0);
                let uncov: Vec<String> = f["uncovered_lines"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .take(10)
                            .filter_map(|v| v.as_u64().map(|n| n.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                let uncov_str = if uncov.is_empty() {
                    "-".to_owned()
                } else {
                    uncov.join(", ")
                };
                lines.push(format!(
                    "{name:<36} {:>10} {:>7.1}% {:>10} {:>8.1}%  {uncov_str}",
                    format!("{l_cov}/{l_tot}"),
                    l_pct,
                    format!("{b_cov}/{b_tot}"),
                    b_pct,
                ));
            }
        }
        lines.push("-".repeat(92));
        lines.push(format!(
            "TOTAL: lines {}/{} ({:.1}%), branches {}/{} ({:.1}%)",
            summary["covered_lines"].as_u64().unwrap_or(0),
            summary["total_lines"].as_u64().unwrap_or(0),
            summary["line_coverage_pct"].as_f64().unwrap_or(100.0),
            summary["covered_branches"].as_u64().unwrap_or(0),
            summary["total_branches"].as_u64().unwrap_or(0),
            summary["branch_coverage_pct"].as_f64().unwrap_or(100.0),
        ));
        lines.join("\n")
    }
}

type BranchKey = (String, usize, usize, String, usize);

#[derive(Clone, Copy)]
enum BranchKind {
    JumpIfFalse,
    TryReturn,
}

struct CoverageObserver<'a> {
    map: &'a SourceMap,
    acc: &'a mut CoverageAccumulator,
    /// Maps (fn_idx, pc) -> (branch_key, branch_kind)
    branch_sites: BTreeMap<(usize, usize), (BranchKey, BranchKind)>,
    pending_branch: Option<(usize, usize, usize, BranchKey, BranchKind)>,
}

impl ExecutionObserver for CoverageObserver<'_> {
    fn before_instruction(&mut self, state: &DebugState<'_>) -> DebugAction {
        let depth = state.frames.len();
        if depth == 0 {
            return DebugAction::Continue;
        }
        let top = &state.frames[depth - 1];
        let fn_idx = top.function.index();
        let pc = top.pc;

        // Resolve outcome of previous branch/try instruction.
        if let Some((prev_depth, prev_fn, prev_pc, key, bkind)) = self.pending_branch.take() {
            let entry = self.acc.branches.entry(key).or_insert((false, false));
            match bkind {
                BranchKind::JumpIfFalse => {
                    if prev_depth == depth && prev_fn == fn_idx {
                        if pc == prev_pc + 1 {
                            entry.0 = true; // condition true (fallthrough)
                        } else {
                            entry.1 = true; // condition false (jumped)
                        }
                    }
                }
                BranchKind::TryReturn => {
                    if prev_depth == depth && prev_fn == fn_idx && pc == prev_pc + 1 {
                        entry.0 = true; // Ok/Some unwrapped (continued)
                    } else if depth < prev_depth {
                        entry.1 = true; // Err/None early-returned to caller
                    }
                }
            }
        }

        if let (Some(src), Some(pos)) = (
            self.map.source(state.span.source_id()),
            self.map.span_start(state.span),
        ) {
            let name = src.name();
            if name.starts_with("src/") && !name.starts_with("src/__qi_test_") {
                self.acc
                    .covered_lines
                    .entry(name.to_owned())
                    .or_default()
                    .insert(pos.line);
            }
        }
        if let Some((key, bkind)) = self.branch_sites.get(&(fn_idx, pc)) {
            self.pending_branch = Some((depth, fn_idx, pc, key.clone(), *bkind));
        }
        DebugAction::Continue
    }
}

fn diagnostics_json(map: &SourceMap, diagnostics: &[Diagnostic]) -> Value {
    let diagnostics: Vec<_> = diagnostics
        .iter()
        .map(|diagnostic| crate::ai_native::diagnostic_entry_json(map, diagnostic))
        .collect();
    json!({"diagnostic_format_version": 1, "ok": diagnostics.is_empty(), "diagnostics": diagnostics})
}

pub(crate) fn check_json() -> Result<String, CliError> {
    let loaded = crate::load_current_project().map_err(|error| CliError::Diagnostics {
        rendered: json!({"diagnostic_format_version": 1, "ok": false, "diagnostics": [{"severity": "error", "code": "QI0002", "message": error.render(), "labels": []}]}).to_string(),
    })?;
    check_json_loaded(loaded)
}

pub(crate) fn check_json_file(path: &Path) -> Result<String, CliError> {
    let display_name = path.to_string_lossy().replace('\\', "/");
    check_json_file_resolved(path, &display_name)
}

pub(crate) fn check_json_file_resolved(path: &Path, display_name: &str) -> Result<String, CliError> {
    let dce = crate::cache::effective_dce(false, DcePolicy::PruneQiStd);
    if crate::cache::cache_enabled(false) {
        if let Some(cached) = crate::cache::hot_check_lookup(path, display_name, dce, true) {
            return match cached {
                Ok(rendered) => Ok(rendered),
                Err(rendered) => Err(CliError::Diagnostics { rendered }),
            };
        }
    }
    let (loaded, text) = crate::load_single_file_with_display(path, display_name).map_err(|error| CliError::Diagnostics {
        rendered: json!({"diagnostic_format_version": 1, "ok": false, "diagnostics": [{"severity": "error", "code": "QI0002", "message": error.render(), "labels": []}]}).to_string(),
    })?;
    let outcome = check_json_loaded(loaded);
    if crate::cache::cache_enabled(false) {
        match &outcome {
            Ok(rendered) => crate::cache::hot_check_insert(
                path,
                display_name,
                dce,
                true,
                &text,
                Ok(rendered.clone()),
            ),
            Err(CliError::Diagnostics { rendered }) => crate::cache::hot_check_insert(
                path,
                display_name,
                dce,
                true,
                &text,
                Err(rendered.clone()),
            ),
            Err(_) => {}
        }
    }
    outcome
}

fn check_json_loaded(project: LoadedProject) -> Result<String, CliError> {
    let files: Vec<_> = project
        .sources
        .iter()
        .map(|source| source.file.clone())
        .collect();
    let ids: Vec<_> = project
        .sources
        .iter()
        .map(|source| source.source_id)
        .collect();
    let dce = crate::cache::effective_dce(false, DcePolicy::PruneQiStd);
    match analyze_with_dce(&files, &ids, dce) {
        Ok(_) => Ok(diagnostics_json(&project.map, &[]).to_string()),
        Err(diagnostics) => Err(CliError::Diagnostics {
            rendered: diagnostics_json(&project.map, &diagnostics).to_string(),
        }),
    }
}

/// Remove only application entry declarations while keeping source offsets and
/// every helper in the same file available to each real Qi test program.
fn without_main(file: &QiSourceFile, id: SourceId) -> Result<QiSourceFile, CliError> {
    let tokens = lexer::lex(id, &file.text).map_err(|error| CliError::Diagnostics {
        rendered: format!("{} in {}: {}", error.code, file.name, error.message),
    })?;
    let unit = parser::parse(id, &file.name, &tokens).map_err(|error| CliError::Diagnostics {
        rendered: format!("{} in {}: {}", error.code, file.name, error.message),
    })?;
    let mut bytes = file.text.as_bytes().to_vec();
    for function in unit
        .functions
        .iter()
        .filter(|function| function.name == "main")
    {
        for byte in &mut bytes[function.span.start() as usize..function.span.end() as usize] {
            if *byte != b'\r' && *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    Ok(QiSourceFile {
        name: file.name.clone(),
        text: String::from_utf8(bytes).expect("blanked UTF-8 declaration"),
    })
}

pub(crate) fn test_project_with_args(args: &[String]) -> Result<String, CliError> {
    let mut filter: Option<String> = None;
    let mut show_metrics = false;
    let mut show_coverage = false;
    let mut as_json = false;
    let mut no_cache = false;
    let mut max_instructions: Option<u64> = None;
    let mut jobs: Option<usize> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--no-cache" => {
                if no_cache {
                    return Err(CliError::Usage("duplicate `--no-cache` flag".into()));
                }
                no_cache = true;
                i += 1;
            }
            "--metrics" => {
                if show_metrics {
                    return Err(CliError::Usage("duplicate `--metrics` flag".into()));
                }
                show_metrics = true;
                i += 1;
            }
            "--coverage" => {
                if show_coverage {
                    return Err(CliError::Usage("duplicate `--coverage` flag".into()));
                }
                show_coverage = true;
                i += 1;
            }
            "--json" => {
                if as_json {
                    return Err(CliError::Usage("duplicate `--json` flag".into()));
                }
                as_json = true;
                i += 1;
            }
            "--max-instructions" => {
                if max_instructions.is_some() {
                    return Err(CliError::Usage(
                        "duplicate `--max-instructions` flag".into(),
                    ));
                }
                let raw = args.get(i + 1).ok_or_else(|| {
                    CliError::Usage(
                        "`qi test --max-instructions` requires a positive integer".into(),
                    )
                })?;
                let parsed = raw.parse::<u64>().map_err(|_| {
                    CliError::Usage(format!(
                        "invalid `--max-instructions` value `{raw}` (expected positive integer)"
                    ))
                })?;
                if parsed == 0 {
                    return Err(CliError::Usage(
                        "`--max-instructions` must be greater than 0".into(),
                    ));
                }
                max_instructions = Some(parsed);
                i += 2;
            }
            "--jobs" | "-j" => {
                if jobs.is_some() {
                    return Err(CliError::Usage("duplicate `--jobs` flag".into()));
                }
                let raw = args.get(i + 1).ok_or_else(|| {
                    CliError::Usage("`qi test --jobs` requires `auto` or a positive integer".into())
                })?;
                jobs = Some(crate::parse_jobs_value(raw, "--jobs")?);
                i += 2;
            }
            "--filter" => {
                if filter.is_some() {
                    return Err(CliError::Usage("duplicate `--filter` flag".into()));
                }
                let value = args.get(i + 1).ok_or_else(|| {
                    CliError::Usage("`qi test --filter` requires a substring argument".into())
                })?;
                if value.is_empty() || value.starts_with('-') {
                    return Err(CliError::Usage(
                        "`qi test --filter` requires a non-empty substring argument".into(),
                    ));
                }
                filter = Some(value.clone());
                i += 2;
            }
            other => {
                if let Some(value) = other.strip_prefix("--filter=") {
                    if filter.is_some() {
                        return Err(CliError::Usage("duplicate `--filter` flag".into()));
                    }
                    if value.is_empty() {
                        return Err(CliError::Usage(
                            "`qi test --filter=` requires a non-empty substring argument".into(),
                        ));
                    }
                    filter = Some(value.to_owned());
                    i += 1;
                } else if let Some(raw) = other.strip_prefix("--max-instructions=") {
                    if max_instructions.is_some() {
                        return Err(CliError::Usage(
                            "duplicate `--max-instructions` flag".into(),
                        ));
                    }
                    let parsed = raw.parse::<u64>().map_err(|_| {
                        CliError::Usage(format!(
                            "invalid `--max-instructions` value `{raw}` (expected positive integer)"
                        ))
                    })?;
                    if parsed == 0 {
                        return Err(CliError::Usage(
                            "`--max-instructions` must be greater than 0".into(),
                        ));
                    }
                    max_instructions = Some(parsed);
                    i += 1;
                } else if let Some(raw) = other.strip_prefix("--jobs=") {
                    if jobs.is_some() {
                        return Err(CliError::Usage("duplicate `--jobs` flag".into()));
                    }
                    jobs = Some(crate::parse_jobs_value(raw, "--jobs")?);
                    i += 1;
                } else {
                    return Err(CliError::Usage(format!(
                        "unknown option `{other}` for `qi test`; see qi --help"
                    )));
                }
            }
        }
    }

    let root =
        fs::canonicalize(".").map_err(|error| CliError::InvalidProject(error.to_string()))?;
    let package = project::load(&root)?;
    if !root.join("tests").is_dir() {
        return Err(CliError::InvalidProject(
            "no tests directory; add tests/example.qi with a zero-parameter main and assert(...)"
                .into(),
        ));
    }
    let all_paths = project::source_paths(&root, &root.join("tests"))?;
    if all_paths.is_empty() {
        return Err(CliError::InvalidProject(
            "tests contains no .qi programs".into(),
        ));
    }
    let paths: Vec<_> = all_paths
        .into_iter()
        .filter(|path| {
            let Some(pattern) = filter.as_deref() else {
                return true;
            };
            let relative = path
                .strip_prefix(&root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            relative.contains(pattern)
        })
        .collect();
    if paths.is_empty() {
        let pattern = filter.as_deref().unwrap_or("");
        return Err(CliError::InvalidProject(format!(
            "no tests matched filter `{pattern}`"
        )));
    }

    let mut base = Vec::new();
    for (index, file) in package.sources.iter().enumerate() {
        if !package.has_explicit_qi_std && file.name.starts_with("deps/qi_std/") {
            continue;
        }
        if file.name.starts_with("deps/") {
            base.push(file.clone());
        } else {
            base.push(without_main(file, SourceId::new(index as u32))?);
        }
    }

    let mut report = Vec::new();
    let mut json_cases = Vec::new();
    let mut failed = 0usize;
    let mut total_instructions = 0u64;
    let mut total_elapsed_ms = 0.0f64;
    let mut coverage = CoverageAccumulator::new();

    let effective_jobs = if show_coverage {
        1
    } else if let Some(requested) = jobs {
        requested.min(paths.len()).max(1)
    } else if paths.len() > 1 {
        crate::adaptive_parallelism().min(paths.len()).max(1)
    } else {
        1
    };

    let use_disk_cache = !show_coverage && crate::cache::cache_enabled(no_cache);

    // Pre-parse shared project source files once in parallel so all test
    // workers reuse immutable ASTs from qi_frontend's parse cache.
    if !show_coverage && paths.len() > 1 && !base.is_empty() {
        let base_ids: Vec<SourceId> = (0..base.len()).map(|i| SourceId::new(i as u32)).collect();
        if effective_jobs > 1 && base.len() > 1 {
            let chunk = base.len().div_ceil(effective_jobs.min(base.len()));
            std::thread::scope(|scope| {
                for (file_chunk, id_chunk) in base.chunks(chunk).zip(base_ids.chunks(chunk)) {
                    scope.spawn(move || {
                        qi_frontend::prewarm_parse_cache(file_chunk, id_chunk);
                    });
                }
            });
        } else {
            qi_frontend::prewarm_parse_cache(&base, &base_ids);
        }
    }

    let run_single_test = |index: usize, path: &Path| -> (String, f64, Result<(String, u64, u64), (CliError, u64, u64)>) {
        let relative = path
            .strip_prefix(&root)
            .expect("validated test path")
            .to_string_lossy()
            .replace('\\', "/");
        let started = Instant::now();
        let result: Result<(String, u64, u64), (CliError, u64, u64)> = (|| {
            let text = fs::read_to_string(path)
                .map_err(|error| (CliError::InvalidProject(error.to_string()), 0, 0))?;
            let mut files = base.clone();
            let source_name = format!("src/__qi_test_{index}.qi");
            if files.iter().any(|file| file.name == source_name) {
                return Err((
                    CliError::InvalidProject(format!(
                        "reserved test source identity `{source_name}` already exists"
                    )),
                    0,
                    0,
                ));
            }
            files.push(QiSourceFile {
                name: source_name.clone(),
                text,
            });
            if !package.has_explicit_qi_std {
                files = qi_host_sdk::stdlib::attach_qi_std(
                    &files,
                    qi_host_sdk::StdAttachmentMode::Auto,
                );
            }
            // Test 0 checks all project `src/*.qi` functions (PruneQiStd), while
            // tests 1..N lazily type only entry-reachable functions (EntryOnly).
            let test_dce = if index == 0 {
                crate::cache::effective_dce(false, qi_frontend::DcePolicy::PruneQiStd)
            } else {
                crate::cache::effective_dce(false, qi_frontend::DcePolicy::EntryOnly)
            };
            let cache_key = if use_disk_cache && crate::cache::should_cache_sources(&files) {
                let tag = if index == 0 {
                    "test0_entry"
                } else {
                    "testN_entry"
                };
                Some(crate::cache::compute_key(tag, test_dce, &files))
            } else {
                None
            };

            let mut loaded = project::register(files);
            let mut map = SourceMap::new();
            for source in &mut loaded.sources {
                let diagnostic_name = if source.file.name == source_name {
                    relative.clone()
                } else {
                    source.file.name.clone()
                };
                source.source_id = map.add_source(diagnostic_name, source.file.text.clone());
            }
            loaded.map = map;

            let (prepared, diag_map) = if let Some(verified) =
                cache_key.as_deref().and_then(crate::cache::load_verified_arc)
            {
                (verified, loaded.map)
            } else {
                let mut analyzed =
                    crate::analyze_loaded_project_with_dce(loaded, test_dce).map_err(|e| (e, 0, 0))?;
                if test_dce != qi_frontend::DcePolicy::None {
                    analyzed.program = qi_frontend::prune_to_entry(analyzed.program);
                }
                let prepared = std::sync::Arc::new(artifact::prepare(&analyzed).map_err(|e| (e, 0, 0))?);
                if let Some(ref key) = cache_key {
                    crate::cache::store_verified(key, &prepared, &analyzed.map);
                    crate::cache::store_verified_in_memory(key, std::sync::Arc::clone(&prepared));
                }
                (prepared, analyzed.map)
            };

            let mut limits = crate::checked_limits();
            limits.execution.max_instructions = max_instructions.unwrap_or(1_000_000);
            limits.execution.deadline =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(5_000));
            let jit_key = cache_key.as_deref().and_then(crate::parse_jit_cache_key);
            let exec_res = crate::execute_checked_cached(&prepared, &limits, jit_key);
            match exec_res {
                Ok(execution) => Ok((
                    execution.stdout,
                    execution.execution_usage.instructions,
                    execution.value_usage.work,
                )),
                Err(error) => Err((
                    crate::checked_error(&diag_map, &error),
                    error.execution_usage.instructions,
                    error.value_usage.work,
                )),
            }
        })();
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        (relative, elapsed_ms, result)
    };

    let outcomes: Vec<(String, f64, Result<(String, u64, u64), (CliError, u64, u64)>)> =
        if effective_jobs > 1 {
            let indexed: Vec<(usize, &std::path::PathBuf)> = paths.iter().enumerate().collect();
            let chunk_size = indexed.len().div_ceil(effective_jobs);
            std::thread::scope(|scope| {
                let mut handles = Vec::new();
                for chunk in indexed.chunks(chunk_size) {
                    handles.push(scope.spawn(move || {
                        chunk
                            .iter()
                            .map(|(index, path)| run_single_test(*index, path))
                            .collect::<Vec<_>>()
                    }));
                }
                let mut merged = Vec::with_capacity(paths.len());
                for handle in handles {
                    merged.extend(handle.join().expect("test worker panicked"));
                }
                merged
            })
        } else if !show_coverage {
            paths
                .iter()
                .enumerate()
                .map(|(index, path)| run_single_test(index, path))
                .collect()
        } else {
            let mut seq_outcomes = Vec::with_capacity(paths.len());
            for (index, path) in paths.iter().enumerate() {
                let relative = path
                    .strip_prefix(&root)
                    .expect("validated test path")
                    .to_string_lossy()
                    .replace('\\', "/");
                let started = Instant::now();
                let result: Result<(String, u64, u64), (CliError, u64, u64)> = (|| {
                    let text = fs::read_to_string(path)
                        .map_err(|error| (CliError::InvalidProject(error.to_string()), 0, 0))?;
                    let mut files = base.clone();
                    let source_name = format!("src/__qi_test_{index}.qi");
                    if files.iter().any(|file| file.name == source_name) {
                        return Err((
                            CliError::InvalidProject(format!(
                                "reserved test source identity `{source_name}` already exists"
                            )),
                            0,
                            0,
                        ));
                    }
                    files.push(QiSourceFile {
                        name: source_name.clone(),
                        text,
                    });
                    let mut loaded = project::register(files);
                    let last = loaded.sources.len() - 1;
                    let mut map = SourceMap::new();
                    for (source_index, source) in loaded.sources.iter_mut().enumerate() {
                        let diagnostic_name = if source_index == last {
                            relative.clone()
                        } else {
                            source.file.name.clone()
                        };
                        source.source_id = map.add_source(diagnostic_name, source.file.text.clone());
                    }
                    loaded.map = map;
                    let analyzed = crate::analyze_loaded_project(loaded).map_err(|e| (e, 0, 0))?;
                    let prepared = artifact::prepare(&analyzed).map_err(|e| (e, 0, 0))?;
                    let mut limits = crate::checked_limits();
                    limits.execution.max_instructions = max_instructions.unwrap_or(1_000_000);
                    limits.execution.deadline =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(5_000));
                    let mut branch_sites = BTreeMap::new();
                    for (fn_idx, func) in prepared.program().functions.iter().enumerate() {
                        for (pc, instr) in func.instructions.iter().enumerate() {
                            let span = instr.span();
                            if let (Some(src), Some(pos)) = (
                                analyzed.map.source(span.source_id()),
                                analyzed.map.span_start(span),
                            ) {
                                let name = src.name();
                                if name.starts_with("src/") && !name.starts_with("src/__qi_test_") {
                                    coverage
                                        .coverable_lines
                                        .entry(name.to_owned())
                                        .or_default()
                                        .insert(pos.line);
                                    match instr {
                                        Instruction::JumpIfFalse { target, .. }
                                            if *target != pc + 1 =>
                                        {
                                            let key = (
                                                name.to_owned(),
                                                pos.line,
                                                pos.column,
                                                func.name.clone(),
                                                pc,
                                            );
                                            coverage
                                                .branches
                                                .entry(key.clone())
                                                .or_insert((false, false));
                                            branch_sites
                                                .insert((fn_idx, pc), (key, BranchKind::JumpIfFalse));
                                        }
                                        Instruction::TryOptionInt { .. }
                                        | Instruction::TryResultInt { .. } => {
                                            let key = (
                                                name.to_owned(),
                                                pos.line,
                                                pos.column,
                                                func.name.clone(),
                                                pc,
                                            );
                                            coverage
                                                .branches
                                                .entry(key.clone())
                                                .or_insert((false, false));
                                            branch_sites
                                                .insert((fn_idx, pc), (key, BranchKind::TryReturn));
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    let has_lists = prepared
                        .program()
                        .schema()
                        .is_some_and(|schema| schema.list_type_count() > 0);
                    let policy = ListPolicy {
                        max_list_elements: 100_000,
                        max_array_request_bytes: 67_108_864,
                        checkpoint_batch_elements: 256,
                    };
                    let mut obs = CoverageObserver {
                        map: &analyzed.map,
                        acc: &mut coverage,
                        branch_sites,
                        pending_branch: None,
                    };
                    let exec_res = run_checked_function_with_observer(
                        &prepared,
                        prepared.program().entry,
                        &[],
                        &limits,
                        if has_lists { Some(&policy) } else { None },
                        &mut obs,
                    );
                    match exec_res {
                        Ok(execution) => Ok((
                            execution.stdout,
                            execution.execution_usage.instructions,
                            execution.value_usage.work,
                        )),
                        Err(error) => Err((
                            crate::checked_error(&analyzed.map, &error),
                            error.execution_usage.instructions,
                            error.value_usage.work,
                        )),
                    }
                })();
                let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
                seq_outcomes.push((relative, elapsed_ms, result));
            }
            seq_outcomes
        };

    for (relative, elapsed_ms, result) in outcomes {
        total_elapsed_ms += elapsed_ms;

        match result {
            Ok((stdout, instructions, value_work)) => {
                total_instructions = total_instructions.saturating_add(instructions);
                if as_json {
                    json_cases.push(json!({
                        "path": relative,
                        "status": "pass",
                        "instructions": instructions,
                        "value_work": value_work,
                        "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
                        "stdout": stdout,
                        "error": Value::Null,
                    }));
                } else {
                    if show_metrics {
                        report.push(format!(
                            "PASS {relative} ({instructions} instr, {elapsed_ms:.2} ms)"
                        ));
                    } else {
                        report.push(format!("PASS {relative}"));
                    }
                    if !stdout.is_empty() {
                        report.push(stdout.trim_end().to_owned());
                    }
                }
            }
            Err((error, instructions, value_work)) => {
                failed += 1;
                total_instructions = total_instructions.saturating_add(instructions);
                let rendered_err = error.render();
                if as_json {
                    json_cases.push(json!({
                        "path": relative,
                        "status": "fail",
                        "instructions": instructions,
                        "value_work": value_work,
                        "elapsed_ms": (elapsed_ms * 100.0).round() / 100.0,
                        "stdout": "",
                        "error": rendered_err,
                    }));
                } else if show_metrics {
                    report.push(format!(
                        "FAIL {relative} ({instructions} instr, {elapsed_ms:.2} ms)\n{rendered_err}"
                    ));
                } else {
                    report.push(format!("FAIL {relative}\n{rendered_err}"));
                }
            }
        }
    }

    let passed = paths.len() - failed;
    if as_json {
        let mut payload = json!({
            "test_format_version": 1,
            "ok": failed == 0,
            "filter": filter,
            "passed": passed,
            "failed": failed,
            "jobs": effective_jobs,
            "total_instructions": total_instructions,
            "total_elapsed_ms": (total_elapsed_ms * 100.0).round() / 100.0,
            "tests": json_cases,
        });
        if show_coverage {
            payload["coverage"] = coverage.summary_json();
        }
        let rendered = payload.to_string();
        return if failed != 0 {
            Err(CliError::Diagnostics { rendered })
        } else {
            Ok(rendered)
        };
    }

    if show_metrics {
        report.push(format!(
            "Qi tests: {passed} passed, {failed} failed ({total_instructions} instr total, {total_elapsed_ms:.2} ms)"
        ));
    } else {
        report.push(format!("Qi tests: {passed} passed, {failed} failed"));
    }
    if show_coverage {
        report.push(coverage.format_table());
    }
    let rendered = report.join("\n");
    if failed != 0 {
        Err(CliError::Diagnostics { rendered })
    } else {
        Ok(rendered)
    }
}

pub(crate) fn debug_project() -> Result<String, CliError> {
    let analyzed = crate::frontend_pass()?;
    let prepared = artifact::prepare(&analyzed)?;
    let mut output = vec![format!(
        "verified bytecode v{} entry {}",
        prepared.program().version,
        prepared.program().entry.raw()
    )];
    for function in &prepared.program().functions {
        output.push(format!(
            "function {} ({} parameter(s))",
            function.name, function.arity
        ));
        for (index, instruction) in function.instructions.iter().enumerate() {
            let span = instruction.span();
            let origin = match (
                analyzed.map.source(span.source_id()),
                analyzed.map.span_start(span),
            ) {
                (Some(source), Some(position)) => {
                    format!("{}:{}:{}", source.name(), position.line, position.column)
                }
                _ => format!(
                    "source {} bytes {}..{}",
                    span.source_id().raw(),
                    span.start(),
                    span.end()
                ),
            };
            output.push(format!("  {index:04} {origin} {instruction:?}"));
        }
    }
    for index in 0..analyzed.map.len() {
        let source = analyzed
            .map
            .source(SourceId::new(index as u32))
            .expect("registered source");
        output.push(format!(
            "source {index} {} sha256 {}",
            source.name(),
            artifact::fingerprint(source.text().as_bytes())
        ));
    }
    Ok(output.join("\n"))
}

pub(crate) fn editor() -> Result<String, CliError> {
    use std::io::Write;
    let _ = project::load(std::path::Path::new("."))?;
    let tasks: Vec<_> = ["check", "test", "build", "run"].iter().map(|command| json!({
        "label": format!("qi {command}"), "type": "process", "command": "qi", "args": [command],
        "options": {"cwd": "${workspaceFolder}"},
        "problemMatcher": {"owner": "qi", "fileLocation": ["relative", "${workspaceFolder}"],
            "pattern": [
                {"regexp": "^error\\[([^\\]]+)\\]:\\s*(.*)$", "code": 1, "message": 2},
                {"regexp": "^\\s*-->\\s*(.+):(\\d+):(\\d+)$", "file": 1, "line": 2, "column": 3}
            ]}
    })).collect();
    fs::create_dir_all(".vscode").map_err(|error| CliError::InvalidProject(error.to_string()))?;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(".vscode/tasks.json")
        .map_err(|error| {
            CliError::InvalidProject(format!("cannot create .vscode/tasks.json: {error}"))
        })?;
    let bytes = serde_json::to_vec_pretty(&json!({"version": "2.0.0", "tasks": tasks}))
        .map_err(|error| CliError::InvalidProject(error.to_string()))?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|error| CliError::InvalidProject(error.to_string()))?;
    Ok("created .vscode/tasks.json; the editor task runner must have qi on PATH".into())
}

pub(crate) fn explain(code: &str) -> Result<String, CliError> {
    if let Some(reference) = lyi_diagnostics::lookup(code) {
        return Ok(format!(
            "{} {}\n{}\n{}",
            reference.code, reference.title, reference.explanation, reference.next_step
        ));
    }
    let explanation = match code {
        "QI0001" => "Command usage is invalid. Run qi --help for supported command forms.",
        "QI0002" => "Project, dependency, artifact or file handling failed. Check the named path and qi.toml.",
        "QI0003" => "The qi new target already exists. Choose a new project directory.",
        "QI3001" => "Lexical input is invalid. Check the highlighted character, string delimiter or escape sequence.",
        "QI3002" => "The source does not match Qi grammar. Check the highlighted token and surrounding declaration or statement.",
        "QI4001" => "The application entry is missing. Provide a zero-parameter main in the root package.",
        "QI4002" => "A declaration or application entry is invalid. Check duplicate names and the main signature.",
        "QI4003" => "A function name is declared more than once. Rename it or use distinct module namespaces.",
        "QI4004" => "The called function is unavailable. Check its spelling and module imports.",
        "QI4005" => "A declaration name is reserved for a builtin or standard-library function. Choose another name.",
        "QI4006" => "Function arguments, aggregate declarations, constructors or patterns have an invalid shape. Check arity and members.",
        "QI4007" => "The program exceeds the shared IR function identifier range. Reduce source or generated declarations.",
        "QI4101" => "A referenced name is unavailable. Check spelling, lexical scope, module imports and dependency aliases.",
        "QI4102" => "An expression or operation has incompatible types. Match the required scalar or nominal type.",
        "QI4103" => "A condition must have type Bool. Produce a Bool expression at the highlighted location.",
        "QI4104" => "A parameter, local or pattern binding is duplicated. Use distinct names within its scope.",
        "QI4106" => "An expression statement produces a value. Store it in a let binding or pass it to another call.",
        "QI4107" => "A bare return is only valid in a Unit-returning function; value-returning functions must return an expression.",
        "QI4108" => "A value-returning function can finish without returning a value. Return on every reachable path.",
        "QI4109" => "Recursive return-type inference needs an explicit return annotation.",
        "QI4110" => "A parameter or match pattern binding is immutable. Introduce a let binding for mutable local state.",
        "QI4111" => "A loop-control statement appears outside a loop.",
        "QI4112" => "A for statement reached an internal compiler stage without desugaring. Report this compiler diagnostic with its source.",
        "QI4115" => "Postfix `?` requires an Option or Result operand and a compatible Option/Result return type on the enclosing function.",
        "QI4201" => "An operator cannot accept these operand types. Check Bool logic, numeric operations and same-type equality operands.",
        "QI4202" => "A Float literal is not finite. Use a finite floating-point value in the supported range.",
        "QI4301" => "An imported module is unavailable. Check the source path and local dependency manifest.",
        "QI4302" => "Two source files declare the same logical module name. Rename one module or source path.",
        "QI4303" => "An import alias is duplicated or conflicts with a declaration in this source file.",
        "QI4304" => "A qualified name refers to an unimported module, unavailable member or incompatible declaration kind.",
        "QI4305" => "A source path cannot form an ASCII module identifier. Rename its module path components.",
        "QI4401" => "A generic or Map type cannot be represented. Check the admitted element, key and value types.",
        "QI4402" => "Generic type arguments have the wrong count or cannot be inferred. Provide compatible explicit arguments.",
        "QI4403" => "Generic instantiation exceeded the compiler's work, depth or instance limit.",
        "QI4410" => "A local closure escaped its supported scope or its binding was changed. Keep it local and immutable.",
        "QI4601" => "A `@repr(c)` POD struct layout constraint was violated (unsupported field type, generic type parameter, or `size = N` mismatch).",
        "QI4701" => "An `impl Interface for Type` block is missing a required interface method or defines a method not declared in the interface.",
        "QI4702" => "An interface method declaration or implementation has a mismatched `self`, parameter, or return type signature.",
        "QI4703" => "An `impl` or `interface` declaration targets an unknown/generic type, duplicates an existing implementation, or uses unsupported generic method parameters.",
        "QI4704" => "A concrete value passed to `Interface::from(...)` does not implement that interface.",
        "QI4705" => "A dot-method call on a concrete value matches multiple implemented interfaces; disambiguate with `Interface::from(value).method(...)`.",
        _ => return Err(CliError::Usage(format!("no explanation is registered for `{code}`"))),
    };
    Ok(format!(
        "{code}\n{explanation}\nUse qi check --json for byte ranges, paths and source positions."
    ))
}
