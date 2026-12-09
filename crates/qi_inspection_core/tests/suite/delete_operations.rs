use std::{
    fs,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

use qi_inspection_core::{
    codec,
    dto::{Command, Draft, ErrorTarget, Record, RuleConfig, Snapshot, Status},
    limits::product_profile,
    session::{
        CancelAck, Operation, Outcome, PollResult, Request, Response, Session, SessionConfig,
    },
    store::CommitPoint,
    ApplyOutcome, Engine, EngineState,
};

static NEXT_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "qi-inspection-delete-{}-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn database(&self) -> PathBuf {
        self.0.join("inspection.sqlite3")
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        assert!(self.0.is_absolute() && self.0.starts_with(std::env::temp_dir()));
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn draft(title: &str) -> Draft {
    Draft {
        title: title.into(),
        category: "设备".into(),
        status: Status::Open,
        notes: "原样\r\n😀 e\u{301}".into(),
    }
}

fn accepted(outcome: ApplyOutcome) -> EngineState {
    match outcome {
        ApplyOutcome::Accepted(state) => state,
        other => panic!("expected accepted state, got {other:?}"),
    }
}

fn response(session: &Session, id: i64) -> Response {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match session.poll(id) {
            PollResult::Completed(response) => return response,
            PollResult::Pending => {}
            PollResult::UnknownRequest => panic!("unknown request {id}"),
        }
        assert!(Instant::now() < deadline, "request {id} timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn submit(session: &Session, id: i64, operation: Operation) -> Response {
    session
        .submit(Request {
            request_id: id,
            operation,
        })
        .unwrap();
    response(session, id)
}

fn committed(response: Response) -> Snapshot {
    match response.outcome {
        Outcome::Committed(snapshot) => snapshot,
        other => panic!("expected committed snapshot, got {other:?}"),
    }
}

fn seeded(directory: &Directory) -> Snapshot {
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    committed(submit(&session, 1, Operation::Add(draft("初始记录"))))
}

fn stored(directory: &Directory) -> qi_inspection_core::store::CommittedSnapshot {
    let connection = rusqlite::Connection::open_with_flags(
        directory.database(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let (version, revision, payload): (i64, i64, Vec<u8>) = connection
        .query_row(
            "SELECT storage_version, revision, payload FROM inspection_snapshot WHERE slot=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(version, 1);
    qi_inspection_core::store::CommittedSnapshot {
        revision,
        snapshot: codec::decode_snapshot(&payload, &product_profile()).unwrap(),
    }
}

#[test]
fn qi_delete_preserves_sorted_survivors_old_handles_and_exhausted_next_id() {
    let limits = product_profile();
    let mut engine = Engine::new().unwrap();
    let original = Snapshot {
        next_id: i64::MAX,
        records: [9, 3, 7]
            .into_iter()
            .map(|id| Record {
                id,
                title: format!("记录{id}"),
                category: "设备".into(),
                status: Status::Resolved,
                notes: String::new(),
            })
            .collect(),
    };
    let initial = accepted(engine.restore(&original, &limits).unwrap().value);
    engine
        .configure_rules(
            RuleConfig {
                require_resolution_notes: true,
            },
            &limits,
        )
        .unwrap();
    let before = initial.snapshot().clone();
    let mut state = initial.clone();
    for (id, survivors) in [(7, vec![3, 9]), (3, vec![9]), (9, vec![])] {
        state = accepted(
            engine
                .apply(&state, &Command::Delete(id), &limits)
                .unwrap()
                .value,
        );
        assert_eq!(state.snapshot().next_id, i64::MAX);
        let expected: Vec<_> = before
            .records
            .iter()
            .filter(|row| survivors.contains(&row.id))
            .cloned()
            .collect();
        assert_eq!(state.snapshot().records, expected);
        assert_eq!(initial.snapshot(), &before);
    }
    let ApplyOutcome::Rejected(error) = engine
        .apply(&state, &Command::Add(draft("新增")), &limits)
        .unwrap()
        .value
    else {
        panic!("deletion must retain exhausted next_id");
    };
    assert_eq!(error.code, "IdExhausted");
    for id in [0, -1, 8, i64::MAX] {
        let ApplyOutcome::Rejected(error) = engine
            .apply(&initial, &Command::Delete(id), &limits)
            .unwrap()
            .value
        else {
            panic!("unexpected acceptance for missing id {id}");
        };
        assert_eq!(error.code, "RecordNotFound");
        assert_eq!(error.target, ErrorTarget::RecordField(id, "id".into()));
        assert_eq!(initial.snapshot(), &before);
    }
}

#[test]
fn delete_protocol_requires_only_an_integer_id_and_rejects_attachments() {
    let limits = product_profile();
    let envelope = br#"{"protocol_version":1,"request_id":1,"operation":"delete","id":7}"#;
    assert!(matches!(
        codec::decode_request(envelope, &[], &limits)
            .unwrap()
            .operation,
        Operation::Delete { id: 7 }
    ));
    assert_eq!(
        codec::decode_request(envelope, b"attachment", &limits)
            .unwrap_err()
            .code,
        "InvalidAttachment"
    );
    for invalid in [
        r#"{"protocol_version":1,"request_id":1,"operation":"delete"}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":null}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":true}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":1.0}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":9223372036854775808}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":7,"id":9}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":7,"\u0069d":9}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":7,"draft":{"title":"t","category":"c","status":"open","notes":""}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":7,"preview_id":2}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":7,"query":{"title_contains":"","category":null,"status":null}}"#,
        r#"{"protocol_version":1,"request_id":1,"operation":"delete","id":7,"rules":{"require_resolution_notes":true}}"#,
    ] {
        assert!(
            codec::decode_request(invalid.as_bytes(), &[], &limits).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn session_delete_exports_reopens_expires_preview_and_never_reuses_ids() {
    let directory = Directory::new();
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    committed(submit(&session, 1, Operation::Add(draft("保留记录"))));
    let before = committed(submit(&session, 2, Operation::Add(draft("将删除记录"))));
    let preview = match submit(
        &session,
        3,
        Operation::PreviewImport(codec::encode_snapshot(&before, &product_profile()).unwrap()),
    )
    .outcome
    {
        Outcome::ImportPreview(preview) => preview,
        other => panic!("{other:?}"),
    };
    let envelope = br#"{"protocol_version":1,"request_id":4,"operation":"delete","id":2}"#;
    session
        .submit(codec::decode_request(envelope, &[], &product_profile()).unwrap())
        .unwrap();
    let deleted = response(&session, 4);
    assert_eq!(deleted.revision, 3);
    let expected = committed(deleted);
    assert_eq!(
        expected,
        Snapshot {
            next_id: 3,
            records: vec![before.records[0].clone()]
        }
    );
    let stale = submit(
        &session,
        5,
        Operation::ImportReplace {
            preview_id: preview.preview_id,
        },
    );
    assert!(
        matches!(stale.outcome, Outcome::InvalidInput(error) if error.code == "PreviewExpired")
    );
    let database_before = fs::read(directory.database()).unwrap();
    let missing = submit(&session, 6, Operation::Delete { id: 2 });
    assert_eq!(missing.revision, 3);
    assert!(
        matches!(missing.outcome, Outcome::BusinessRejected(error) if error.code == "RecordNotFound")
    );
    assert_eq!(session.snapshot().snapshot, expected);
    assert_eq!(fs::read(directory.database()).unwrap(), database_before);
    let bytes = match submit(&session, 7, Operation::Export).outcome {
        Outcome::Export(bytes) => bytes,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        codec::decode_snapshot(&bytes, &product_profile()).unwrap(),
        expected
    );
    assert_eq!(stored(&directory).snapshot, expected);
    drop(session);
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    assert_eq!(session.snapshot().revision, 3);
    assert_eq!(session.snapshot().snapshot, expected);
    let added = committed(submit(&session, 1, Operation::Add(draft("继续新增"))));
    assert_eq!(added.records[1].id, 3);
    assert_eq!(added.next_id, 4);
    let last_removed = committed(submit(&session, 2, Operation::Delete { id: 3 }));
    assert_eq!(last_removed.next_id, 4);
    let empty = committed(submit(&session, 3, Operation::Delete { id: 1 }));
    assert!(empty.records.is_empty());
    assert_eq!(empty.next_id, 4);
    drop(session);
    let reopened = Session::open(SessionConfig::new(&directory.0)).unwrap();
    assert_eq!(reopened.snapshot().snapshot, empty);
    assert_eq!(reopened.snapshot().revision, 6);
}

#[test]
fn failed_delete_commit_preserves_session_database_and_allows_retry() {
    let directory = Directory::new();
    let initial = seeded(&directory);
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    let reader = rusqlite::Connection::open(directory.database()).unwrap();
    reader
        .execute_batch("BEGIN; SELECT revision FROM inspection_snapshot;")
        .unwrap();
    let failed = submit(&session, 1, Operation::Delete { id: 1 });
    assert!(
        matches!(failed.outcome, Outcome::StorageFailed(_)),
        "{failed:?}"
    );
    assert_eq!(failed.revision, 1);
    assert_eq!(session.snapshot().snapshot, initial);
    assert_eq!(stored(&directory).snapshot, initial);
    reader.execute_batch("ROLLBACK").unwrap();
    drop(reader);
    let deleted = committed(submit(&session, 2, Operation::Delete { id: 1 }));
    assert_eq!(
        deleted,
        Snapshot {
            next_id: 2,
            records: vec![]
        }
    );
    assert_eq!(stored(&directory).snapshot, deleted);
    drop(session);
    assert_eq!(
        Session::open(SessionConfig::new(&directory.0))
            .unwrap()
            .snapshot()
            .snapshot,
        deleted
    );
}

fn blocked_config(
    directory: &Directory,
    point: CommitPoint,
) -> (SessionConfig, mpsc::Receiver<()>, mpsc::SyncSender<()>) {
    let (entered_tx, entered_rx) = mpsc::sync_channel(0);
    let (release_tx, release_rx) = mpsc::sync_channel(0);
    let release_rx = Mutex::new(release_rx);
    let mut config = SessionConfig::new(&directory.0);
    config.commit_observer = Some(Arc::new(move |actual| {
        if actual == point {
            entered_tx.send(()).unwrap();
            release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
        }
    }));
    (config, entered_rx, release_tx)
}

#[test]
fn cancellation_before_delete_commit_keeps_the_entire_original_snapshot() {
    let directory = Directory::new();
    let initial = seeded(&directory);
    let (config, entered, release) = blocked_config(&directory, CommitPoint::Updated);
    let session = Session::open(config).unwrap();
    session
        .submit(Request {
            request_id: 1,
            operation: Operation::Delete { id: 1 },
        })
        .unwrap();
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(session.cancel(1), CancelAck::Requested);
    release.send(()).unwrap();
    let result = response(&session, 1);
    assert!(matches!(result.outcome, Outcome::Cancelled));
    assert_eq!(result.revision, 1);
    assert_eq!(session.snapshot().snapshot, initial);
    assert_eq!(stored(&directory).snapshot, initial);
    drop(session);
    let reopened = Session::open(SessionConfig::new(&directory.0)).unwrap();
    assert_eq!(reopened.snapshot().snapshot, initial);
    assert_eq!(reopened.snapshot().revision, 1);
}

#[test]
fn cancellation_after_delete_gate_reports_the_committed_deletion() {
    let directory = Directory::new();
    seeded(&directory);
    let (config, entered, release) = blocked_config(&directory, CommitPoint::Committing);
    let session = Session::open(config).unwrap();
    session
        .submit(Request {
            request_id: 1,
            operation: Operation::Delete { id: 1 },
        })
        .unwrap();
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(session.cancel(1), CancelAck::Committing);
    release.send(()).unwrap();
    let result = response(&session, 1);
    assert!(result.late_cancelled);
    assert_eq!(result.revision, 2);
    let deleted = committed(result);
    assert_eq!(
        deleted,
        Snapshot {
            next_id: 2,
            records: vec![]
        }
    );
    assert_eq!(session.snapshot().snapshot, deleted);
    assert_eq!(stored(&directory).snapshot, deleted);
}

#[test]
fn stale_delete_conflicts_then_reload_exposes_the_latest_record() {
    let directory = Directory::new();
    seeded(&directory);
    let first = Session::open(SessionConfig::new(&directory.0)).unwrap();
    let second = Session::open(SessionConfig::new(&directory.0)).unwrap();
    let changed = committed(submit(
        &first,
        1,
        Operation::Edit {
            id: 1,
            draft: draft("其他窗口已编辑"),
        },
    ));
    let stale = submit(&second, 1, Operation::Delete { id: 1 });
    assert!(matches!(
        stale.outcome,
        Outcome::Conflict { actual_revision: 2 }
    ));
    assert_eq!(stored(&directory).snapshot, changed);
    assert!(
        matches!(submit(&second, 2, Operation::Reload).outcome, Outcome::Reloaded(snapshot) if snapshot == changed)
    );
    let removed = committed(submit(&second, 3, Operation::Delete { id: 1 }));
    assert_eq!(removed.next_id, 2);
    assert!(removed.records.is_empty());
    assert_eq!(stored(&directory).revision, 3);
}

#[test]
fn lost_delete_receipt_requires_reload_and_recovers_the_committed_empty_snapshot() {
    let directory = Directory::new();
    seeded(&directory);
    let mut config = SessionConfig::new(&directory.0);
    config.commit_observer = Some(Arc::new(|point| {
        if point == CommitPoint::Committed {
            panic!("test lost delete receipt");
        }
    }));
    let session = Session::open(config).unwrap();
    let lost = submit(&session, 1, Operation::Delete { id: 1 });
    assert!(matches!(lost.outcome, Outcome::StorageUnknown(_)));
    assert_eq!(
        session
            .submit(Request {
                request_id: 2,
                operation: Operation::Delete { id: 1 }
            })
            .unwrap_err()
            .code,
        "RecoveryRequired"
    );
    let restored = submit(&session, 2, Operation::Reload);
    assert_eq!(restored.revision, 2);
    let expected = Snapshot {
        next_id: 2,
        records: vec![],
    };
    assert!(matches!(restored.outcome, Outcome::Reloaded(snapshot) if snapshot == expected));
    assert_eq!(stored(&directory).revision, 2);
    assert!(stored(&directory).snapshot.records.is_empty());
    drop(session);
    let reopened = Session::open(SessionConfig::new(&directory.0)).unwrap();
    assert_eq!(reopened.snapshot().revision, 2);
    assert_eq!(reopened.snapshot().snapshot.next_id, 2);
    assert!(reopened.snapshot().snapshot.records.is_empty());
}
