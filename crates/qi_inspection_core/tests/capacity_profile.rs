//! Capacity and notes-rule regressions exercise the product's default profile.
use std::{
    fs,
    path::PathBuf,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use qi_inspection_core::{
    codec,
    dto::{Command, Draft, Filter, Record, RuleConfig, Snapshot, Status},
    session::{Operation, Outcome, PollResult, Request, Response, Session, SessionConfig},
    ApplyOutcome, Engine, HostError, OperationLimits, OperationUsage,
};
use rusqlite::Connection;
use serde_json::{json, Value};

struct Evidence {
    directory: PathBuf,
    steps: Vec<Value>,
    failures: Vec<String>,
}

impl Evidence {
    fn new() -> Self {
        let base = std::env::var_os("QI_CAPACITY_EVIDENCE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/verification/continuation-408-capacity-profile")
            });
        fs::create_dir_all(&base).unwrap();
        let directory = base.join(format!(
            "run-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        println!("CAPACITY_PROFILE_EVIDENCE={}", directory.display());
        Self {
            directory,
            steps: Vec::new(),
            failures: Vec::new(),
        }
    }

    fn step(&mut self, value: Value) {
        println!("CAPACITY_STEP={value}");
        self.steps.push(value);
        self.save();
    }

    fn check(&mut self, condition: bool, message: impl Into<String>) {
        if !condition {
            self.failures.push(message.into());
        }
        self.save();
    }

    fn save(&self) {
        let config = SessionConfig::new(&self.directory);
        let profile = &config.profile;
        let values = profile.execution.values;
        let execution = &profile.execution.execution;
        let report = json!({
            "requirement": 408,
            "business_source": "apps/inspection-records/src/main.qi",
            "entry": "Engine::new and Session::open(SessionConfig::new)",
            "profile_origin": "inspection product_profile and SessionConfig::new",
            "profile": {
                "operation_timeout_ms": config.operation_timeout.as_millis(),
                "max_instructions": execution.max_instructions,
                "max_stdout_bytes": execution.max_stdout_bytes,
                "max_string_bytes": execution.max_string_bytes,
                "values": {
                    "max_string_bytes": values.max_string_bytes,
                    "max_logical_nodes": values.max_logical_nodes,
                    "max_logical_slots": values.max_logical_slots,
                    "max_logical_string_bytes": values.max_logical_string_bytes,
                    "max_depth": values.max_depth,
                    "max_stored_nodes": values.max_stored_nodes,
                    "max_stored_slots": values.max_stored_slots,
                    "max_stored_string_bytes": values.max_stored_string_bytes,
                    "max_reference_copies": values.max_reference_copies,
                    "max_work": values.max_work
                },
                "max_call_depth": profile.execution.max_call_depth,
                "max_operand_slots": profile.execution.max_operand_slots,
                "max_frame_slots": profile.execution.max_frame_slots,
                "max_workspace_bytes": profile.execution.max_workspace_bytes,
                "max_work": profile.execution.max_work,
                "lists": {
                    "max_list_elements": profile.lists.max_list_elements,
                    "max_array_request_bytes": profile.lists.max_array_request_bytes,
                    "checkpoint_batch_elements": profile.lists.checkpoint_batch_elements
                }
            },
            "delete_operation": "Command::Delete(Int) through Session::Apply; covered by delete_operations",
            "steps": self.steps,
            "failures": self.failures
        });
        fs::write(
            self.directory.join("report.json"),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }
}

fn usage(value: &OperationUsage) -> Value {
    let values = |stage: Option<lyi_vm::ValueUsage>| {
        stage.map(|stage| json!({
        "stored_nodes": stage.stored_nodes, "stored_slots": stage.stored_slots,
        "stored_string_bytes": stage.stored_string_bytes, "reference_copies": stage.reference_copies,
        "work": stage.work
    }))
    };
    let lists =
        |stage: Option<lyi_vm::ListUsage>| {
            stage.map(|stage| json!({
        "array_request_bytes": stage.array_request_bytes, "checkpoints": stage.checkpoints
    }))
        };
    json!({
        "input_values": values(value.input_values), "input_lists": lists(value.input_lists),
        "runtime_values": values(value.runtime_values), "runtime_lists": lists(value.runtime_lists),
        "output_values": values(value.output_values), "output_lists": lists(value.output_lists),
        "execution": value.execution.map(|stage| json!({
            "instructions": stage.instructions, "work": stage.work,
            "workspace_bytes": stage.workspace_bytes, "peak_operand_slots": stage.peak_operand_slots,
            "peak_frames": stage.peak_frames, "peak_frame_slots": stage.peak_frame_slots,
            "stdout_bytes": stage.stdout_bytes
        }))
    })
}

fn failure(error: &HostError) -> Value {
    json!({"category": error.category(), "stage": format!("{:?}", error.stage),
        "kind": format!("{:?}", error.kind), "usage": usage(&error.usage)})
}

fn maximum() -> Draft {
    Draft {
        title: "😀".repeat(120),
        category: "😀".repeat(40),
        status: Status::Open,
        notes: "😀".repeat(2000),
    }
}

fn trailing_content() -> Draft {
    Draft {
        title: format!("{}😀", " ".repeat(119)),
        category: format!("{}😀", "\t".repeat(39)),
        status: Status::Resolved,
        notes: format!("{}😀", " ".repeat(1999)),
    }
}

fn mixed_boundary() -> Draft {
    Draft {
        title: "e\u{301}".repeat(60),
        category: "e\u{301}".repeat(20),
        status: Status::Resolved,
        notes: "😀e\u{301}\r\n".repeat(400),
    }
}

fn snapshot(count: i64, draft: &Draft) -> Snapshot {
    Snapshot {
        next_id: count + 1,
        records: (1..=count)
            .rev()
            .map(|id| Record {
                id,
                title: draft.title.clone(),
                category: draft.category.clone(),
                status: draft.status,
                notes: draft.notes.clone(),
            })
            .collect(),
    }
}

fn accepted(outcome: ApplyOutcome) -> Result<qi_inspection_core::EngineState, String> {
    match outcome {
        ApplyOutcome::Accepted(state) => Ok(state),
        ApplyOutcome::Rejected(error) => Err(format!("business rejection {}", error.code)),
    }
}

fn engine_profiles(evidence: &mut Evidence) -> Result<(), String> {
    let mut engine = Engine::new().map_err(|error| error.to_string())?;
    for (shape, draft) in [
        ("maximum_utf8", maximum()),
        ("trailing_nonblank", trailing_content()),
    ] {
        for count in [100, 1000] {
            let input = snapshot(count, &draft);
            let started = Instant::now();
            let restored = engine.restore(&input, &qi_inspection_core::limits::product_profile());
            let elapsed_us = started.elapsed().as_micros();
            let result = match restored {
                Ok(result) => {
                    evidence.step(json!({"layer": "engine", "shape": shape, "count": count,
                        "operation": "restore", "elapsed_us": elapsed_us, "usage": usage(&result.usage),
                        "outcome": format!("{:?}", match &result.value {
                            ApplyOutcome::Accepted(_) => "accepted", ApplyOutcome::Rejected(_) => "business_rejected"
                        })}));
                    result
                }
                Err(error) => {
                    evidence.step(json!({"layer": "engine", "shape": shape, "count": count,
                        "operation": "restore", "elapsed_us": elapsed_us, "error": failure(&error)}));
                    evidence.check(false, format!("{shape} {count} restore failed"));
                    continue;
                }
            };
            let state = accepted(result.value)?;
            let mut expected = input.clone();
            expected.records.sort_by_key(|record| record.id);
            evidence.check(
                state.snapshot() == &expected,
                format!("{shape} {count} restore field mismatch"),
            );
            let started = Instant::now();
            let filtered = engine.filter(
                &state,
                &Filter::default(),
                &qi_inspection_core::limits::product_profile(),
            );
            match filtered {
                Ok(result) => {
                    evidence.step(json!({"layer": "engine", "shape": shape, "count": count,
                        "operation": "query_all", "elapsed_us": started.elapsed().as_micros(),
                        "record_count": result.value.len(), "usage": usage(&result.usage)}));
                    evidence.check(
                        result.value == expected.records,
                        format!("{shape} {count} query mismatch"),
                    );
                }
                Err(error) => {
                    evidence.step(json!({"layer": "engine", "shape": shape, "count": count,
                        "operation": "query_all", "elapsed_us": started.elapsed().as_micros(), "error": failure(&error)}));
                    evidence.check(false, format!("{shape} {count} query failed"));
                }
            }
            for (operation, command) in [
                ("edit", Command::Edit(count / 2, draft.clone())),
                ("add", Command::Add(draft.clone())),
            ] {
                let started = Instant::now();
                match engine.apply(
                    &state,
                    &command,
                    &qi_inspection_core::limits::product_profile(),
                ) {
                    Ok(result) => {
                        let (outcome, matches) = match result.value {
                            ApplyOutcome::Accepted(candidate) => {
                                let mut expected = expected.clone();
                                if operation == "add" {
                                    expected.records.push(Record {
                                        id: count + 1,
                                        title: draft.title.clone(),
                                        category: draft.category.clone(),
                                        status: Status::Open,
                                        notes: draft.notes.clone(),
                                    });
                                    expected.next_id += 1;
                                }
                                (
                                    "accepted".to_owned(),
                                    (count < 1000 || operation == "edit")
                                        && candidate.snapshot() == &expected,
                                )
                            }
                            ApplyOutcome::Rejected(error) => (
                                error.code.clone(),
                                count == 1000
                                    && operation == "add"
                                    && error.code == "RecordLimitExceeded",
                            ),
                        };
                        evidence.step(json!({"layer": "engine", "shape": shape, "count": count,
                            "operation": operation, "elapsed_us": started.elapsed().as_micros(),
                            "outcome": outcome, "usage": usage(&result.usage), "expected_result": matches}));
                        evidence.check(
                            matches,
                            format!("{shape} {count} {operation} unexpected outcome"),
                        );
                    }
                    Err(error) => {
                        evidence.step(json!({"layer": "engine", "shape": shape, "count": count,
                            "operation": operation, "elapsed_us": started.elapsed().as_micros(), "error": failure(&error)}));
                        evidence.check(false, format!("{shape} {count} {operation} failed"));
                    }
                }
                evidence.check(
                    state.snapshot() == &expected,
                    "Engine changed the retained state handle",
                );
            }
        }
    }
    let started = Instant::now();
    let oversized = engine.preview_import(
        &snapshot(1001, &maximum()),
        &qi_inspection_core::limits::product_profile(),
    );
    match oversized {
        Ok(result) => {
            let code = match result.value {
                ApplyOutcome::Rejected(error) => error.code,
                ApplyOutcome::Accepted(_) => "accepted".into(),
            };
            evidence.step(json!({"layer": "engine", "operation": "preview_import_1001", "count": 1001,
                "elapsed_us": started.elapsed().as_micros(), "outcome": code, "usage": usage(&result.usage)}));
            evidence.check(
                code == "RecordLimitExceeded",
                "1001 records did not reach Qi capacity rejection",
            );
        }
        Err(error) => {
            evidence.step(
                json!({"layer": "engine", "operation": "preview_import_1001", "count": 1001,
                "elapsed_us": started.elapsed().as_micros(), "error": failure(&error)}),
            );
            evidence.check(false, "1001 records failed before Qi business rejection");
        }
    }
    engine
        .configure_rules(
            RuleConfig {
                require_resolution_notes: true,
            },
            &qi_inspection_core::limits::product_profile(),
        )
        .map_err(|error| error.to_string())?;
    let mut middle = maximum();
    middle.status = Status::Resolved;
    middle.notes = format!("{}\u{301}{}", " \t\r\n".repeat(250), " ".repeat(999));
    let mut whitespace = maximum();
    whitespace.status = Status::Resolved;
    whitespace.notes = " \t\r\n".repeat(500);
    let mut carriage_return = maximum();
    carriage_return.status = Status::Resolved;
    carriage_return.notes = format!("{}😀", "\r".repeat(1999));
    for (shape, draft, expected_code) in [
        ("trailing_nonblank", trailing_content(), "accepted"),
        ("middle_nonblank", middle, "accepted"),
        ("carriage_return_prefix", carriage_return, "accepted"),
        (
            "ascii_whitespace_only",
            whitespace,
            "ResolutionNotesRequired",
        ),
    ] {
        let input = snapshot(1000, &draft);
        let started = Instant::now();
        match engine.preview_import(&input, &qi_inspection_core::limits::product_profile()) {
            Ok(result) => {
                let (code, exact) = match result.value {
                    ApplyOutcome::Accepted(state) => {
                        let mut expected = input.clone();
                        expected.records.sort_by_key(|record| record.id);
                        ("accepted".to_owned(), state.snapshot() == &expected)
                    }
                    ApplyOutcome::Rejected(error) => (error.code, true),
                };
                evidence.step(json!({"layer": "engine", "operation": "rule_enabled_import",
                    "shape": shape, "count": 1000, "elapsed_us": started.elapsed().as_micros(),
                    "outcome": code, "full_snapshot_comparison": exact, "usage": usage(&result.usage)}));
                evidence.check(
                    code == expected_code && exact,
                    format!("rule enabled {shape} returned {code}, expected {expected_code}"),
                );
            }
            Err(error) => {
                evidence.step(
                    json!({"layer": "engine", "operation": "rule_enabled_import",
                    "shape": shape, "count": 1000, "elapsed_us": started.elapsed().as_micros(),
                    "error": failure(&error)}),
                );
                evidence.check(
                    false,
                    format!("rule enabled {shape} exceeded the default profile"),
                );
            }
        }
    }
    Ok(())
}

fn submit(session: &Session, next_id: &mut i64, operation: Operation) -> Result<Response, String> {
    *next_id += 1;
    session
        .submit(Request {
            request_id: *next_id,
            operation,
        })
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(65);
    loop {
        match session.poll(*next_id) {
            PollResult::Completed(response) => return Ok(response),
            PollResult::UnknownRequest => return Err(format!("unknown request {}", *next_id)),
            PollResult::Pending => {}
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "request {} exceeded the product's 60s deadline",
                *next_id
            ));
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn import(session: &Session, id: &mut i64, candidate: &Snapshot) -> Result<Response, String> {
    let bytes = codec::encode_snapshot(candidate, &qi_inspection_core::limits::product_profile())
        .map_err(|error| error.to_string())?;
    let preview = submit(session, id, Operation::PreviewImport(bytes))?;
    let Outcome::ImportPreview(preview) = preview.outcome else {
        return Err(format!("preview failed {:?}", preview.outcome));
    };
    submit(
        session,
        id,
        Operation::ImportReplace {
            preview_id: preview.preview_id,
        },
    )
}

fn persisted(session: &Session, directory: &PathBuf) -> Result<(i64, Vec<u8>), String> {
    let connection = Connection::open_with_flags(
        directory.join("inspection.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|error| error.to_string())?;
    let (revision, payload) = connection
        .query_row(
            "SELECT revision,payload FROM inspection_snapshot WHERE slot=1",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?)),
        )
        .map_err(|error| error.to_string())?;
    let decoded = codec::decode_snapshot(&payload, &qi_inspection_core::limits::product_profile())
        .map_err(|error| error.to_string())?;
    if decoded != session.snapshot().snapshot || revision != session.snapshot().revision {
        return Err("independent SQLite read differs from committed session".into());
    }
    Ok((revision, payload))
}

fn rejection(
    evidence: &mut Evidence,
    session: &Session,
    directory: &PathBuf,
    id: &mut i64,
    name: &str,
    operation: Operation,
    expected_code: &str,
) -> Result<(), String> {
    let before = session.snapshot();
    let disk_before = persisted(session, directory)?;
    let started = Instant::now();
    let response = submit(session, id, operation)?;
    let code = match response.outcome {
        Outcome::BusinessRejected(error) => error.code,
        other => format!("{other:?}"),
    };
    let after = session.snapshot();
    let disk_after = persisted(session, directory)?;
    let equal =
        before == after && disk_before == disk_after && response.revision == before.revision;
    evidence.step(json!({"layer": "session", "operation": name,
        "elapsed_us": started.elapsed().as_micros(), "outcome": code, "expected_code": expected_code,
        "revision_before": before.revision, "revision_after": after.revision,
        "next_id_before": before.snapshot.next_id, "next_id_after": after.snapshot.next_id,
        "record_count": after.snapshot.records.len(), "full_snapshot_and_sqlite_payload_unchanged": equal}));
    evidence.check(
        code == expected_code && equal,
        format!("{name} rejection or committed state mismatch"),
    );
    Ok(())
}

fn session_profile(evidence: &mut Evidence) -> Result<(), String> {
    let directory = evidence.directory.join("product-session");
    let session =
        Session::open(SessionConfig::new(&directory)).map_err(|error| error.to_string())?;
    let mut id = 0;
    let started = Instant::now();
    let response = import(&session, &mut id, &snapshot(999, &maximum()))?;
    evidence.check(
        matches!(response.outcome, Outcome::Committed(_)),
        "999 import was not committed",
    );
    evidence.step(
        json!({"layer": "session", "operation": "preview_and_commit_999",
        "elapsed_us": started.elapsed().as_micros(), "revision": response.revision,
        "record_count": session.snapshot().snapshot.records.len()}),
    );
    let started = Instant::now();
    let added = submit(&session, &mut id, Operation::Add(maximum()))?;
    let Outcome::Committed(expected) = added.outcome else {
        return Err(format!("1000th add failed {:?}", added.outcome));
    };
    evidence.check(
        expected.records.len() == 1000
            && expected.next_id == 1001
            && expected.records.last().unwrap().id == 1000,
        "1000th add count or identifiers mismatch",
    );
    evidence.step(json!({"layer": "session", "operation": "add_1000th", "elapsed_us": started.elapsed().as_micros(),
        "revision": added.revision, "record_count": expected.records.len(), "next_id": expected.next_id}));
    rejection(
        evidence,
        &session,
        &directory,
        &mut id,
        "add_1001st",
        Operation::Add(maximum()),
        "RecordLimitExceeded",
    )?;
    rejection(
        evidence,
        &session,
        &directory,
        &mut id,
        "preview_1001",
        Operation::PreviewImport(
            codec::encode_snapshot(
                &snapshot(1001, &maximum()),
                &qi_inspection_core::limits::product_profile(),
            )
            .map_err(|error| error.to_string())?,
        ),
        "RecordLimitExceeded",
    )?;
    for (field, code) in [
        ("title", "InvalidTitle"),
        ("category", "InvalidCategory"),
        ("notes", "InvalidNotes"),
    ] {
        let mut draft = mixed_boundary();
        match field {
            "title" => draft.title.push('😀'),
            "category" => draft.category.push('😀'),
            _ => draft.notes.push('😀'),
        }
        rejection(
            evidence,
            &session,
            &directory,
            &mut id,
            &format!("add_{field}_over_scalar_limit"),
            Operation::Add(draft.clone()),
            code,
        )?;
        rejection(
            evidence,
            &session,
            &directory,
            &mut id,
            &format!("edit_{field}_over_scalar_limit"),
            Operation::Edit { id: 500, draft },
            code,
        )?;
    }
    let mixed = mixed_boundary();
    evidence.check(
        mixed.title.chars().count() == 120
            && mixed.category.chars().count() == 40
            && mixed.notes.chars().count() == 2000,
        "Unicode boundary fixture scalar counts differ",
    );
    let started = Instant::now();
    let edited = submit(
        &session,
        &mut id,
        Operation::Edit {
            id: 500,
            draft: mixed.clone(),
        },
    )?;
    let Outcome::Committed(expected) = edited.outcome else {
        return Err(format!("boundary edit failed {:?}", edited.outcome));
    };
    evidence.check(
        expected.records[499]
            == Record {
                id: 500,
                title: mixed.title.clone(),
                category: mixed.category.clone(),
                status: mixed.status,
                notes: mixed.notes.clone(),
            },
        "mixed boundary edit changed fields",
    );
    evidence.step(json!({"layer": "session", "operation": "edit_exact_unicode_scalar_limits",
        "elapsed_us": started.elapsed().as_micros(), "revision": edited.revision,
        "title_scalars": mixed.title.chars().count(), "category_scalars": mixed.category.chars().count(),
        "notes_scalars": mixed.notes.chars().count(), "preserves_combining_and_crlf": true}));
    let started = Instant::now();
    let queried = submit(&session, &mut id, Operation::Query(Filter::default()))?;
    let all_match =
        matches!(queried.outcome, Outcome::View(ref records) if records == &expected.records);
    evidence.check(all_match, "query all fields differ from expected snapshot");
    evidence.step(json!({"layer": "session", "operation": "query_all_1000", "elapsed_us": started.elapsed().as_micros(),
        "full_record_comparison": all_match, "revision": queried.revision}));
    let started = Instant::now();
    let filtered = submit(
        &session,
        &mut id,
        Operation::Query(Filter {
            title_contains: mixed.title.clone(),
            ..Filter::default()
        }),
    )?;
    let filtered_match = matches!(filtered.outcome, Outcome::View(ref records) if records == &vec![expected.records[499].clone()]);
    evidence.check(
        filtered_match,
        "combined Unicode title query returned unexpected fields",
    );
    evidence.step(json!({"layer": "session", "operation": "query_unicode_title", "elapsed_us": started.elapsed().as_micros(),
        "full_record_comparison": filtered_match, "revision": filtered.revision}));
    let started = Instant::now();
    let exported = submit(&session, &mut id, Operation::Export)?;
    let Outcome::Export(bytes) = exported.outcome else {
        return Err(format!("export failed {:?}", exported.outcome));
    };
    let decoded = codec::decode_snapshot(&bytes, &qi_inspection_core::limits::product_profile())
        .map_err(|error| error.to_string())?;
    evidence.check(
        decoded == expected,
        "export differs from committed snapshot",
    );
    fs::write(evidence.directory.join("exported-1000.json"), &bytes)
        .map_err(|error| error.to_string())?;
    evidence.step(json!({"layer": "session", "operation": "export_1000", "elapsed_us": started.elapsed().as_micros(),
        "bytes": bytes.len(), "full_snapshot_comparison": decoded == expected, "revision": exported.revision}));
    let started = Instant::now();
    let reloaded = submit(&session, &mut id, Operation::Reload)?;
    let reload_matches =
        matches!(reloaded.outcome, Outcome::Reloaded(ref snapshot) if snapshot == &expected);
    evidence.check(reload_matches, "reload changed committed fields");
    evidence.step(json!({"layer": "session", "operation": "reload_1000", "elapsed_us": started.elapsed().as_micros(),
        "full_snapshot_comparison": reload_matches, "revision": reloaded.revision}));
    let revision = session.snapshot().revision;
    session.close();
    drop(session);
    let started = Instant::now();
    let reopened =
        Session::open(SessionConfig::new(&directory)).map_err(|error| error.to_string())?;
    let reopened_matches =
        reopened.snapshot().snapshot == expected && reopened.snapshot().revision == revision;
    evidence.check(
        reopened_matches,
        "reopen changed committed fields or revision",
    );
    let (_, payload) = persisted(&reopened, &directory)?;
    fs::write(
        evidence.directory.join("sqlite-payload-after-reopen.json"),
        payload,
    )
    .map_err(|error| error.to_string())?;
    evidence.step(json!({"layer": "session", "operation": "reopen_1000", "elapsed_us": started.elapsed().as_micros(),
        "full_snapshot_comparison": reopened_matches, "revision": revision}));
    reopened.close();
    Ok(())
}

fn notes_rule_session_profile(evidence: &mut Evidence) -> Result<(), String> {
    let directory = evidence.directory.join("notes-rule-session");
    let mut config = SessionConfig::new(&directory);
    config.rules.require_resolution_notes = true;
    let session = Session::open(config).map_err(|error| error.to_string())?;
    let mut request = 0;
    let input = snapshot(1000, &trailing_content());
    let mut expected = input.clone();
    expected.records.sort_by_key(|record| record.id);
    let started = Instant::now();
    let imported = import(&session, &mut request, &input)?;
    evidence.check(
        matches!(&imported.outcome, Outcome::Committed(state) if state == &expected)
            && imported.revision == 1,
        "notes-rule full-capacity import did not commit the exact input",
    );
    evidence.step(
        json!({"layer": "notes_rule_session", "operation": "import_1000",
        "elapsed_us": started.elapsed().as_micros(), "revision": imported.revision,
        "record_count": expected.records.len()}),
    );

    let mut blank = trailing_content();
    blank.notes = " \t\r\n".repeat(500);
    rejection(
        evidence,
        &session,
        &directory,
        &mut request,
        "rule_blank_notes_edit",
        Operation::Edit {
            id: 500,
            draft: blank.clone(),
        },
        "ResolutionNotesRequired",
    )?;
    blank.title.push('😀');
    rejection(
        evidence,
        &session,
        &directory,
        &mut request,
        "rule_invalid_title_precedence",
        Operation::Edit {
            id: 500,
            draft: blank,
        },
        "InvalidTitle",
    )?;

    let mut middle = trailing_content();
    middle.notes = format!("{}\u{301}{}", " \t\r\n".repeat(250), " ".repeat(999));
    expected.records[499].notes = middle.notes.clone();
    let edited = submit(
        &session,
        &mut request,
        Operation::Edit {
            id: 500,
            draft: middle,
        },
    )?;
    evidence.check(
        matches!(&edited.outcome, Outcome::Committed(state) if state == &expected)
            && edited.revision == 2,
        "notes-rule middle-content edit did not preserve the full snapshot",
    );
    let exported = submit(&session, &mut request, Operation::Export)?;
    let Outcome::Export(bytes) = exported.outcome else {
        return Err(format!("notes-rule export failed {:?}", exported.outcome));
    };
    let decoded = codec::decode_snapshot(&bytes, &qi_inspection_core::limits::product_profile())
        .map_err(|error| error.to_string())?;
    evidence.check(decoded == expected, "notes-rule export fields differ");
    fs::write(
        evidence.directory.join("notes-rule-exported-1000.json"),
        &bytes,
    )
    .map_err(|error| error.to_string())?;
    let revision = session.snapshot().revision;
    session.close();
    drop(session);
    let mut config = SessionConfig::new(&directory);
    config.rules.require_resolution_notes = true;
    let reopened = Session::open(config).map_err(|error| error.to_string())?;
    let exact =
        reopened.snapshot().snapshot == expected && reopened.snapshot().revision == revision;
    let (_, payload) = persisted(&reopened, &directory)?;
    evidence.check(exact, "notes-rule reopened fields or revision differ");
    fs::write(
        evidence
            .directory
            .join("notes-rule-payload-after-reopen.json"),
        payload,
    )
    .map_err(|error| error.to_string())?;
    evidence.step(
        json!({"layer": "notes_rule_session", "operation": "edit_export_reopen_1000",
        "revision": revision, "full_snapshot_comparison": exact}),
    );
    reopened.close();
    Ok(())
}

#[test]
fn product_default_capacity_and_unicode_boundaries() {
    let mut evidence = Evidence::new();
    let profile = qi_inspection_core::limits::product_profile();
    evidence.check(
        profile.execution.execution.max_instructions == 100_000_000
            && profile.execution.max_work == 320_000_000
            && profile.execution.values.max_work == 600_000_000,
        "capacity test differs from the declared inspection product profile",
    );
    if let Err(error) = engine_profiles(&mut evidence) {
        evidence.check(false, format!("engine profile aborted {error}"));
    }
    if let Err(error) = session_profile(&mut evidence) {
        evidence.check(false, format!("session profile aborted {error}"));
    }
    if let Err(error) = notes_rule_session_profile(&mut evidence) {
        evidence.check(false, format!("notes-rule session profile aborted {error}"));
    }
    evidence.save();
    assert!(
        evidence.failures.is_empty(),
        "capacity profile failures {:?}; evidence {}",
        evidence.failures,
        evidence.directory.display()
    );
}
