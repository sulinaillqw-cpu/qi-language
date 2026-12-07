//! Deterministic instruction-budget and latency benchmark runner (`qi bench`).
//!
//! Benchmarks compiled Qi programs or `.lybc` artifacts over a single entry or
//! a `qi replay`-compatible JSONL dataset, reporting:
//! - Exact deterministic VM instructions per case and total
//! - Warmup-stabilized latency percentiles (P50 / P95 / P99 / Max µs) and RPS
//! - Optional baseline save (`--save`) and deterministic instruction-regression
//!   gate (`--baseline` + `--max-instruction-regression-pct`) immune to CI CPU jitter.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    services::ServiceLimits, BoundFunction, OperationLimits, Program, StdAttachmentMode,
};
use serde_json::{json, Value};

use crate::{project, CliError};

enum BenchSource {
    Project(PathBuf),
    Sources(Vec<PathBuf>),
    Artifact(PathBuf),
}

struct BenchConfig {
    dataset_path: Option<PathBuf>,
    source: BenchSource,
    function_override: Option<String>,
    iterations: usize,
    warmup: usize,
    max_instructions: u64,
    timeout_ms: u64,
    save_path: Option<PathBuf>,
    baseline_path: Option<PathBuf>,
    max_regression_pct: f64,
    json_output: bool,
}

#[derive(Clone)]
struct BenchCase {
    id: String,
    function_name: String,
    args_bytes: Vec<u8>,
}

fn usage_error(msg: impl Into<String>) -> CliError {
    CliError::Usage(msg.into())
}

fn parse_args(args: &[String]) -> Result<BenchConfig, CliError> {
    let mut dataset_path: Option<PathBuf> = None;
    let mut artifact_path: Option<PathBuf> = None;
    let mut project_dir: Option<PathBuf> = None;
    let mut source_paths: Vec<PathBuf> = Vec::new();
    let mut function_override: Option<String> = None;
    let mut iterations: usize = 50;
    let mut warmup: usize = 5;
    let mut max_instructions: u64 = 1_000_000;
    let mut timeout_ms: u64 = 1_000;
    let mut save_path: Option<PathBuf> = None;
    let mut baseline_path: Option<PathBuf> = None;
    let mut max_regression_pct: f64 = 0.0;
    let mut json_output = false;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let next_val = |idx: &mut usize, name: &str| -> Result<String, CliError> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| usage_error(format!("`qi bench {name}` requires a value")))
        };
        match flag {
            "--dataset" => dataset_path = Some(PathBuf::from(next_val(&mut i, "--dataset")?)),
            "--artifact" => artifact_path = Some(PathBuf::from(next_val(&mut i, "--artifact")?)),
            "--project" => project_dir = Some(PathBuf::from(next_val(&mut i, "--project")?)),
            "--source" => source_paths.push(PathBuf::from(next_val(&mut i, "--source")?)),
            "--function" => function_override = Some(next_val(&mut i, "--function")?),
            "--iterations" => {
                let raw = next_val(&mut i, "--iterations")?;
                iterations = raw
                    .parse::<usize>()
                    .map_err(|_| usage_error(format!("invalid --iterations value `{raw}`")))?;
                if iterations == 0 {
                    return Err(usage_error("`--iterations` must be >= 1"));
                }
            }
            "--warmup" => {
                let raw = next_val(&mut i, "--warmup")?;
                warmup = raw
                    .parse::<usize>()
                    .map_err(|_| usage_error(format!("invalid --warmup value `{raw}`")))?;
            }
            "--max-instructions" => {
                let raw = next_val(&mut i, "--max-instructions")?;
                max_instructions = raw.parse::<u64>().map_err(|_| {
                    usage_error(format!("invalid --max-instructions value `{raw}`"))
                })?;
                if max_instructions == 0 {
                    return Err(usage_error("`--max-instructions` must be >= 1"));
                }
            }
            "--timeout-ms" => {
                let raw = next_val(&mut i, "--timeout-ms")?;
                timeout_ms = raw
                    .parse::<u64>()
                    .map_err(|_| usage_error(format!("invalid --timeout-ms value `{raw}`")))?;
                if timeout_ms == 0 {
                    return Err(usage_error("`--timeout-ms` must be >= 1"));
                }
            }
            "--save" => save_path = Some(PathBuf::from(next_val(&mut i, "--save")?)),
            "--baseline" => baseline_path = Some(PathBuf::from(next_val(&mut i, "--baseline")?)),
            "--max-instruction-regression-pct" => {
                let raw = next_val(&mut i, "--max-instruction-regression-pct")?;
                max_regression_pct = raw.parse::<f64>().map_err(|_| {
                    usage_error(format!(
                        "invalid --max-instruction-regression-pct value `{raw}`"
                    ))
                })?;
                if !max_regression_pct.is_finite() || max_regression_pct < 0.0 {
                    return Err(usage_error(
                        "`--max-instruction-regression-pct` must be a finite number >= 0",
                    ));
                }
            }
            "--json" => json_output = true,
            other => {
                return Err(usage_error(format!(
                    "unknown `qi bench` flag `{other}`; see qi --help"
                )))
            }
        }
        i += 1;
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
        BenchSource::Artifact(path)
    } else if !source_paths.is_empty() {
        BenchSource::Sources(source_paths)
    } else {
        BenchSource::Project(project_dir.unwrap_or_else(|| PathBuf::from(".")))
    };

    Ok(BenchConfig {
        dataset_path,
        source,
        function_override,
        iterations,
        warmup,
        max_instructions,
        timeout_ms,
        save_path,
        baseline_path,
        max_regression_pct,
        json_output,
    })
}

fn load_program(source: &BenchSource) -> Result<Program, CliError> {
    match source {
        BenchSource::Artifact(path) => {
            let bytes = fs::read(path).map_err(|e| {
                CliError::InvalidProject(format!(
                    "cannot read artifact `{}`: {e}",
                    path.display()
                ))
            })?;
            Program::from_artifact_bytes(&bytes).map_err(|e| CliError::Diagnostics {
                rendered: e.describe(None),
            })
        }
        BenchSource::Sources(paths) => {
            let mut files = Vec::with_capacity(paths.len());
            for (idx, path) in paths.iter().enumerate() {
                let text = fs::read_to_string(path).map_err(|e| {
                    CliError::InvalidProject(format!(
                        "cannot read source `{}`: {e}",
                        path.display()
                    ))
                })?;
                let name = if idx == 0 {
                    "src/main.qi".to_owned()
                } else {
                    format!(
                        "src/{}",
                        path.file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("extra.qi")
                    )
                };
                files.push(QiSourceFile { name, text });
            }
            Program::compile_with_std(&files, StdAttachmentMode::Auto).map_err(|e| {
                CliError::Diagnostics {
                    rendered: e.describe(None),
                }
            })
        }
        BenchSource::Project(dir) => {
            let root = fs::canonicalize(dir).map_err(|e| {
                CliError::InvalidProject(format!("cannot open project `{}`: {e}", dir.display()))
            })?;
            let pkg = project::load(&root)?;
            Program::compile_with_std(&pkg.sources, StdAttachmentMode::Auto).map_err(|e| {
                CliError::Diagnostics {
                    rendered: e.describe(None),
                }
            })
        }
    }
}

fn load_cases(
    dataset_path: Option<&Path>,
    function_override: Option<&str>,
) -> Result<Vec<BenchCase>, CliError> {
    let default_fn = function_override.unwrap_or("main");
    let Some(path) = dataset_path else {
        return Ok(vec![BenchCase {
            id: default_fn.to_owned(),
            function_name: default_fn.to_owned(),
            args_bytes: b"[]".to_vec(),
        }]);
    };
    let text = fs::read_to_string(path).map_err(|e| {
        CliError::InvalidProject(format!("cannot read dataset `{}`: {e}", path.display()))
    })?;
    let mut cases = Vec::new();
    for (idx, raw) in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .enumerate()
    {
        let row: Value = serde_json::from_str(raw).map_err(|e| {
            CliError::InvalidProject(format!(
                "invalid JSON on dataset line {}: {e}",
                idx + 1
            ))
        })?;
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("case-{}", idx + 1));
        let func = function_override
            .or_else(|| row.get("function").and_then(Value::as_str))
            .unwrap_or("main")
            .to_owned();
        let args_bytes = row
            .get("args")
            .map(|v| serde_json::to_vec(v).unwrap_or_default())
            .unwrap_or_else(|| b"[]".to_vec());
        cases.push(BenchCase {
            id,
            function_name: func,
            args_bytes,
        });
    }
    if cases.is_empty() {
        return Err(CliError::InvalidProject(format!(
            "dataset `{}` contains no JSONL cases",
            path.display()
        )));
    }
    Ok(cases)
}

fn percentile(sorted: &[u64], pct: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = ((sorted.len() as f64 * pct).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[idx]
}

fn make_limits(max_instructions: u64, timeout_ms: u64) -> OperationLimits {
    let mut limits = OperationLimits::default();
    limits.execution.execution.max_instructions = max_instructions;
    limits.execution.execution.max_stdout_bytes = 65_536;
    limits.execution.execution.deadline = Some(Instant::now() + Duration::from_millis(timeout_ms));
    limits
}

pub(crate) fn dispatch(args: &[String]) -> Result<String, CliError> {
    let cfg = parse_args(args)?;
    let program = load_program(&cfg.source)?;
    let cases = load_cases(cfg.dataset_path.as_deref(), cfg.function_override.as_deref())?;

    let mut bound_fns: HashMap<String, BoundFunction> = HashMap::new();
    for case in &cases {
        if !bound_fns.contains_key(&case.function_name) {
            let bound = program.bind_any(&case.function_name).map_err(|e| {
                CliError::Diagnostics {
                    rendered: e.describe(None),
                }
            })?;
            bound_fns.insert(case.function_name.clone(), bound);
        }
    }

    let svc = ServiceLimits::default();
    // Warmup iterations (unmeasured)
    for _ in 0..cfg.warmup {
        for case in &cases {
            let bound = &bound_fns[&case.function_name];
            let limits = make_limits(cfg.max_instructions, cfg.timeout_ms);
            program
                .invoke_json_bytes(bound, &case.args_bytes, &limits, &svc)
                .map_err(|e| CliError::Runtime {
                    rendered: format!("warmup failed on case `{}`: {}", case.id, e.describe(None)),
                })?;
        }
    }

    // Measured iterations
    let mut per_case_ins: Vec<u64> = vec![0; cases.len()];
    let mut per_case_latencies: Vec<Vec<u64>> = vec![Vec::with_capacity(cfg.iterations); cases.len()];
    let mut all_latencies_us: Vec<u64> = Vec::with_capacity(cfg.iterations * cases.len());
    let wall_start = Instant::now();

    for iter in 0..cfg.iterations {
        for (idx, case) in cases.iter().enumerate() {
            let bound = &bound_fns[&case.function_name];
            let limits = make_limits(cfg.max_instructions, cfg.timeout_ms);
            let call_start = Instant::now();
            let inv = program
                .invoke_json_bytes(bound, &case.args_bytes, &limits, &svc)
                .map_err(|e| CliError::Runtime {
                    rendered: format!(
                        "benchmark failed on case `{}` (iter {}): {}",
                        case.id,
                        iter + 1,
                        e.describe(None)
                    ),
                })?;
            let call_us = call_start.elapsed().as_micros() as u64;
            let ins = inv.usage.execution.map(|e| e.instructions).unwrap_or(0);
            if iter == 0 {
                per_case_ins[idx] = ins;
            }
            per_case_latencies[idx].push(call_us);
            all_latencies_us.push(call_us);
        }
    }
    let wall_secs = wall_start.elapsed().as_secs_f64();
    let total_calls = all_latencies_us.len() as u64;
    let throughput_rps = if wall_secs > 0.0 {
        ((total_calls as f64 / wall_secs) * 10.0).round() / 10.0
    } else {
        0.0
    };

    all_latencies_us.sort_unstable();
    let p50_us = percentile(&all_latencies_us, 0.50);
    let p95_us = percentile(&all_latencies_us, 0.95);
    let p99_us = percentile(&all_latencies_us, 0.99);
    let max_us = all_latencies_us.last().copied().unwrap_or(0);
    let mean_us = if total_calls > 0 {
        let sum: u128 = all_latencies_us.iter().map(|&v| v as u128).sum();
        ((sum as f64 / total_calls as f64) * 10.0).round() / 10.0
    } else {
        0.0
    };

    let total_instructions: u64 = per_case_ins.iter().copied().sum();
    let avg_instructions = if !cases.is_empty() {
        total_instructions / cases.len() as u64
    } else {
        0
    };
    let max_case_instructions = per_case_ins.iter().copied().max().unwrap_or(0);

    let mut case_reports = Vec::with_capacity(cases.len());
    for (idx, case) in cases.iter().enumerate() {
        let lats = &mut per_case_latencies[idx];
        lats.sort_unstable();
        case_reports.push(json!({
            "id": case.id,
            "function": case.function_name,
            "instructions": per_case_ins[idx],
            "p50_us": percentile(lats, 0.50),
            "p95_us": percentile(lats, 0.95),
            "max_us": lats.last().copied().unwrap_or(0),
        }));
    }

    // Optional baseline comparison
    let mut regression_failed = false;
    let mut baseline_comparison = Value::Null;
    if let Some(base_path) = &cfg.baseline_path {
        let raw = fs::read_to_string(base_path).map_err(|e| {
            CliError::InvalidProject(format!(
                "cannot read baseline `{}`: {e}",
                base_path.display()
            ))
        })?;
        let base: Value = serde_json::from_str(&raw).map_err(|e| {
            CliError::InvalidProject(format!(
                "invalid baseline JSON `{}`: {e}",
                base_path.display()
            ))
        })?;
        let base_total = base["total_instructions"].as_u64().ok_or_else(|| {
            CliError::InvalidProject("baseline JSON missing `total_instructions`".into())
        })?;
        let delta = total_instructions as i64 - base_total as i64;
        let delta_pct = if base_total > 0 {
            ((delta as f64 / base_total as f64) * 10000.0).round() / 100.0
        } else {
            0.0
        };
        if delta_pct > cfg.max_regression_pct {
            regression_failed = true;
        }
        let mut base_by_id: BTreeMap<String, u64> = BTreeMap::new();
        if let Some(arr) = base["cases"].as_array() {
            for item in arr {
                if let (Some(id), Some(ins)) = (
                    item.get("id").and_then(Value::as_str),
                    item.get("instructions").and_then(Value::as_u64),
                ) {
                    base_by_id.insert(id.to_owned(), ins);
                }
            }
        }
        let case_deltas: Vec<Value> = cases
            .iter()
            .enumerate()
            .filter_map(|(idx, case)| {
                let prev = base_by_id.get(&case.id).copied()?;
                let cur = per_case_ins[idx];
                if prev == cur {
                    None
                } else {
                    Some(json!({
                        "id": case.id,
                        "baseline_instructions": prev,
                        "current_instructions": cur,
                        "delta_instructions": cur as i64 - prev as i64,
                    }))
                }
            })
            .collect();
        baseline_comparison = json!({
            "baseline_path": base_path.display().to_string(),
            "baseline_total_instructions": base_total,
            "current_total_instructions": total_instructions,
            "delta_instructions": delta,
            "delta_percent": delta_pct,
            "max_allowed_regression_pct": cfg.max_regression_pct,
            "passed": !regression_failed,
            "changed_cases": case_deltas,
        });
    }

    let report = json!({
        "bench_format_version": 1,
        "ok": !regression_failed,
        "sha256": program.sha256(),
        "case_count": cases.len(),
        "iterations": cfg.iterations,
        "warmup": cfg.warmup,
        "total_calls": total_calls,
        "wall_ms": (wall_secs * 100_000.0).round() / 100.0,
        "throughput_rps": throughput_rps,
        "total_instructions": total_instructions,
        "avg_instructions": avg_instructions,
        "max_instructions": max_case_instructions,
        "latency_us": {
            "mean": mean_us,
            "p50": p50_us,
            "p95": p95_us,
            "p99": p99_us,
            "max": max_us,
        },
        "cases": case_reports,
        "baseline": baseline_comparison,
    });

    if let Some(save_path) = &cfg.save_path {
        if let Some(parent) = save_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|e| {
                CliError::InvalidProject(format!(
                    "cannot create directory `{}`: {e}",
                    parent.display()
                ))
            })?;
        }
        let pretty = serde_json::to_string_pretty(&report).unwrap_or_else(|_| report.to_string());
        fs::write(save_path, format!("{pretty}\n")).map_err(|e| {
            CliError::InvalidProject(format!(
                "cannot write benchmark baseline `{}`: {e}",
                save_path.display()
            ))
        })?;
    }

    if cfg.json_output {
        let text = report.to_string();
        return if regression_failed {
            Err(CliError::Diagnostics { rendered: text })
        } else {
            Ok(text)
        };
    }

    let mut lines = vec![
        "=== Qi Deterministic Benchmark ===".to_owned(),
        format!(
            "Cases: {}  |  Iterations: {} (warmup {})  |  Calls: {}  |  Throughput: {:.1} RPS",
            cases.len(),
            cfg.iterations,
            cfg.warmup,
            total_calls,
            throughput_rps
        ),
        format!(
            "Instructions (1 pass): total={}  avg={}  max={}  |  Latency (µs): p50={}  p95={}  p99={}  max={}",
            total_instructions, avg_instructions, max_case_instructions, p50_us, p95_us, p99_us, max_us
        ),
        format!(
            "{:<30} {:<20} {:>12} {:>10} {:>10}",
            "CASE", "FUNCTION", "INSTR", "P50 (µs)", "P95 (µs)"
        ),
        "-".repeat(86),
    ];
    for item in &case_reports {
        let id = item["id"].as_str().unwrap_or("");
        let func = item["function"].as_str().unwrap_or("");
        let ins = item["instructions"].as_u64().unwrap_or(0);
        let c_p50 = item["p50_us"].as_u64().unwrap_or(0);
        let c_p95 = item["p95_us"].as_u64().unwrap_or(0);
        lines.push(format!(
            "{id:<30} {func:<20} {ins:>12} {c_p50:>10} {c_p95:>10}"
        ));
    }
    if !baseline_comparison.is_null() {
        let delta = baseline_comparison["delta_instructions"].as_i64().unwrap_or(0);
        let pct = baseline_comparison["delta_percent"].as_f64().unwrap_or(0.0);
        let status = if regression_failed { "REGRESSION" } else { "PASS" };
        lines.push(format!(
            "\nBaseline comparison [{status}]: {:+} instr ({:+.2}%, max allowed +{:.2}%)",
            delta, pct, cfg.max_regression_pct
        ));
    }
    if let Some(save_path) = &cfg.save_path {
        lines.push(format!("Saved benchmark baseline to {}", save_path.display()));
    }
    let rendered = lines.join("\n");
    if regression_failed {
        Err(CliError::Diagnostics { rendered })
    } else {
        Ok(rendered)
    }
}
