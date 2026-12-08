//! Source-oriented testing, editor diagnostics and instruction inspection.

use std::fs;
use std::path::Path;
use std::time::Instant;

use lyi_diagnostics::{Diagnostic, SourceId, SourceMap};
use lyi_vm::{
    run_checked_function_with_observer, DebugAction, DebugState, ExecutionObserver, ListPolicy,
};
use qi_frontend::{analyze_with_source_function_count, lexer, parser, QiSourceFile};
use serde_json::{json, Value};

use crate::{artifact, project, CliError, LoadedProject};

pub(crate) fn run_metrics() -> Result<String, CliError> {
    run_metrics_loaded(crate::load_current_project()?)
}

pub(crate) fn run_metrics_file(path: &Path) -> Result<String, CliError> {
    run_metrics_loaded(crate::load_single_file(path)?)
}

fn run_metrics_loaded(loaded: LoadedProject) -> Result<String, CliError> {
    let analyzed = crate::analyze_loaded_project(loaded)?;
    let prepared = artifact::prepare(&analyzed)?;
    let limits = crate::checked_limits();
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

fn diagnostics_json(map: &SourceMap, diagnostics: &[Diagnostic]) -> Value {
    let diagnostics: Vec<_> = diagnostics
        .iter()
        .map(|diagnostic| {
            let labels: Vec<_> = diagnostic
                .labels()
                .iter()
                .map(|label| {
                    let span = label.span();
                    let position = map.span_start(span);
                    json!({"path": map.source(span.source_id()).map(|source| source.name()),
                "start_byte": span.start(), "end_byte": span.end(),
                "line": position.map(|position| position.line),
                "column": position.map(|position| position.column), "message": label.message(),
                "style": format!("{:?}", label.style()).to_lowercase()})
                })
                .collect();
            json!({"severity": diagnostic.severity().as_str(), "code": diagnostic.code(),
            "message": diagnostic.message(), "labels": labels, "notes": diagnostic.notes()})
        })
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
    let loaded = crate::load_single_file(path).map_err(|error| CliError::Diagnostics {
        rendered: json!({"diagnostic_format_version": 1, "ok": false, "diagnostics": [{"severity": "error", "code": "QI0002", "message": error.render(), "labels": []}]}).to_string(),
    })?;
    check_json_loaded(loaded)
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
    match analyze_with_source_function_count(&files, &ids) {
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
    let mut as_json = false;
    let mut max_instructions: Option<u64> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--metrics" => {
                if show_metrics {
                    return Err(CliError::Usage("duplicate `--metrics` flag".into()));
                }
                show_metrics = true;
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
            // Root-level source identity keeps the test's main in the same
            // compatibility namespace as existing unqualified source helpers.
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
            // Register the physical relative name for diagnostics while the
            // frontend receives its root-module logical name.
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
            match crate::execute_checked(&prepared, &limits) {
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
        let payload = json!({
            "test_format_version": 1,
            "ok": failed == 0,
            "filter": filter,
            "passed": passed,
            "failed": failed,
            "total_instructions": total_instructions,
            "total_elapsed_ms": (total_elapsed_ms * 100.0).round() / 100.0,
            "tests": json_cases,
        })
        .to_string();
        return if failed != 0 {
            Err(CliError::Diagnostics { rendered: payload })
        } else {
            Ok(payload)
        };
    }

    if show_metrics {
        report.push(format!(
            "Qi tests: {passed} passed, {failed} failed ({total_instructions} instr total, {total_elapsed_ms:.2} ms)"
        ));
    } else {
        report.push(format!("Qi tests: {passed} passed, {failed} failed"));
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
        "QI4107" => "A bare return is unavailable. A Unit function ends by reaching its closing brace.",
        "QI4108" => "A value-returning function can finish without returning a value. Return on every reachable path.",
        "QI4109" => "Recursive return-type inference needs an explicit return annotation.",
        "QI4110" => "A parameter or match pattern binding is immutable. Introduce a let binding for mutable local state.",
        "QI4111" => "A loop-control statement appears outside a loop.",
        "QI4112" => "A for statement reached an internal compiler stage without desugaring. Report this compiler diagnostic with its source.",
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
        _ => return Err(CliError::Usage(format!("no explanation is registered for `{code}`"))),
    };
    Ok(format!(
        "{code}\n{explanation}\nUse qi check --json for byte ranges, paths and source positions."
    ))
}
