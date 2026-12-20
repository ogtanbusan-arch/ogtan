//! SQLite-backed task queue.
//!
//! State machine (worker-contract §3):
//! `queued → running → succeeded | failed`, `running → deferred → queued`,
//! `queued | running | deferred → cancelled`. After a crash, [`Queue::requeue_running`]
//! returns interrupted `running` tasks to `queued`; the idempotency key prevents
//! duplicate work.
//!
//! Time is passed in by the caller (`now`, unix seconds) so behaviour is deterministic.

use std::fmt;
use std::path::Path;

use ogtan_core::{ErrorCode, Status, Task};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

#[derive(Debug)]
pub enum QueueError {
    Db(rusqlite::Error),
    Json(serde_json::Error),
    /// The task was not in the state the operation requires.
    InvalidTransition {
        id: String,
        expected: Status,
        found: Option<Status>,
    },
    Corrupt(String),
}

impl fmt::Display for QueueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Db(e) => write!(f, "database error: {e}"),
            Self::Json(e) => write!(f, "json error: {e}"),
            Self::InvalidTransition {
                id,
                expected,
                found,
            } => write!(
                f,
                "task {id}: expected status {}, found {}",
                expected.as_str(),
                found.map_or("missing", Status::as_str)
            ),
            Self::Corrupt(m) => write!(f, "corrupt queue data: {m}"),
        }
    }
}

impl std::error::Error for QueueError {}

impl From<rusqlite::Error> for QueueError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e)
    }
}

impl From<serde_json::Error> for QueueError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

pub type Result<T> = std::result::Result<T, QueueError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Enqueued {
    /// A new task was stored.
    Created { id: String },
    /// A task with the same idempotency key already exists; nothing was stored.
    Existing { id: String, status: Status },
}

pub struct Queue {
    conn: Connection,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS tasks (
    id              TEXT PRIMARY KEY,
    idempotency_key TEXT NOT NULL UNIQUE,
    grade           TEXT NOT NULL,
    task_json       TEXT NOT NULL,
    status          TEXT NOT NULL,
    attempts        INTEGER NOT NULL DEFAULT 0,
    result_json     TEXT,
    error_code      TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_tasks_claim ON tasks (status, grade DESC, created_at);
";

fn code_str(code: ErrorCode) -> Result<String> {
    match serde_json::to_value(code)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(QueueError::Corrupt(format!(
            "error code serialized as {other}"
        ))),
    }
}

impl Queue {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        // WAL lets other processes read status while a worker writes.
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// Store a task unless one with the same idempotency key exists.
    pub fn enqueue(&mut self, task: &Task, now: i64) -> Result<Enqueued> {
        let json = serde_json::to_string(task)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let inserted = tx.execute(
            "INSERT INTO tasks (id, idempotency_key, grade, task_json, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'queued', ?5, ?5)
             ON CONFLICT(idempotency_key) DO NOTHING",
            params![task.id, task.idempotency_key, task.grade.as_str(), json, now],
        )?;
        let outcome = if inserted == 1 {
            Enqueued::Created {
                id: task.id.clone(),
            }
        } else {
            let (id, status): (String, String) = tx.query_row(
                "SELECT id, status FROM tasks WHERE idempotency_key = ?1",
                params![task.idempotency_key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let status = Status::parse(&status)
                .ok_or_else(|| QueueError::Corrupt(format!("unknown status {status}")))?;
            Enqueued::Existing { id, status }
        };
        tx.commit()?;
        Ok(outcome)
    }

    /// Take the next queued task (highest grade first, then oldest) and mark it running.
    pub fn claim_next(&mut self, now: i64) -> Result<Option<Task>> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row: Option<(String, String)> = tx
            .query_row(
                "SELECT id, task_json FROM tasks WHERE status = 'queued'
                 ORDER BY grade DESC, created_at ASC, rowid ASC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((id, json)) = row else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE tasks SET status = 'running', attempts = attempts + 1, updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        tx.commit()?;
        Ok(Some(serde_json::from_str(&json)?))
    }

    /// `running → succeeded`, storing the result JSON.
    pub fn complete(&mut self, id: &str, result_json: &str, now: i64) -> Result<()> {
        self.transition(
            id,
            Status::Running,
            "UPDATE tasks SET status = 'succeeded', result_json = ?2, updated_at = ?3
             WHERE id = ?1 AND status = 'running'",
            params![id, result_json, now],
        )
    }

    /// `running → failed`.
    pub fn fail(&mut self, id: &str, code: ErrorCode, now: i64) -> Result<()> {
        let code = code_str(code)?;
        self.transition(
            id,
            Status::Running,
            "UPDATE tasks SET status = 'failed', error_code = ?2, updated_at = ?3
             WHERE id = ?1 AND status = 'running'",
            params![id, code, now],
        )
    }

    /// `running → deferred` (resource mode or budget); keeps the reason.
    pub fn defer(&mut self, id: &str, reason: ErrorCode, now: i64) -> Result<()> {
        let reason = code_str(reason)?;
        self.transition(
            id,
            Status::Running,
            "UPDATE tasks SET status = 'deferred', error_code = ?2, updated_at = ?3
             WHERE id = ?1 AND status = 'running'",
            params![id, reason, now],
        )
    }

    /// Move every deferred task back to `queued` (e.g. LLM is available again).
    pub fn release_deferred(&mut self, now: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE tasks SET status = 'queued', error_code = NULL, updated_at = ?1
             WHERE status = 'deferred'",
            params![now],
        )?)
    }

    /// Crash recovery: tasks left `running` go back to `queued`.
    pub fn requeue_running(&mut self, now: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE tasks SET status = 'queued', updated_at = ?1 WHERE status = 'running'",
            params![now],
        )?)
    }

    /// Cancel a task that has not finished. Returns false if it was already final or unknown.
    pub fn cancel(&mut self, id: &str, now: i64) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE tasks SET status = 'cancelled', updated_at = ?2
             WHERE id = ?1 AND status IN ('queued', 'running', 'deferred')",
            params![id, now],
        )?;
        Ok(n == 1)
    }

    pub fn status(&self, id: &str) -> Result<Option<Status>> {
        let s: Option<String> = self
            .conn
            .query_row("SELECT status FROM tasks WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        s.map(|s| {
            Status::parse(&s).ok_or_else(|| QueueError::Corrupt(format!("unknown status {s}")))
        })
        .transpose()
    }

    pub fn attempts(&self, id: &str) -> Result<Option<u32>> {
        Ok(self
            .conn
            .query_row(
                "SELECT attempts FROM tasks WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn result_json(&self, id: &str) -> Result<Option<String>> {
        let v: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT result_json FROM tasks WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.flatten())
    }

    pub fn error_code(&self, id: &str) -> Result<Option<String>> {
        let v: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT error_code FROM tasks WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.flatten())
    }

    /// Number of tasks in the given status.
    pub fn count(&self, status: Status) -> Result<u64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM tasks WHERE status = ?1",
            params![status.as_str()],
            |r| r.get(0),
        )?)
    }

    fn transition(
        &mut self,
        id: &str,
        expected: Status,
        sql: &str,
        args: impl rusqlite::Params,
    ) -> Result<()> {
        let changed = self.conn.execute(sql, args)?;
        if changed == 1 {
            Ok(())
        } else {
            Err(QueueError::InvalidTransition {
                id: id.to_owned(),
                expected,
                found: self.status(id)?,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ogtan_core::{Constraints, Grade, Sensitivity, TaskType};

    fn task(id: &str, key: &str, grade: Grade) -> Task {
        Task {
            id: id.into(),
            task_type: TaskType::Summarize,
            grade,
            sensitivity: Sensitivity::S0,
            route_hint: None,
            input: serde_json::json!({"text": "x"}),
            constraints: Constraints::default(),
            idempotency_key: key.into(),
        }
    }

    fn q() -> Queue {
        Queue::open_in_memory().unwrap()
    }

    #[test]
    fn enqueue_is_idempotent_by_key() {
        let mut q = q();
        assert_eq!(
            q.enqueue(&task("a", "k1", Grade::T1), 1).unwrap(),
            Enqueued::Created { id: "a".into() }
        );
        let again = q.enqueue(&task("b", "k1", Grade::T1), 2).unwrap();
        assert_eq!(
            again,
            Enqueued::Existing {
                id: "a".into(),
                status: Status::Queued
            }
        );
        assert_eq!(q.count(Status::Queued).unwrap(), 1);
    }

    #[test]
    fn claim_prefers_higher_grade_then_oldest() {
        let mut q = q();
        q.enqueue(&task("old-t1", "k1", Grade::T1), 1).unwrap();
        q.enqueue(&task("new-t1", "k2", Grade::T1), 2).unwrap();
        q.enqueue(&task("t2", "k3", Grade::T2), 3).unwrap();
        q.enqueue(&task("t0", "k4", Grade::T0), 0).unwrap();
        let order: Vec<String> =
            std::iter::from_fn(|| q.claim_next(10).unwrap().map(|t| t.id)).collect();
        assert_eq!(order, ["t2", "old-t1", "new-t1", "t0"]);
        assert_eq!(q.claim_next(11).unwrap(), None);
    }

    #[test]
    fn claim_marks_running_and_counts_attempts() {
        let mut q = q();
        q.enqueue(&task("a", "k", Grade::T1), 1).unwrap();
        let t = q.claim_next(2).unwrap().unwrap();
        assert_eq!(t.id, "a");
        assert_eq!(q.status("a").unwrap(), Some(Status::Running));
        assert_eq!(q.attempts("a").unwrap(), Some(1));
    }

    #[test]
    fn complete_and_fail_store_outcome() {
        let mut q = q();
        q.enqueue(&task("ok", "k1", Grade::T1), 1).unwrap();
        q.enqueue(&task("bad", "k2", Grade::T0), 1).unwrap();
        q.claim_next(2).unwrap(); // ok (T1 first)
        q.claim_next(2).unwrap(); // bad
        q.complete("ok", r#"{"answer":1}"#, 3).unwrap();
        q.fail("bad", ErrorCode::SchemaInvalid, 3).unwrap();
        assert_eq!(q.status("ok").unwrap(), Some(Status::Succeeded));
        assert_eq!(
            q.result_json("ok").unwrap().as_deref(),
            Some(r#"{"answer":1}"#)
        );
        assert_eq!(q.status("bad").unwrap(), Some(Status::Failed));
        assert_eq!(
            q.error_code("bad").unwrap().as_deref(),
            Some("schema_invalid")
        );
    }

    #[test]
    fn transitions_are_validated() {
        let mut q = q();
        q.enqueue(&task("a", "k", Grade::T1), 1).unwrap();
        // not running yet
        let err = q.complete("a", "{}", 2).unwrap_err();
        assert!(matches!(
            err,
            QueueError::InvalidTransition {
                expected: Status::Running,
                found: Some(Status::Queued),
                ..
            }
        ));
        // unknown task
        assert!(matches!(
            q.fail("nope", ErrorCode::Internal, 2).unwrap_err(),
            QueueError::InvalidTransition { found: None, .. }
        ));
        // final states are final
        q.claim_next(2).unwrap();
        q.complete("a", "{}", 3).unwrap();
        assert!(q.fail("a", ErrorCode::Internal, 4).is_err());
        assert!(!q.cancel("a", 4).unwrap());
    }

    #[test]
    fn defer_then_release_returns_to_queue() {
        let mut q = q();
        q.enqueue(&task("a", "k", Grade::T1), 1).unwrap();
        q.claim_next(2).unwrap();
        q.defer("a", ErrorCode::ModeBlocked, 3).unwrap();
        assert_eq!(q.status("a").unwrap(), Some(Status::Deferred));
        assert_eq!(q.error_code("a").unwrap().as_deref(), Some("mode_blocked"));
        assert_eq!(
            q.claim_next(4).unwrap(),
            None,
            "deferred tasks are not claimable"
        );

        assert_eq!(q.release_deferred(5).unwrap(), 1);
        assert_eq!(q.status("a").unwrap(), Some(Status::Queued));
        assert_eq!(q.error_code("a").unwrap(), None);
        assert_eq!(q.claim_next(6).unwrap().unwrap().id, "a");
        assert_eq!(q.attempts("a").unwrap(), Some(2));
    }

    #[test]
    fn requeue_running_recovers_after_crash() {
        let mut q = q();
        q.enqueue(&task("a", "k", Grade::T1), 1).unwrap();
        q.claim_next(2).unwrap();
        assert_eq!(q.requeue_running(3).unwrap(), 1);
        assert_eq!(q.status("a").unwrap(), Some(Status::Queued));
        // same key does not create a duplicate
        assert!(matches!(
            q.enqueue(&task("a2", "k", Grade::T1), 4).unwrap(),
            Enqueued::Existing { .. }
        ));
    }

    #[test]
    fn cancel_works_until_final() {
        let mut q = q();
        q.enqueue(&task("a", "k1", Grade::T1), 1).unwrap();
        assert!(q.cancel("a", 2).unwrap());
        assert_eq!(q.status("a").unwrap(), Some(Status::Cancelled));
        assert_eq!(q.claim_next(3).unwrap(), None);
        assert!(!q.cancel("missing", 3).unwrap());
    }

    #[test]
    fn data_survives_reopen() {
        let path = std::env::temp_dir().join(format!(
            "ogtan-queue-test-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let mut q = Queue::open(&path).unwrap();
            q.enqueue(&task("a", "k", Grade::T1), 1).unwrap();
            q.claim_next(2).unwrap();
        }
        {
            let mut q = Queue::open(&path).unwrap();
            assert_eq!(q.status("a").unwrap(), Some(Status::Running));
            q.requeue_running(3).unwrap();
            assert_eq!(q.claim_next(4).unwrap().unwrap().id, "a");
        }
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }
}
