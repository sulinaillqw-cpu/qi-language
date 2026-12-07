//! Safe, transactional SQLite schema migration (v1 -> v2) with cold backup,
//! Qi business validation, SHA-256 payload integrity checks, and atomic rollback.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::{
    codec::{decode_snapshot, MAX_IMPORT_BYTES},
    engine::Engine,
    limits::OperationLimits,
    store::{reject_unexpected_wal, CommittedSnapshot, Store, StoreError, STORAGE_VERSION},
};

pub const STORAGE_VERSION_V2: i64 = 2;
static BACKUP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MigrationReport {
    pub from_version: i64,
    pub to_version: i64,
    pub revision: i64,
    pub record_count: usize,
    pub payload_sha256: String,
    pub backup_path: PathBuf,
    pub backup_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MigrationAuditRow {
    pub from_version: i64,
    pub to_version: i64,
    pub migrated_at_ms: i64,
    pub revision: i64,
    pub payload_sha256: String,
    pub backup_file: String,
}

fn error_at(path: &Path, code: &str, message: impl std::fmt::Display) -> StoreError {
    StoreError {
        code: code.into(),
        message: message.to_string(),
        path: path.to_owned(),
    }
}

/// Pure safe Rust FIPS 180-4 SHA-256 digest returning lowercase hex.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for block in padded.chunks_exact(64) {
        let mut w = [0_u32; 64];
        for i in 0..16 {
            let off = i * 4;
            w[i] = u32::from_be_bytes([block[off], block[off + 1], block[off + 2], block[off + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write as _;
        let _ = write!(out, "{word:08x}");
    }
    out
}

pub(crate) fn has_v2_schema(connection: &Connection, path: &Path) -> Result<bool, StoreError> {
    let mut stmt = connection
        .prepare("PRAGMA table_info(inspection_snapshot)")
        .map_err(|e| error_at(path, "ReadFailed", e))?;
    let cols: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| error_at(path, "ReadFailed", e))?
        .collect::<Result<_, _>>()
        .map_err(|e| error_at(path, "ReadFailed", e))?;
    let has_sha_col = cols.iter().any(|c| c == "payload_sha256");
    if !has_sha_col {
        return Ok(false);
    }
    let mig_table: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='schema_migrations'",
            [],
            |row| row.get(0),
        )
        .map_err(|e| error_at(path, "ReadFailed", e))?;
    Ok(mig_table == 1)
}

pub(crate) fn create_v2_tables(
    connection: &Connection,
    initial_payload: &[u8],
) -> rusqlite::Result<()> {
    let sha = sha256_hex(initial_payload);
    connection.execute_batch(
        "CREATE TABLE inspection_snapshot (
            slot INTEGER PRIMARY KEY CHECK(slot=1),
            storage_version INTEGER NOT NULL,
            revision INTEGER NOT NULL CHECK(revision>=0),
            payload BLOB NOT NULL,
            payload_sha256 TEXT NOT NULL
        );
        CREATE TABLE schema_migrations (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            from_version INTEGER NOT NULL,
            to_version INTEGER NOT NULL,
            migrated_at_ms INTEGER NOT NULL,
            revision INTEGER NOT NULL,
            payload_sha256 TEXT NOT NULL,
            backup_file TEXT NOT NULL
        );",
    )?;
    connection.execute(
        "INSERT INTO inspection_snapshot(slot,storage_version,revision,payload,payload_sha256) VALUES(1,?1,0,?2,?3)",
        params![STORAGE_VERSION_V2, initial_payload, sha],
    )?;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    connection.execute(
        "INSERT INTO schema_migrations(from_version,to_version,migrated_at_ms,revision,payload_sha256,backup_file) VALUES(0,?1,?2,0,?3,'')",
        params![STORAGE_VERSION_V2, now_ms, sha],
    )?;
    Ok(())
}

fn configure_connection(connection: &Connection, path: &Path) -> Result<(), StoreError> {
    connection
        .busy_timeout(Duration::from_millis(250))
        .map_err(|e| error_at(path, "ConfigureFailed", e))?;
    connection
        .execute_batch(
            "PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;",
        )
        .map_err(|e| error_at(path, "ConfigureFailed", e))?;
    let check: String = connection
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|e| error_at(path, "CorruptStorage", e))?;
    if check != "ok" {
        return Err(error_at(path, "CorruptStorage", check));
    }
    Ok(())
}

/// Migrates a verified v1 inspection SQLite database to v2 with a verified cold
/// backup, Qi business validation, SHA-256 integrity column, and audit row.
pub fn migrate_v1_to_v2(
    path: impl AsRef<Path>,
    limits: &OperationLimits,
) -> Result<MigrationReport, StoreError> {
    migrate_v1_to_v2_observed(path, limits, |_| Ok(()))
}

/// Same as `migrate_v1_to_v2`, with a pre-commit hook for deterministic fault
/// injection and atomic rollback verification.
pub fn migrate_v1_to_v2_observed(
    path: impl AsRef<Path>,
    limits: &OperationLimits,
    before_commit: impl FnOnce(&Connection) -> Result<(), StoreError>,
) -> Result<MigrationReport, StoreError> {
    let path = path.as_ref().to_path_buf();
    reject_unexpected_wal(&path)?;
    if !path.is_file() {
        return Err(error_at(&path, "MissingDatabase", "待迁移数据库不存在"));
    }

    // 1. Inspect v1 state and validate with Qi business rules before touching disk.
    let (revision, payload, record_count) = {
        let connection =
            Connection::open(&path).map_err(|e| error_at(&path, "OpenFailed", e))?;
        configure_connection(&connection, &path)?;
        let row: Option<(i64, i64, Vec<u8>)> = connection
            .query_row(
                "SELECT storage_version,revision,payload FROM inspection_snapshot WHERE slot=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| error_at(&path, "ReadFailed", e))?;
        let (version, revision, payload) =
            row.ok_or_else(|| error_at(&path, "MissingSnapshot", "快照行缺失"))?;
        if version == STORAGE_VERSION_V2 && has_v2_schema(&connection, &path)? {
            return Err(error_at(
                &path,
                "AlreadyMigrated",
                "数据库已经是 storage_version=2",
            ));
        }
        if version != STORAGE_VERSION {
            return Err(error_at(
                &path,
                "UnsupportedStorageVersion",
                format!("仅支持从版本 {STORAGE_VERSION} 迁移，当前为 {version}"),
            ));
        }
        if payload.len() > MAX_IMPORT_BYTES {
            return Err(error_at(&path, "PayloadLimitExceeded", "数据库快照超过16 MiB"));
        }
        let snapshot = decode_snapshot(&payload, limits)
            .map_err(|e| error_at(&path, "CorruptPayload", e))?;
        let engine = Engine::new().map_err(|e| error_at(&path, "BusinessEngineFailed", e))?;
        let validation = engine
            .validate_snapshot(&snapshot, limits)
            .map_err(|e| error_at(&path, "BusinessValidationFailed", e))?;
        if let Err(business_error) = validation.value {
            return Err(error_at(
                &path,
                "InvalidBusinessState",
                format!("{}: {}", business_error.code, business_error.message),
            ));
        }
        (revision, payload, snapshot.records.len())
    };

    // 2. Create durable, SHA-256 verified cold backup before mutating the database.
    let original_bytes = fs::read(&path).map_err(|e| error_at(&path, "BackupReadFailed", e))?;
    let backup_sha256 = sha256_hex(&original_bytes);
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("inspection.db");
    let backup_name = format!("{file_name}.v1-rev{revision}-{now_ms}-{seq}.bak");
    let backup_path = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(&backup_name);
    {
        let mut bak = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup_path)
            .map_err(|e| error_at(&backup_path, "BackupCreateFailed", e))?;
        bak.write_all(&original_bytes)
            .and_then(|_| bak.sync_all())
            .map_err(|e| error_at(&backup_path, "BackupWriteFailed", e))?;
    }
    let verify_backup = fs::read(&backup_path).map_err(|e| error_at(&backup_path, "BackupVerifyFailed", e))?;
    if sha256_hex(&verify_backup) != backup_sha256 {
        return Err(error_at(&backup_path, "BackupChecksumMismatch", "冷备份校验和不匹配"));
    }

    // 3. Upgrade schema atomically inside BEGIN IMMEDIATE; rollback on any error.
    let payload_sha256 = sha256_hex(&payload);
    let connection = Connection::open(&path).map_err(|e| error_at(&path, "OpenFailed", e))?;
    configure_connection(&connection, &path)?;
    connection
        .execute_batch("BEGIN IMMEDIATE")
        .map_err(|e| error_at(&path, "MigrationBeginFailed", e))?;

    let upgraded: Result<(), StoreError> = (|| {
        let (cur_ver, cur_rev, cur_payload): (i64, i64, Vec<u8>) = connection
            .query_row(
                "SELECT storage_version,revision,payload FROM inspection_snapshot WHERE slot=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .map_err(|e| error_at(&path, "MigrationReadFailed", e))?;
        if cur_ver != STORAGE_VERSION || cur_rev != revision || cur_payload != payload {
            return Err(error_at(
                &path,
                "MigrationConflict",
                "迁移期间源数据库已发生变化",
            ));
        }
        connection
            .execute_batch(
                "ALTER TABLE inspection_snapshot ADD COLUMN payload_sha256 TEXT NOT NULL DEFAULT '';
                 CREATE TABLE schema_migrations (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    from_version INTEGER NOT NULL,
                    to_version INTEGER NOT NULL,
                    migrated_at_ms INTEGER NOT NULL,
                    revision INTEGER NOT NULL,
                    payload_sha256 TEXT NOT NULL,
                    backup_file TEXT NOT NULL
                 );",
            )
            .map_err(|e| error_at(&path, "MigrationSchemaFailed", e))?;
        let updated = connection
            .execute(
                "UPDATE inspection_snapshot SET storage_version=?1, payload_sha256=?2 WHERE slot=1 AND storage_version=?3 AND revision=?4",
                params![STORAGE_VERSION_V2, payload_sha256, STORAGE_VERSION, revision],
            )
            .map_err(|e| error_at(&path, "MigrationUpdateFailed", e))?;
        if updated != 1 {
            return Err(error_at(&path, "MigrationUpdateFailed", "未能更新唯一快照行"));
        }
        connection
            .execute(
                "INSERT INTO schema_migrations(from_version,to_version,migrated_at_ms,revision,payload_sha256,backup_file) VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    STORAGE_VERSION,
                    STORAGE_VERSION_V2,
                    now_ms,
                    revision,
                    payload_sha256,
                    backup_name,
                ],
            )
            .map_err(|e| error_at(&path, "MigrationAuditFailed", e))?;
        before_commit(&connection)?;
        connection
            .execute_batch("COMMIT")
            .map_err(|e| error_at(&path, "MigrationCommitFailed", e))?;
        Ok(())
    })();

    if let Err(err) = upgraded {
        let _ = connection.execute_batch("ROLLBACK");
        return Err(err);
    }

    // 4. Post-migration integrity check and v2 reload.
    let check: String = connection
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|e| error_at(&path, "PostMigrationCheckFailed", e))?;
    if check != "ok" {
        return Err(error_at(&path, "PostMigrationCheckFailed", check));
    }
    drop(connection);
    let reopened = Store::open_v2(
        &path,
        &crate::dto::Snapshot {
            next_id: 1,
            records: Vec::new(),
        },
        limits,
    )?;
    let loaded = reopened.load(limits)?;
    if loaded.revision != revision || loaded.snapshot.records.len() != record_count {
        return Err(error_at(
            &path,
            "PostMigrationMismatch",
            "迁移后重读快照与迁移前不一致",
        ));
    }

    Ok(MigrationReport {
        from_version: STORAGE_VERSION,
        to_version: STORAGE_VERSION_V2,
        revision,
        record_count,
        payload_sha256,
        backup_path,
        backup_sha256,
    })
}

/// Reads recorded migration audit rows from a v2 database.
pub fn read_migration_history(path: impl AsRef<Path>) -> Result<Vec<MigrationAuditRow>, StoreError> {
    let path = path.as_ref();
    let connection = Connection::open(path).map_err(|e| error_at(path, "OpenFailed", e))?;
    configure_connection(&connection, path)?;
    if !has_v2_schema(&connection, path)? {
        return Err(error_at(path, "NotMigrated", "数据库尚未升级到 v2"));
    }
    let mut stmt = connection
        .prepare("SELECT from_version,to_version,migrated_at_ms,revision,payload_sha256,backup_file FROM schema_migrations ORDER BY id ASC")
        .map_err(|e| error_at(path, "ReadFailed", e))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(MigrationAuditRow {
                from_version: row.get(0)?,
                to_version: row.get(1)?,
                migrated_at_ms: row.get(2)?,
                revision: row.get(3)?,
                payload_sha256: row.get(4)?,
                backup_file: row.get(5)?,
            })
        })
        .map_err(|e| error_at(path, "ReadFailed", e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| error_at(path, "ReadFailed", e))?;
    Ok(rows)
}

/// Restores a database atomically from a verified v1 cold backup.
pub fn rollback_to_backup(
    db_path: impl AsRef<Path>,
    backup_path: impl AsRef<Path>,
    expected_backup_sha256: &str,
    limits: &OperationLimits,
) -> Result<CommittedSnapshot, StoreError> {
    let db_path = db_path.as_ref();
    let backup_path = backup_path.as_ref();
    let bytes = fs::read(backup_path).map_err(|e| error_at(backup_path, "BackupReadFailed", e))?;
    let actual_sha = sha256_hex(&bytes);
    if actual_sha != expected_backup_sha256 {
        return Err(error_at(
            backup_path,
            "BackupChecksumMismatch",
            format!("期望 {expected_backup_sha256}，实际 {actual_sha}"),
        ));
    }
    // Validate backup SQLite integrity in place before replacing live database.
    {
        let conn = Connection::open(backup_path)
            .map_err(|e| error_at(backup_path, "BackupOpenFailed", e))?;
        configure_connection(&conn, backup_path)?;
    }
    let parent = db_path.parent().unwrap_or_else(|| Path::new("."));
    let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
    let stage = parent.join(format!(".qi-rollback-{}-{seq}.tmp", std::process::id()));
    {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&stage)
            .map_err(|e| error_at(&stage, "RollbackStageFailed", e))?;
        f.write_all(&bytes)
            .and_then(|_| f.sync_all())
            .map_err(|e| error_at(&stage, "RollbackWriteFailed", e))?;
    }
    if let Err(err) = fs::rename(&stage, db_path) {
        let _ = fs::remove_file(&stage);
        return Err(error_at(db_path, "RollbackReplaceFailed", err));
    }
    let restored = Store::open(
        db_path,
        &crate::dto::Snapshot {
            next_id: 1,
            records: Vec::new(),
        },
        limits,
    )?;
    restored.load(limits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
