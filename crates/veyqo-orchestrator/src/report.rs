//! Human-readable execution reports built from stored run state.

use chrono::{DateTime, Utc};
use veyqo_core::{Run, RunStatus, Task, TaskStatus};

fn fmt_time(time: Option<DateTime<Utc>>) -> String {
    time.map(|value| value.format("%Y-%m-%d %H:%M:%S UTC").to_string())
        .unwrap_or_else(|| "-".to_owned())
}

fn marker(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Completed => "[OK]",
        TaskStatus::Failed => "[!!]",
        TaskStatus::Cancelled => "[XX]",
        TaskStatus::WaitingForApproval => "[??]",
        TaskStatus::Running | TaskStatus::Retrying => "[..]",
        TaskStatus::Created | TaskStatus::Queued => "[  ]",
    }
}

fn short(text: &str, limit: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= limit {
        return cleaned;
    }
    let mut out: String = cleaned.chars().take(limit).collect();
    out.push_str("...");
    out
}

/// Render the final or current report for a run.
///
/// The report keeps agent claims, harness-observed facts, harness-run
/// verification evidence, and unresolved items separate.
pub fn render_report(run: &Run, tasks: &[Task]) -> String {
    let mut out = String::new();
    out.push_str("VEYQO EXECUTION REPORT\n======================\n\n");
    out.push_str(&format!("Run: {}\n", run.id));
    out.push_str(&format!("Objective: {}\n", run.objective));
    out.push_str(&format!("Status: {}\n", run.status.as_str()));
    out.push_str(&format!("Created: {}\n", fmt_time(Some(run.created_at))));
    out.push_str(&format!("Started: {}\n", fmt_time(run.started_at)));
    out.push_str(&format!("Finished: {}\n\n", fmt_time(run.finished_at)));

    out.push_str("Tasks:\n");
    if tasks.is_empty() {
        out.push_str("(no tasks)\n");
    }
    for task in tasks {
        out.push_str(&format!(
            "{} {}  ({})\n",
            marker(task.status),
            task.title,
            task.id
        ));
        out.push_str(&format!("     Status: {}\n", task.status.as_str()));
        if let Some(employee_id) = task.assigned_employee_id {
            out.push_str(&format!(
                "     Employee: {employee_id} (failed attempts: {})\n",
                task.retry_count
            ));
        } else {
            out.push_str(&format!(
                "     Employee: unassigned (failed attempts: {})\n",
                task.retry_count
            ));
        }
        out.push_str(&format!(
            "     Agent claim: {}\n",
            task.agent_reported_result
                .as_deref()
                .map(|text| short(text, 300))
                .unwrap_or_else(|| "(none)".to_owned())
        ));
        out.push_str(&format!(
            "     Harness observed: {}\n",
            task.harness_observed_result
                .as_deref()
                .map(|text| short(text, 300))
                .unwrap_or_else(|| "(none)".to_owned())
        ));
        if task.verification_evidence.is_empty() {
            out.push_str("     Verification: (none recorded)\n");
        } else {
            out.push_str("     Verification:\n");
            for line in &task.verification_evidence {
                out.push_str(&format!("       - {}\n", short(line, 300)));
            }
        }
        if let Some(error) = &task.error {
            out.push_str(&format!("     Error: {}\n", short(error, 300)));
        }
        out.push('\n');
    }

    out.push_str("Verification:\n");
    let total_commands = tasks
        .iter()
        .flat_map(|task| task.verification_evidence.iter())
        .filter(|line| line.starts_with("$ "))
        .count();
    let checked_tasks = tasks
        .iter()
        .filter(|task| !task.verification_evidence.is_empty())
        .count();
    out.push_str(&format!(
        "- Harness-ran verification commands recorded: {total_commands}\n"
    ));
    out.push_str(&format!(
        "- Tasks with verification evidence: {checked_tasks} of {}\n\n",
        tasks.len()
    ));

    out.push_str("Unresolved:\n");
    let mut unresolved = Vec::new();
    if let Some(error) = &run.error {
        unresolved.push(format!("Run error: {}", short(error, 300)));
    }
    for task in tasks {
        match task.status {
            TaskStatus::Failed => unresolved.push(format!(
                "Task {:?} ({}) failed: {}",
                task.title,
                task.id,
                task.error
                    .as_deref()
                    .map(|text| short(text, 200))
                    .unwrap_or_else(|| "no error recorded".to_owned())
            )),
            TaskStatus::Cancelled => unresolved.push(format!(
                "Task {:?} ({}) was cancelled: {}",
                task.title,
                task.id,
                task.error
                    .as_deref()
                    .map(|text| short(text, 200))
                    .unwrap_or_else(|| "no reason recorded".to_owned())
            )),
            TaskStatus::WaitingForApproval => unresolved.push(format!(
                "Task {:?} ({}) waits for owner approval. Run: veyqo approve {}",
                task.title, task.id, task.id
            )),
            TaskStatus::Created
            | TaskStatus::Queued
            | TaskStatus::Running
            | TaskStatus::Retrying => {
                if run.status.is_terminal() {
                    unresolved.push(format!(
                        "Task {:?} ({}) did not finish (status: {})",
                        task.title,
                        task.id,
                        task.status.as_str()
                    ));
                }
            }
            TaskStatus::Completed => {}
        }
    }
    if unresolved.is_empty() {
        out.push_str("- None.\n");
    } else {
        for item in unresolved {
            out.push_str(&format!("- {item}\n"));
        }
    }

    out.push_str("\nSummary:\n");
    let count = |status: TaskStatus| tasks.iter().filter(|task| task.status == status).count();
    out.push_str(&format!(
        "Completed: {}, Failed: {}, Cancelled: {}, Waiting for approval: {}, Other: {}\n",
        count(TaskStatus::Completed),
        count(TaskStatus::Failed),
        count(TaskStatus::Cancelled),
        count(TaskStatus::WaitingForApproval),
        tasks.len()
            - count(TaskStatus::Completed)
            - count(TaskStatus::Failed)
            - count(TaskStatus::Cancelled)
            - count(TaskStatus::WaitingForApproval),
    ));
    let closing = match run.status {
        RunStatus::Completed => {
            "All planned tasks completed. Review the claims and evidence above."
        }
        RunStatus::Failed => "The run failed. Read the unresolved items before you retry.",
        RunStatus::Cancelled => "The run was cancelled.",
        RunStatus::WaitingForApproval => "The run waits for an owner approval decision.",
        RunStatus::Paused => "The run is paused.",
        RunStatus::Created | RunStatus::Running => "The run is not finished yet.",
    };
    out.push_str(closing);
    out.push('\n');
    out
}
