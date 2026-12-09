//! Comprehensive tests for v1 -> v2 schema migration, SHA-256 tamper detection,
//! fault-injected atomic rollback, cold backup restore, and future-version rejection.

use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use qi_inspection_core::{
    dto::{Record, Snapshot, Status},
    migration::{
        migrate_v1_to_v2, migrate_v1_to_v2_observed, read_migration_history, rollback_to_backup,
        sha256_hex, STORAGE_VERSION_V2,
    },
    store::{CommitResult, Store, StoreError, STORAGE_VERSION},
    OperationLimits,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "qi-migration-{name}-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn db(&self) -> PathBuf {
        self.0.join("inspection.db")
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample_snapshot() -> Snapshot {
    Snapshot {
        next_id: 3,
        records: vec![
            Record {
                id: 1,
                title: "配电柜巡检".into(),
                category: "电气".into(),
                status: Status::Open,
                notes: "温度正常".into(),
            },
            Record {
                id: 2,
                title: "消防栓压力复检".into(),
                category: "消防".into(),
                status: Status::Resolved,
                notes: "已更换压力表".into(),
            },
        ],
    }
}

#[test]
fn migrate_v1_to_v2_preserves_data_commits_sha256_and_supports_backup_rollback() {
    let dir = TempDir::new("happy-path");
    let limits = OperationLimits::default();
    let initial = Snapshot {
        next_id: 1,
        records: Vec::new(),
    };
    let sample = sample_snapshot();

    // 1. Create and commit data in a v1 store.
    let mut store = Store::open(dir.db(), &initial, &limits).unwrap();
    assert_eq!(store.storage_version(), STORAGE_VERSION);
    assert!(matches!(
        store.commit(0, &sample, &limits, || true),
        CommitResult::Committed { revision: 1 }
    ));
    drop(store);
    let original_db_sha = sha256_hex(&fs::read(dir.db()).unwrap());

    // 2. Migrate v1 -> v2 with automatic cold backup.
    let report = migrate_v1_to_v2(dir.db(), &limits).unwrap();
    assert_eq!(report.from_version, 1);
    assert_eq!(report.to_version, STORAGE_VERSION_V2);
    assert_eq!(report.revision, 1);
    assert_eq!(report.record_count, 2);
    assert_eq!(report.backup_sha256, original_db_sha);
    assert!(report.backup_path.is_file());

    // 3. Reopen via both Store::open and Store::open_v2, verify data + audit row.
    let mut store_v2 = Store::open_v2(dir.db(), &initial, &limits).unwrap();
    assert_eq!(store_v2.storage_version(), STORAGE_VERSION_V2);
    let loaded = store_v2.load(&limits).unwrap();
    assert_eq!(loaded.revision, 1);
    assert_eq!(loaded.snapshot, sample);

    let history = read_migration_history(dir.db()).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].from_version, 1);
    assert_eq!(history[0].to_version, 2);
    assert_eq!(history[0].payload_sha256, report.payload_sha256);

    // 4. Commit another revision in v2 and ensure payload_sha256 stays valid.
    let mut updated = sample.clone();
    updated.records[0].notes = "v2 写入更新".into();
    assert!(matches!(
        store_v2.commit(1, &updated, &limits, || true),
        CommitResult::Committed { revision: 2 }
    ));
    drop(store_v2);
    let reopened = Store::open(dir.db(), &initial, &limits).unwrap();
    assert_eq!(reopened.storage_version(), STORAGE_VERSION_V2);
    assert_eq!(reopened.load(&limits).unwrap().snapshot, updated);
    drop(reopened);

    // 5. Roll back to the cold v1 backup and verify original v1 revision=1 returns.
    let restored =
        rollback_to_backup(dir.db(), &report.backup_path, &report.backup_sha256, &limits).unwrap();
    assert_eq!(restored.revision, 1);
    assert_eq!(restored.snapshot, sample);
    let v1_again = Store::open(dir.db(), &initial, &limits).unwrap();
    assert_eq!(v1_again.storage_version(), STORAGE_VERSION);
}

#[test]
fn migration_failure_before_commit_rolls_back_atomically_and_keeps_v1_intact() {
    let dir = TempDir::new("fault-rollback");
    let limits = OperationLimits::default();
    let sample = sample_snapshot();
    let mut store = Store::open(dir.db(), &sample, &limits).unwrap();
    assert!(matches!(
        store.commit(0, &sample, &limits, || true),
        CommitResult::Committed { revision: 1 }
    ));
    drop(store);

    let err = migrate_v1_to_v2_observed(dir.db(), &limits, |_| {
        Err(StoreError {
            code: "InjectedPreCommitFailure".into(),
            message: "模拟提交前故障".into(),
            path: dir.db(),
        })
    })
    .unwrap_err();
    assert_eq!(err.code, "InjectedPreCommitFailure");

    // Database must remain completely usable as v1 with original revision and records.
    let still_v1 = Store::open(dir.db(), &sample, &limits).unwrap();
    assert_eq!(still_v1.storage_version(), STORAGE_VERSION);
    let loaded = still_v1.load(&limits).unwrap();
    assert_eq!(loaded.revision, 1);
    assert_eq!(loaded.snapshot, sample);
}

#[test]
fn v2_detects_silent_payload_tampering_and_rejects_future_versions() {
    let dir = TempDir::new("tamper-and-future");
    let limits = OperationLimits::default();
    let sample = sample_snapshot();
    let (store, report) = Store::open_or_migrate_v2(dir.db(), &sample, &limits).unwrap();
    assert!(report.is_none()); // freshly created v2
    assert_eq!(store.storage_version(), STORAGE_VERSION_V2);
    drop(store);

    // Tamper payload_sha256 directly in SQLite -> Store must reject with CorruptPayload.
    {
        let conn = rusqlite::Connection::open(dir.db()).unwrap();
        conn.execute(
            "UPDATE inspection_snapshot SET payload_sha256=?1 WHERE slot=1",
            ["0".repeat(64)],
        )
        .unwrap();
    }
    let err = Store::open_v2(dir.db(), &sample, &limits).err().unwrap();
    assert_eq!(err.code, "CorruptPayload");

    // Set unknown future storage_version=99 -> rejected as UnsupportedStorageVersion.
    {
        let conn = rusqlite::Connection::open(dir.db()).unwrap();
        conn.execute("UPDATE inspection_snapshot SET storage_version=99 WHERE slot=1", [])
            .unwrap();
    }
    let err = Store::open(dir.db(), &sample, &limits).err().unwrap();
    assert_eq!(err.code, "UnsupportedStorageVersion");
}
