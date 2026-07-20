//! SQLite storage with bounded database size and parameterized queries.

use chrono::{DateTime, NaiveDate, Utc};
use flakeharbor_core::{RunMetadata, TestResult, TestStatus};
use rusqlite::{Connection, params};
use std::path::Path;
use thiserror::Error;

pub const MAX_DATABASE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("database would exceed the {limit}-byte safety limit: {path}")]
    TooLarge { path: String, limit: u64 },
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error("invalid stored timestamp: {0}")]
    Timestamp(String),
}

#[derive(Debug, Clone, Default)]
pub struct Filters {
    pub minimum_runs: usize,
    pub branch: Option<String>,
    pub suite: Option<String>,
    pub test_substring: Option<String>,
    pub since: Option<NaiveDate>,
}

pub struct Database {
    connection: Connection,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Ok(metadata) = std::fs::metadata(path)
            && metadata.len() > MAX_DATABASE_BYTES
        {
            return Err(StorageError::TooLarge {
                path: path.display().to_string(),
                limit: MAX_DATABASE_BYTES,
            });
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        }
        let connection = Connection::open(path)?;
        connection.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA max_page_count = 131072;
            CREATE TABLE IF NOT EXISTS runs (id INTEGER PRIMARY KEY, identifier TEXT NOT NULL UNIQUE, branch TEXT, commit_sha TEXT, recorded_at TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS test_results (id INTEGER PRIMARY KEY, run_id INTEGER NOT NULL REFERENCES runs(id), suite_name TEXT NOT NULL, test_name TEXT NOT NULL, source_file TEXT, status TEXT NOT NULL CHECK(status IN ('passed','failed','skipped','errored')), duration_seconds REAL NOT NULL CHECK(duration_seconds >= 0), failure_message TEXT, failure_type TEXT);
            CREATE INDEX IF NOT EXISTS idx_results_identity ON test_results(suite_name, test_name, source_file, run_id);
            CREATE INDEX IF NOT EXISTS idx_runs_branch_time ON runs(branch, recorded_at);")?;
        Ok(Self { connection })
    }

    pub fn ingest(&mut self, results: &[TestResult]) -> Result<usize, StorageError> {
        let tx = self.connection.transaction()?;
        for result in results {
            tx.execute("INSERT INTO runs(identifier, branch, commit_sha, recorded_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(identifier) DO UPDATE SET branch=excluded.branch, commit_sha=excluded.commit_sha, recorded_at=excluded.recorded_at", params![result.run.run_identifier, result.run.branch, result.run.commit, result.run.recorded_at.to_rfc3339()])?;
            let run_id: i64 = tx.query_row(
                "SELECT id FROM runs WHERE identifier = ?1",
                [&result.run.run_identifier],
                |row| row.get(0),
            )?;
            tx.execute("INSERT INTO test_results(run_id, suite_name, test_name, source_file, status, duration_seconds, failure_message, failure_type) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)", params![run_id, result.suite_name, result.test_name, result.source_file, status_text(result.result), result.duration_seconds, result.failure_message, result.failure_type])?;
        }
        tx.commit()?;
        Ok(results.len())
    }

    pub fn results(&self, filters: &Filters) -> Result<Vec<TestResult>, StorageError> {
        let mut statement = self.connection.prepare("SELECT tr.suite_name, tr.test_name, tr.source_file, r.identifier, r.branch, r.commit_sha, r.recorded_at, tr.status, tr.duration_seconds, tr.failure_message, tr.failure_type FROM test_results tr JOIN runs r ON r.id=tr.run_id WHERE (?1 IS NULL OR r.branch = ?1) AND (?2 IS NULL OR tr.suite_name = ?2) AND (?3 IS NULL OR tr.test_name LIKE '%' || ?3 || '%') AND (?4 IS NULL OR r.recorded_at >= ?4) ORDER BY r.recorded_at, tr.id")?;
        let since = filters.since.map(|date| format!("{date}T00:00:00+00:00"));
        let rows = statement.query_map(
            params![filters.branch, filters.suite, filters.test_substring, since],
            |row| {
                let timestamp: String = row.get(6)?;
                let recorded_at = DateTime::parse_from_rfc3339(&timestamp)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?
                    .with_timezone(&Utc);
                Ok(TestResult {
                    suite_name: row.get(0)?,
                    test_name: row.get(1)?,
                    source_file: row.get(2)?,
                    run: RunMetadata {
                        run_identifier: row.get(3)?,
                        branch: row.get(4)?,
                        commit: row.get(5)?,
                        recorded_at,
                    },
                    result: parse_status(&row.get::<_, String>(7)?)?,
                    duration_seconds: row.get(8)?,
                    failure_message: row.get(9)?,
                    failure_type: row.get(10)?,
                })
            },
        )?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    }

    pub fn result_count(&self) -> Result<usize, StorageError> {
        self.connection
            .query_row("SELECT COUNT(*) FROM test_results", [], |row| row.get(0))
            .map_err(Into::into)
    }
}

fn status_text(status: TestStatus) -> &'static str {
    match status {
        TestStatus::Passed => "passed",
        TestStatus::Failed => "failed",
        TestStatus::Skipped => "skipped",
        TestStatus::Errored => "errored",
    }
}
fn parse_status(value: &str) -> rusqlite::Result<TestStatus> {
    match value {
        "passed" => Ok(TestStatus::Passed),
        "failed" => Ok(TestStatus::Failed),
        "skipped" => Ok(TestStatus::Skipped),
        "errored" => Ok(TestStatus::Errored),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn stores_and_filters_results() {
        let dir = tempdir().unwrap();
        let mut db = Database::open(&dir.path().join("db.sqlite")).unwrap();
        db.ingest(&[TestResult {
            suite_name: "suite".into(),
            test_name: "test".into(),
            source_file: None,
            run: RunMetadata {
                run_identifier: "r1".into(),
                branch: Some("main".into()),
                commit: None,
                recorded_at: Utc::now(),
            },
            result: TestStatus::Passed,
            duration_seconds: 1.0,
            failure_message: None,
            failure_type: None,
        }])
        .unwrap();
        assert_eq!(
            db.results(&Filters {
                branch: Some("main".into()),
                ..Default::default()
            })
            .unwrap()
            .len(),
            1
        );
    }
}
