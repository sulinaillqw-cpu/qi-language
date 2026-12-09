//! Golden dataset record and regression replay runner (`qi replay`).

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    services::ServiceLimits, usage_to_json, BoundFunction, HostError, OperationLimits,
    OperationUsage, Program, StdAttachmentMode,
};
use serde_json::{json, Value};

use crate::{project, CliError};

enum ProgramSource {
    Project(PathBuf),
    Sources(Vec<PathBuf>),
    Artifact(PathBuf),
}

struct ReplayConfig {
    dataset_path: PathBuf,
    golden_path: Option<PathBuf>,
    source: ProgramSource,
    function_override: Option<String>,
    record: bool,
    json_output: bool,
    max_instructions: u64,
    timeout_ms: u64,
    jobs: Option<usize>,
}

#[derive(Debug, Clone)]
struct ExpectedSpec {
    expected_outcome: String,
    expected_value: Option<Value>,
    expected_stdout: Option<String>,
    expected_code: Option<String>,
}

#[derive(Debug, Clone)]
struct DatasetRow {
    id: String,
    line_no: usize,
    function_name: Option<String>,
    args: Value,
    inline_expected: Option<ExpectedSpec>,
}

fn usage_error(msg: impl Into<String>) -> CliError {
    CliError::Usage(msg.into())
}

fn parse_args(args: &[String]) -> Result<ReplayConfig, CliError> {
    let mut dataset_path: Option<PathBuf> = None;
    let mut golden_path: Option<PathBuf> = None;
    let mut artifact_path: Option<PathBuf> = None;
    let mut project_dir: Option<PathBuf> = None;
    let mut source_paths: Vec<PathBuf> = Vec::new();
    let mut function_override: Option<String> = None;
    let mut record = false;
    let mut json_output = false;
    let mut max_instructions: u64 = 1_000_000;
    let mut timeout_ms: u64 = 1_000;
    let mut jobs: Option<usize> = None;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let next_val = |idx: &mut usize, name: &str| -> Result<String, CliError> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| usage_error(format!("`qi replay {name}` requires a value")))
        };
        match flag {
            "--dataset" => dataset_path = Some(PathBuf::from(next_val(&mut i, "--dataset")?)),
            "--golden" => golden_path = Some(PathBuf::from(next_val(&mut i, "--golden")?)),
            "--artifact" => artifact_path = Some(PathBuf::from(next_val(&mut i, "--artifact")?)),
            "--project" => project_dir = Some(PathBuf::from(next_val(&mut i, "--project")?)),
            "--source" => source_paths.push(PathBuf::from(next_val(&mut i, "--source")?)),
            "--function" => function_override = Some(next_val(&mut i, "--function")?),
            "--max-instructions" => {
                let raw = next_val(&mut i, "--max-instructions")?;
                max_instructions = raw.parse::<u64>().map_err(|_| {
                    usage_error(format!("invalid --max-instructions value `{raw}`"))
                })?;
            }
            "--timeout-ms" => {
                let raw = next_val(&mut i, "--timeout-ms")?;
                timeout_ms = raw
                    .parse::<u64>()
                    .map_err(|_| usage_error(format!("invalid --timeout-ms value `{raw}`")))?;
            }
            "--jobs" | "-j" => {
                let raw = next_val(&mut i, flag)?;
                jobs = Some(crate::parse_jobs_value(&raw, "--jobs")?);
            }
            "--record" => record = true,
            "--json" => json_output = true,
            other => {
                if let Some(raw) = other.strip_prefix("--jobs=") {
                    jobs = Some(crate::parse_jobs_value(raw, "--jobs")?);
                } else {
                    return Err(usage_error(format!(
                        "unknown `qi replay` flag `{other}`"
                    )));
                }
            }
        }
        i += 1;
    }

    let dataset_path =
        dataset_path.ok_or_else(|| usage_error("`qi replay` requires `--dataset <FILE.jsonl>`"))?;
    if record && golden_path.is_none() {
        return Err(usage_error(
            "`qi replay --record` requires `--golden <FILE.jsonl>`",
        ));
    }

    let mut source_modes = 0;
    if artifact_path.is_some() {
        source_modes += 1;
    }
    if !source_paths.is_empty() {
        source_modes += 1;
    }
    if project_dir.is_some() {
        source_modes += 1;
    }
    if source_modes > 1 {
        return Err(usage_error(
            "`--artifact`, `--source`, and `--project` are mutually exclusive",
        ));
    }

    let source = if let Some(path) = artifact_path {
        ProgramSource::Artifact(path)
    } else if !source_paths.is_empty() {
        ProgramSource::Sources(source_paths)
    } else {
        ProgramSource::Project(project_dir.unwrap_or_else(|| PathBuf::from(".")))
    };

    Ok(ReplayConfig {
        dataset_path,
        golden_path,
        source,
        function_override,
        record,
        json_output,
        max_instructions,
        timeout_ms,
        jobs,
    })
}

fn load_program(source: &ProgramSource) -> Result<(Program, String), CliError> {
    match source {
        ProgramSource::Artifact(path) => {
            let bytes = fs::read(path).map_err(|err| {
                CliError::InvalidProject(format!(
                    "cannot read artifact `{}`: {err}",
                    path.display()
                ))
            })?;
            let program = Program::from_artifact_bytes(&bytes).map_err(|err| {
                CliError::Diagnostics {
                    rendered: format!("artifact error in `{}`: {}", path.display(), err.describe(None)),
                }
            })?;
            Ok((program, format!("artifact:{}", path.display())))
        }
        ProgramSource::Sources(paths) => {
            let mut files = Vec::with_capacity(paths.len());
            for path in paths {
                let text = fs::read_to_string(path).map_err(|err| {
                    CliError::InvalidProject(format!(
                        "cannot read source `{}`: {err}",
                        path.display()
                    ))
                })?;
                files.push(QiSourceFile {
                    name: path.to_string_lossy().replace('\\', "/"),
                    text,
                });
            }
            let program =
                Program::compile_with_std(&files, StdAttachmentMode::Auto).map_err(|err| {
                    CliError::Diagnostics {
                        rendered: format_host_compile_error(&err),
                    }
                })?;
            let names: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
            Ok((program, format!("source:{}", names.join(","))))
        }
        ProgramSource::Project(dir) => {
            let package = project::load(dir)?;
            let std_mode = if package.name == "qi_std"
                || package
                    .sources
                    .iter()
                    .any(|s| s.name.starts_with("deps/qi_std/"))
            {
                StdAttachmentMode::None
            } else {
                StdAttachmentMode::Auto
            };
            let program = Program::compile_with_std(&package.sources, std_mode).map_err(|err| {
                CliError::Diagnostics {
                    rendered: format_host_compile_error(&err),
                }
            })?;
            Ok((program, format!("project:{}", package.name)))
        }
    }
}

fn format_host_compile_error(err: &HostError) -> String {
    if let Some(loc) = &err.location {
        format!(
            "{} at {}:{}:{}: {}",
            err.code(),
            loc.source_name,
            loc.line,
            loc.column,
            err.describe(None)
        )
    } else {
        format!("{}: {}", err.code(), err.describe(None))
    }
}

fn row_id_from_value(obj: &serde_json::Map<String, Value>, line_no: usize) -> String {
    match obj.get("id") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => format!("line-{line_no}"),
    }
}

fn parse_expected_from_map(obj: &serde_json::Map<String, Value>) -> Option<ExpectedSpec> {
    let has_expected_value = obj.contains_key("expected");
    let has_expected_outcome = obj.get("expected_outcome").and_then(|v| v.as_str()).is_some();
    let has_expected_stdout = obj.get("expected_stdout").and_then(|v| v.as_str()).is_some();
    let has_expected_code = obj.get("expected_code").and_then(|v| v.as_str()).is_some();

    if !has_expected_value && !has_expected_outcome && !has_expected_stdout && !has_expected_code {
        return None;
    }

    let expected_outcome = obj
        .get("expected_outcome")
        .and_then(|v| v.as_str())
        .unwrap_or("ok")
        .to_owned();

    Some(ExpectedSpec {
        expected_outcome,
        expected_value: obj.get("expected").cloned(),
        expected_stdout: obj
            .get("expected_stdout")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned),
        expected_code: obj
            .get("expected_code")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned),
    })
}

fn parse_dataset_jsonl(path: &Path) -> Result<Vec<DatasetRow>, CliError> {
    let raw = fs::read_to_string(path).map_err(|err| {
        CliError::InvalidProject(format!("cannot read dataset `{}`: {err}", path.display()))
    })?;
    let mut rows = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parsed: Value = serde_json::from_str(trimmed).map_err(|err| {
            CliError::InvalidProject(format!(
                "invalid JSON in dataset `{}` line {line_no}: {err}",
                path.display()
            ))
        })?;
        let obj = parsed.as_object().ok_or_else(|| {
            CliError::InvalidProject(format!(
                "dataset `{}` line {line_no} must be a JSON object",
                path.display()
            ))
        })?;
        let id = row_id_from_value(obj, line_no);
        let function_name = obj
            .get("function")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let args = obj
            .get("args")
            .or_else(|| obj.get("input"))
            .cloned()
            .unwrap_or(Value::Array(Vec::new()));
        let inline_expected = parse_expected_from_map(obj);
        rows.push(DatasetRow {
            id,
            line_no,
            function_name,
            args,
            inline_expected,
        });
    }
    if rows.is_empty() {
        return Err(CliError::InvalidProject(format!(
            "dataset `{}` contains no test cases",
            path.display()
        )));
    }
    Ok(rows)
}

fn parse_golden_jsonl(path: &Path) -> Result<BTreeMap<String, ExpectedSpec>, CliError> {
    let raw = fs::read_to_string(path).map_err(|err| {
        CliError::InvalidProject(format!(
            "cannot read golden file `{}`: {err}",
            path.display()
        ))
    })?;
    let mut map = BTreeMap::new();
    for (idx, line) in raw.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parsed: Value = serde_json::from_str(trimmed).map_err(|err| {
            CliError::InvalidProject(format!(
                "invalid JSON in golden file `{}` line {line_no}: {err}",
                path.display()
            ))
        })?;
        let obj = parsed.as_object().ok_or_else(|| {
            CliError::InvalidProject(format!(
                "golden file `{}` line {line_no} must be a JSON object",
                path.display()
            ))
        })?;
        let id = row_id_from_value(obj, line_no);
        let spec = parse_expected_from_map(obj).ok_or_else(|| {
            CliError::InvalidProject(format!(
                "golden file `{}` line {line_no} (`{id}`) is missing expected/expected_outcome",
                path.display()
            ))
        })?;
        map.insert(id, spec);
    }
    Ok(map)
}

fn diff_json(path: &str, expected: &Value, actual: &Value, diffs: &mut Vec<String>) {
    if diffs.len() >= 16 {
        return;
    }
    match (expected, actual) {
        (Value::Object(exp), Value::Object(act)) => {
            for (k, ev) in exp {
                let child = format!("{path}.{k}");
                match act.get(k) {
                    Some(av) => diff_json(&child, ev, av, diffs),
                    None => diffs.push(format!("{child}: expected {ev}, got <missing>")),
                }
            }
            for (k, av) in act {
                if !exp.contains_key(k) {
                    diffs.push(format!("{path}.{k}: expected <absent>, got {av}"));
                }
            }
        }
        (Value::Array(exp), Value::Array(act)) => {
            if exp.len() != act.len() {
                diffs.push(format!(
                    "{path}.length: expected {}, got {}",
                    exp.len(),
                    act.len()
                ));
            }
            for (idx, (ev, av)) in exp.iter().zip(act.iter()).enumerate() {
                diff_json(&format!("{path}[{idx}]"), ev, av, diffs);
            }
        }
        (Value::Number(en), Value::Number(an)) => {
            let eq = match (en.as_i64(), an.as_i64()) {
                (Some(ei), Some(ai)) => ei == ai,
                _ => match (en.as_f64(), an.as_f64()) {
                    (Some(ef), Some(af)) => (ef - af).abs() <= 1e-12,
                    _ => en == an,
                },
            };
            if !eq {
                diffs.push(format!("{path}: expected {en}, got {an}"));
            }
        }
        _ => {
            if expected != actual {
                diffs.push(format!("{path}: expected {expected}, got {actual}"));
            }
        }
    }
}

fn percentile(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() - 1) * pct) / 100;
    sorted[idx]
}

fn make_limits(max_instructions: u64, timeout_ms: u64) -> OperationLimits {
    let mut limits = OperationLimits::default();
    limits.execution.execution.max_instructions = max_instructions;
    limits.execution.execution.deadline =
        Instant::now().checked_add(Duration::from_millis(timeout_ms));
    limits
}

pub(crate) fn dispatch(args: &[String]) -> Result<String, CliError> {
    let config = parse_args(args)?;
    let (program, target_label) = load_program(&config.source)?;
    let rows = parse_dataset_jsonl(&config.dataset_path)?;

    let golden_map = if !config.record {
        if let Some(golden_path) = &config.golden_path {
            Some(parse_golden_jsonl(golden_path)?)
        } else {
            None
        }
    } else {
        None
    };

    let service_limits = ServiceLimits::default();
    let effective_jobs = if rows.is_empty() {
        1
    } else if let Some(requested) = config.jobs {
        requested.min(rows.len()).max(1)
    } else if rows.len() >= 128 {
        (rows.len() / 64)
            .min(crate::adaptive_parallelism())
            .max(1)
    } else {
        1
    };

    struct RowExecution {
        fn_name: String,
        actual_outcome: String,
        actual_value: Option<Value>,
        actual_stdout: Option<String>,
        actual_code: Option<String>,
        error_msg: Option<String>,
        usage_json: Value,
        instrs: u64,
        elapsed_us: u64,
    }

    let eval_chunk = |chunk: &[DatasetRow]| -> Vec<RowExecution> {
        let mut bound_cache: HashMap<String, BoundFunction> = HashMap::new();
        let mut out = Vec::with_capacity(chunk.len());
        for row in chunk {
            let fn_name = config
                .function_override
                .as_deref()
                .or(row.function_name.as_deref())
                .unwrap_or("main");
            let bound = match bound_cache.get(fn_name) {
                Some(b) => Ok(b.clone()),
                None => match program.bind_any(fn_name) {
                    Ok(b) => {
                        bound_cache.insert(fn_name.to_owned(), b.clone());
                        Ok(b)
                    }
                    Err(err) => Err(err),
                },
            };
            let limits = make_limits(config.max_instructions, config.timeout_ms);
            let case_start = Instant::now();
            let exec_res = match bound {
                Ok(b) => program.invoke_json_value(
                    &b,
                    &row.args,
                    &limits,
                    &service_limits,
                    case_start,
                    OperationUsage::default(),
                ),
                Err(err) => Err(err),
            };
            let elapsed_us = case_start.elapsed().as_micros() as u64;
            let (
                actual_outcome,
                actual_value,
                actual_stdout,
                actual_code,
                error_msg,
                usage_json,
                instrs,
            ) = match &exec_res {
                Ok(inv) => {
                    let instrs = inv
                        .usage
                        .execution
                        .map(|e| e.instructions)
                        .unwrap_or(0);
                    (
                        "ok".to_owned(),
                        Some(inv.value.clone()),
                        Some(inv.stdout.clone()),
                        None,
                        None,
                        usage_to_json(&inv.usage, Some(&inv.timings)),
                        instrs,
                    )
                }
                Err(err) => {
                    let instrs = err
                        .usage
                        .execution
                        .map(|e| e.instructions)
                        .unwrap_or(0);
                    (
                        err.category().to_owned(),
                        None,
                        None,
                        Some(err.code()),
                        Some(err.describe(Some(program.source_map()))),
                        usage_to_json(&err.usage, None),
                        instrs,
                    )
                }
            };
            out.push(RowExecution {
                fn_name: fn_name.to_owned(),
                actual_outcome,
                actual_value,
                actual_stdout,
                actual_code,
                error_msg,
                usage_json,
                instrs,
                elapsed_us,
            });
        }
        out
    };

    let executions: Vec<RowExecution> = if effective_jobs <= 1 {
        eval_chunk(&rows)
    } else {
        let chunk_size = rows.len().div_ceil(effective_jobs);
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for chunk in rows.chunks(chunk_size) {
                handles.push(scope.spawn(move || eval_chunk(chunk)));
            }
            let mut merged = Vec::with_capacity(rows.len());
            for handle in handles {
                merged.extend(handle.join().expect("replay worker panicked"));
            }
            merged
        })
    };

    let mut matched_count: usize = 0;
    let mut changed_count: usize = 0;
    let mut error_count: usize = 0;
    let mut recorded_count: usize = 0;

    let mut instructions_vec: Vec<u64> = Vec::with_capacity(rows.len());
    let mut latencies_us: Vec<u64> = Vec::with_capacity(rows.len());
    let mut case_reports: Vec<Value> = Vec::with_capacity(rows.len());
    let mut recorded_lines: Vec<Value> = if config.record {
        Vec::with_capacity(rows.len())
    } else {
        Vec::new()
    };

    for (row, exec) in rows.iter().zip(executions) {
        let RowExecution {
            fn_name,
            actual_outcome,
            actual_value,
            actual_stdout,
            actual_code,
            error_msg,
            usage_json,
            instrs,
            elapsed_us,
        } = exec;

        instructions_vec.push(instrs);
        latencies_us.push(elapsed_us);

        if config.record {
            let mut rec = serde_json::Map::new();
            rec.insert("id".into(), Value::String(row.id.clone()));
            rec.insert("function".into(), Value::String(fn_name.to_owned()));
            rec.insert("args".into(), row.args.clone());
            rec.insert("expected_outcome".into(), Value::String(actual_outcome.clone()));
            if let Some(val) = &actual_value {
                rec.insert("expected".into(), val.clone());
            }
            if let Some(stdout) = &actual_stdout {
                if !stdout.is_empty() {
                    rec.insert("expected_stdout".into(), Value::String(stdout.clone()));
                }
            }
            if let Some(code) = &actual_code {
                rec.insert("expected_code".into(), Value::String(code.clone()));
            }
            rec.insert("instructions".into(), json!(instrs));
            rec.insert("duration_us".into(), json!(elapsed_us));
            recorded_lines.push(Value::Object(rec));
            recorded_count += 1;
            case_reports.push(json!({
                "id": row.id,
                "line": row.line_no,
                "function": fn_name,
                "status": "recorded",
                "outcome": actual_outcome,
                "value": actual_value,
                "instructions": instrs,
                "duration_us": elapsed_us,
            }));
            continue;
        }

        let expected_opt = golden_map
            .as_ref()
            .and_then(|map| map.get(&row.id).cloned())
            .or_else(|| row.inline_expected.clone());

        let Some(expected) = expected_opt else {
            error_count += 1;
            case_reports.push(json!({
                "id": row.id,
                "line": row.line_no,
                "function": fn_name,
                "status": "error",
                "diffs": ["missing expected/expected_outcome and no matching entry in --golden"],
                "actual_outcome": actual_outcome,
                "instructions": instrs,
                "duration_us": elapsed_us,
            }));
            continue;
        };

        let mut diffs = Vec::new();
        if actual_outcome != expected.expected_outcome {
            diffs.push(format!(
                "outcome: expected `{}`, got `{actual_outcome}`{}",
                expected.expected_outcome,
                error_msg
                    .as_deref()
                    .map(|m| format!(" ({m})"))
                    .unwrap_or_default()
            ));
        }
        if let (Some(exp_val), Some(act_val)) = (&expected.expected_value, &actual_value) {
            diff_json("$", exp_val, act_val, &mut diffs);
        } else if expected.expected_value.is_some() && actual_value.is_none() && diffs.is_empty() {
            diffs.push("expected a return value, got runtime failure".to_owned());
        }
        if let Some(exp_stdout) = &expected.expected_stdout {
            let act_stdout = actual_stdout.as_deref().unwrap_or("");
            if exp_stdout != act_stdout {
                diffs.push(format!(
                    "stdout: expected `{exp_stdout}`, got `{act_stdout}`"
                ));
            }
        }
        if let Some(exp_code) = &expected.expected_code {
            let act_code = actual_code.as_deref().unwrap_or("");
            if exp_code != act_code {
                diffs.push(format!(
                    "code: expected `{exp_code}`, got `{act_code}`"
                ));
            }
        }

        if diffs.is_empty() {
            matched_count += 1;
            case_reports.push(json!({
                "id": row.id,
                "line": row.line_no,
                "function": fn_name,
                "status": "matched",
                "outcome": actual_outcome,
                "instructions": instrs,
                "duration_us": elapsed_us,
            }));
        } else {
            if expected.expected_outcome == "ok" && actual_outcome != "ok" {
                error_count += 1;
            } else {
                changed_count += 1;
            }
            case_reports.push(json!({
                "id": row.id,
                "line": row.line_no,
                "function": fn_name,
                "status": if expected.expected_outcome == "ok" && actual_outcome != "ok" {
                    "error"
                } else {
                    "changed"
                },
                "expected_outcome": expected.expected_outcome,
                "actual_outcome": actual_outcome,
                "expected": expected.expected_value,
                "actual": actual_value,
                "error": error_msg,
                "diffs": diffs,
                "instructions": instrs,
                "duration_us": elapsed_us,
                "usage": usage_json,
            }));
        }
    }

    if config.record {
        let golden_path = config
            .golden_path
            .as_ref()
            .expect("golden_path required for --record");
        if let Some(parent) = golden_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).map_err(|err| {
                CliError::InvalidProject(format!(
                    "cannot create directory `{}`: {err}",
                    parent.display()
                ))
            })?;
        }
        let mut out = File::create(golden_path).map_err(|err| {
            CliError::InvalidProject(format!(
                "cannot write golden file `{}`: {err}",
                golden_path.display()
            ))
        })?;
        for rec in &recorded_lines {
            let line = serde_json::to_string(rec)
                .map_err(|err| CliError::InvalidProject(err.to_string()))?;
            writeln!(out, "{line}").map_err(|err| {
                CliError::InvalidProject(format!(
                    "cannot write golden file `{}`: {err}",
                    golden_path.display()
                ))
            })?;
        }
    }

    let total_instructions: u64 = instructions_vec.iter().sum();
    let max_seen_instructions = instructions_vec.iter().copied().max().unwrap_or(0);
    let avg_instructions = if rows.is_empty() {
        0
    } else {
        total_instructions / rows.len() as u64
    };

    let mut sorted_latencies = latencies_us.clone();
    sorted_latencies.sort_unstable();
    let p50_us = percentile(&sorted_latencies, 50);
    let p95_us = percentile(&sorted_latencies, 95);
    let max_us = sorted_latencies.last().copied().unwrap_or(0);

    let regressions = changed_count + error_count;
    let passed = config.record || regressions == 0;

    if config.json_output {
        let report = json!({
            "replay_format_version": 1,
            "mode": if config.record { "record" } else { "verify" },
            "passed": passed,
            "target": target_label,
            "program_sha256": program.sha256(),
            "dataset": config.dataset_path.display().to_string(),
            "golden": config.golden_path.as_ref().map(|p| p.display().to_string()),
            "summary": {
                "total": rows.len(),
                "jobs": effective_jobs,
                "matched": matched_count,
                "changed": changed_count,
                "errors": error_count,
                "recorded": recorded_count,
                "total_instructions": total_instructions,
                "avg_instructions": avg_instructions,
                "max_instructions": max_seen_instructions,
                "p50_us": p50_us,
                "p95_us": p95_us,
                "max_us": max_us,
            },
            "cases": case_reports,
        })
        .to_string();
        return if passed {
            Ok(report)
        } else {
            Err(CliError::Runtime { rendered: report })
        };
    }

    let mut lines = Vec::new();
    if config.record {
        lines.push(format!(
            "qi replay --record: wrote {} golden case(s) to {} (target={}, sha256={})",
            recorded_count,
            config
                .golden_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            target_label,
            &program.sha256()[..12.min(program.sha256().len())]
        ));
    } else {
        lines.push(format!(
            "qi replay: {} total, {} matched, {} changed, {} error(s) (target={}, sha256={})",
            rows.len(),
            matched_count,
            changed_count,
            error_count,
            target_label,
            &program.sha256()[..12.min(program.sha256().len())]
        ));
    }
    lines.push(format!(
        "  budget telemetry: instructions(total={total_instructions}, avg={avg_instructions}, max={max_seen_instructions}) latency_us(p50={p50_us}, p95={p95_us}, max={max_us})"
    ));

    if !passed {
        lines.push("  diffs:".to_owned());
        for c in &case_reports {
            let status = c["status"].as_str().unwrap_or("");
            if status != "matched" {
                let id = c["id"].as_str().unwrap_or("");
                let fn_name = c["function"].as_str().unwrap_or("");
                lines.push(format!("    - [{status}] {id} ({fn_name}):"));
                if let Some(arr) = c["diffs"].as_array() {
                    for d in arr {
                        if let Some(s) = d.as_str() {
                            lines.push(format!("        {s}"));
                        }
                    }
                }
            }
        }
        return Err(CliError::Runtime {
            rendered: lines.join("\n"),
        });
    }

    Ok(lines.join("\n"))
}
