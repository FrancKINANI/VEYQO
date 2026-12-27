//! VEYQO orchestrator: Boss planner, scheduler, approvals, and reports.

pub mod boss;
pub mod engine;
pub mod plan;
pub mod report;
pub mod workforce;

pub use boss::BossPlanner;
pub use engine::{Harness, MAX_STORED_OUTPUT_LINES, RunOutcome, RunResult};
pub use plan::{MAX_PLAN_TASKS, Plan, PlanTask, parse_plan_text, topological_order, validate_plan};
pub use report::render_report;
pub use workforce::employees_from_config;
