//! Task plan model, parsing, and validation.
//!
//! The Boss proposes a plan. The orchestrator validates it before any task is
//! stored or executed: unique keys, known dependencies, no cycles, bounded
//! depth and size, and capabilities that an enabled employee can provide.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use veyqo_core::{Availability, Config, Employee, HarnessError};

/// Largest number of tasks in one plan.
pub const MAX_PLAN_TASKS: usize = 32;

/// A plan proposed by the Boss.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    /// Short summary of the plan.
    #[serde(default)]
    pub summary: String,
    /// Tasks in the plan.
    pub tasks: Vec<PlanTask>,
}

/// One task in a plan. Dependencies use plan keys, not task IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanTask {
    /// Unique short key, such as `research` or `implement`.
    pub key: String,
    /// Short task title.
    pub title: String,
    /// Full task description.
    #[serde(default)]
    pub description: String,
    /// Conditions that the result must meet.
    #[serde(default)]
    pub acceptance_criteria: Vec<String>,
    /// Capabilities an employee needs for this task.
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    /// Keys of tasks that must finish first.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Priority. Higher values run first.
    #[serde(default)]
    pub priority: u8,
    /// True if the owner must approve this task before it runs.
    #[serde(default)]
    pub requires_approval: bool,
}

/// Parse plan JSON from model output. Markdown code fences are ignored.
pub fn parse_plan_text(text: &str) -> Result<Plan, HarnessError> {
    let trimmed = text.trim();
    let start = trimmed
        .find('{')
        .ok_or_else(|| HarnessError::Model("boss plan has no JSON object".to_owned()))?;
    let end = trimmed
        .rfind('}')
        .ok_or_else(|| HarnessError::Model("boss plan has no closing JSON brace".to_owned()))?;
    if end < start {
        return Err(HarnessError::Model(
            "boss plan JSON is not valid".to_owned(),
        ));
    }
    serde_json::from_str(&trimmed[start..=end])
        .map_err(|error| HarnessError::Model(format!("boss plan is not valid JSON: {error}")))
}

fn invalid(message: impl Into<String>) -> HarnessError {
    HarnessError::InvalidInput {
        message: message.into(),
    }
}

/// Return plan task indexes in dependency order, keeping plan order for ties.
pub fn topological_order(plan: &Plan) -> Result<Vec<usize>, HarnessError> {
    let mut index_by_key: HashMap<&str, usize> = HashMap::new();
    for (index, task) in plan.tasks.iter().enumerate() {
        if index_by_key.insert(task.key.as_str(), index).is_some() {
            return Err(invalid(format!("duplicate plan task key {:?}", task.key)));
        }
    }

    let mut done = vec![false; plan.tasks.len()];
    let mut order = Vec::with_capacity(plan.tasks.len());
    while order.len() < plan.tasks.len() {
        let mut progressed = false;
        for (index, task) in plan.tasks.iter().enumerate() {
            if done[index] {
                continue;
            }
            let mut ready = true;
            for dependency in &task.depends_on {
                let Some(&dep_index) = index_by_key.get(dependency.as_str()) else {
                    return Err(invalid(format!(
                        "task {:?} depends on unknown key {:?}",
                        task.key, dependency
                    )));
                };
                if dep_index == index {
                    return Err(invalid(format!("task {:?} depends on itself", task.key)));
                }
                if !done[dep_index] {
                    ready = false;
                    break;
                }
            }
            if ready {
                done[index] = true;
                order.push(index);
                progressed = true;
            }
        }
        if !progressed {
            let cycle = plan
                .tasks
                .iter()
                .zip(done.iter())
                .find(|(_, finished)| !**finished)
                .map(|(task, _)| task.key.clone())
                .unwrap_or_default();
            return Err(invalid(format!(
                "plan task dependencies contain a cycle (for example {cycle:?})"
            )));
        }
    }
    Ok(order)
}

/// Validate a plan against config limits and the enabled workforce.
pub fn validate_plan(
    plan: &Plan,
    config: &Config,
    employees: &[Employee],
) -> Result<(), HarnessError> {
    if plan.tasks.is_empty() {
        return Err(invalid("plan has no tasks"));
    }
    if plan.tasks.len() > MAX_PLAN_TASKS {
        return Err(invalid(format!(
            "plan has {} tasks; the limit is {MAX_PLAN_TASKS}",
            plan.tasks.len()
        )));
    }

    let mut seen = HashSet::new();
    for task in &plan.tasks {
        if task.key.trim().is_empty() {
            return Err(invalid("plan task key must not be empty"));
        }
        if task.title.trim().is_empty() {
            return Err(invalid(format!(
                "plan task {:?} has an empty title",
                task.key
            )));
        }
        if !seen.insert(task.key.as_str()) {
            return Err(invalid(format!("duplicate plan task key {:?}", task.key)));
        }
        let mut deps = HashSet::new();
        for dependency in &task.depends_on {
            if !deps.insert(dependency.as_str()) {
                return Err(invalid(format!(
                    "task {:?} lists dependency {:?} more than once",
                    task.key, dependency
                )));
            }
        }
    }

    let order = topological_order(plan)?;

    // Longest dependency chain, in levels.
    let mut index_by_key: HashMap<&str, usize> = HashMap::new();
    for (index, task) in plan.tasks.iter().enumerate() {
        index_by_key.insert(task.key.as_str(), index);
    }
    let mut depth = vec![1usize; plan.tasks.len()];
    for &index in &order {
        for dependency in &plan.tasks[index].depends_on {
            let dep_index = index_by_key[dependency.as_str()];
            depth[index] = depth[index].max(depth[dep_index] + 1);
        }
    }
    let max_depth = config.workforce.max_delegation_depth.max(1) as usize;
    let deepest = depth.iter().copied().max().unwrap_or(0);
    if deepest > max_depth {
        return Err(invalid(format!(
            "plan dependency depth is {deepest}; the limit is {max_depth}"
        )));
    }

    for task in &plan.tasks {
        let can_take = employees.iter().any(|employee| {
            employee.availability == Availability::Available
                && task
                    .required_capabilities
                    .iter()
                    .all(|needed| employee.capabilities.contains(needed))
        });
        if !can_take {
            return Err(invalid(format!(
                "no enabled employee can take task {:?} (requires capabilities: {})",
                task.key,
                if task.required_capabilities.is_empty() {
                    "any".to_owned()
                } else {
                    task.required_capabilities.join(", ")
                }
            )));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(tasks: Vec<PlanTask>) -> Plan {
        Plan {
            summary: "test".to_owned(),
            tasks,
        }
    }

    fn task(key: &str, deps: &[&str], capabilities: &[&str]) -> PlanTask {
        PlanTask {
            key: key.to_owned(),
            title: format!("Task {key}"),
            description: String::new(),
            acceptance_criteria: Vec::new(),
            required_capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
            depends_on: deps.iter().map(|d| (*d).to_owned()).collect(),
            priority: 0,
            requires_approval: false,
        }
    }

    #[test]
    fn parses_json_wrapped_in_code_fences() {
        let text = "```json\n{\"summary\":\"s\",\"tasks\":[{\"key\":\"a\",\"title\":\"A\"}]}\n```";
        let parsed = parse_plan_text(text).expect("plan");
        assert_eq!(parsed.tasks.len(), 1);
        assert_eq!(parsed.tasks[0].key, "a");
        assert!(parse_plan_text("no json here").is_err());
    }

    #[test]
    fn topological_order_respects_dependencies() {
        let plan = plan(vec![task("review", &["work"], &[]), task("work", &[], &[])]);
        let order = topological_order(&plan).expect("order");
        assert_eq!(order, vec![1, 0]);
    }

    #[test]
    fn detects_cycles_and_unknown_dependencies() {
        let cyclic = plan(vec![task("a", &["b"], &[]), task("b", &["a"], &[])]);
        assert!(topological_order(&cyclic).is_err());

        let unknown = plan(vec![task("a", &["missing"], &[])]);
        assert!(topological_order(&unknown).is_err());
    }

    #[test]
    fn validate_rejects_bad_plans() {
        let config = Config::default();
        let employees = vec![Employee::new(
            "dev",
            "fake",
            vec!["developer".to_owned()],
            vec!["developer".to_owned()],
        )];

        assert!(validate_plan(&plan(vec![]), &config, &employees).is_err());
        assert!(
            validate_plan(
                &plan(vec![task("a", &[], &[]), task("a", &[], &[])]),
                &config,
                &employees
            )
            .is_err()
        );
        assert!(
            validate_plan(
                &plan(vec![task("a", &[], &["security"])]),
                &config,
                &employees
            )
            .is_err()
        );
        assert!(
            validate_plan(
                &plan(vec![
                    task("a", &[], &[]),
                    task("b", &["a"], &[]),
                    task("c", &["b"], &[]),
                    task("d", &["c"], &[]),
                ]),
                &config,
                &employees
            )
            .is_err()
        );
        assert!(
            validate_plan(
                &plan(vec![task("a", &[], &["developer"]), task("b", &["a"], &[]),]),
                &config,
                &employees
            )
            .is_ok()
        );
    }
}
