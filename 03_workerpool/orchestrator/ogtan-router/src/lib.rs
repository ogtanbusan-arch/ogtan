//! Routing policy for the ogtan worker pool.
//!
//! Implements `00_docs/specs/routing-policy.md` §3 (decision order), §4 (local
//! parameters) and §5 (retry → escalate). Pure functions only: the caller
//! supplies the current environment through [`RouteContext`].

use ogtan_core::{ErrorCode, Grade, Route, Sensitivity, Task, TaskType};

/// Snapshot of what is currently available. Built by the orchestrator from the
/// resource mode (`08_logs/mode.json`), server health and the token budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteContext {
    /// Local main model reachable (resource mode `dev` and server healthy).
    pub llm_available: bool,
    /// A separate small model is loaded.
    pub small_model_available: bool,
    /// Claude daily/per-task token budget not exhausted.
    pub claude_budget_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub route: Route,
    pub thinking: bool,
    pub max_tokens: u32,
    /// Whether a failed local run may be escalated to Claude. Always false for S2.
    pub allow_escalation: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Run(Plan),
    /// Wait in the queue (resource mode or budget); never silently rerouted to Claude.
    Defer(ErrorCode),
    Fail(ErrorCode),
}

/// Raise a grade to T2 when the touched paths are security-relevant. Never lowers.
pub fn raise_grade(grade: Grade, paths: &[&str]) -> Grade {
    if paths.iter().any(|p| is_security_path(p)) {
        grade.max(Grade::T2)
    } else {
        grade
    }
}

fn is_security_path(path: &str) -> bool {
    const LOCKFILES: [&str; 4] = [
        "uv.lock",
        "cargo.lock",
        "package-lock.json",
        "pnpm-lock.yaml",
    ];
    const SENSITIVE_STEMS: [&str; 13] = [
        "auth",
        "authn",
        "authz",
        "authentication",
        "authorization",
        "crypto",
        "secret",
        "secrets",
        "credentials",
        "permissions",
        "deploy",
        "infra",
        "dockerfile",
    ];
    let p = path.replace('\\', "/").to_lowercase();
    if p.contains(".github/workflows/") {
        return true;
    }
    let name = p.rsplit('/').next().unwrap_or("");
    if LOCKFILES.contains(&name) {
        return true;
    }
    p.split('/').any(|seg| {
        let stem = seg.split('.').next().unwrap_or("");
        SENSITIVE_STEMS.contains(&stem)
    })
}

/// Per-type local defaults (routing-policy §4): (thinking, max_tokens).
fn local_defaults(t: TaskType) -> (bool, u32) {
    match t {
        TaskType::Classify => (false, 128),
        TaskType::Summarize => (false, 512),
        TaskType::TestWrite => (false, 2048),
        TaskType::Codegen | TaskType::CodeReview => (true, 2048),
        TaskType::DesignDraft => (true, 4096),
        TaskType::Format | TaskType::Lint | TaskType::Parse => (false, 0),
    }
}

/// First-run routing decision. `route_hint` is advisory and ignored.
pub fn decide(task: &Task, ctx: &RouteContext) -> Decision {
    let allow_escalation = task.constraints.allow_escalation && task.sensitivity != Sensitivity::S2;

    // 2. no model needed
    if task.task_type.is_model_free() {
        return Decision::Run(Plan {
            route: Route::LocalCpu,
            thinking: false,
            max_tokens: 0,
            allow_escalation: false,
        });
    }

    // 3. safety/security tier goes to Claude, except secrets which never leave the machine
    if task.grade == Grade::T2 {
        if task.sensitivity == Sensitivity::S2 {
            return Decision::Fail(ErrorCode::SensitiveData);
        }
        if !ctx.claude_budget_ok {
            return Decision::Defer(ErrorCode::BudgetExceeded);
        }
        return Decision::Run(Plan {
            route: Route::Claude,
            thinking: false,
            max_tokens: task.constraints.max_tokens,
            allow_escalation: false,
        });
    }

    // 6. local model stopped (ci/perf mode): wait, do not spend Claude tokens
    if !ctx.llm_available {
        return Decision::Defer(ErrorCode::ModeBlocked);
    }

    let (default_thinking, max_tokens) = local_defaults(task.task_type);
    match task.grade {
        Grade::T0 => Decision::Run(Plan {
            route: if ctx.small_model_available {
                Route::LocalSmall
            } else {
                Route::LocalMain
            },
            thinking: false,
            max_tokens,
            allow_escalation,
        }),
        _ => Decision::Run(Plan {
            route: Route::LocalMain,
            thinking: default_thinking || task.constraints.thinking,
            max_tokens,
            allow_escalation,
        }),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextStep {
    /// Retry on the same local route. `force_thinking` is set on the last retry.
    Retry {
        force_thinking: bool,
    },
    Escalate,
    Fail(ErrorCode),
}

/// What to do after a failed attempt (routing-policy §5): up to 2 local retries,
/// then escalate once if allowed.
pub fn after_failure(
    route: Route,
    failed_attempts: u32,
    allow_escalation: bool,
    sensitivity: Sensitivity,
    claude_budget_ok: bool,
) -> NextStep {
    if route == Route::Claude {
        return NextStep::Fail(ErrorCode::ValidationFailed);
    }
    match failed_attempts {
        0 | 1 => NextStep::Retry {
            force_thinking: false,
        },
        2 => NextStep::Retry {
            force_thinking: true,
        },
        _ if allow_escalation && sensitivity != Sensitivity::S2 => {
            if claude_budget_ok {
                NextStep::Escalate
            } else {
                NextStep::Fail(ErrorCode::BudgetExceeded)
            }
        }
        _ => NextStep::Fail(ErrorCode::ValidationFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ogtan_core::Constraints;

    fn ctx() -> RouteContext {
        RouteContext {
            llm_available: true,
            small_model_available: false,
            claude_budget_ok: true,
        }
    }

    fn task(t: TaskType, g: Grade, s: Sensitivity) -> Task {
        Task {
            id: "t".into(),
            task_type: t,
            grade: g,
            sensitivity: s,
            route_hint: Some(Route::Claude), // must be ignored
            input: serde_json::Value::Null,
            constraints: Constraints::default(),
            idempotency_key: "k".into(),
        }
    }

    fn plan(d: Decision) -> Plan {
        match d {
            Decision::Run(p) => p,
            other => panic!("expected Run, got {other:?}"),
        }
    }

    #[test]
    fn model_free_work_goes_to_cpu_even_for_t2() {
        let p = plan(decide(
            &task(TaskType::Lint, Grade::T2, Sensitivity::S1),
            &ctx(),
        ));
        assert_eq!(p.route, Route::LocalCpu);
    }

    #[test]
    fn t2_goes_to_claude_and_hint_is_ignored() {
        let p = plan(decide(
            &task(TaskType::CodeReview, Grade::T2, Sensitivity::S1),
            &ctx(),
        ));
        assert_eq!(p.route, Route::Claude);
        assert!(!p.allow_escalation);
    }

    #[test]
    fn t2_with_secrets_fails_instead_of_leaving_the_machine() {
        let d = decide(
            &task(TaskType::CodeReview, Grade::T2, Sensitivity::S2),
            &ctx(),
        );
        assert_eq!(d, Decision::Fail(ErrorCode::SensitiveData));
    }

    #[test]
    fn t2_defers_when_budget_exhausted() {
        let c = RouteContext {
            claude_budget_ok: false,
            ..ctx()
        };
        let d = decide(&task(TaskType::CodeReview, Grade::T2, Sensitivity::S0), &c);
        assert_eq!(d, Decision::Defer(ErrorCode::BudgetExceeded));
    }

    #[test]
    fn t0_prefers_small_model_when_loaded() {
        let c = RouteContext {
            small_model_available: true,
            ..ctx()
        };
        let p = plan(decide(
            &task(TaskType::Classify, Grade::T0, Sensitivity::S0),
            &c,
        ));
        assert_eq!(p.route, Route::LocalSmall);
        assert!(!p.thinking);
        assert_eq!(p.max_tokens, 128);

        let p = plan(decide(
            &task(TaskType::Classify, Grade::T0, Sensitivity::S0),
            &ctx(),
        ));
        assert_eq!(p.route, Route::LocalMain);
    }

    #[test]
    fn t1_uses_main_model_with_type_defaults() {
        let p = plan(decide(
            &task(TaskType::CodeReview, Grade::T1, Sensitivity::S1),
            &ctx(),
        ));
        assert_eq!(p.route, Route::LocalMain);
        assert!(p.thinking);
        assert_eq!(p.max_tokens, 2048);

        let p = plan(decide(
            &task(TaskType::TestWrite, Grade::T1, Sensitivity::S1),
            &ctx(),
        ));
        assert!(!p.thinking);

        let mut t = task(TaskType::TestWrite, Grade::T1, Sensitivity::S1);
        t.constraints.thinking = true;
        assert!(plan(decide(&t, &ctx())).thinking);
    }

    #[test]
    fn llm_stopped_defers_and_never_falls_back_to_claude() {
        let c = RouteContext {
            llm_available: false,
            ..ctx()
        };
        let d = decide(&task(TaskType::Codegen, Grade::T1, Sensitivity::S0), &c);
        assert_eq!(d, Decision::Defer(ErrorCode::ModeBlocked));
    }

    #[test]
    fn s2_disables_escalation() {
        let p = plan(decide(
            &task(TaskType::Codegen, Grade::T1, Sensitivity::S2),
            &ctx(),
        ));
        assert!(!p.allow_escalation);
        let p = plan(decide(
            &task(TaskType::Codegen, Grade::T1, Sensitivity::S1),
            &ctx(),
        ));
        assert!(p.allow_escalation);
    }

    #[test]
    fn grade_is_raised_for_security_paths_never_lowered() {
        assert_eq!(raise_grade(Grade::T0, &["src/app.py"]), Grade::T0);
        assert_eq!(raise_grade(Grade::T1, &["src/auth/login.py"]), Grade::T2);
        assert_eq!(
            raise_grade(Grade::T0, &[".github/workflows/ci.yml"]),
            Grade::T2
        );
        assert_eq!(raise_grade(Grade::T1, &["C:\\repo\\Dockerfile"]), Grade::T2);
        assert_eq!(raise_grade(Grade::T1, &["Cargo.lock"]), Grade::T2);
        assert_eq!(raise_grade(Grade::T2, &["README.md"]), Grade::T2);
        // "authors.md" is not an auth directory/file stem
        assert_eq!(raise_grade(Grade::T1, &["docs/authors.md"]), Grade::T1);
    }

    #[test]
    fn retries_then_escalation() {
        use NextStep::*;
        let f = |n, esc, s, b| after_failure(Route::LocalMain, n, esc, s, b);
        assert_eq!(
            f(1, true, Sensitivity::S1, true),
            Retry {
                force_thinking: false
            }
        );
        assert_eq!(
            f(2, true, Sensitivity::S1, true),
            Retry {
                force_thinking: true
            }
        );
        assert_eq!(f(3, true, Sensitivity::S1, true), Escalate);
        assert_eq!(
            f(3, true, Sensitivity::S1, false),
            Fail(ErrorCode::BudgetExceeded)
        );
        assert_eq!(
            f(3, false, Sensitivity::S1, true),
            Fail(ErrorCode::ValidationFailed)
        );
        assert_eq!(
            f(3, true, Sensitivity::S2, true),
            Fail(ErrorCode::ValidationFailed)
        );
        assert_eq!(
            after_failure(Route::Claude, 1, true, Sensitivity::S0, true),
            Fail(ErrorCode::ValidationFailed)
        );
    }
}
