//! SQLite single-snapshot transactions and independent commit reconciliation.
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Serialize;

use crate::{
    codec::{decode_snapshot, encode_snapshot},
    dto::Snapshot,
    limits::OperationLimits,
};

pub const STORAGE_VERSION: i64 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StoreError {
    pub code: String,
    pub message: String,
    pub path: PathBuf,
}
impl std::fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} {} ({})",
            self.code,
            self.message,
            self.path.display()
        )
    }
}
impl std::error::Error for StoreError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommittedSnapshot {
    pub revision: i64,
    pub snapshot: Snapshot,
}

#[derive(Debug)]
pub enum CommitResult {
    Committed { revision: i64 },
    Conflict { actual_revision: i64 },
    Cancelled,
    Failed(StoreError),
    Unknown(StoreError),
}

/// Observable transaction boundaries also support actual process interruption tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitPoint {
    Begun,
    Updated,
    Committing,
    Committed,
}

pub struct Store {
    connection: Connection,
    path: PathBuf,
    storage_version: i64,
}

impl Store {
    pub fn open(
        path: impl AsRef<Path>,
        initial: &Snapshot,
        limits: &OperationLimits,
    ) -> Result<Self, StoreError> {
        Self::open_internal(path, initial, limits, false)
    }

    /// Opens an existing v2 database or initializes a new v2 database with
    /// SHA-256 payload integrity and `schema_migrations` audit tracking.
    /// Existing v1 databases require explicit migration (`migrate_v1_to_v2` or
    /// `open_or_migrate_v2`).
    pub fn open_v2(
        path: impl AsRef<Path>,
        initial: &Snapshot,
        limits: &OperationLimits,
    ) -> Result<Self, StoreError> {
        Self::open_internal(path, initial, limits, true)
    }

    /// Opens a v2 database, transparently migrating an existing v1 database to
    /// v2 with a verified cold backup before returning the store and report.
    pub fn open_or_migrate_v2(
        path: impl AsRef<Path>,
        initial: &Snapshot,
        limits: &OperationLimits,
    ) -> Result<(Self, Option<crate::migration::MigrationReport>), StoreError> {
        let path = path.as_ref();
        let mut report = None;
        if path.is_file() && std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) > 0 {
            reject_unexpected_wal(path)?;
            let probe = Connection::open(path).map_err(|e| error_at(path, "OpenFailed", e))?;
            let version: Option<i64> = probe
                .query_row(
                    "SELECT storage_version FROM inspection_snapshot WHERE slot=1",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| error_at(path, "ReadFailed", e))?;
            drop(probe);
            if version == Some(STORAGE_VERSION) {
                report = Some(crate::migration::migrate_v1_to_v2(path, limits)?);
            }
        }
        let store = Self::open_v2(path, initial, limits)?;
        Ok((store, report))
    }

    fn open_internal(
        path: impl AsRef<Path>,
        initial: &Snapshot,
        limits: &OperationLimits,
        create_v2: bool,
    ) -> Result<Self, StoreError> {
        let path = path.as_ref().to_path_buf();
        reject_unexpected_wal(&path)?;
        let connection =
            Connection::open(&path).map_err(|error| error_at(&path, "OpenFailed", error))?;
        connection
            .busy_timeout(Duration::from_millis(250))
            .map_err(|error| error_at(&path, "ConfigureFailed", error))?;
        connection.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;").map_err(|error| error_at(&path, "ConfigureFailed", error))?;
        let check: String = connection
            .query_row("PRAGMA quick_check", [], |row| row.get(0))
            .map_err(|error| error_at(&path, "CorruptStorage", error))?;
        if check != "ok" {
            return Err(error_at(&path, "CorruptStorage", check));
        }
        let initial = encode_snapshot(initial, limits)
            .map_err(|error| error_at(&path, "InvalidInitialSnapshot", error))?;
        connection
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|error| error_at(&path, "InitializeFailed", error))?;
        let initialized = (|| -> rusqlite::Result<()> {
            let tables: i64 = connection.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'", [], |row| row.get(0))?;
            if tables == 0 {
                if create_v2 {
                    crate::migration::create_v2_tables(&connection, &initial)?;
                } else {
                    connection.execute_batch("CREATE TABLE inspection_snapshot (slot INTEGER PRIMARY KEY CHECK(slot=1), storage_version INTEGER NOT NULL, revision INTEGER NOT NULL CHECK(revision>=0), payload BLOB NOT NULL)")?;
                    connection.execute("INSERT INTO inspection_snapshot(slot,storage_version,revision,payload) VALUES(1,?1,0,?2)", params![STORAGE_VERSION, initial])?;
                }
            }
            connection.execute_batch("COMMIT")
        })();
        if let Err(error) = initialized {
            let _ = connection.execute_batch("ROLLBACK");
            return Err(error_at(&path, "InitializeFailed", error));
        }
        let (detected_version, _, _) = read_raw_versioned(&connection, &path)?;
        if create_v2 && detected_version != crate::migration::STORAGE_VERSION_V2 {
            return Err(error_at(
                &path,
                "MigrationRequired",
                format!("数据库版本为 {detected_version}，需要先迁移至 v2"),
            ));
        }
        let store = Self {
            connection,
            path,
            storage_version: detected_version,
        };
        store.load(limits)?;
        Ok(store)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn storage_version(&self) -> i64 {
        self.storage_version
    }

    pub fn load(&self, limits: &OperationLimits) -> Result<CommittedSnapshot, StoreError> {
        let (revision, payload) = read_raw(&self.connection, &self.path)?;
        let snapshot = decode_snapshot(&payload, limits)
            .map_err(|error| error_at(&self.path, "CorruptPayload", error))?;
        Ok(CommittedSnapshot { revision, snapshot })
    }

    /// Drops the old transaction/connection before taking a new committed view.
    pub fn recover(&mut self, limits: &OperationLimits) -> Result<CommittedSnapshot, StoreError> {
        let placeholder = Connection::open_in_memory()
            .map_err(|error| error_at(&self.path, "RecoveryFailed", error))?;
        drop(std::mem::replace(&mut self.connection, placeholder));
        let replacement = Self::open(
            &self.path,
            &Snapshot {
                next_id: 1,
                records: Vec::new(),
            },
            limits,
        )?;
        let committed = replacement.load(limits)?;
        *self = replacement;
        Ok(committed)
    }

    /// The gate shares the caller's short control lock with cancellation and
    /// transitions to Committing before the physical COMMIT is issued.
    pub fn commit(
        &mut self,
        expected_revision: i64,
        candidate: &Snapshot,
        limits: &OperationLimits,
        gate: impl FnOnce() -> bool,
    ) -> CommitResult {
        self.commit_observed(expected_revision, candidate, limits, gate, |_| {})
    }

    pub fn commit_observed(
        &mut self,
        expected_revision: i64,
        candidate: &Snapshot,
        limits: &OperationLimits,
        gate: impl FnOnce() -> bool,
        observe: impl Fn(CommitPoint),
    ) -> CommitResult {
        let payload = match encode_snapshot(candidate, limits) {
            Ok(payload) => payload,
            Err(error) => return CommitResult::Failed(error_at(&self.path, "EncodeFailed", error)),
        };
        let next_revision = match expected_revision.checked_add(1) {
            Some(revision) if expected_revision >= 0 => revision,
            _ => {
                return CommitResult::Failed(error_at(
                    &self.path,
                    "RevisionExhausted",
                    "存储版本已耗尽",
                ))
            }
        };
        if let Err(error) = self.connection.execute_batch("BEGIN IMMEDIATE") {
            return CommitResult::Failed(error_at(&self.path, "BeginFailed", error));
        }
        observe(CommitPoint::Begun);
        let (original_version, original_rev, original_payload) =
            match read_raw_versioned(&self.connection, &self.path) {
                Ok(original) => original,
                Err(error) => return self.rollback_error(error),
            };
        if original_rev != expected_revision {
            if let Err(error) = self.connection.execute_batch("ROLLBACK") {
                return CommitResult::Unknown(error_at(&self.path, "RollbackUnknown", error));
            }
            return CommitResult::Conflict {
                actual_revision: original_rev,
            };
        }
        let update = if original_version == crate::migration::STORAGE_VERSION_V2 {
            let payload_sha = crate::migration::sha256_hex(&payload);
            self.connection.execute(
                "UPDATE inspection_snapshot SET revision=?1,payload=?2,payload_sha256=?3 WHERE slot=1 AND revision=?4",
                params![next_revision, payload, payload_sha, expected_revision],
            )
        } else {
            self.connection.execute(
                "UPDATE inspection_snapshot SET revision=?1,payload=?2 WHERE slot=1 AND revision=?3",
                params![next_revision, payload, expected_revision],
            )
        };
        match update {
            Ok(1) => {}
            Ok(_) => {
                return self.rollback_error(error_at(
                    &self.path,
                    "InvalidStorageShape",
                    "快照行缺失",
                ))
            }
            Err(error) => return self.rollback_error(error_at(&self.path, "WriteFailed", error)),
        }
        observe(CommitPoint::Updated);
        if !gate() {
            return match self.connection.execute_batch("ROLLBACK") {
                Ok(()) => CommitResult::Cancelled,
                Err(error) => CommitResult::Unknown(error_at(&self.path, "RollbackUnknown", error)),
            };
        }
        observe(CommitPoint::Committing);
        match self.connection.execute_batch("COMMIT") {
            Ok(()) => {
                observe(CommitPoint::Committed);
                CommitResult::Committed {
                    revision: next_revision,
                }
            }
            Err(error) => self.reconcile(
                (original_rev, original_payload),
                next_revision,
                payload,
                error,
            ),
        }
    }

    fn rollback_error(&self, error: StoreError) -> CommitResult {
        if self.connection.is_autocommit() || self.connection.execute_batch("ROLLBACK").is_ok() {
            CommitResult::Failed(error)
        } else {
            CommitResult::Unknown(error)
        }
    }

    fn reconcile(
        &self,
        original: (i64, Vec<u8>),
        revision: i64,
        payload: Vec<u8>,
        error: rusqlite::Error,
    ) -> CommitResult {
        let rolled_back =
            self.connection.is_autocommit() || self.connection.execute_batch("ROLLBACK").is_ok();
        let independent = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|connection| {
                connection.busy_timeout(Duration::from_millis(250))?;
                Ok(connection)
            })
            .map_err(|failure| error_at(&self.path, "ReconcileFailed", failure))
            .and_then(|connection| read_raw(&connection, &self.path));
        match independent {
            Ok((actual_rev, actual_payload))
                if actual_rev == revision && actual_payload == payload =>
            {
                CommitResult::Committed { revision }
            }
            Ok((actual_rev, actual_payload))
                if actual_rev == original.0 && actual_payload == original.1 && rolled_back =>
            {
                CommitResult::Failed(error_at(&self.path, "CommitFailed", error))
            }
            _ => CommitResult::Unknown(error_at(&self.path, "CommitUnknown", error)),
        }
    }
}

// DELETE/FULL is the supported storage mode. Opening an orphaned WAL can make
// SQLite discard a damaged tail and expose an older snapshot before quick_check.
// Preserve the sidecars for recovery before SQLite can open or checkpoint them.
pub(crate) fn reject_unexpected_wal(path: &Path) -> Result<(), StoreError> {
    let mut wal_name = path.as_os_str().to_os_string();
    wal_name.push("-wal");
    match std::fs::metadata(PathBuf::from(wal_name)) {
        Ok(metadata) if !metadata.is_file() => Err(error_at(
            path,
            "InspectWalFailed",
            "WAL路径不是普通文件，请保留数据库及相关文件并执行恢复核验",
        )),
        Ok(metadata) if metadata.len() > 0 => Err(error_at(
            path,
            "UnexpectedWal",
            "发现非空WAL文件，请保留数据库及相关文件并执行恢复核验",
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error_at(path, "InspectWalFailed", error)),
    }
}

fn read_raw(connection: &Connection, path: &Path) -> Result<(i64, Vec<u8>), StoreError> {
    let (_, revision, payload) = read_raw_versioned(connection, path)?;
    Ok((revision, payload))
}

fn read_raw_versioned(
    connection: &Connection,
    path: &Path,
) -> Result<(i64, i64, Vec<u8>), StoreError> {
    let count: i64 = connection
        .query_row("SELECT count(*) FROM inspection_snapshot", [], |row| {
            row.get(0)
        })
        .map_err(|error| error_at(path, "ReadFailed", error))?;
    if count != 1 {
        return Err(error_at(
            path,
            "InvalidStorageShape",
            "数据库需要且仅能有一行快照",
        ));
    }
    let payload_bytes: i64 = connection
        .query_row(
            "SELECT length(payload) FROM inspection_snapshot WHERE slot=1",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error_at(path, "ReadFailed", error))?;
    if payload_bytes < 0 || payload_bytes as u64 > crate::codec::MAX_IMPORT_BYTES as u64 {
        return Err(error_at(
            path,
            "PayloadLimitExceeded",
            "数据库快照超过16 MiB",
        ));
    }
    let row: Option<(i64, i64, Vec<u8>)> = connection
        .query_row(
            "SELECT storage_version,revision,payload FROM inspection_snapshot WHERE slot=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|error| error_at(path, "ReadFailed", error))?;
    let (version, revision, payload) =
        row.ok_or_else(|| error_at(path, "MissingSnapshot", "快照行缺失"))?;
    if version == crate::migration::STORAGE_VERSION_V2 {
        if !crate::migration::has_v2_schema(connection, path)? {
            return Err(error_at(
                path,
                "UnsupportedStorageVersion",
                "不支持此数据库版本",
            ));
        }
        let stored_sha: String = connection
            .query_row(
                "SELECT payload_sha256 FROM inspection_snapshot WHERE slot=1",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error_at(path, "ReadFailed", error))?;
        let actual_sha = crate::migration::sha256_hex(&payload);
        if stored_sha != actual_sha {
            return Err(error_at(
                path,
                "CorruptPayload",
                "v2 快照 SHA-256 校验和不匹配",
            ));
        }
    } else if version != STORAGE_VERSION {
        return Err(error_at(
            path,
            "UnsupportedStorageVersion",
            "不支持此数据库版本",
        ));
    }
    if revision < 0 {
        return Err(error_at(path, "InvalidRevision", "存储版本必须为非负i64"));
    }
    if payload.len() > crate::codec::MAX_IMPORT_BYTES {
        return Err(error_at(
            path,
            "PayloadLimitExceeded",
            "数据库快照超过16 MiB",
        ));
    }
    Ok((version, revision, payload))
}

fn error_at(path: &Path, code: &str, message: impl std::fmt::Display) -> StoreError {
    StoreError {
        code: code.into(),
        message: message.to_string(),
        path: path.to_owned(),
    }
}

#[cfg(test)]
#[path = "store_recovery_tests.rs"]
mod recovery_tests;
