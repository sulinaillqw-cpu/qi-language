use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Barrier,
    },
    time::{Duration, Instant},
};

use qi_inspection_core::{
    codec,
    dto::{Draft, RuleConfig, Snapshot, Status},
    session::{CancelAck, Operation, Outcome, PollResult, Request, Session, SessionConfig},
    store::{CommitPoint, CommitResult, Store},
    OperationLimits,
};

static NEXT_DIR: AtomicU64 = AtomicU64::new(1);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "qi-inspection-test-{}-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed),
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
        for _ in 0..20 {
            if fs::remove_dir_all(&self.0).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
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
fn response(session: &Session, id: i64) -> qi_inspection_core::session::Response {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match session.poll(id) {
            PollResult::Completed(response) => return response,
            PollResult::Pending => {}
            PollResult::UnknownRequest => panic!("unknown request {id}"),
        }
        assert!(Instant::now() < deadline, "request {id} timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn submit(
    session: &Session,
    id: i64,
    operation: Operation,
) -> qi_inspection_core::session::Response {
    session
        .submit(Request {
            request_id: id,
            operation,
        })
        .unwrap();
    response(session, id)
}
fn committed(outcome: Outcome) -> Snapshot {
    match outcome {
        Outcome::Committed(snapshot) => snapshot,
        other => panic!("expected committed {other:?}"),
    }
}
fn empty() -> Snapshot {
    Snapshot {
        next_id: 1,
        records: Vec::new(),
    }
}

#[test]
fn committed_add_edit_export_reopen_and_strict_input_failure() {
    let directory = Directory::new();
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    let added = committed(submit(&session, 1, Operation::Add(draft("设备巡检"))).outcome);
    assert_eq!(session.snapshot().revision, 1);
    let mut edit = draft("设备巡检");
    edit.status = Status::Resolved;
    let edited = submit(&session, 2, Operation::Edit { id: 1, draft: edit });
    assert_eq!(edited.revision, 2);
    let expected = committed(edited.outcome);
    assert_eq!(expected.records[0].id, added.records[0].id);
    let exported = submit(&session, 3, Operation::Export);
    let bytes = match exported.outcome {
        Outcome::Export(bytes) => bytes,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        codec::decode_snapshot(&bytes, &OperationLimits::default()).unwrap(),
        expected
    );
    let invalid = submit(
        &session,
        4,
        Operation::PreviewImport(
            br#"{"format_version":1,"next_id":1,"next_id":2,"records":[]}"#.to_vec(),
        ),
    );
    assert!(matches!(invalid.outcome, Outcome::InvalidInput(_)));
    assert_eq!(session.snapshot().snapshot, expected);
    drop(session);
    let reopened = Session::open(SessionConfig::new(&directory.0)).unwrap();
    assert_eq!(reopened.snapshot().revision, 2);
    assert_eq!(reopened.snapshot().snapshot, expected);
}

#[test]
fn import_preview_is_bound_to_owned_content_and_invalidated_by_changes() {
    let directory = Directory::new();
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    let candidate = Snapshot {
        next_id: 8,
        records: vec![qi_inspection_core::dto::Record {
            id: 7,
            title: "预览标题".into(),
            category: "设备".into(),
            status: Status::Resolved,
            notes: "保留".into(),
        }],
    };
    let file = directory.0.join("source.json");
    fs::write(
        &file,
        codec::encode_snapshot(&candidate, &OperationLimits::default()).unwrap(),
    )
    .unwrap();
    let preview = match submit(
        &session,
        1,
        Operation::PreviewImport(fs::read(&file).unwrap()),
    )
    .outcome
    {
        Outcome::ImportPreview(preview) => preview,
        other => panic!("{other:?}"),
    };
    fs::write(&file, b"changed after preview").unwrap();
    assert_eq!(preview.record_count, 1);
    assert_eq!(preview.next_id, 8);
    assert_eq!(preview.based_on_revision, 0);
    assert_eq!(
        committed(
            submit(
                &session,
                2,
                Operation::ImportReplace {
                    preview_id: preview.preview_id
                }
            )
            .outcome
        ),
        candidate
    );
    assert_eq!(
        committed(submit(&session, 3, Operation::Add(draft("导入后新增"))).outcome).records[1].id,
        8
    );
    let stale = submit(
        &session,
        4,
        Operation::ImportReplace {
            preview_id: preview.preview_id,
        },
    );
    assert!(matches!(stale.outcome,Outcome::InvalidInput(error) if error.code=="PreviewExpired"));
    let first = match submit(
        &session,
        5,
        Operation::PreviewImport(
            codec::encode_snapshot(&empty(), &OperationLimits::default()).unwrap(),
        ),
    )
    .outcome
    {
        Outcome::ImportPreview(preview) => preview,
        _ => panic!(),
    };
    let second = match submit(
        &session,
        6,
        Operation::PreviewImport(
            codec::encode_snapshot(&candidate, &OperationLimits::default()).unwrap(),
        ),
    )
    .outcome
    {
        Outcome::ImportPreview(preview) => preview,
        _ => panic!(),
    };
    assert!(matches!(
        submit(
            &session,
            7,
            Operation::ImportReplace {
                preview_id: first.preview_id
            }
        )
        .outcome,
        Outcome::InvalidInput(_)
    ));
    assert_eq!(
        committed(
            submit(
                &session,
                8,
                Operation::ImportReplace {
                    preview_id: second.preview_id
                }
            )
            .outcome
        ),
        candidate
    );
}

#[test]
fn busy_unclaimed_results_monotonic_ids_and_close_are_explicit() {
    let directory = Directory::new();
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    session
        .submit(Request {
            request_id: 1,
            operation: Operation::Add(draft("第一条")),
        })
        .unwrap();
    assert_eq!(
        session
            .submit(Request {
                request_id: 2,
                operation: Operation::Export
            })
            .unwrap_err()
            .code,
        "Busy"
    );
    response(&session, 1);
    assert!(matches!(session.poll(1), PollResult::UnknownRequest));
    assert_eq!(
        session
            .submit(Request {
                request_id: 1,
                operation: Operation::Export
            })
            .unwrap_err()
            .code,
        "InvalidRequestId"
    );
    assert_eq!(
        session
            .submit(Request {
                request_id: 0,
                operation: Operation::Export
            })
            .unwrap_err()
            .code,
        "InvalidRequestId"
    );
    submit(&session, i64::MAX, Operation::Export);
    assert_eq!(
        session
            .submit(Request {
                request_id: i64::MAX,
                operation: Operation::Export
            })
            .unwrap_err()
            .code,
        "RequestIdExhausted"
    );
    session.close();
    assert_eq!(
        session
            .submit(Request {
                request_id: i64::MAX,
                operation: Operation::Export
            })
            .unwrap_err()
            .code,
        "Closed"
    );
    assert!(matches!(session.poll(1), PollResult::UnknownRequest));
}

#[test]
fn registry_generation_rejects_stale_handles_and_zero() {
    use qi_inspection_core::session::{SessionHandle, SessionRegistry};
    let directory = Directory::new();
    let registry = SessionRegistry::default();
    assert!(registry.session(SessionHandle(0)).is_err());
    let first = registry.create(SessionConfig::new(&directory.0)).unwrap();
    let old = registry.session(first).unwrap();
    registry.close(first).unwrap();
    assert!(registry.session(first).is_err());
    assert_eq!(
        old.submit(Request {
            request_id: 1,
            operation: Operation::Export
        })
        .unwrap_err()
        .code,
        "Closed"
    );
    let second = registry.create(SessionConfig::new(&directory.0)).unwrap();
    assert_ne!(first, second);
    assert!(registry.session(first).is_err());
    assert!(registry.session(second).is_ok());
    registry.close(second).unwrap();
}

#[test]
fn two_sessions_conflict_then_reload_and_continue() {
    let directory = Directory::new();
    let first = Session::open(SessionConfig::new(&directory.0)).unwrap();
    let second = Session::open(SessionConfig::new(&directory.0)).unwrap();
    committed(submit(&first, 1, Operation::Add(draft("会话一"))).outcome);
    assert!(matches!(
        submit(&second, 1, Operation::Add(draft("旧会话草稿"))).outcome,
        Outcome::Conflict { actual_revision: 1 }
    ));
    assert_eq!(second.snapshot().revision, 0);
    assert!(matches!(
        submit(&second, 2, Operation::Reload).outcome,
        Outcome::Reloaded(_)
    ));
    let snapshot = committed(submit(&second, 3, Operation::Add(draft("重试草稿"))).outcome);
    assert_eq!(snapshot.records.len(), 2);
    assert_eq!(snapshot.records[1].id, 2);
}

#[test]
fn configured_callback_rejection_and_busy_retry_preserve_the_database() {
    let directory = Directory::new();
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    committed(submit(&session, 1, Operation::Add(draft("检查"))).outcome);
    let before = session.snapshot();
    let reader = rusqlite::Connection::open(directory.database()).unwrap();
    let read_raw = |connection: &rusqlite::Connection| -> (i64, Vec<u8>) {
        connection
            .query_row(
                "SELECT revision,payload FROM inspection_snapshot WHERE slot=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    };
    let original = read_raw(&reader);
    let rules = RuleConfig {
        require_resolution_notes: true,
    };
    let configured = submit(&session, 2, Operation::ConfigureRules(rules));
    assert!(matches!(configured.outcome, Outcome::RulesConfigured(actual) if actual == rules));
    assert_eq!(configured.revision, before.revision);

    let mut edit = draft("检查");
    edit.status = Status::Resolved;
    edit.notes.clear();
    let rejected = submit(
        &session,
        3,
        Operation::Edit {
            id: 1,
            draft: edit.clone(),
        },
    );
    assert!(
        matches!(rejected.outcome, Outcome::BusinessRejected(error) if error.code == "ResolutionNotesRequired")
    );
    assert_eq!(session.snapshot(), before);
    assert_eq!(read_raw(&reader), original);

    // A SHARED reader permits UPDATE but makes the writer's COMMIT fail.
    reader.execute_batch("BEGIN").unwrap();
    assert_eq!(read_raw(&reader), original);
    edit.notes = "处理完成 😀\r\n复核".into();
    let failed = submit(
        &session,
        4,
        Operation::Edit {
            id: 1,
            draft: edit.clone(),
        },
    );
    assert!(matches!(failed.outcome, Outcome::StorageFailed(_)));
    assert_eq!(session.snapshot(), before);
    assert_eq!(read_raw(&reader), original);
    reader.execute_batch("ROLLBACK").unwrap();
    let saved = submit(
        &session,
        5,
        Operation::Edit {
            id: 1,
            draft: edit.clone(),
        },
    );
    assert_eq!(saved.revision, before.revision + 1);
    assert_eq!(committed(saved.outcome).records[0].notes, edit.notes);
    assert_eq!(read_raw(&reader).0, before.revision + 1);
    let quick_check: String = reader
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(quick_check, "ok");
}

#[test]
fn rule_switch_expires_previews_and_existing_records_remain_readable() {
    let directory = Directory::new();
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    committed(submit(&session, 1, Operation::Add(draft("既有记录"))).outcome);
    let mut edit = draft("既有记录");
    edit.status = Status::Resolved;
    edit.notes.clear();
    committed(
        submit(
            &session,
            2,
            Operation::Edit {
                id: 1,
                draft: edit.clone(),
            },
        )
        .outcome,
    );
    let before = session.snapshot();
    let bytes = codec::encode_snapshot(&before.snapshot, &OperationLimits::default()).unwrap();
    let preview_id = match submit(&session, 3, Operation::PreviewImport(bytes.clone())).outcome {
        Outcome::ImportPreview(preview) => preview.preview_id,
        other => panic!("expected preview {other:?}"),
    };
    let rules = RuleConfig {
        require_resolution_notes: true,
    };
    assert!(matches!(
        submit(&session, 4, Operation::ConfigureRules(rules)).outcome,
        Outcome::RulesConfigured(_)
    ));
    let stale = submit(&session, 5, Operation::ImportReplace { preview_id });
    assert!(
        matches!(stale.outcome, Outcome::InvalidInput(error) if error.code == "PreviewExpired")
    );
    let rejected = submit(&session, 6, Operation::PreviewImport(bytes));
    assert!(
        matches!(rejected.outcome, Outcome::BusinessRejected(error) if error.code == "ResolutionNotesRequired")
    );
    assert_eq!(session.snapshot(), before);
    assert!(matches!(
        submit(&session, 7, Operation::Reload).outcome,
        Outcome::Reloaded(_)
    ));
    assert!(matches!(
        submit(
            &session,
            8,
            Operation::Edit {
                id: 1,
                draft: edit.clone()
            }
        )
        .outcome,
        Outcome::BusinessRejected(_)
    ));
    drop(session);
    let mut config = SessionConfig::new(&directory.0);
    config.rules = rules;
    let reopened = Session::open(config).unwrap();
    assert_eq!(reopened.snapshot(), before);
    assert!(matches!(
        submit(
            &reopened,
            1,
            Operation::Edit {
                id: 1,
                draft: edit.clone()
            }
        )
        .outcome,
        Outcome::BusinessRejected(_)
    ));
    assert!(matches!(
        submit(
            &reopened,
            2,
            Operation::ConfigureRules(RuleConfig::default())
        )
        .outcome,
        Outcome::RulesConfigured(_)
    ));
    assert!(matches!(
        submit(&reopened, 3, Operation::Edit { id: 1, draft: edit }).outcome,
        Outcome::Committed(_)
    ));
}

fn blocked_config(
    directory: &Directory,
    point: CommitPoint,
) -> (SessionConfig, Arc<Barrier>, Arc<Barrier>) {
    let entered = Arc::new(Barrier::new(2));
    let released = Arc::new(Barrier::new(2));
    let entered_worker = entered.clone();
    let released_worker = released.clone();
    let mut config = SessionConfig::new(&directory.0);
    config.commit_observer = Some(Arc::new(move |actual| {
        if actual == point {
            entered_worker.wait();
            released_worker.wait();
        }
    }));
    (config, entered, released)
}

#[test]
fn cancellation_before_commit_rolls_back_and_releases_candidate() {
    let directory = Directory::new();
    let (config, entered, released) = blocked_config(&directory, CommitPoint::Updated);
    let session = Session::open(config).unwrap();
    session
        .submit(Request {
            request_id: 1,
            operation: Operation::Add(draft("取消")),
        })
        .unwrap();
    entered.wait();
    assert_eq!(session.cancel(1), CancelAck::Requested);
    released.wait();
    assert!(matches!(response(&session, 1).outcome, Outcome::Cancelled));
    assert_eq!(session.snapshot().snapshot, empty());
    assert_eq!(session.snapshot().revision, 0);
    let loaded = Store::open(directory.database(), &empty(), &OperationLimits::default())
        .unwrap()
        .load(&OperationLimits::default())
        .unwrap();
    assert_eq!(loaded.snapshot, empty());
    assert_eq!(loaded.revision, 0);
}

#[test]
fn cancellation_after_commit_gate_reports_actual_commit_and_late_flag() {
    let directory = Directory::new();
    let (config, entered, released) = blocked_config(&directory, CommitPoint::Committing);
    let session = Session::open(config).unwrap();
    session
        .submit(Request {
            request_id: 1,
            operation: Operation::Add(draft("已过提交门限")),
        })
        .unwrap();
    entered.wait();
    assert_eq!(session.cancel(1), CancelAck::Committing);
    released.wait();
    let result = response(&session, 1);
    assert!(result.late_cancelled);
    assert_eq!(result.revision, 1);
    assert_eq!(committed(result.outcome).records.len(), 1);
}

#[test]
fn commit_result_loss_requires_recovery_and_reopens_committed_database() {
    let directory = Directory::new();
    let mut config = SessionConfig::new(&directory.0);
    let once = AtomicBool::new(false);
    config.commit_observer = Some(Arc::new(move |point| {
        if point == CommitPoint::Committed && !once.swap(true, Ordering::Relaxed) {
            panic!("injected lost commit receipt");
        }
    }));
    let session = Session::open(config).unwrap();
    assert!(matches!(
        submit(&session, 1, Operation::Add(draft("数据库已提交"))).outcome,
        Outcome::StorageUnknown(_)
    ));
    assert_eq!(
        session
            .submit(Request {
                request_id: 2,
                operation: Operation::Add(draft("等待恢复"))
            })
            .unwrap_err()
            .code,
        "RecoveryRequired"
    );
    let restored = submit(&session, 2, Operation::Reload);
    assert_eq!(restored.revision, 1);
    assert!(
        matches!(restored.outcome,Outcome::Reloaded(snapshot) if snapshot.records[0].title=="数据库已提交")
    );
    assert_eq!(
        committed(submit(&session, 3, Operation::Add(draft("恢复后"))).outcome)
            .records
            .len(),
        2
    );
}

#[test]
fn sqlite_commit_busy_failure_is_reconciled_against_an_independent_connection() {
    let directory = Directory::new();
    let limits = OperationLimits::default();
    let mut store = Store::open(directory.database(), &empty(), &limits).unwrap();
    let reader = rusqlite::Connection::open(directory.database()).unwrap();
    reader
        .execute_batch("BEGIN; SELECT revision FROM inspection_snapshot;")
        .unwrap();
    let result = store.commit(
        0,
        &Snapshot {
            next_id: 2,
            records: Vec::new(),
        },
        &limits,
        || true,
    );
    assert!(matches!(result, CommitResult::Failed(_)), "{result:?}");
    assert_eq!(store.load(&limits).unwrap().revision, 0);
    reader.execute_batch("ROLLBACK").unwrap();
    assert!(matches!(
        store.commit(
            0,
            &Snapshot {
                next_id: 2,
                records: Vec::new()
            },
            &limits,
            || true
        ),
        CommitResult::Committed { revision: 1 }
    ));
}

#[test]
fn unknown_storage_version_missing_row_bad_payload_and_corrupt_file_require_recovery() {
    for sql in [
        "UPDATE inspection_snapshot SET storage_version=2",
        "DELETE FROM inspection_snapshot",
        "UPDATE inspection_snapshot SET payload=x'FF'",
    ] {
        let directory = Directory::new();
        drop(Store::open(directory.database(), &empty(), &OperationLimits::default()).unwrap());
        let connection = rusqlite::Connection::open(directory.database()).unwrap();
        connection.execute_batch(sql).unwrap();
        drop(connection);
        assert!(
            Session::open(SessionConfig::new(&directory.0)).is_err(),
            "{sql}"
        );
    }
    let directory = Directory::new();
    fs::write(directory.database(), b"not a SQLite database").unwrap();
    assert!(Session::open(SessionConfig::new(&directory.0)).is_err());
}

#[test]
fn revision_exhaustion_keeps_the_original_snapshot() {
    let directory = Directory::new();
    drop(Store::open(directory.database(), &empty(), &OperationLimits::default()).unwrap());
    let connection = rusqlite::Connection::open(directory.database()).unwrap();
    connection
        .execute("UPDATE inspection_snapshot SET revision=?1", [i64::MAX])
        .unwrap();
    drop(connection);
    let session = Session::open(SessionConfig::new(&directory.0)).unwrap();
    assert!(
        matches!(submit(&session,1,Operation::Add(draft("版本耗尽"))).outcome,Outcome::StorageFailed(error) if error.code=="RevisionExhausted")
    );
    assert_eq!(session.snapshot().snapshot, empty());
}

#[test]
#[ignore = "child process for actual interrupted database recovery"]
fn interruption_child() {
    let Ok(path) = std::env::var("QI_INSPECTION_CRASH_DB") else {
        return;
    };
    let stop = std::env::var("QI_INSPECTION_CRASH_POINT").unwrap();
    let limits = OperationLimits::default();
    let mut store = Store::open(Path::new(&path), &empty(), &limits).unwrap();
    store.commit_observed(
        0,
        &Snapshot {
            next_id: 2,
            records: Vec::new(),
        },
        &limits,
        || true,
        |point| {
            if format!("{point:?}") == stop {
                std::process::exit(91);
            }
        },
    );
    panic!("child checkpoint was not reached");
}

#[test]
fn process_exit_before_during_and_after_transaction_recovers_whole_snapshots() {
    for point in [
        CommitPoint::Begun,
        CommitPoint::Updated,
        CommitPoint::Committing,
        CommitPoint::Committed,
    ] {
        let directory = Directory::new();
        drop(Store::open(directory.database(), &empty(), &OperationLimits::default()).unwrap());
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "suite::persistence_sessions::interruption_child",
                "--ignored",
                "--nocapture",
            ])
            .env("QI_INSPECTION_CRASH_DB", directory.database())
            .env("QI_INSPECTION_CRASH_POINT", format!("{point:?}"))
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(91));
        let reopened = Session::open(SessionConfig::new(&directory.0)).unwrap();
        let expected = if point == CommitPoint::Committed {
            1
        } else {
            0
        };
        assert_eq!(reopened.snapshot().revision, expected);
        assert_eq!(reopened.snapshot().snapshot.next_id, expected + 1);
        assert!(reopened.snapshot().snapshot.records.is_empty());
    }
}
