#![forbid(unsafe_code)]

mod fixtures;
mod storage;

use std::{
    error::Error,
    fs::{self, OpenOptions},
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    time::Instant,
};

use qi_inspection_core::{
    codec::{self, CodecError, Query},
    dto::{BusinessError, Command, Draft, Filter, Record, Snapshot},
    limits::product_profile,
    ApplyOutcome, Engine, EngineState, OperationLimits,
};
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MAX_PLAN_CALLS: u64 = 1_000_000;
const TIMING_BOUNDARY: &str =
    "prepared input through business result materialization and lightweight consumption";

enum PreparedOperation {
    Apply(Command),
    Filter(Filter),
    Export,
    CancelDraft,
    InputRejected(InputDiagnostic),
}

#[derive(Clone)]
struct InputDiagnostic {
    native: CodecError,
    common_code: String,
}

enum Output {
    None,
    Records(Vec<Record>),
    Snapshot(Snapshot),
}

struct Actual {
    state: Snapshot,
    output: Output,
    business_error: Option<BusinessError>,
    input_error: Option<InputDiagnostic>,
}

impl Actual {
    fn accepted(state: Snapshot, output: Output) -> Self {
        Self {
            state,
            output,
            business_error: None,
            input_error: None,
        }
    }

    fn checksum(&self) -> u64 {
        let output_count = match &self.output {
            Output::None => 0,
            Output::Records(records) => records.len(),
            Output::Snapshot(snapshot) => snapshot.records.len(),
        };
        (self.state.next_id as u64)
            .wrapping_add(self.state.records.len() as u64)
            .wrapping_add(output_count as u64)
    }

    fn value(&self) -> Value {
        let mut value = json!({
            "outcome": "accepted",
            "code": null,
            "layer": null,
            "state": snapshot_value(&self.state),
            "output": match &self.output {
                Output::None => Value::Null,
                Output::Records(records) => json!(records),
                Output::Snapshot(snapshot) => snapshot_value(snapshot),
            },
        });
        if let Some(error) = &self.business_error {
            value["outcome"] = json!("rejected");
            value["code"] = json!(error.code);
            value["layer"] = json!("business");
            value["native_business_error"] = json!(error);
        }
        if let Some(error) = &self.input_error {
            value["outcome"] = json!("rejected");
            value["code"] = json!(error.common_code);
            value["layer"] = json!("input");
            value["native_codec_error"] = json!(error.native);
            value["input_code_projection"] = json!(
                "adapter projection from native diagnostics and raw escape evidence for ambiguous hex errors"
            );
        }
        value
    }
}

fn snapshot_value(snapshot: &Snapshot) -> Value {
    json!({"format_version": 1, "next_id": snapshot.next_id, "records": snapshot.records})
}

// These rules classify actual production diagnostics. Fixture expectations are
// read only by the comparison code after the actual result has been produced.
fn common_input_code<'a>(error: &'a CodecError, source: &[u8]) -> &'a str {
    if error.code == "InvalidJson"
        && error.message.starts_with("unexpected end of hex escape")
        && has_unpaired_surrogate(source)
    {
        return "InvalidUnicodeScalar";
    }
    if error.code != "InvalidShape" {
        return &error.code;
    }
    if error.message.contains("expected i64") {
        return "InvalidInteger";
    }
    if error.message.contains("the string open or resolved")
        || (error.message.contains("unknown variant")
            && error.message.contains("open")
            && error.message.contains("resolved"))
    {
        return "InvalidStatus";
    }
    if error.message.contains("expected a string") || error.message.contains("expected a sequence")
    {
        return "InvalidType";
    }
    &error.code
}

fn input_diagnostic(native: CodecError, source: &[u8]) -> InputDiagnostic {
    let common_code = common_input_code(&native, source).to_owned();
    InputDiagnostic {
        native,
        common_code,
    }
}

fn hex_quad(source: &[u8]) -> Option<u16> {
    source.get(..4)?.iter().try_fold(0_u16, |value, &digit| {
        Some((value << 4) | (digit as char).to_digit(16)? as u16)
    })
}

// This scanner runs only after the production codec has rejected the input.
// It replaces only complete, unpaired string escapes in a temporary copy.
// The repaired document must parse as JSON, so ordinary malformed syntax keeps
// its native InvalidJson classification.
fn has_unpaired_surrogate(source: &[u8]) -> bool {
    let mut repaired = source.to_vec();
    let mut position = 0;
    let mut in_string = false;
    let mut unpaired = false;
    while let Some(&byte) = source.get(position) {
        position += 1;
        match byte {
            b'"' => in_string = !in_string,
            b'\\' if in_string => {
                let Some(&escape) = source.get(position) else {
                    return false;
                };
                position += 1;
                match escape {
                    b'u' => {
                        let hex_start = position;
                        let Some(unit) = hex_quad(&source[position..]) else {
                            return false;
                        };
                        position += 4;
                        let unpaired_unit = match unit {
                            0xd800..=0xdbff => {
                                let following = &source[position..];
                                let low = following.strip_prefix(b"\\u").and_then(hex_quad);
                                if low.is_some_and(|unit| (0xdc00..=0xdfff).contains(&unit)) {
                                    position += 6;
                                    false
                                } else {
                                    true
                                }
                            }
                            0xdc00..=0xdfff => true,
                            _ => false,
                        };
                        if unpaired_unit {
                            repaired[hex_start..hex_start + 4].copy_from_slice(b"FFFD");
                            unpaired = true;
                        }
                    }
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                    _ => return false,
                }
            }
            0..=0x1f if in_string => return false,
            _ => {}
        }
    }
    !in_string && unpaired && serde_json::from_slice::<Value>(&repaired).is_ok()
}

fn execute(
    engine: &Engine,
    state: &EngineState,
    operation: &PreparedOperation,
    limits: &OperationLimits,
) -> Result<Actual> {
    match operation {
        PreparedOperation::Apply(command) => match engine.apply(state, command, limits)?.value {
            ApplyOutcome::Accepted(candidate) => {
                Ok(Actual::accepted(candidate.snapshot().clone(), Output::None))
            }
            ApplyOutcome::Rejected(error) => Ok(Actual {
                state: state.snapshot().clone(),
                output: Output::None,
                business_error: Some(error),
                input_error: None,
            }),
        },
        PreparedOperation::Filter(query) => {
            let records = engine.filter(state, query, limits)?.value;
            Ok(Actual::accepted(
                state.snapshot().clone(),
                Output::Records(records),
            ))
        }
        PreparedOperation::Export => Ok(Actual::accepted(
            state.snapshot().clone(),
            Output::Snapshot(state.snapshot().clone()),
        )),
        PreparedOperation::CancelDraft => {
            Ok(Actual::accepted(state.snapshot().clone(), Output::None))
        }
        PreparedOperation::InputRejected(error) => Ok(Actual {
            state: state.snapshot().clone(),
            output: Output::None,
            business_error: None,
            input_error: Some(error.clone()),
        }),
    }
}

fn prepare_operation(
    step: &Value,
    base: &Path,
    limits: &OperationLimits,
) -> Result<PreparedOperation> {
    let command = match string(step, "operation")? {
        "add" => Command::Add(serde_json::from_value::<Draft>(step["draft"].clone())?),
        "edit" => Command::Edit(
            step["id"].as_i64().ok_or("edit requires an i64 id")?,
            serde_json::from_value::<Draft>(step["draft"].clone())?,
        ),
        "import_replace" => {
            let path = base.join(string(step, "snapshot")?);
            let source = fs::read(path)?;
            match codec::decode_snapshot(&source, limits) {
                Ok(snapshot) => Command::ImportReplace(snapshot),
                Err(error) => {
                    return Ok(PreparedOperation::InputRejected(input_diagnostic(
                        error, &source,
                    )))
                }
            }
        }
        "filter" => {
            let query: Query = serde_json::from_value(step["query"].clone())?;
            return Ok(PreparedOperation::Filter(query.into()));
        }
        "export" => return Ok(PreparedOperation::Export),
        "cancel_draft" => return Ok(PreparedOperation::CancelDraft),
        other => return Err(format!("unsupported operation {other}").into()),
    };
    Ok(PreparedOperation::Apply(command))
}

fn restore(engine: &Engine, snapshot: &Snapshot, limits: &OperationLimits) -> Result<EngineState> {
    match engine.restore(snapshot, limits)?.value {
        ApplyOutcome::Accepted(state) => Ok(state),
        ApplyOutcome::Rejected(error) => Err(format!("base state rejected: {error:?}").into()),
    }
}

fn read_snapshot(path: &Path, limits: &OperationLimits) -> Result<Snapshot> {
    Ok(codec::decode_snapshot(&fs::read(path)?, limits)?)
}

fn read_json(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field]
        .as_str()
        .ok_or_else(|| format!("missing string {field}").into())
}

fn absolute(path: impl AsRef<Path>) -> Result<PathBuf> {
    let path = path.as_ref();
    if !path.is_absolute() {
        return Err(format!("absolute path required: {}", path.display()).into());
    }
    Ok(path.to_path_buf())
}

fn ensure_new(path: &Path) -> Result<()> {
    if path.try_exists()? {
        return Err(format!("refusing to overwrite {}", path.display()).into());
    }
    Ok(())
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    ensure_new(path)?;
    let filename = path.file_name().ok_or("output has no filename")?;
    let temporary = path.with_file_name(format!(
        ".{}.{}.tmp",
        filename.to_string_lossy(),
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, path)?;
    Ok(())
}

fn event(value: Value) -> Result<()> {
    let stdout = io::stdout();
    let mut output = stdout.lock();
    serde_json::to_writer(&mut output, &value)?;
    output.write_all(b"\n")?;
    output.flush()?;
    Ok(())
}

fn handshake(expected: &str) -> Result<()> {
    let mut line = String::new();
    let count = io::stdin().lock().read_line(&mut line)?;
    if count == 0 || line.trim() != expected {
        return Err(format!("expected stdin handshake {expected}").into());
    }
    Ok(())
}

struct Scenario {
    id: String,
    source: Value,
    base: EngineState,
    original: Snapshot,
    operation: PreparedOperation,
    warmup: u64,
    batches: u64,
    iterations: u64,
}

fn parameter(value: &Value, field: &str, minimum: u64) -> Result<u64> {
    let number = value[field]
        .as_u64()
        .ok_or_else(|| format!("{field} must be u64"))?;
    if !(minimum..=MAX_PLAN_CALLS).contains(&number) {
        return Err(format!("{field} must be {minimum}..={MAX_PLAN_CALLS}").into());
    }
    Ok(number)
}

fn run_plan(plan_path: &Path, output: &Path, once: bool) -> Result<()> {
    let preparation = Instant::now();
    let plan = read_json(plan_path)?;
    if plan["schema_version"] != 1 {
        return Err("unsupported plan schema_version".into());
    }
    let use_handshake = plan["handshake"]
        .as_bool()
        .ok_or("plan requires handshake bool")?;
    let entries = plan["scenarios"]
        .as_array()
        .ok_or("plan requires scenarios array")?;
    if entries.is_empty() || entries.len() > 128 {
        return Err("plan scenarios must contain 1..=128 entries".into());
    }
    if once && (use_handshake || entries.len() != 1) {
        return Err("once requires one scenario and handshake=false".into());
    }
    let limits = product_profile();
    let engine_started = Instant::now();
    let engine = Engine::new()?;
    let engine_prepare_ns = engine_started.elapsed().as_nanos();
    let mut scenarios = Vec::with_capacity(entries.len());
    let mut total_calls = 0_u64;
    let mut ids = std::collections::HashSet::new();
    for entry in entries {
        let id = string(entry, "id")?.to_owned();
        if !ids.insert(id.clone()) {
            return Err(format!("duplicate scenario id {id}").into());
        }
        let warmup = parameter(entry, "warmup_iterations", 0)?;
        let batches = parameter(entry, "batches", 1)?;
        let iterations = parameter(entry, "iterations_per_batch", 1)?;
        if once && (warmup != 0 || batches != 1 || iterations != 1) {
            return Err("once requires 0 warmup, 1 batch and 1 iteration".into());
        }
        total_calls = total_calls
            .checked_add(warmup + batches * iterations)
            .ok_or("plan call count overflow")?;
        if total_calls > MAX_PLAN_CALLS {
            return Err(format!("plan exceeds {MAX_PLAN_CALLS} business calls").into());
        }
        let state_path = absolute(string(entry, "state_path")?)?;
        if entry["step"]["operation"] == "import_replace" {
            absolute(string(&entry["step"], "snapshot")?)?;
        }
        let snapshot = read_snapshot(&state_path, &limits)?;
        let base = restore(&engine, &snapshot, &limits)?;
        let original = base.snapshot().clone();
        let operation = prepare_operation(&entry["step"], Path::new(""), &limits)?;
        scenarios.push(Scenario {
            id,
            source: entry.clone(),
            base,
            original,
            operation,
            warmup,
            batches,
            iterations,
        });
    }
    let ready_preparation_ns = preparation.elapsed().as_nanos();
    event(json!({
        "event": "ready", "implementation": "qi",
        "ready_preparation_ns": ready_preparation_ns,
        "engine_prepare_ns": engine_prepare_ns,
    }))?;
    if use_handshake {
        handshake("start")?;
    }
    let mut cases = Vec::with_capacity(scenarios.len());
    let mut passed = true;
    for scenario in scenarios {
        let mut checksum = 0_u64;
        let mut last = None;
        for _ in 0..scenario.warmup {
            let actual = execute(&engine, &scenario.base, &scenario.operation, &limits)?;
            checksum = checksum.wrapping_add(actual.checksum());
            std::hint::black_box(&actual);
            last = Some(actual);
        }
        let mut batch_ns = Vec::with_capacity(scenario.batches as usize);
        for _ in 0..scenario.batches {
            let started = Instant::now();
            for _ in 0..scenario.iterations {
                let actual = execute(&engine, &scenario.base, &scenario.operation, &limits)?;
                checksum = checksum.wrapping_add(actual.checksum());
                std::hint::black_box(&actual);
                last = Some(actual);
            }
            batch_ns.push(started.elapsed().as_nanos());
        }
        let unchanged = scenario.base.snapshot() == &scenario.original;
        passed &= unchanged;
        let mut actual = last.ok_or("scenario performed no calls")?.value();
        actual["id"] = json!(scenario.id);
        actual["scenario"] = scenario.source;
        actual["old_state_unchanged"] = json!(unchanged);
        actual["original_state"] = snapshot_value(&scenario.original);
        actual["consumed_checksum"] = json!(checksum);
        actual["timing"] = json!({
            "warmup_iterations": scenario.warmup,
            "batches": scenario.batches,
            "iterations_per_batch": scenario.iterations,
            "batch_ns": batch_ns,
            "boundary": TIMING_BOUNDARY,
        });
        cases.push(actual);
    }
    let result = json!({
        "schema_version": 1, "implementation": "qi",
        "status": if passed { "passed" } else { "failed" },
        "runtime": env!("PILOT_RUSTC_VERSION"),
        "ready_preparation_ns": ready_preparation_ns,
        "engine_prepare_ns": engine_prepare_ns,
        "operation_limits_profile": "qi_inspection_core::limits::product_profile",
        "maximum_total_calls": MAX_PLAN_CALLS,
        "total_calls": total_calls,
        "cases": cases,
    });
    write_json(output, &result)?;
    event(
        json!({"event": "done", "implementation": "qi", "status": result["status"], "output": output}),
    )?;
    if use_handshake {
        handshake("exit")?;
    }
    if !passed {
        return Err("old state changed during scenario".into());
    }
    Ok(())
}

fn option(args: &[String], name: &str) -> Result<PathBuf> {
    let position = args
        .iter()
        .position(|argument| argument == name)
        .ok_or_else(|| format!("missing {name}"))?;
    absolute(
        args.get(position + 1)
            .ok_or_else(|| format!("missing {name} value"))?,
    )
}

fn main_result() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("fixtures") if args.len() == 3 => {
            let manifest = absolute(&args[1])?;
            let output = absolute(&args[2])?;
            ensure_new(&output)?;
            fixtures::run(&manifest, &output)
        }
        Some("resident") if args.len() == 5 => {
            let plan = option(&args, "--plan")?;
            let directory = option(&args, "--output")?;
            ensure_new(&directory)?;
            fs::create_dir(&directory)?;
            run_plan(&plan, &directory.join("result.json"), false)
        }
        Some("once") if args.len() == 5 => {
            let plan = option(&args, "--scenario")?;
            let output = option(&args, "--output")?;
            ensure_new(&output)?;
            run_plan(&plan, &output, true)
        }
        Some("storage-info") if args.len() == 5 => {
            let data = option(&args, "--data")?;
            let output = option(&args, "--output")?;
            ensure_new(&data)?;
            ensure_new(&output)?;
            storage::run(&data, &output)
        }
        _ => {
            Err("expected fixtures, resident, once or storage-info with contract arguments".into())
        }
    }
}

fn main() {
    if let Err(error) = main_result() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        codec, common_input_code, has_unpaired_surrogate, input_diagnostic, product_profile,
    };

    fn snapshot_with_title(title_json: &str) -> Vec<u8> {
        format!(
            r#"{{"format_version":1,"next_id":2,"records":[{{"id":1,"title":{title_json},"category":"c","status":"open","notes":""}}]}}"#
        )
        .into_bytes()
    }

    #[test]
    fn complete_unpaired_surrogates_keep_native_errors_and_project_to_unicode_scalar() {
        for title in [r#""\uD800""#, r#""\uDC00""#, r#""\uDBFF\u0041""#] {
            let source = snapshot_with_title(title);
            let native = codec::decode_snapshot(&source, &product_profile()).unwrap_err();
            let diagnostic = input_diagnostic(native.clone(), &source);
            assert_eq!(diagnostic.native, native, "{title}");
            assert_eq!(diagnostic.common_code, "InvalidUnicodeScalar", "{title}");
        }
    }

    #[test]
    fn incomplete_and_nonhex_escapes_remain_invalid_json() {
        for title in [
            r#""\uD80""#,
            r#""\uD8X0""#,
            r#""\uD800\uDFF""#,
            r#""\uD800\uDXXF""#,
            r#""\u12\uD800""#,
        ] {
            let source = snapshot_with_title(title);
            let native = codec::decode_snapshot(&source, &product_profile()).unwrap_err();
            assert!(!has_unpaired_surrogate(&source), "{title}");
            assert_eq!(
                common_input_code(&native, &source),
                "InvalidJson",
                "{title}"
            );
        }
    }

    #[test]
    fn valid_pairs_and_literal_escaped_backslashes_decode_normally() {
        for title in [r#""\uD83D\uDE00""#, r#""\\uD800""#, r#""test\"\\uDC00""#] {
            let source = snapshot_with_title(title);
            assert!(!has_unpaired_surrogate(&source), "{title}");
            assert!(
                codec::decode_snapshot(&source, &product_profile()).is_ok(),
                "{title}"
            );
        }
    }

    #[test]
    fn a_complete_surrogate_cannot_hide_unterminated_json() {
        let mut missing_brace = snapshot_with_title(r#""\uD800""#);
        missing_brace.pop();
        let unterminated_string =
            br#"{"format_version":1,"next_id":2,"records":[{"id":1,"title":"\uD800"#.to_vec();
        for source in [missing_brace, unterminated_string] {
            let native = codec::decode_snapshot(&source, &product_profile()).unwrap_err();
            assert!(!has_unpaired_surrogate(&source));
            assert_eq!(common_input_code(&native, &source), "InvalidJson");
        }
    }
}
