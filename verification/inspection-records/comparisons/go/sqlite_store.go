package main

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"math"
	"net/url"
	"path/filepath"
	"strings"

	_ "modernc.org/sqlite"
)

type StoreError struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func (e *StoreError) Error() string             { return e.Code + ": " + e.Message }
func storageError(code string, err error) error { return &StoreError{code, err.Error()} }

type Stored struct {
	Revision int64    `json:"revision"`
	Snapshot Snapshot `json:"snapshot"`
	Payload  []byte   `json:"-"`
}

type Commit struct {
	Status   string `json:"status"`
	Revision int64  `json:"revision"`
	Code     string `json:"code,omitempty"`
	Message  string `json:"message,omitempty"`
}

type SQLiteStore struct {
	path string
	db   *sql.DB
	conn *sql.Conn
}

func openConnection(path string, readOnly bool) (*sql.DB, *sql.Conn, error) {
	abs, err := filepath.Abs(path)
	if err != nil {
		return nil, nil, err
	}
	uri := url.URL{Scheme: "file", Path: "/" + strings.TrimPrefix(filepath.ToSlash(abs), "/")}
	if readOnly {
		uri.RawQuery = "mode=ro"
	}
	db, err := sql.Open("sqlite", uri.String())
	if err != nil {
		return nil, nil, err
	}
	db.SetMaxOpenConns(1)
	conn, err := db.Conn(context.Background())
	if err == nil {
		_, err = conn.ExecContext(context.Background(), "PRAGMA busy_timeout=250")
	}
	if err != nil {
		if conn != nil {
			conn.Close()
		}
		db.Close()
		return nil, nil, err
	}
	return db, conn, nil
}

func (s *SQLiteStore) exec(query string, args ...any) (sql.Result, error) {
	return s.conn.ExecContext(context.Background(), query, args...)
}

func OpenStore(path string, initial Snapshot) (*SQLiteStore, error) {
	payload, err := json.Marshal(initial)
	if err != nil {
		return nil, err
	}
	value, err := ParseJSON(payload)
	if err == nil {
		_, err = Restore(value)
	}
	if err != nil {
		return nil, storageError("InvalidInitialSnapshot", err)
	}
	db, conn, err := openConnection(path, false)
	if err != nil {
		return nil, storageError("OpenFailed", err)
	}
	s := &SQLiteStore{path, db, conn}
	fail := func(err error) (*SQLiteStore, error) { s.Close(); return nil, err }
	for _, pragma := range []string{"PRAGMA journal_mode=DELETE", "PRAGMA synchronous=FULL", "PRAGMA foreign_keys=ON", "PRAGMA trusted_schema=OFF"} {
		if _, err = s.exec(pragma); err != nil {
			return fail(storageError("ConfigureFailed", err))
		}
	}
	var check string
	if err = conn.QueryRowContext(context.Background(), "PRAGMA quick_check").Scan(&check); err != nil || check != "ok" {
		return fail(&StoreError{"CorruptStorage", fmt.Sprint(check, " ", err)})
	}
	if _, err = s.exec("BEGIN IMMEDIATE"); err != nil {
		return fail(storageError("InitializeFailed", err))
	}
	var count int
	err = conn.QueryRowContext(context.Background(), "SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'").Scan(&count)
	if err == nil && count == 0 {
		_, err = s.exec("CREATE TABLE inspection_snapshot (slot INTEGER PRIMARY KEY CHECK(slot=1), storage_version INTEGER NOT NULL, revision INTEGER NOT NULL CHECK(revision>=0), payload BLOB NOT NULL)")
		if err == nil {
			_, err = s.exec("INSERT INTO inspection_snapshot VALUES(1,1,0,?)", payload)
		}
	}
	if err == nil {
		_, err = s.exec("COMMIT")
	}
	if err != nil {
		s.exec("ROLLBACK")
		return fail(storageError("InitializeFailed", err))
	}
	if _, err = s.Load(); err != nil {
		return fail(err)
	}
	return s, nil
}

func (s *SQLiteStore) Close() { s.conn.Close(); s.db.Close() }

func readStored(conn *sql.Conn) (Stored, error) {
	ctx := context.Background()
	var count, length int64
	if err := conn.QueryRowContext(ctx, "SELECT count(*) FROM inspection_snapshot").Scan(&count); err != nil {
		return Stored{}, storageError("ReadFailed", err)
	}
	if count != 1 {
		return Stored{}, &StoreError{"InvalidStorageShape", "expected one snapshot row"}
	}
	if err := conn.QueryRowContext(ctx, "SELECT length(payload) FROM inspection_snapshot WHERE slot=1").Scan(&length); err != nil {
		return Stored{}, storageError("ReadFailed", err)
	}
	if length < 0 || length > maxImportBytes {
		return Stored{}, &StoreError{"PayloadLimitExceeded", "payload exceeds 16 MiB"}
	}
	var version, revision int64
	var payload []byte
	if err := conn.QueryRowContext(ctx, "SELECT storage_version,revision,payload FROM inspection_snapshot WHERE slot=1").Scan(&version, &revision, &payload); err != nil {
		return Stored{}, storageError("ReadFailed", err)
	}
	if version != 1 {
		return Stored{}, &StoreError{"UnsupportedStorageVersion", "expected storage_version 1"}
	}
	if revision < 0 {
		return Stored{}, &StoreError{"InvalidRevision", "negative revision"}
	}
	value, err := ParseJSON(payload)
	var snapshot Snapshot
	if err == nil {
		snapshot, err = Restore(value)
	}
	if err != nil {
		return Stored{}, storageError("CorruptPayload", err)
	}
	return Stored{revision, snapshot, payload}, nil
}

func (s *SQLiteStore) Load() (Stored, error) { return readStored(s.conn) }

func IndependentRead(path string) (Stored, error) {
	db, conn, err := openConnection(path, true)
	if err != nil {
		return Stored{}, storageError("ReadFailed", err)
	}
	defer db.Close()
	defer conn.Close()
	return readStored(conn)
}

func sameStored(a, b Stored) bool {
	return a.Revision == b.Revision && bytes.Equal(a.Payload, b.Payload)
}

func (s *SQLiteStore) Commit(expected int64, candidate Snapshot) Commit {
	failure := func(code string, err error) Commit { return Commit{Status: "failed", Code: code, Message: err.Error()} }
	if expected < 0 || expected == math.MaxInt64 {
		return failure("RevisionExhausted", fmt.Errorf("revision cannot increment"))
	}
	payload, err := json.Marshal(candidate)
	if err != nil {
		return failure("EncodeFailed", err)
	}
	value, err := ParseJSON(payload)
	if err == nil {
		_, err = Restore(value)
	}
	if err != nil {
		return failure("EncodeFailed", err)
	}
	if _, err = s.exec("BEGIN IMMEDIATE"); err != nil {
		return failure("BeginFailed", err)
	}
	rollback := func(code string, err error) Commit {
		if _, undo := s.exec("ROLLBACK"); undo != nil {
			return Commit{Status: "unknown", Code: "RollbackUnknown", Message: undo.Error()}
		}
		return failure(code, err)
	}
	original, err := s.Load()
	if err != nil {
		return rollback("ReadFailed", err)
	}
	if original.Revision != expected {
		if _, err = s.exec("ROLLBACK"); err != nil {
			return Commit{Status: "unknown", Code: "RollbackUnknown", Message: err.Error()}
		}
		return Commit{Status: "conflict", Revision: original.Revision}
	}
	update, err := s.exec("UPDATE inspection_snapshot SET revision=?,payload=? WHERE slot=1 AND revision=?", expected+1, payload, expected)
	if err != nil {
		return rollback("WriteFailed", err)
	}
	rows, err := update.RowsAffected()
	if err != nil || rows != 1 {
		return rollback("InvalidStorageShape", fmt.Errorf("updated rows %d: %v", rows, err))
	}
	if _, err = s.exec("COMMIT"); err == nil {
		return Commit{Status: "committed", Revision: expected + 1}
	}
	_, undo := s.exec("ROLLBACK")
	actual, readErr := IndependentRead(s.path)
	if readErr == nil && actual.Revision == expected+1 && bytes.Equal(actual.Payload, payload) {
		return Commit{Status: "committed", Revision: expected + 1}
	}
	if readErr == nil && undo == nil && sameStored(actual, original) {
		return failure("CommitFailed", err)
	}
	return Commit{Status: "unknown", Code: "CommitUnknown", Message: fmt.Sprint(err, "; rollback=", undo, "; independent=", readErr)}
}
