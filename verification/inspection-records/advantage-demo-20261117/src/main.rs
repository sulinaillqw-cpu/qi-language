use qi_inspection_core::{
    codec::encode_snapshot,
    dto::{Command, Draft, Record, RuleConfig, Snapshot, Status},
    limits::product_profile,
    store::{CommitResult, Store},
    ApplyOutcome, CancellationToken, Engine, EngineState, HostError, HostErrorKind, Measured,
    OperationUsage, Stage, BUSINESS_SOURCE, SOURCE_NAME,
};
use serde_json::{json, Value};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

type DemoResult<T> = Result<T, Box<dyn Error>>;

fn require(condition: bool, message: &str) -> DemoResult<()> {
    if !condition {
        return Err(message.into());
    }
    Ok(())
}

fn write_json(directory: &Path, name: &str, value: &Value) -> DemoResult<()> {
    fs::write(directory.join(name), serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

fn usage_json(usage: &OperationUsage) -> Value {
    json!({
        "execution": usage.execution.as_ref().map(|execution| json!({
            "instructions": execution.instructions,
            "work": execution.work,
            "workspace_bytes": execution.workspace_bytes,
            "peak_operand_slots": execution.peak_operand_slots,
            "peak_frames": execution.peak_frames,
            "peak_frame_slots": execution.peak_frame_slots,
            "stdout_bytes": execution.stdout_bytes,
        })),
        "raw_debug": format!("{usage:?}"),
    })
}

fn error_json(error: &HostError) -> Value {
    json!({
        "stage": format!("{:?}", error.stage),
        "category": error.category(),
        "kind_debug": format!("{:?}", error.kind),
        "location": error.location.as_ref().map(|location| json!({
            "source_name": location.source_name,
            "line": location.line,
            "column": location.column,
            "source_line": location.line.checked_sub(1)
                .and_then(|index| BUSINESS_SOURCE.lines().nth(index)),
        })),
        "usage": usage_json(&error.usage),
        "raw_debug": format!("{error:?}"),
    })
}

fn invocation_json(result: &Result<Measured<ApplyOutcome>, HostError>) -> Value {
    match result {
        Err(error) => json!({ "outcome": "HostError", "error": error_json(error) }),
        Ok(measured) => match &measured.value {
            ApplyOutcome::Accepted(state) => json!({
                "outcome": "Accepted",
                "snapshot": state.snapshot(),
                "usage": usage_json(&measured.usage),
            }),
            ApplyOutcome::Rejected(error) => json!({
                "outcome": "Rejected",
                "business_error": error,
                "usage": usage_json(&measured.usage),
            }),
        },
    }
}

fn accepted(result: Result<Measured<ApplyOutcome>, HostError>) -> DemoResult<EngineState> {
    match result?.value {
        ApplyOutcome::Accepted(state) => Ok(state),
        ApplyOutcome::Rejected(error) => {
            Err(format!("unexpected business rejection: {error:?}").into())
        }
    }
}

fn instructions(error: &HostError) -> Option<u64> {
    error
        .usage
        .execution
        .as_ref()
        .map(|usage| usage.instructions)
}

fn run(directory: &Path, report: &mut Value) -> DemoResult<()> {
    fs::write(
        directory.join("embedded-business.qi"),
        BUSINESS_SOURCE.as_bytes(),
    )?;
    let mut engine = Engine::new()?;
    report["engine"] = json!({
        "constructor": "qi_inspection_core::Engine::new",
        "source_name": SOURCE_NAME,
        "source_bytes": BUSINESS_SOURCE.len(),
        "source_lines": BUSINESS_SOURCE.lines().count(),
        "embedded_source_artifact": "embedded-business.qi",
    });

    // A successful candidate becomes durable only at the caller's commit step.
    let initialized = engine.init(&product_profile())?;
    let empty_state = initialized.value;
    require(
        empty_state.snapshot()
            == &Snapshot {
                next_id: 1,
                records: vec![],
            },
        "init must return the empty next_id=1 snapshot",
    )?;
    report["A"]["init"] = json!({
        "snapshot": empty_state.snapshot(),
        "usage": usage_json(&initialized.usage),
    });

    let baseline_command = Command::Add(Draft {
        title: "Door inspection".into(),
        category: "Safety".into(),
        status: Status::Open,
        notes: "Baseline entry".into(),
    });
    let baseline_result = engine.apply(&empty_state, &baseline_command, &product_profile());
    report["A"]["baseline_add"] = invocation_json(&baseline_result);
    write_json(
        directory,
        "a-baseline-add.json",
        &report["A"]["baseline_add"],
    )?;
    let baseline_state = accepted(baseline_result)?;
    let baseline_snapshot = baseline_state.snapshot().clone();
    require(
        baseline_snapshot.next_id == 2
            && baseline_snapshot.records.len() == 1
            && baseline_snapshot.records[0].id == 1,
        "baseline must contain id=1 and next_id=2",
    )?;

    let database_path = directory.join("inspection.sqlite3");
    let mut store = Store::open(&database_path, empty_state.snapshot(), &product_profile())?;
    let revision_zero = store.load(&product_profile())?;
    report["A"]["store_initial"] = json!({
        "revision": revision_zero.revision,
        "snapshot": revision_zero.snapshot,
    });
    require(
        revision_zero.revision == 0 && revision_zero.snapshot == *empty_state.snapshot(),
        "new Store must start at the empty revision 0",
    )?;
    let baseline_commit = store.commit(0, &baseline_snapshot, &product_profile(), || true);
    report["A"]["baseline_commit_debug"] = json!(format!("{baseline_commit:?}"));
    require(
        matches!(baseline_commit, CommitResult::Committed { revision: 1 }),
        "baseline commit must advance Store to revision 1",
    )?;
    let saved_baseline = store.load(&product_profile())?;
    require(
        saved_baseline.revision == 1 && saved_baseline.snapshot == baseline_snapshot,
        "revision 1 must contain the baseline snapshot",
    )?;
    let baseline_payload = encode_snapshot(&baseline_snapshot, &product_profile())?;
    fs::write(directory.join("a-baseline-payload.json"), &baseline_payload)?;
    let baseline_database_bytes = fs::read(&database_path)?;
    report["A"]["baseline"] = json!({
        "revision": saved_baseline.revision,
        "snapshot": saved_baseline.snapshot,
        "encoded_payload_bytes": baseline_payload.len(),
        "sqlite_file_bytes": baseline_database_bytes.len(),
    });

    let retry_command = Command::Add(Draft {
        title: "Exit sign inspection".into(),
        category: "Safety".into(),
        status: Status::Open,
        notes: "Second valid entry".into(),
    });
    let mut limited = product_profile();
    limited.execution.execution.max_instructions = 64;
    let budget_result = engine.apply(&baseline_state, &retry_command, &limited);
    report["A"]["instruction_budget"] = json!({
        "max_instructions": 64,
        "command_debug": format!("{retry_command:?}"),
        "result": invocation_json(&budget_result),
    });
    write_json(
        directory,
        "a-budget-error.json",
        &report["A"]["instruction_budget"],
    )?;
    let budget_error = match budget_result {
        Err(error) => error,
        Ok(_) => return Err("64-instruction Add must return a HostError".into()),
    };
    require(
        budget_error.stage == Stage::Run,
        "budget failure must occur in Stage::Run",
    )?;
    require(
        budget_error.category() == "limit_exceeded",
        "budget category must be limit_exceeded",
    )?;
    require(
        instructions(&budget_error) == Some(64),
        "budget failure must report exactly 64 instructions",
    )?;
    // The core exports HostErrorKind. The nested runtime enum remains in its VM dependency.
    require(
        matches!(&budget_error.kind, HostErrorKind::Runtime(kind)
            if format!("{kind:?}") == "LimitExceeded { kind: Instructions }"),
        "runtime kind must identify the Instructions limit",
    )?;
    let location = budget_error
        .location
        .as_ref()
        .ok_or("budget error must expose a location")?;
    require(
        location.source_name == SOURCE_NAME && location.line > 0 && location.column > 0,
        "budget location must identify the production source and positive line/column",
    )?;
    let source_line = BUSINESS_SOURCE
        .lines()
        .nth(location.line - 1)
        .ok_or("budget location line must exist in the production source")?;
    require(
        !source_line.trim().is_empty(),
        "budget location must reference a nonempty source line",
    )?;
    report["C"] = json!({
        "reused_error_artifact": "a-budget-error.json",
        "source_name": location.source_name,
        "line": location.line,
        "column": location.column,
        "source_line": source_line,
        "public_location_fields": ["source_name", "line", "column"],
        "error": error_json(&budget_error),
    });
    write_json(directory, "c-source-location.json", &report["C"])?;

    let after_budget = store.load(&product_profile())?;
    let budget_state_unchanged = baseline_state.snapshot() == &baseline_snapshot;
    let budget_store_unchanged =
        after_budget.revision == 1 && after_budget.snapshot == baseline_snapshot;
    let budget_payload_unchanged =
        encode_snapshot(&after_budget.snapshot, &product_profile())? == baseline_payload;
    let budget_database_unchanged = fs::read(&database_path)? == baseline_database_bytes;
    report["A"]["after_budget"] = json!({
        "revision": after_budget.revision,
        "snapshot": after_budget.snapshot,
        "old_state_unchanged": budget_state_unchanged,
        "store_unchanged": budget_store_unchanged,
        "encoded_payload_unchanged": budget_payload_unchanged,
        "sqlite_bytes_unchanged": budget_database_unchanged,
    });
    write_json(
        directory,
        "a-after-budget.json",
        &report["A"]["after_budget"],
    )?;
    require(
        budget_state_unchanged
            && budget_store_unchanged
            && budget_payload_unchanged
            && budget_database_unchanged,
        "budget failure must preserve the old handle and revision 1 payload/database bytes",
    )?;

    let retry_result = engine.apply(&baseline_state, &retry_command, &product_profile());
    report["A"]["retry"] = invocation_json(&retry_result);
    write_json(directory, "a-retry.json", &report["A"]["retry"])?;
    let committed_state = accepted(retry_result)?;
    let committed_snapshot = committed_state.snapshot().clone();
    let mut expected_retry = baseline_snapshot.clone();
    expected_retry.next_id = 3;
    let Command::Add(retry_draft) = &retry_command else {
        unreachable!()
    };
    expected_retry.records.push(Record {
        id: 2,
        title: retry_draft.title.clone(),
        category: retry_draft.category.clone(),
        status: Status::Open,
        notes: retry_draft.notes.clone(),
    });
    require(
        committed_snapshot == expected_retry,
        "retry must produce the expected two-record candidate",
    )?;
    let retry_commit = store.commit(1, &committed_snapshot, &product_profile(), || true);
    report["A"]["retry_commit_debug"] = json!(format!("{retry_commit:?}"));
    require(
        matches!(retry_commit, CommitResult::Committed { revision: 2 }),
        "successful retry commit must advance Store to revision 2",
    )?;
    let saved_retry = store.load(&product_profile())?;
    require(
        saved_retry.revision == 2 && saved_retry.snapshot == committed_snapshot,
        "revision 2 must equal the successful retry candidate",
    )?;
    let committed_payload = encode_snapshot(&committed_snapshot, &product_profile())?;
    fs::write(
        directory.join("a-committed-payload.json"),
        &committed_payload,
    )?;
    let committed_database_bytes = fs::read(&database_path)?;
    report["A"]["committed"] = json!({
        "revision": saved_retry.revision,
        "snapshot": saved_retry.snapshot,
        "old_baseline_handle_unchanged": baseline_state.snapshot() == &baseline_snapshot,
    });
    require(
        baseline_state.snapshot() == &baseline_snapshot,
        "retry must preserve the baseline handle",
    )?;
    write_json(directory, "a-complete.json", &report["A"])?;

    // B uses valid production input that exercises Qi validation, sorting and rules.
    let import_snapshot = Snapshot {
        next_id: 1001,
        records: (1..=1000)
            .rev()
            .map(|id| Record {
                id,
                title: format!("{}检", " ".repeat(119)),
                category: format!("{}类", " ".repeat(39)),
                status: Status::Open,
                notes: String::new(),
            })
            .collect(),
    };
    write_json(directory, "b-import-input.json", &json!(import_snapshot))?;
    report["B"] = json!({
        "entry_point": "Engine::preview_import",
        "input_artifact": "b-import-input.json",
        "record_count": import_snapshot.records.len(),
        "next_id": import_snapshot.next_id,
        "input_order": "descending id 1000 through 1",
        "title_scalars": 120,
        "category_scalars": 40,
        "delay_schedule_ms": [1, 2, 4, 8, 16, 32, 64, 128, 256],
        "attempts": [],
        "running_cancellation_observed": false,
        "candidate_policy": "The host commits only a successful candidate it selects. Import previews in this stage are never submitted to Store::commit.",
        "storage_test_scope": "VM preview failure/cancellation preserves caller state and the existing SQLite snapshot. A physical database COMMIT failure is outside this demonstration.",
    });

    for delay_ms in [1_u64, 2, 4, 8, 16, 32, 64, 128, 256] {
        let mut profile = product_profile();
        let token = CancellationToken::default();
        profile.execution.execution.cancellation = token.clone();
        let timer_token = token.clone();
        let started = Instant::now();
        let timer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(delay_ms));
            timer_token.cancel();
        });
        let result = engine.preview_import(&import_snapshot, &profile);
        let call_elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let timer_joined = timer.join().is_ok();
        let running_cancellation = match &result {
            Err(error) => {
                error.stage == Stage::Run
                    && error.category() == "cancelled"
                    && instructions(error).is_some_and(|count| count > 0)
            }
            Ok(_) => false,
        };
        let loaded = store.load(&product_profile())?;
        let old_states_unchanged = baseline_state.snapshot() == &baseline_snapshot
            && committed_state.snapshot() == &committed_snapshot;
        let store_unchanged = loaded.revision == 2 && loaded.snapshot == committed_snapshot;
        let payload_unchanged =
            encode_snapshot(&loaded.snapshot, &product_profile())? == committed_payload;
        let database_unchanged = fs::read(&database_path)? == committed_database_bytes;
        let attempt = json!({
            "delay_ms": delay_ms,
            "call_elapsed_ms": call_elapsed_ms,
            "timer_joined": timer_joined,
            "token_cancelled_after_join": token.is_cancelled(),
            "qualifies_as_running_cancellation": running_cancellation,
            "result": invocation_json(&result),
            "after": {
                "revision": loaded.revision,
                "snapshot": loaded.snapshot,
                "old_states_unchanged": old_states_unchanged,
                "store_unchanged": store_unchanged,
                "encoded_payload_unchanged": payload_unchanged,
                "sqlite_bytes_unchanged": database_unchanged,
            },
        });
        write_json(
            directory,
            &format!("b-cancel-attempt-{delay_ms:03}ms.json"),
            &attempt,
        )?;
        report["B"]["attempts"]
            .as_array_mut()
            .ok_or("attempt report must be an array")?
            .push(attempt);
        write_json(directory, "b-cancellation-attempts.json", &report["B"])?;
        require(timer_joined, "cancellation timer must join successfully")?;
        require(
            old_states_unchanged && store_unchanged && payload_unchanged && database_unchanged,
            "each import attempt must preserve both old handles and revision 2 payload/database bytes",
        )?;
        if running_cancellation {
            report["B"]["running_cancellation_observed"] = json!(true);
            report["B"]["successful_delay_ms"] = json!(delay_ms);
            break;
        }
    }
    require(
        report["B"]["running_cancellation_observed"] == json!(true),
        "all timer delays completed without a Stage::Run cancellation with executed instructions",
    )?;

    let retry_started = Instant::now();
    let import_retry = engine.preview_import(&import_snapshot, &product_profile());
    report["B"]["retry"] = json!({
        "elapsed_ms": retry_started.elapsed().as_secs_f64() * 1000.0,
        "fresh_product_profile": true,
        "result": invocation_json(&import_retry),
    });
    write_json(directory, "b-import-retry.json", &report["B"]["retry"])?;
    let preview_state = accepted(import_retry)?;
    let mut expected_import = import_snapshot.clone();
    expected_import.records.reverse();
    require(
        preview_state.snapshot() == &expected_import,
        "fresh-profile import retry must preserve all 1000 records in ascending id order and next_id=1001",
    )?;
    let after_import = store.load(&product_profile())?;
    let import_states_unchanged = baseline_state.snapshot() == &baseline_snapshot
        && committed_state.snapshot() == &committed_snapshot;
    let import_store_unchanged =
        after_import.revision == 2 && after_import.snapshot == committed_snapshot;
    let import_payload_unchanged =
        encode_snapshot(&after_import.snapshot, &product_profile())? == committed_payload;
    let import_database_unchanged = fs::read(&database_path)? == committed_database_bytes;
    report["B"]["after_retry"] = json!({
        "candidate_record_count": preview_state.snapshot().records.len(),
        "candidate_next_id": preview_state.snapshot().next_id,
        "candidate_ids": preview_state.snapshot().records.iter().map(|record| record.id).collect::<Vec<_>>(),
        "candidate_matches_complete_sorted_input": preview_state.snapshot() == &expected_import,
        "candidate_committed": false,
        "revision": after_import.revision,
        "snapshot": after_import.snapshot,
        "old_states_unchanged": import_states_unchanged,
        "store_unchanged": import_store_unchanged,
        "encoded_payload_unchanged": import_payload_unchanged,
        "sqlite_bytes_unchanged": import_database_unchanged,
    });
    write_json(directory, "b-after-retry.json", &report["B"]["after_retry"])?;
    require(
        import_states_unchanged && import_store_unchanged && import_payload_unchanged && import_database_unchanged,
        "successful preview retry must preserve both old handles and revision 2 payload/database bytes",
    )?;
    write_json(directory, "b-complete.json", &report["B"])?;

    // D checks that a failed rule replacement leaves the installed closure usable.
    let strict_rules = RuleConfig {
        require_resolution_notes: true,
    };
    let strict_configuration = engine.configure_rules(strict_rules, &product_profile())?;
    report["D"]["strict_configuration"] = json!({
        "configured": strict_configuration.value,
        "usage": usage_json(&strict_configuration.usage),
        "rules_after": engine.rules(),
    });
    require(
        engine.rules() == strict_rules,
        "strict resolution notes rule must be installed",
    )?;
    let mut zero_instructions = product_profile();
    zero_instructions.execution.execution.max_instructions = 0;
    let replacement = engine.configure_rules(RuleConfig::default(), &zero_instructions);
    report["D"]["failed_replacement"] = json!({
        "requested": RuleConfig::default(),
        "max_instructions": 0,
        "result": match &replacement {
            Ok(measured) => json!({ "outcome": "Configured", "configured": measured.value, "usage": usage_json(&measured.usage) }),
            Err(error) => json!({ "outcome": "HostError", "error": error_json(error) }),
        },
        "rules_after": engine.rules(),
    });
    write_json(directory, "d-rule-replacement.json", &report["D"])?;
    let replacement_error = match replacement {
        Err(error) => error,
        Ok(_) => return Err("zero-instruction rule replacement must fail".into()),
    };
    require(
        replacement_error.stage == Stage::Run
            && replacement_error.category() == "limit_exceeded"
            && instructions(&replacement_error) == Some(0),
        "rule replacement must fail in Run with a zero-instruction limit",
    )?;
    require(
        engine.rules() == strict_rules,
        "failed replacement must preserve strict rules",
    )?;

    let first_record = committed_snapshot
        .records
        .first()
        .ok_or("committed state must contain id=1")?;
    let missing_notes = Draft {
        title: first_record.title.clone(),
        category: first_record.category.clone(),
        status: Status::Resolved,
        notes: String::new(),
    };
    let rejected_edit = engine.apply(
        &committed_state,
        &Command::Edit(1, missing_notes.clone()),
        &product_profile(),
    );
    report["D"]["missing_notes_edit"] = invocation_json(&rejected_edit);
    write_json(
        directory,
        "d-missing-notes-edit.json",
        &report["D"]["missing_notes_edit"],
    )?;
    require(
        matches!(&rejected_edit, Ok(measured)
            if matches!(&measured.value, ApplyOutcome::Rejected(error) if error.code == "ResolutionNotesRequired")),
        "strict callback must reject resolved id=1 without notes as ResolutionNotesRequired",
    )?;
    let with_notes = Draft {
        notes: "Door repaired and verified".into(),
        ..missing_notes
    };
    let resolved_edit = engine.apply(
        &committed_state,
        &Command::Edit(1, with_notes.clone()),
        &product_profile(),
    );
    report["D"]["retry_with_notes"] = invocation_json(&resolved_edit);
    write_json(
        directory,
        "d-edit-retry.json",
        &report["D"]["retry_with_notes"],
    )?;
    let resolved_state = accepted(resolved_edit)?;
    let mut expected_resolved = committed_snapshot.clone();
    expected_resolved.records[0].status = Status::Resolved;
    expected_resolved.records[0].notes = with_notes.notes;
    require(
        resolved_state.snapshot() == &expected_resolved,
        "edit with notes must produce exactly the expected resolved candidate",
    )?;
    let after_rules = store.load(&product_profile())?;
    let final_states_unchanged = baseline_state.snapshot() == &baseline_snapshot
        && committed_state.snapshot() == &committed_snapshot;
    let final_store_unchanged =
        after_rules.revision == 2 && after_rules.snapshot == committed_snapshot;
    let final_payload_unchanged =
        encode_snapshot(&after_rules.snapshot, &product_profile())? == committed_payload;
    let final_database_unchanged = fs::read(&database_path)? == committed_database_bytes;
    report["D"]["after"] = json!({
        "rules": engine.rules(),
        "successful_edit_candidate_committed": false,
        "revision": after_rules.revision,
        "snapshot": after_rules.snapshot,
        "old_states_unchanged": final_states_unchanged,
        "store_unchanged": final_store_unchanged,
        "encoded_payload_unchanged": final_payload_unchanged,
        "sqlite_bytes_unchanged": final_database_unchanged,
    });
    write_json(directory, "d-complete.json", &report["D"])?;
    require(
        engine.rules() == strict_rules && final_states_unchanged && final_store_unchanged
            && final_payload_unchanged && final_database_unchanged,
        "rule checks must retain strict rules, both old state handles and revision 2 payload/database bytes",
    )?;
    report["final_store"] =
        json!({ "revision": after_rules.revision, "snapshot": after_rules.snapshot });
    Ok(())
}

fn main() {
    let started = Instant::now();
    let mut arguments = std::env::args_os().skip(1);
    let output = match (arguments.next(), arguments.next()) {
        (Some(path), None) => PathBuf::from(path),
        _ => {
            println!(
                "{}",
                json!({ "status": "failed", "error": "usage: qi-inspection-advantage-demo <new-output-directory>" })
            );
            std::process::exit(1);
        }
    };
    // create_dir refuses an existing file, directory or symlink without overwriting evidence.
    if let Err(error) = fs::create_dir(&output) {
        println!(
            "{}",
            json!({ "status": "failed", "output_directory": output, "error": format!("cannot create new output directory: {error}") })
        );
        std::process::exit(1);
    }
    let mut report = json!({
        "schema_version": 1,
        "status": "running",
        "output_directory": output,
        "database_artifact": "inspection.sqlite3",
        "execution_surface": "public inspection Engine and Store",
        "host_os": std::env::consts::OS,
        "host_arch": std::env::consts::ARCH,
        "ui_exercised": false,
    });
    let result = run(&output, &mut report);
    report["elapsed_ms"] = json!(started.elapsed().as_secs_f64() * 1000.0);
    match result {
        Ok(()) => {
            report["status"] = json!("passed");
            if let Err(error) = write_json(&output, "result.json", &report) {
                println!(
                    "{}",
                    json!({ "status": "failed", "error": format!("cannot write result.json: {error}"), "partial_result": report })
                );
                std::process::exit(1);
            }
            println!("{report}");
        }
        Err(error) => {
            report["status"] = json!("failed");
            report["error"] = json!(error.to_string());
            if let Err(write_error) = write_json(&output, "failure.json", &report) {
                report["failure_write_error"] = json!(write_error.to_string());
            }
            println!("{report}");
            std::process::exit(1);
        }
    }
}
