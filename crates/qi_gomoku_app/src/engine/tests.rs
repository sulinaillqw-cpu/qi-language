use super::*;
use lyi_bytecode::Instruction;

fn rules() -> CompiledRules {
    CompiledRules::compile(super::super::GAME_QI).unwrap()
}
fn request(state: GameState, kind: Action) -> Request {
    let mut control = ActionControl::new(Instant::now());
    // Isolate deterministic instruction/type checks from test scheduling.
    // Production always uses ActionControl::new's fixed 100 ms deadline.
    control.deadline += Duration::from_secs(10);
    Request {
        key: Key {
            generation: 0,
            version: 0,
            sequence: 1,
        },
        state,
        kind,
        control,
    }
}
fn candidate(outcome: Outcome) -> GameState {
    match outcome {
        Outcome::Candidate(state) => state,
        Outcome::NoChange => panic!("expected candidate"),
    }
}
fn stub(rules: &mut CompiledRules, stage: Stage, build: impl FnOnce(Span) -> Vec<Instruction>) {
    let id = rules.program.by_name(stage.name()).unwrap();
    let function = &mut rules.program.functions[id.index()];
    function.instructions = build(function.span);
    rules.program.validate().unwrap();
}
fn return_value(value: Value, span: Span) -> Vec<Instruction> {
    let instruction = match value {
        Value::String(value) => Instruction::ConstString { value, span },
        Value::Bool(value) => Instruction::ConstBool { value, span },
        Value::Int(value) => Instruction::ConstInt { value, span },
        _ => unreachable!(),
    };
    vec![instruction, Instruction::ReturnValue { span }]
}
fn manual_controller(
    state: GameState,
) -> (GameController, Receiver<Request>, SyncSender<Response>) {
    let (requests, receiver) = mpsc::sync_channel(1);
    let (sender, responses) = mpsc::sync_channel(1);
    (
        GameController {
            state,
            generation: 0,
            version: 0,
            sequence: 0,
            pending: None,
            deferred: None,
            requests,
            responses,
            stopping: Arc::new(AtomicBool::new(false)),
            error: None,
        },
        receiver,
        sender,
    )
}
fn preserves_failure(rules: &CompiledRules, kind: Action, expected_stage: Stage) -> EngineError {
    let old = GameState::default();
    let request = request(old.clone(), kind);
    let mut seen = Vec::new();
    let result = rules.execute_observed(&request, |stage| seen.push(stage));
    let error = result.as_ref().unwrap_err().clone();
    assert_eq!(error.stage, expected_stage, "{}", error.display());
    if expected_stage != Stage::Prepare {
        assert_eq!(
            seen.last(),
            Some(&expected_stage),
            "later stage ran after failure"
        );
    }
    let (mut controller, _receiver, _sender) = manual_controller(old.clone());
    controller.pending = Some(Pending {
        key: request.key,
        control: request.control.clone(),
    });
    controller.receive(
        Response {
            key: request.key,
            result,
        },
        Instant::now(),
    );
    assert_eq!(controller.state, old, "all five fields must stay unchanged");
    assert!(controller.error.is_some());
    error
}

#[test]
fn initial_and_alternating_moves_publish_complete_candidates() {
    let rules = rules();
    let initial = candidate(
        rules
            .execute(&request(GameState::default(), Action::Reset))
            .unwrap(),
    );
    assert_eq!(initial, GameState::default());
    let first = candidate(
        rules
            .execute(&request(initial.clone(), Action::Move(40)))
            .unwrap(),
    );
    assert_eq!(initial, GameState::default());
    assert_eq!(first.board.as_bytes()[40], b'X');
    assert_eq!(
        (first.player, first.winner, first.moves, first.last_move),
        (WHITE, None, 1, Some(40))
    );
    let second = candidate(
        rules
            .execute(&request(first.clone(), Action::Move(41)))
            .unwrap(),
    );
    assert_eq!(second.board.as_bytes()[40..42], *b"XO");
    assert_eq!(
        (second.player, second.winner, second.moves, second.last_move),
        (BLACK, None, 2, Some(41))
    );
}

#[test]
fn occupied_cells_stop_after_cell_empty_and_preserve_the_whole_state() {
    let rules = rules();
    let state = candidate(
        rules
            .execute(&request(GameState::default(), Action::Move(0)))
            .unwrap(),
    );
    let snapshot = state.clone();
    let mut seen = Vec::new();
    assert!(matches!(
        rules
            .execute_observed(&request(state, Action::Move(0)), |stage| seen.push(stage))
            .unwrap(),
        Outcome::NoChange
    ));
    assert_eq!(seen, vec![Stage::CellEmpty]);
    assert_eq!(snapshot.moves, 1);
}

#[test]
fn four_win_directions_and_terminal_rejection_use_real_qi_rules() {
    let rules = rules();
    for line in [
        [0, 1, 2, 3, 4],
        [0, 9, 18, 27, 36],
        [0, 10, 20, 30, 40],
        [4, 12, 20, 28, 36],
    ] {
        let mut state = GameState::default();
        let mut bytes = state.board.into_bytes();
        for &index in &line[..4] {
            bytes[index] = b'X';
        }
        state.board = String::from_utf8(bytes).unwrap();
        state.moves = 4;
        state.last_move = Some(line[3]);
        let mut seen = Vec::new();
        let won = candidate(
            rules
                .execute_observed(&request(state, Action::Move(line[4])), |stage| {
                    seen.push(stage)
                })
                .unwrap(),
        );
        assert_eq!(
            (won.winner, won.player, won.moves, won.last_move),
            (Some(BLACK), BLACK, 5, Some(line[4]))
        );
        assert!(!seen.contains(&Stage::NextPlayer));
        let error = rules.execute(&request(won, Action::Move(80))).unwrap_err();
        assert_eq!(error.stage, Stage::Prepare);
    }
}

#[test]
fn full_draw_commits_without_invoking_next_player() {
    let mut rules = rules();
    stub(&mut rules, Stage::NextPlayer, |span| {
        vec![Instruction::Jump { target: 0, span }]
    });
    let mut bytes: Vec<u8> = (0..81)
        .map(|i| {
            if (i / 9 + 2 * (i % 9)) % 4 < 2 {
                b'X'
            } else {
                b'O'
            }
        })
        .collect();
    bytes[80] = b'.';
    let state = GameState {
        board: String::from_utf8(bytes).unwrap(),
        moves: 80,
        last_move: Some(79),
        ..GameState::default()
    };
    let full = candidate(rules.execute(&request(state, Action::Move(80))).unwrap());
    assert_eq!(
        (full.moves, full.winner, full.last_move),
        (81, None, Some(80))
    );
    assert!(full.finished());
}

#[test]
fn every_stage_enforces_its_instruction_budget_and_aborts_later_calls() {
    for stage in [
        Stage::Initial,
        Stage::CellEmpty,
        Stage::Place,
        Stage::Won,
        Stage::NextPlayer,
    ] {
        let mut rules = rules();
        stub(&mut rules, stage, |span| {
            vec![Instruction::Jump { target: 0, span }]
        });
        let error = preserves_failure(
            &rules,
            if stage == Stage::Initial {
                Action::Reset
            } else {
                Action::Move(0)
            },
            stage,
        );
        assert_eq!(error.code, Some("LYI5021"));
        assert!(error.message.contains(&stage.budget().to_string()));
    }
}

#[test]
fn missing_and_wrong_return_types_never_publish_partial_state() {
    for stage in [
        Stage::Initial,
        Stage::CellEmpty,
        Stage::Place,
        Stage::Won,
        Stage::NextPlayer,
    ] {
        for missing in [false, true] {
            let mut rules = rules();
            stub(&mut rules, stage, |span| {
                if missing {
                    vec![Instruction::Return { span }]
                } else {
                    return_value(Value::Int(7), span)
                }
            });
            let error = preserves_failure(
                &rules,
                if stage == Stage::Initial {
                    Action::Reset
                } else {
                    Action::Move(0)
                },
                stage,
            );
            assert_eq!(error.kind, ErrorKind::Contract);
            assert_eq!(error.code, None);
            assert_eq!(error.span, None);
        }
    }
}

#[test]
fn place_rejects_short_unicode_invalid_and_non_target_board_changes() {
    let mut changed_elsewhere = ".".repeat(81).into_bytes();
    changed_elsewhere[0] = b'X';
    changed_elsewhere[1] = b'O';
    for board in [
        ".".repeat(80),
        "界".repeat(27),
        "?".repeat(81),
        ".".repeat(81),
        "O".to_owned() + &".".repeat(80),
        String::from_utf8(changed_elsewhere).unwrap(),
    ] {
        let mut rules = rules();
        stub(&mut rules, Stage::Place, |span| {
            return_value(Value::String(board), span)
        });
        let error = preserves_failure(&rules, Action::Move(0), Stage::Place);
        assert_eq!(error.kind, ErrorKind::Contract);
    }
}

#[test]
fn reset_failure_keeps_old_board_and_all_old_metadata() {
    for board in [
        ".".repeat(80),
        "界".repeat(27),
        "X".to_owned() + &".".repeat(80),
    ] {
        let mut rules = rules();
        stub(&mut rules, Stage::Initial, |span| {
            return_value(Value::String(board), span)
        });
        let old = candidate(
            rules
                .execute(&request(GameState::default(), Action::Move(40)))
                .unwrap(),
        );
        let reset = request(old.clone(), Action::Reset);
        let result = rules.execute(&reset);
        assert_eq!(result.as_ref().unwrap_err().stage, Stage::Initial);
        let (mut controller, _receiver, _sender) = manual_controller(old.clone());
        controller.pending = Some(Pending {
            key: reset.key,
            control: reset.control.clone(),
        });
        controller.receive(
            Response {
                key: reset.key,
                result,
            },
            Instant::now(),
        );
        assert_eq!(controller.state, old);
    }
}

#[test]
fn next_player_must_be_exactly_the_other_side_and_empty_claim_must_match() {
    for value in [Value::Int(BLACK), Value::Int(0), Value::Bool(true)] {
        let mut rules = rules();
        stub(&mut rules, Stage::NextPlayer, |span| {
            return_value(value, span)
        });
        assert_eq!(
            preserves_failure(&rules, Action::Move(0), Stage::NextPlayer).kind,
            ErrorKind::Contract
        );
    }
    let mut rules = rules();
    stub(&mut rules, Stage::CellEmpty, |span| {
        return_value(Value::Bool(false), span)
    });
    assert_eq!(
        preserves_failure(&rules, Action::Move(0), Stage::CellEmpty).kind,
        ErrorKind::Contract
    );
}

#[test]
fn output_input_and_long_strings_fail_inside_the_real_vm() {
    for fault in 0..3 {
        let mut rules = rules();
        stub(&mut rules, Stage::CellEmpty, |span| match fault {
            0 => vec![
                Instruction::ConstString {
                    value: "forbidden output".into(),
                    span,
                },
                Instruction::Print { span },
                Instruction::Return { span },
            ],
            1 => vec![
                Instruction::InputLine { span },
                Instruction::ReturnValue { span },
            ],
            _ => return_value(Value::String("a".repeat(4_097)), span),
        });
        let error = preserves_failure(&rules, Action::Move(0), Stage::CellEmpty);
        assert_eq!(
            error.code,
            Some(if fault == 1 { "LYI5024" } else { "LYI5025" })
        );
    }
}

#[test]
fn runtime_diagnostics_keep_the_stage_code_and_actual_game_source_span() {
    let mut rules = rules();
    let source_span = rules
        .program
        .function(rules.program.by_name("won").unwrap())
        .unwrap()
        .span;
    stub(&mut rules, Stage::Won, |span| {
        vec![
            Instruction::ConstBool { value: false, span },
            Instruction::Assert { span },
            Instruction::Return { span },
        ]
    });
    let error = preserves_failure(&rules, Action::Move(0), Stage::Won);
    assert_eq!(error.code, Some("LYI5007"));
    assert_eq!(error.span, Some(source_span));
    assert!(error.display().contains("won"));
    assert!(error.message.contains("src/game.qi"));
    assert!(error.message.contains("fun won("));
}

#[test]
fn cancellation_at_every_boundary_prevents_candidate_publication() {
    let rules = rules();
    for cancelled_at in [
        Stage::CellEmpty,
        Stage::Place,
        Stage::Won,
        Stage::NextPlayer,
        Stage::Commit,
    ] {
        let request = request(GameState::default(), Action::Move(0));
        let token = request.control.token.clone();
        let mut seen = Vec::new();
        let error = rules
            .execute_observed(&request, |stage| {
                seen.push(stage);
                if stage == cancelled_at {
                    token.cancel();
                }
            })
            .unwrap_err();
        assert_eq!(
            (error.stage, error.kind),
            (cancelled_at, ErrorKind::Cancelled)
        );
        assert_eq!(seen.last(), Some(&cancelled_at));
    }
    let pre_cancelled = request(GameState::default(), Action::Reset);
    pre_cancelled.control.token.cancel();
    assert_eq!(
        rules.execute(&pre_cancelled).unwrap_err().kind,
        ErrorKind::Cancelled
    );
    assert!(
        rules
            .execute(&request(GameState::default(), Action::Reset))
            .is_ok(),
        "new action must have a new token"
    );
}

#[test]
fn fixed_limits_share_one_deadline_and_token_and_expiry_never_extends() {
    let now = Instant::now();
    let control = ActionControl::new(now);
    assert_eq!(control.deadline, now + Duration::from_millis(100));
    let mut shared_tokens = Vec::new();
    for stage in [
        Stage::Initial,
        Stage::CellEmpty,
        Stage::Place,
        Stage::Won,
        Stage::NextPlayer,
    ] {
        let limits = control.limits(stage);
        assert_eq!(
            (
                limits.deadline,
                limits.max_instructions,
                limits.max_string_bytes,
                limits.max_stdout_bytes
            ),
            (Some(control.deadline), stage.budget(), 4_096, 0)
        );
        assert_eq!(
            control.check_at(stage, control.deadline).unwrap_err().kind,
            ErrorKind::Deadline
        );
        shared_tokens.push(limits.cancellation);
    }
    shared_tokens.last().unwrap().cancel();
    assert!(control.token.is_cancelled());
    let mut expired = request(GameState::default(), Action::Move(0));
    expired.control.deadline = Instant::now() - Duration::from_millis(1);
    assert_eq!(
        rules().execute(&expired).unwrap_err().kind,
        ErrorKind::Deadline
    );
}

#[test]
fn publication_rechecks_cancel_deadline_generation_and_version() {
    let rules = rules();
    for reason in 0..4 {
        let old = GameState::default();
        let request = request(old.clone(), Action::Move(0));
        let result = rules.execute(&request).unwrap();
        let (mut controller, _receiver, _sender) = manual_controller(old.clone());
        controller.pending = Some(Pending {
            key: request.key,
            control: request.control.clone(),
        });
        let mut receipt = Instant::now();
        match reason {
            0 => request.control.token.cancel(),
            1 => receipt = request.control.deadline,
            2 => controller.generation += 1,
            _ => controller.version += 1,
        }
        controller.receive(
            Response {
                key: request.key,
                result: Ok(result),
            },
            receipt,
        );
        assert_eq!(
            controller.state, old,
            "late result must not change any field"
        );
    }
}

#[test]
fn rapid_restart_coalesces_queue_and_late_success_or_error_cannot_win() {
    let rules = rules();
    let (mut controller, receiver, _sender) = manual_controller(GameState::default());
    controller.play(0);
    let first = receiver.try_recv().unwrap();
    let first_success = rules.execute(&first).unwrap();
    for _ in 0..100 {
        controller.reset();
    }
    let latest_key = controller.pending.as_ref().unwrap().key;
    assert!(first.control.token.is_cancelled());
    assert!(controller.deferred.is_some());
    let queued = receiver.try_recv().unwrap();
    assert!(queued.control.token.is_cancelled());
    assert!(matches!(receiver.try_recv(), Err(TryRecvError::Empty)));
    controller.receive(
        Response {
            key: first.key,
            result: Ok(first_success),
        },
        Instant::now(),
    );
    controller.receive(
        Response {
            key: queued.key,
            result: Err(EngineError::contract(Stage::Won, "old failure")),
        },
        Instant::now(),
    );
    assert_eq!(controller.pending.as_ref().unwrap().key, latest_key);
    assert_eq!(controller.state, GameState::default());
    assert!(controller.error.is_none());
    controller.dispatch();
    let latest = receiver.try_recv().unwrap();
    assert_eq!(latest.key, latest_key);
    let result = rules.execute(&latest);
    controller.receive(
        Response {
            key: latest.key,
            result,
        },
        Instant::now(),
    );
    assert!(!controller.busy());
    assert_eq!(controller.version, 1);
}

#[test]
fn background_worker_commits_a_real_move_and_rejects_click_accumulation() {
    let mut controller = GameController::new(Arc::new(rules()), || {}).unwrap();
    controller.play(40);
    for index in 0..81 {
        controller.play(index);
    }
    let timeout = Instant::now() + Duration::from_secs(2);
    while controller.busy() && Instant::now() < timeout {
        controller.poll();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!controller.busy());
    assert!(controller.error.is_none(), "{:?}", controller.error);
    assert_eq!(
        (controller.state.moves, controller.state.last_move),
        (1, Some(40))
    );
}

#[test]
fn closing_cancels_and_does_not_wait_for_a_blocked_worker() {
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut controller = GameController::new(Arc::new(rules()), move || {
        let _ = started_tx.send(());
        let _ = release_rx.recv();
    })
    .unwrap();
    controller.play(0);
    let token = controller.pending.as_ref().unwrap().control.token.clone();
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let (closed_tx, closed_rx) = mpsc::channel();
    std::thread::spawn(move || {
        drop(controller);
        let _ = closed_tx.send(());
    });
    let closed_without_waiting = closed_rx.recv_timeout(Duration::from_millis(200)).is_ok();
    let _ = release_tx.send(());
    assert!(
        closed_without_waiting,
        "UI close waited for worker completion"
    );
    assert!(token.is_cancelled());
}
