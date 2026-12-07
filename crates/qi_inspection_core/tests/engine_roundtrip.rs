use std::time::{Duration, Instant};

use qi_inspection_core::{
    dto::{
        BusinessError, CategoryFilter, Command, Draft, ErrorTarget, Filter, Record, RuleConfig,
        Snapshot, Status, StatusFilter,
    },
    ApplyOutcome, Engine, EngineState, HostErrorKind, OperationLimits, Stage, BUSINESS_SOURCE,
};

fn draft(title: &str) -> Draft {
    Draft {
        title: title.to_owned(),
        category: "设备".to_owned(),
        status: Status::Resolved,
        notes: "第一行\r\n第二行 😀 e\u{301}".to_owned(),
    }
}

fn record(id: i64) -> Record {
    let draft = draft(&format!("巡检{id}"));
    Record {
        id,
        title: draft.title,
        category: draft.category,
        status: draft.status,
        notes: draft.notes,
    }
}

fn accepted(outcome: ApplyOutcome) -> EngineState {
    match outcome {
        ApplyOutcome::Accepted(state) => state,
        ApplyOutcome::Rejected(error) => panic!("unexpected rejection {error:?}"),
    }
}

fn rejected(outcome: ApplyOutcome) -> BusinessError {
    match outcome {
        ApplyOutcome::Rejected(error) => error,
        ApplyOutcome::Accepted(state) => panic!("unexpected acceptance {state:?}"),
    }
}

fn add(engine: &Engine, state: &EngineState, draft: Draft) -> EngineState {
    accepted(
        engine
            .apply(state, &Command::Add(draft), &OperationLimits::default())
            .unwrap()
            .value,
    )
}

#[test]
fn real_qi_add_edit_and_immutable_state_roundtrip() {
    let engine = Engine::new().unwrap();
    let empty = engine.init(&OperationLimits::default()).unwrap().value;
    assert_eq!(
        empty.snapshot(),
        &Snapshot {
            next_id: 1,
            records: vec![]
        }
    );
    let input = draft("  检查\t配电柜 😀 ");
    let state = add(&engine, &empty, input.clone());
    assert_eq!(empty.snapshot().next_id, 1);
    assert!(empty.snapshot().records.is_empty());
    assert_eq!(state.snapshot().next_id, 2);
    let row = &state.snapshot().records[0];
    assert_eq!(row.id, 1);
    assert_eq!(row.status, Status::Open);
    assert_eq!(row.title, input.title);
    assert_eq!(row.notes, input.notes);
    for status in [Status::Resolved, Status::Open] {
        let mut edit = input.clone();
        edit.status = status;
        let candidate = accepted(
            engine
                .apply(
                    &state,
                    &Command::Edit(1, edit.clone()),
                    &OperationLimits::default(),
                )
                .unwrap()
                .value,
        );
        assert_eq!(candidate.snapshot().next_id, 2);
        assert_eq!(candidate.snapshot().records[0].id, 1);
        assert_eq!(candidate.snapshot().records[0].status, status);
        assert_eq!(candidate.snapshot().records[0].notes, edit.notes);
        assert_eq!(state.snapshot().records[0].status, Status::Open);
        assert_eq!(
            engine
                .filter(&candidate, &Filter::default(), &OperationLimits::default())
                .unwrap()
                .value,
            candidate.snapshot().records
        );
    }
}

#[test]
fn filters_use_and_case_sensitive_comparison_and_sorted_ids() {
    let engine = Engine::new().unwrap();
    let snapshot = Snapshot {
        next_id: 10,
        records: vec![
            Record {
                title: "Check风机".into(),
                category: "设备".into(),
                status: Status::Open,
                ..record(7)
            },
            Record {
                title: "Check标识".into(),
                category: "标识".into(),
                status: Status::Resolved,
                ..record(2)
            },
            Record {
                title: "检查风机".into(),
                category: "设备".into(),
                status: Status::Resolved,
                ..record(4)
            },
        ],
    };
    let state = accepted(
        engine
            .restore(&snapshot, &OperationLimits::default())
            .unwrap()
            .value,
    );
    let cases = [
        (Filter::default(), vec![2, 4, 7]),
        (
            Filter {
                title_contains: "Check".into(),
                ..Filter::default()
            },
            vec![2, 7],
        ),
        (
            Filter {
                title_contains: "check".into(),
                ..Filter::default()
            },
            vec![],
        ),
        (
            Filter {
                category: CategoryFilter::Exact("设备".into()),
                ..Filter::default()
            },
            vec![4, 7],
        ),
        (
            Filter {
                status: StatusFilter::Exact(Status::Resolved),
                ..Filter::default()
            },
            vec![2, 4],
        ),
        (
            Filter {
                title_contains: "风机".into(),
                category: CategoryFilter::Exact("设备".into()),
                status: StatusFilter::Exact(Status::Open),
            },
            vec![7],
        ),
        (
            Filter {
                category: CategoryFilter::Exact("设备 ".into()),
                ..Filter::default()
            },
            vec![],
        ),
    ];
    for (query, expected) in cases {
        let actual = engine
            .filter(&state, &query, &OperationLimits::default())
            .unwrap()
            .value;
        assert_eq!(
            actual.iter().map(|record| record.id).collect::<Vec<_>>(),
            expected
        );
    }
    assert_eq!(
        state
            .snapshot()
            .records
            .iter()
            .map(|record| record.id)
            .collect::<Vec<_>>(),
        vec![2, 4, 7]
    );
}

#[test]
fn unicode_scalar_boundaries_and_field_targets_come_from_qi() {
    let engine = Engine::new().unwrap();
    let state = engine.init(&OperationLimits::default()).unwrap().value;
    for (field, limit, code) in [
        ("title", 120, "InvalidTitle"),
        ("category", 40, "InvalidCategory"),
        ("notes", 2000, "InvalidNotes"),
    ] {
        for (count, valid) in [(limit, true), (limit + 1, false)] {
            let mut candidate = draft("标题");
            // Emoji is one scalar and four UTF-8 bytes.
            let text = "😀".repeat(count);
            match field {
                "title" => candidate.title = text,
                "category" => candidate.category = text,
                _ => candidate.notes = text,
            }
            let outcome = engine
                .apply(
                    &state,
                    &Command::Add(candidate),
                    &OperationLimits::default(),
                )
                .unwrap()
                .value;
            if valid {
                assert_eq!(accepted(outcome).snapshot().next_id, 2);
            } else {
                let error = rejected(outcome);
                assert_eq!(error.code, code);
                assert_eq!(error.target, ErrorTarget::Field(field.to_owned()));
            }
        }
    }
    let mut combining = draft(&"e\u{301}".repeat(60));
    assert_eq!(
        accepted(
            engine
                .apply(
                    &state,
                    &Command::Add(combining.clone()),
                    &OperationLimits::default()
                )
                .unwrap()
                .value
        )
        .snapshot()
        .records[0]
            .title
            .chars()
            .count(),
        120
    );
    combining.title.push('\u{301}');
    assert_eq!(
        rejected(
            engine
                .apply(
                    &state,
                    &Command::Add(combining),
                    &OperationLimits::default()
                )
                .unwrap()
                .value
        )
        .code,
        "InvalidTitle"
    );
    assert_eq!(state.snapshot().next_id, 1);
}

#[test]
fn whitespace_newline_nul_and_empty_fields() {
    let engine = Engine::new().unwrap();
    let state = engine.init(&OperationLimits::default()).unwrap().value;
    for field in ["title", "category", "notes"] {
        let invalid: Vec<&str> = if field == "notes" {
            vec!["x\0y"]
        } else {
            vec!["", " \t ", "x\ny", "x\ry", "x\0y"]
        };
        for text in invalid {
            let mut input = draft("标题");
            match field {
                "title" => input.title = text.into(),
                "category" => input.category = text.into(),
                _ => input.notes = text.into(),
            }
            let error = rejected(
                engine
                    .apply(&state, &Command::Add(input), &OperationLimits::default())
                    .unwrap()
                    .value,
            );
            assert_eq!(error.target, ErrorTarget::Field(field.to_owned()));
        }
    }
    for text in ["\u{a0}", "\t x \t", "\u{200b}"] {
        let candidate = add(&engine, &state, draft(text));
        assert_eq!(candidate.snapshot().records[0].title, text);
    }
    let mut input = draft("空备注");
    input.notes.clear();
    assert!(add(&engine, &state, input).snapshot().records[0]
        .notes
        .is_empty());
}

#[test]
fn invalid_edits_and_missing_records_preserve_previous_state() {
    let engine = Engine::new().unwrap();
    let empty = engine.init(&OperationLimits::default()).unwrap().value;
    let state = add(&engine, &empty, draft("初始标题"));
    let before = state.snapshot().clone();
    let mut invalid = draft(" ");
    invalid.notes = "不能修改".into();
    assert_eq!(
        rejected(
            engine
                .apply(
                    &state,
                    &Command::Edit(1, invalid),
                    &OperationLimits::default()
                )
                .unwrap()
                .value
        )
        .code,
        "InvalidTitle"
    );
    let error = rejected(
        engine
            .apply(
                &state,
                &Command::Edit(77, draft("标题")),
                &OperationLimits::default(),
            )
            .unwrap()
            .value,
    );
    assert_eq!(error.code, "RecordNotFound");
    assert_eq!(error.target, ErrorTarget::RecordField(77, "id".into()));
    assert_eq!(state.snapshot(), &before);
    assert_eq!(
        add(&engine, &state, draft("下一条")).snapshot().records[1].id,
        2
    );
}

#[test]
fn snapshots_validate_sort_gaps_duplicate_and_i64_edges() {
    let engine = Engine::new().unwrap();
    let valid = Snapshot {
        next_id: 99,
        records: vec![record(7), record(2), record(30)],
    };
    assert!(engine
        .validate_snapshot(&valid, &OperationLimits::default())
        .unwrap()
        .value
        .is_ok());
    let state = accepted(
        engine
            .restore(&valid, &OperationLimits::default())
            .unwrap()
            .value,
    );
    assert_eq!(
        state
            .snapshot()
            .records
            .iter()
            .map(|record| record.id)
            .collect::<Vec<_>>(),
        vec![2, 7, 30]
    );
    assert_eq!(
        add(&engine, &state, draft("新增")).snapshot().records[3].id,
        99
    );
    let cases = [
        (
            Snapshot {
                next_id: 8,
                records: vec![record(7), record(7)],
            },
            "DuplicateId",
        ),
        (
            Snapshot {
                next_id: 7,
                records: vec![record(7)],
            },
            "InvalidNextId",
        ),
        (
            Snapshot {
                next_id: 0,
                records: vec![],
            },
            "InvalidNextId",
        ),
        (
            Snapshot {
                next_id: i64::MIN,
                records: vec![],
            },
            "InvalidNextId",
        ),
        (
            Snapshot {
                next_id: 8,
                records: vec![record(0)],
            },
            "InvalidId",
        ),
        (
            Snapshot {
                next_id: 8,
                records: vec![record(-1)],
            },
            "InvalidId",
        ),
        (
            Snapshot {
                next_id: i64::MAX,
                records: vec![record(i64::MAX)],
            },
            "InvalidId",
        ),
    ];
    for (snapshot, code) in cases {
        assert_eq!(
            engine
                .validate_snapshot(&snapshot, &OperationLimits::default())
                .unwrap()
                .value
                .unwrap_err()
                .code,
            code
        );
        assert_eq!(
            rejected(
                engine
                    .restore(&snapshot, &OperationLimits::default())
                    .unwrap()
                    .value
            )
            .code,
            code
        );
    }
    let last = accepted(
        engine
            .restore(
                &Snapshot {
                    next_id: i64::MAX - 1,
                    records: vec![],
                },
                &OperationLimits::default(),
            )
            .unwrap()
            .value,
    );
    let exhausted = add(&engine, &last, draft("最后编号"));
    assert_eq!(exhausted.snapshot().next_id, i64::MAX);
    assert_eq!(exhausted.snapshot().records[0].id, i64::MAX - 1);
    assert_eq!(
        rejected(
            engine
                .apply(
                    &exhausted,
                    &Command::Add(draft("耗尽")),
                    &OperationLimits::default()
                )
                .unwrap()
                .value
        )
        .code,
        "IdExhausted"
    );
}

#[test]
fn snapshot_field_errors_include_record_id_and_import_keeps_old_state() {
    let engine = Engine::new().unwrap();
    let state = engine.init(&OperationLimits::default()).unwrap().value;
    let invalid = Snapshot {
        next_id: 9,
        records: vec![Record {
            notes: "bad\0notes".into(),
            ..record(8)
        }],
    };
    let error = engine
        .validate_snapshot(&invalid, &OperationLimits::default())
        .unwrap()
        .value
        .unwrap_err();
    assert_eq!(error.code, "InvalidNotes");
    assert_eq!(error.target, ErrorTarget::RecordField(8, "notes".into()));
    assert_eq!(
        rejected(
            engine
                .apply(
                    &state,
                    &Command::ImportReplace(invalid),
                    &OperationLimits::default()
                )
                .unwrap()
                .value
        ),
        error
    );
    assert!(state.snapshot().records.is_empty());
}

#[test]
fn schema_identity_requires_dto_reconstruction_and_states_survive_engine_drop() {
    let first = Engine::new().unwrap();
    let state = add(
        &first,
        &first.init(&OperationLimits::default()).unwrap().value,
        draft("跨调用"),
    );
    let second = Engine::new().unwrap();
    let error = second
        .filter(&state, &Filter::default(), &OperationLimits::default())
        .unwrap_err();
    assert_eq!(error.stage, Stage::Input);
    assert!(matches!(
        error.kind,
        HostErrorKind::Value(lyi_vm::ValueError::ForeignSchema)
    ));
    let snapshot = state.snapshot().clone();
    drop(first);
    assert_eq!(state.snapshot(), &snapshot);
    let restored = accepted(
        second
            .restore(&snapshot, &OperationLimits::default())
            .unwrap()
            .value,
    );
    assert_eq!(
        second
            .filter(&restored, &Filter::default(), &OperationLimits::default())
            .unwrap()
            .value,
        snapshot.records
    );
}

// Extracting complete top-level blocks also changes function declaration order.
fn reordered_source() -> String {
    let mut blocks = Vec::new();
    let mut start = 0;
    let mut depth = 0;
    for (offset, scalar) in BUSINESS_SOURCE.char_indices() {
        match scalar {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    let block = BUSINESS_SOURCE[start..offset + 1].trim();
                    let reordered = if block.starts_with("struct ") || block.starts_with("enum ") {
                        let open = block.find('{').unwrap();
                        let mut members: Vec<_> = block[open + 1..block.len() - 1]
                            .lines()
                            .map(str::trim)
                            .filter(|line| !line.is_empty())
                            .collect();
                        members.reverse();
                        format!("{}{{\n{}\n}}", &block[..open], members.join("\n"))
                    } else {
                        block.to_owned()
                    };
                    blocks.push(reordered);
                    start = offset + 1;
                }
            }
            _ => {}
        }
    }
    blocks.reverse();
    format!(
        "struct Unrelated {{ marker: Int }}\nenum Another {{ X\nY }}\n{}\n",
        blocks.join("\n")
    )
}

#[test]
fn named_binding_survives_reordered_types_fields_variants_and_functions() {
    let engine = Engine::from_source("reordered.qi", &reordered_source()).unwrap();
    let empty = engine.init(&OperationLimits::default()).unwrap().value;
    let state = add(&engine, &empty, draft("重排字段"));
    assert_eq!(state.snapshot().records[0].status, Status::Open);
    let edited = accepted(
        engine
            .apply(
                &state,
                &Command::Edit(1, draft("修改")),
                &OperationLimits::default(),
            )
            .unwrap()
            .value,
    );
    assert_eq!(edited.snapshot().records[0].status, Status::Resolved);
    let query = Filter {
        category: CategoryFilter::Exact("设备".into()),
        status: StatusFilter::Exact(Status::Resolved),
        ..Filter::default()
    };
    assert_eq!(
        engine
            .filter(&edited, &query, &OperationLimits::default())
            .unwrap()
            .value[0]
            .title,
        "修改"
    );
    assert_eq!(
        rejected(
            engine
                .apply(
                    &edited,
                    &Command::Add(draft("")),
                    &OperationLimits::default()
                )
                .unwrap()
                .value
        )
        .target,
        ErrorTarget::Field("title".into())
    );
    let restored = accepted(
        engine
            .restore(edited.snapshot(), &OperationLimits::default())
            .unwrap()
            .value,
    );
    assert_eq!(restored.snapshot(), edited.snapshot());
}

#[test]
fn incompatible_schema_and_function_signatures_fail_during_binding() {
    // Adding a scalar field preserves valid Qi semantics while violating the host contract.
    let source = format!("{}\nstruct Unrelated {{ marker: Int }}\n", BUSINESS_SOURCE).replace(
        "struct Filter { title_contains: String",
        "struct Filter { unexpected: Int\n    title_contains: String",
    );
    let error = Engine::from_source("bad-contract.qi", &source).unwrap_err();
    assert_eq!(error.stage, Stage::Bind);
    assert!(matches!(error.kind, HostErrorKind::Binding(_)));
    let source = BUSINESS_SOURCE.replace(
        "fun inspection_init() -> State",
        "fun inspection_init(unexpected: Int) -> State",
    );
    let error = Engine::from_source("bad-signature.qi", &source).unwrap_err();
    assert_eq!(error.stage, Stage::Bind);
}

#[test]
fn cancellation_deadline_and_resource_failures_preserve_stage_kind_and_usage() {
    let engine = Engine::new().unwrap();
    let state = engine.init(&OperationLimits::default()).unwrap().value;
    let cancelled = OperationLimits::default();
    cancelled.execution.execution.cancellation.cancel();
    let error = engine
        .apply(&state, &Command::Add(draft("取消")), &cancelled)
        .unwrap_err();
    assert_eq!(error.category(), "cancelled");
    assert_eq!(error.stage, Stage::Input);
    assert!(error.usage.input_values.is_none());
    let mut expired = OperationLimits::default();
    expired.execution.execution.deadline = Some(Instant::now() - Duration::from_secs(1));
    assert_eq!(
        engine.init(&expired).unwrap_err().category(),
        "limit_exceeded"
    );
    let mut budget = OperationLimits::default();
    budget.execution.execution.max_instructions = 0;
    let error = engine
        .apply(&state, &Command::Add(draft("预算")), &budget)
        .unwrap_err();
    assert_eq!(error.stage, Stage::Run);
    assert_eq!(error.category(), "limit_exceeded");
    assert!(error.usage.input_values.is_some());
    assert!(error.usage.execution.is_some());
    assert!(error.location.is_some());
    let mut input = OperationLimits::default();
    input.execution.values.max_stored_nodes = 0;
    let error = engine
        .apply(&state, &Command::Add(draft("输入预算")), &input)
        .unwrap_err();
    assert_eq!(error.stage, Stage::Input);
    assert_eq!(error.category(), "limit_exceeded");
    let mut lists = OperationLimits::default();
    lists.lists.max_array_request_bytes = 0;
    let error = engine
        .restore(
            &Snapshot {
                next_id: 2,
                records: vec![record(1)],
            },
            &lists,
        )
        .unwrap_err();
    assert_eq!(error.category(), "limit_exceeded");
    assert!(state.snapshot().records.is_empty());
}

#[test]
fn technical_input_cap_is_checked_before_record_construction() {
    let engine = Engine::new().unwrap();
    let mut limits = OperationLimits::default();
    limits.lists.max_list_elements = 1;
    limits.execution.values.max_stored_nodes = 0;
    let snapshot = Snapshot {
        next_id: 3,
        records: vec![record(1), record(2)],
    };
    let error = engine.validate_snapshot(&snapshot, &limits).unwrap_err();
    assert_eq!(error.stage, Stage::Input);
    assert!(matches!(
        error.kind,
        HostErrorKind::Value(lyi_vm::ValueError::ListElementsExceeded)
    ));
    assert_eq!(error.usage.input_values.unwrap().stored_nodes, 0);
}

#[test]
fn cancellation_during_vm_execution_uses_the_request_token() {
    let source = BUSINESS_SOURCE.replace(
        "fun inspection_init() -> State {",
        "fun inspection_init() -> State {\nlet spin = 0\nfor i in 0..100000000 { spin = spin + 1 }",
    );
    let engine = Engine::from_source("cancel-running.qi", &source).unwrap();
    let limits = OperationLimits::default();
    let token = limits.execution.execution.cancellation.clone();
    let cancelling = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(10));
        token.cancel();
    });
    let error = engine.init(&limits).unwrap_err();
    cancelling.join().unwrap();
    assert_eq!(error.stage, Stage::Run);
    assert_eq!(error.category(), "cancelled");
    assert!(error.usage.execution.unwrap().instructions > 0);
    assert_eq!(error.location.unwrap().source_name, "cancel-running.qi");
}

#[test]
fn compile_and_runtime_diagnostics_retain_original_kind_and_source_position() {
    let error = Engine::from_source("syntax.qi", "fun main() { let = }").unwrap_err();
    assert_eq!(error.stage, Stage::Compile);
    assert_eq!(error.location.as_ref().unwrap().source_name, "syntax.qi");
    let source = BUSINESS_SOURCE.replace(
        "return State(next_id: 1, records: List<Record>())",
        "return State(next_id: 1 / 0, records: List<Record>())",
    );
    let engine = Engine::from_source("runtime.qi", &source).unwrap();
    let error = engine.init(&OperationLimits::default()).unwrap_err();
    assert_eq!(error.stage, Stage::Run);
    assert_eq!(error.category(), "source_failure");
    let location = error.location.unwrap();
    assert_eq!(location.source_name, "runtime.qi");
    assert!(location.line > 1);
    assert!(location.column > 1);
}

#[test]
fn captured_rule_is_reused_by_writes_and_can_be_switched_without_recompiling() {
    let mut engine = Engine::new().unwrap();
    let limits = OperationLimits::default();
    let empty = engine.init(&limits).unwrap().value;
    let mut input = draft("设备检查");
    input.notes.clear();
    let initial = add(&engine, &empty, input.clone());
    assert_eq!(initial.snapshot().records[0].status, Status::Open);
    let allowed = accepted(
        engine
            .apply(&initial, &Command::Edit(1, input.clone()), &limits)
            .unwrap()
            .value,
    );
    assert_eq!(allowed.snapshot().records[0].status, Status::Resolved);

    engine
        .configure_rules(
            RuleConfig {
                require_resolution_notes: true,
            },
            &limits,
        )
        .unwrap();
    // The factory's context has ended. These later calls use its captured value.
    for notes in ["", " \t\r\n "] {
        input.notes = notes.into();
        let error = rejected(
            engine
                .apply(&initial, &Command::Edit(1, input.clone()), &limits)
                .unwrap()
                .value,
        );
        assert_eq!(error.code, "ResolutionNotesRequired");
        assert_eq!(error.target, ErrorTarget::Field("notes".into()));
    }
    for notes in ["已更换接地线 😀", "\u{a0}", "e\u{301}"] {
        input.notes = notes.into();
        let updated = accepted(
            engine
                .apply(&initial, &Command::Edit(1, input.clone()), &limits)
                .unwrap()
                .value,
        );
        assert_eq!(updated.snapshot().records[0].notes, notes);
    }
    // Rules act on the actual new record, whose status is normalized to Open.
    input.notes.clear();
    let added = add(&engine, &initial, input.clone());
    assert_eq!(added.snapshot().records[1].status, Status::Open);
    assert_eq!(initial.snapshot().records[0].status, Status::Open);
    engine
        .configure_rules(RuleConfig::default(), &limits)
        .unwrap();
    let updated = accepted(
        engine
            .apply(&initial, &Command::Edit(1, input), &limits)
            .unwrap()
            .value,
    );
    assert_eq!(updated.snapshot().records[0].notes, "");
    assert_eq!(updated.snapshot().records[0].status, Status::Resolved);
}

#[test]
fn import_rule_has_record_targets_while_restore_can_read_existing_records() {
    let mut engine = Engine::new().unwrap();
    let limits = OperationLimits::default();
    engine
        .configure_rules(
            RuleConfig {
                require_resolution_notes: true,
            },
            &limits,
        )
        .unwrap();
    let snapshot = Snapshot {
        next_id: 8,
        records: vec![Record {
            notes: String::new(),
            ..record(7)
        }],
    };
    let state = accepted(engine.restore(&snapshot, &limits).unwrap().value);
    assert_eq!(state.snapshot(), &snapshot);
    for result in [
        engine.preview_import(&snapshot, &limits).unwrap().value,
        engine
            .apply(&state, &Command::ImportReplace(snapshot.clone()), &limits)
            .unwrap()
            .value,
    ] {
        let error = rejected(result);
        assert_eq!(error.code, "ResolutionNotesRequired");
        assert_eq!(error.target, ErrorTarget::RecordField(7, "notes".into()));
    }
    // Original invalid field diagnostics precede the additional callback.
    let mut invalid = draft("");
    invalid.notes.clear();
    assert_eq!(
        rejected(
            engine
                .apply(&state, &Command::Edit(7, invalid), &limits)
                .unwrap()
                .value
        )
        .code,
        "InvalidTitle"
    );
    engine
        .configure_rules(RuleConfig::default(), &limits)
        .unwrap();
    assert_eq!(
        accepted(engine.preview_import(&snapshot, &limits).unwrap().value).snapshot(),
        &snapshot
    );
}

#[test]
fn failed_callback_configuration_preserves_the_previous_capture() {
    let mut engine = Engine::new().unwrap();
    let limits = OperationLimits::default();
    engine
        .configure_rules(
            RuleConfig {
                require_resolution_notes: true,
            },
            &limits,
        )
        .unwrap();
    let state = add(&engine, &engine.init(&limits).unwrap().value, draft("检查"));
    let mut no_instructions = OperationLimits::default();
    no_instructions.execution.execution.max_instructions = 0;
    let cancelled = OperationLimits::default();
    cancelled.execution.execution.cancellation.cancel();
    for rejected_limits in [no_instructions, cancelled] {
        assert!(engine
            .configure_rules(RuleConfig::default(), &rejected_limits)
            .is_err());
        assert!(engine.rules().require_resolution_notes);
        let mut input = draft("检查");
        input.notes.clear();
        assert_eq!(
            rejected(
                engine
                    .apply(&state, &Command::Edit(1, input), &limits)
                    .unwrap()
                    .value
            )
            .code,
            "ResolutionNotesRequired"
        );
    }
}

#[test]
fn oversized_snapshots_reach_qi_capacity_rejection() {
    let engine = Engine::new().unwrap();
    for count in [1001, 10_000] {
        let snapshot = Snapshot {
            next_id: count + 1,
            records: (1..=count).map(record).collect(),
        };
        let result = engine
            .validate_snapshot(&snapshot, &OperationLimits::default())
            .unwrap();
        assert_eq!(result.value.unwrap_err().code, "RecordLimitExceeded");
        assert!(result.usage.runtime_values.is_some());
    }
}

#[test]
#[ignore = "explicit P0 capacity measurement, prints per-stage resource counters"]
fn capacity_resource_profiles() {
    let engine = Engine::new().unwrap();
    for count in [100, 1000, 10_000] {
        let snapshot = Snapshot {
            next_id: count + 1,
            records: (1..=count).rev().map(record).collect(),
        };
        let started = Instant::now();
        let result = engine.restore(&snapshot, &OperationLimits::default());
        let elapsed_us = started.elapsed().as_micros();
        if let Err(error) = &result {
            println!(
                "records={count} operation=restore rejection_stage={:?} error_category={} error_kind={:?} elapsed_us={elapsed_us} usage={:?}",
                error.stage,
                error.category(),
                error.kind,
                error.usage
            );
        }
        let result = result.unwrap();
        println!(
            "records={count} operation=restore elapsed_us={} usage={:?}",
            elapsed_us, result.usage
        );
        if count == 10_000 {
            let error = rejected(result.value);
            println!(
                "records={count} operation=restore rejection_stage=Run error_code={} elapsed_us={elapsed_us} usage={:?}",
                error.code,
                result.usage
            );
            assert_eq!(error.code, "RecordLimitExceeded");
            assert!(result.usage.input_values.is_some());
            assert!(result.usage.runtime_values.is_some());
            assert!(result.usage.output_values.is_some());
            continue;
        }
        let state = accepted(result.value);
        let started = Instant::now();
        let result = engine
            .filter(&state, &Filter::default(), &OperationLimits::default())
            .unwrap();
        println!(
            "records={count} operation=filter_all elapsed_us={} usage={:?}",
            started.elapsed().as_micros(),
            result.usage
        );
        assert_eq!(result.value.len(), count as usize);
        let started = Instant::now();
        let result = engine
            .apply(
                &state,
                &Command::Edit(count / 2, draft("容量编辑")),
                &OperationLimits::default(),
            )
            .unwrap();
        println!(
            "records={count} operation=edit elapsed_us={} usage={:?}",
            started.elapsed().as_micros(),
            result.usage
        );
        let edited = accepted(result.value);
        assert_eq!(edited.snapshot().records.len(), count as usize);
        let result = engine
            .apply(
                &edited,
                &Command::Add(draft("容量新增")),
                &OperationLimits::default(),
            )
            .unwrap();
        println!("records={count} operation=add usage={:?}", result.usage);
        if count == 1000 {
            assert_eq!(rejected(result.value).code, "RecordLimitExceeded");
        } else {
            assert_eq!(
                accepted(result.value).snapshot().records.len(),
                count as usize + 1
            );
        }
    }
}
