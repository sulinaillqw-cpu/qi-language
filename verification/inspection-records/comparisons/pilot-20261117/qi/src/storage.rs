use std::{fs, path::Path};

use qi_inspection_core::{
    dto::{Command, Draft, Status},
    store::{CommitResult, Store},
    ApplyOutcome, Engine,
};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::{product_profile, snapshot_value, write_json, Result};

fn integer(connection: &Connection, pragma: &str) -> Result<i64> {
    Ok(connection.query_row(pragma, [], |row| row.get(0))?)
}

pub(crate) fn run(data: &Path, output: &Path) -> Result<()> {
    fs::create_dir(data)?;
    let database = data.join("inspection.sqlite");
    let limits = product_profile();
    let engine = Engine::new()?;
    let initial = engine.init(&limits)?.value;
    let command = Command::Add(Draft {
        title: "持久化核对 😀".into(),
        category: "设备".into(),
        status: Status::Open,
        notes: "第一行\r\n第二行".into(),
    });
    let candidate = match engine.apply(&initial, &command, &limits)?.value {
        ApplyOutcome::Accepted(candidate) => candidate,
        ApplyOutcome::Rejected(error) => {
            return Err(format!("storage candidate rejected: {error:?}").into())
        }
    };
    let mut store = Store::open(&database, initial.snapshot(), &limits)?;
    let before = store.load(&limits)?;
    let revision = match store.commit(before.revision, candidate.snapshot(), &limits, || true) {
        CommitResult::Committed { revision } => revision,
        other => return Err(format!("production Store commit failed: {other:?}").into()),
    };
    let committed = store.load(&limits)?;
    drop(store);
    let reopened = Store::open(&database, initial.snapshot(), &limits)?;
    let loaded = reopened.load(&limits)?;
    drop(reopened);

    // Store.connection is private. All SQL below observes a separate connection
    // after both production Store instances have been dropped.
    let diagnostic = Connection::open(&database)?;
    let sqlite_version: String =
        diagnostic.query_row("SELECT sqlite_version()", [], |row| row.get(0))?;
    let sqlite_source_id: String =
        diagnostic.query_row("SELECT sqlite_source_id()", [], |row| row.get(0))?;
    let mut statement = diagnostic.prepare("PRAGMA compile_options")?;
    let compile_options = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let journal_mode: String = diagnostic.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    let quick_check: String = diagnostic.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    let (storage_version, row_revision, payload): (i64, i64, Vec<u8>) = diagnostic.query_row(
        "SELECT storage_version,revision,payload FROM inspection_snapshot WHERE slot=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let payload_value: Value = serde_json::from_slice(&payload)?;
    let roundtrip = before.revision == 0
        && revision == 1
        && committed.revision == revision
        && loaded.revision == revision
        && loaded.snapshot == *candidate.snapshot()
        && committed.snapshot == *candidate.snapshot()
        && row_revision == revision
        && storage_version == 1
        && payload_value == snapshot_value(candidate.snapshot())
        && quick_check == "ok";
    let result = json!({
        "schema_version": 1, "implementation": "qi",
        "status": if roundtrip { "passed" } else { "failed" },
        "runtime": env!("PILOT_RUSTC_VERSION"),
        "provider": "rusqlite", "provider_version": "0.42.0", "bundled": true,
        "database_path": database,
        "sqlite_version": sqlite_version, "sqlite_source_id": sqlite_source_id,
        "compile_options": compile_options,
        "connection_scope": "independent diagnostic rusqlite connection after production Store close/reopen/load/close",
        "diagnostic_connection_settings_modified_by_adapter": false,
        "pragmas": {
            "journal_mode": journal_mode,
            "synchronous": integer(&diagnostic, "PRAGMA synchronous")?,
            "foreign_keys": integer(&diagnostic, "PRAGMA foreign_keys")?,
            "trusted_schema": integer(&diagnostic, "PRAGMA trusted_schema")?,
            "busy_timeout": integer(&diagnostic, "PRAGMA busy_timeout")?,
            "page_size": integer(&diagnostic, "PRAGMA page_size")?,
            "cache_size": integer(&diagnostic, "PRAGMA cache_size")?,
        },
        "production_store_source_configuration": {
            "observation_method": "source inspection; private production connection PRAGMAs are unavailable through public Store API",
            "source": "crates/qi_inspection_core/src/store.rs",
            "busy_timeout": { "milliseconds": 250, "line": 77 },
            "pragmas": { "journal_mode": "DELETE", "synchronous": "FULL", "foreign_keys": "ON", "trusted_schema": "OFF", "line": 79 },
        },
        "storage_version": storage_version, "initial_revision": before.revision,
        "committed_revision": committed.revision, "reopened_revision": loaded.revision,
        "initial_state": snapshot_value(initial.snapshot()),
        "candidate": snapshot_value(candidate.snapshot()),
        "reopened_state": snapshot_value(&loaded.snapshot),
        "payload": payload_value,
        "payload_utf8": String::from_utf8(payload)?,
        "quick_check": quick_check,
        "roundtrip_match": roundtrip,
    });
    write_json(output, &result)?;
    if !roundtrip {
        return Err("production Store roundtrip mismatch; actual results saved".into());
    }
    Ok(())
}
