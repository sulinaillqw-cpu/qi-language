use std::{collections::BTreeMap, fs, path::Path, time::Instant};

use qi_inspection_core::{codec, ApplyOutcome, Engine};
use serde_json::{json, Value};

use crate::{
    execute, input_diagnostic, prepare_operation, product_profile, read_json, read_snapshot,
    restore, snapshot_value, string, write_json, PreparedOperation, Result,
};

fn compare(actual: &Value, expected: &Value, base: &Path, old_unchanged: bool) -> Result<Value> {
    let mut checks = json!({
        "outcome": actual["outcome"] == expected["result"],
        "code": actual["code"] == expected["code"],
        "layer": actual["layer"] == expected["layer"],
        "old_state_unchanged": old_unchanged,
    });
    if let Some(path) = expected["normalized_snapshot"]
        .as_str()
        .or_else(|| expected["snapshot"].as_str())
    {
        checks["state"] = json!(actual["state"] == read_json(&base.join(path))?);
    }
    if let Some(path) = expected["output"].as_str() {
        checks["output"] = json!(actual["output"] == read_json(&base.join(path))?);
    }
    Ok(checks)
}

fn matched(checks: &Value) -> bool {
    checks
        .as_object()
        .unwrap()
        .values()
        .all(|value| value == true)
}

pub(crate) fn run(manifest_path: &Path, output: &Path) -> Result<()> {
    let manifest = read_json(manifest_path)?;
    let base = manifest_path
        .parent()
        .ok_or("manifest requires parent directory")?;
    let limits = product_profile();
    let started = Instant::now();
    let engine = Engine::new()?;
    let engine_prepare_ns = started.elapsed().as_nanos();
    let mut cases = Vec::new();
    let mut native_input_codes = BTreeMap::<String, usize>::new();
    let mut projected_input_codes = BTreeMap::<String, usize>::new();
    let snapshots = manifest["snapshot_cases"]
        .as_array()
        .ok_or("missing snapshot_cases")?;
    let suites = manifest["operation_suites"]
        .as_array()
        .ok_or("missing operation_suites")?;

    for case in snapshots {
        let source = base.join(string(case, "path")?);
        let source_bytes = fs::read(&source)?;
        let mut actual = match codec::decode_snapshot(&source_bytes, &limits) {
            Ok(snapshot) => match engine.restore(&snapshot, &limits)?.value {
                ApplyOutcome::Accepted(state) => json!({
                    "outcome": "accepted", "code": null, "layer": null,
                    "state": snapshot_value(state.snapshot()), "output": null,
                }),
                ApplyOutcome::Rejected(error) => json!({
                    "outcome": "rejected", "code": error.code, "layer": "business",
                    "state": null, "output": null, "native_business_error": error,
                }),
            },
            Err(error) => {
                let diagnostic = input_diagnostic(error, &source_bytes);
                *native_input_codes
                    .entry(diagnostic.native.code.clone())
                    .or_default() += 1;
                *projected_input_codes
                    .entry(diagnostic.common_code.clone())
                    .or_default() += 1;
                json!({
                    "outcome": "rejected", "code": diagnostic.common_code, "layer": "input",
                    "state": null, "output": null, "native_codec_error": diagnostic.native,
                    "input_code_projection": "adapter projection from native diagnostics and raw escape evidence for ambiguous hex errors",
                })
            }
        };
        // Static expected data is consulted after the production result exists.
        let checks = compare(&actual, &case["expected"], base, true)?;
        actual["id"] = case["id"].clone();
        actual["kind"] = json!("snapshot");
        actual["source_path"] = json!(source);
        actual["expected"] = case["expected"].clone();
        actual["matched"] = json!(matched(&checks));
        actual["checks"] = checks;
        cases.push(actual);
    }

    let mut step_count = 0;
    for suite in suites {
        let initial = read_snapshot(&base.join(string(suite, "initial_snapshot")?), &limits)?;
        let mut state = restore(&engine, &initial, &limits)?;
        let steps = suite["steps"].as_array().ok_or("missing suite steps")?;
        for (index, step) in steps.iter().enumerate() {
            step_count += 1;
            let original = state.snapshot().clone();
            let operation = prepare_operation(step, base, &limits)?;
            let result = execute(&engine, &state, &operation, &limits)?;
            let old_unchanged = state.snapshot() == &original;
            let mut actual = result.value();
            if let Some(error) = &result.input_error {
                *native_input_codes
                    .entry(error.native.code.clone())
                    .or_default() += 1;
                *projected_input_codes
                    .entry(error.common_code.clone())
                    .or_default() += 1;
            }
            let checks = compare(&actual, &step["expected"], base, old_unchanged)?;
            actual["id"] = json!(format!("{}/{}", string(suite, "id")?, index + 1));
            actual["kind"] = json!("operation");
            actual["suite_id"] = suite["id"].clone();
            actual["step_index"] = json!(index + 1);
            actual["operation"] = step["operation"].clone();
            actual["original_state"] = snapshot_value(&original);
            actual["old_state_unchanged"] = json!(old_unchanged);
            actual["expected"] = step["expected"].clone();
            actual["matched"] = json!(matched(&checks));
            actual["checks"] = checks;
            cases.push(actual);
            if matches!(operation, PreparedOperation::Apply(_))
                && result.business_error.is_none()
                && result.input_error.is_none()
            {
                state = restore(&engine, &result.state, &limits)?;
            }
        }
    }

    let matched_count = cases.iter().filter(|case| case["matched"] == true).count();
    let count_check = snapshots.len() == 74 && suites.len() == 4 && step_count == 25;
    let passed = matched_count == cases.len() && count_check;
    let result = json!({
        "schema_version": 1, "implementation": "qi",
        "status": if passed { "passed" } else { "failed" },
        "runtime": env!("PILOT_RUSTC_VERSION"),
        "engine_prepare_ns": engine_prepare_ns,
        "manifest_path": manifest_path,
        "operation_limits_profile": "qi_inspection_core::limits::product_profile",
        "snapshot_cases": snapshots.len(), "operation_suites": suites.len(),
        "operation_steps": step_count, "total": cases.len(),
        "passed": matched_count, "failed": cases.len() - matched_count,
        "corpus_count_check": count_check,
        "input_diagnostic_coverage": {
            "native_codes": native_input_codes,
            "projected_common_codes": projected_input_codes,
            "classification": "adapter projection with all native CodecError fields retained",
            "rules": [
                "InvalidJson with unexpected end of hex escape projects to InvalidUnicodeScalar only when a raw string-escape scan confirms a complete unpaired surrogate and replacing only unpaired escapes with FFFD yields valid whole-document JSON; malformed hex or other syntax retains InvalidJson",
                "All other native codes outside InvalidShape pass through unchanged",
                "InvalidShape message containing expected i64 projects to InvalidInteger",
                "InvalidShape status visitor or open/resolved unknown-variant diagnostic projects to InvalidStatus",
                "InvalidShape message containing expected a string or expected a sequence projects to InvalidType",
                "All remaining InvalidShape diagnostics retain InvalidShape"
            ]
        },
        "cases": cases,
    });
    write_json(output, &result)?;
    if !passed {
        return Err(format!(
            "fixture mismatch: {matched_count}/{} matched, count_check={count_check}; saved {}",
            cases.len(),
            output.display()
        )
        .into());
    }
    Ok(())
}
