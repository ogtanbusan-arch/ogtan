//! Core data types of the ogtan worker pool.
//!
//! These mirror `00_docs/specs/worker-contract.md` and
//! `00_docs/specs/task-grades-and-data-handling.md`.

use serde::{Deserialize, Serialize};

/// Task criticality. Routers may raise a grade but never lower it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Grade {
    /// Routine work (classification, summaries, formatting).
    T0,
    /// Standard development work (codegen, tests, ordinary review).
    T1,
    /// Safety/security critical work.
    T2,
}

/// Data sensitivity. Independent of [`Grade`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Sensitivity {
    /// Already public.
    S0,
    /// Internal; send to Claude only the minimum necessary.
    S1,
    /// Secrets / personal data; never leaves the machine.
    S2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    Classify,
    Summarize,
    Format,
    Lint,
    Parse,
    Codegen,
    TestWrite,
    CodeReview,
    DesignDraft,
}

impl TaskType {
    /// Work that needs no language model at all.
    pub fn is_model_free(self) -> bool {
        matches!(self, Self::Format | Self::Lint | Self::Parse)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Route {
    LocalMain,
    LocalSmall,
    LocalCpu,
    Claude,
}

impl Route {
    pub fn is_local(self) -> bool {
        !matches!(self, Self::Claude)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Deferred,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Deferred => "deferred",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "deferred" => Self::Deferred,
            _ => return None,
        })
    }
}

impl Grade {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::T0 => "T0",
            Self::T1 => "T1",
            Self::T2 => "T2",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    SchemaInvalid,
    ValidationFailed,
    Timeout,
    SensitiveData,
    BudgetExceeded,
    LlmUnavailable,
    ModeBlocked,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Constraints {
    pub max_tokens: u32,
    pub thinking: bool,
    pub timeout_sec: u32,
    pub allow_escalation: bool,
    pub output_schema: Option<String>,
}

impl Default for Constraints {
    fn default() -> Self {
        Self {
            max_tokens: 2048,
            thinking: false,
            timeout_sec: 300,
            allow_escalation: true,
            output_schema: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    #[serde(rename = "type")]
    pub task_type: TaskType,
    pub grade: Grade,
    pub sensitivity: Sensitivity,
    #[serde(default)]
    pub route_hint: Option<Route>,
    pub input: serde_json::Value,
    #[serde(default)]
    pub constraints: Constraints,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskError {
    pub code: ErrorCode,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grade_ordering_allows_raise_check() {
        assert!(Grade::T0 < Grade::T1);
        assert!(Grade::T1 < Grade::T2);
        assert_eq!(Grade::T0.max(Grade::T2), Grade::T2);
    }

    #[test]
    fn task_roundtrips_contract_json() {
        let json = r#"{
            "id": "t1",
            "type": "code_review",
            "grade": "T1",
            "sensitivity": "S1",
            "input": {"text": "diff"},
            "idempotency_key": "pr-1"
        }"#;
        let task: Task = serde_json::from_str(json).unwrap();
        assert_eq!(task.task_type, TaskType::CodeReview);
        assert_eq!(task.grade, Grade::T1);
        assert_eq!(task.sensitivity, Sensitivity::S1);
        assert_eq!(task.route_hint, None);
        assert!(task.constraints.allow_escalation);

        let back = serde_json::to_value(&task).unwrap();
        assert_eq!(back["type"], "code_review");
        assert_eq!(back["grade"], "T1");
    }

    #[test]
    fn route_and_status_serialize_as_specified() {
        assert_eq!(
            serde_json::to_string(&Route::LocalMain).unwrap(),
            "\"local-main\""
        );
        assert_eq!(
            serde_json::to_string(&Status::Deferred).unwrap(),
            "\"deferred\""
        );
        assert_eq!(
            serde_json::to_string(&ErrorCode::SensitiveData).unwrap(),
            "\"sensitive_data\""
        );
    }

    #[test]
    fn status_and_grade_string_forms() {
        for s in [
            Status::Queued,
            Status::Running,
            Status::Succeeded,
            Status::Failed,
            Status::Cancelled,
            Status::Deferred,
        ] {
            assert_eq!(Status::parse(s.as_str()), Some(s));
        }
        assert_eq!(Status::parse("nope"), None);
        assert_eq!(Grade::T2.as_str(), "T2");
    }

    #[test]
    fn model_free_types() {
        assert!(TaskType::Lint.is_model_free());
        assert!(!TaskType::Codegen.is_model_free());
    }
}
