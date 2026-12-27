//! VEYQO command line interface.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow, bail};
use clap::{CommandFactory, Parser, Subcommand};
use veyqo_agents::{program_on_path, resolve_adapter};
use veyqo_core::{Config, Event, Run, RunId, RunStatus, Task, TaskId};
use veyqo_models::{provider_env, provider_for};
use veyqo_orchestrator::{Harness, RunOutcome, RunResult, render_report};
use veyqo_storage::Database;

/// Default configuration written by `veyqo init`.
const DEFAULT_CONFIG: &str = include_str!("../../../config/default.toml");

#[derive(Parser)]
#[command(
    name = "veyqo",
    version,
    about = "Coordinate a workforce of AI agents from one objective"
)]
struct Cli {
    /// Path to the VEYQO config file.
    #[arg(long, global = true, default_value = "veyqo.toml")]
    config: PathBuf,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Create a starter veyqo.toml in the current directory.
    Init {
        /// Overwrite an existing config file.
        #[arg(long)]
        force: bool,
    },
    /// Check config, storage, adapters, and model provider settings.
    Doctor,
    /// Check or validate the config file.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Show a short overview of the latest run and stored runs.
    Status,
    /// Create, list, or inspect tasks.
    Task {
        #[command(subcommand)]
        command: TaskCommand,
    },
    /// List or add AI employees in the config file.
    Team {
        #[command(subcommand)]
        command: TeamCommand,
    },
    /// Plan and run an objective.
    Run {
        /// Objective text.
        objective: Option<String>,
        /// Read the objective from a text file.
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// List, inspect, or resume stored runs.
    Runs {
        #[command(subcommand)]
        command: RunsCommand,
    },
    /// Show stored events for a run.
    Logs {
        /// Run ID. Default: latest run.
        run_id: Option<String>,
        /// Show only the last N events.
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    /// Print the execution report for a run.
    Report {
        /// Run ID. Default: latest run.
        run_id: Option<String>,
    },
    /// Approve a task that waits for approval and continue its run.
    Approve {
        /// Task ID.
        task_id: String,
    },
    /// Reject a task that waits for approval.
    Reject {
        /// Task ID.
        task_id: String,
    },
    /// Cancel a run and its unfinished tasks.
    Stop {
        /// Run ID.
        run_id: String,
    },
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Load and validate a config file.
    Check {
        /// Config file path. Default: the --config value.
        path: Option<PathBuf>,
    },
    /// Same as `config check`.
    Validate {
        /// Config file path. Default: the --config value.
        path: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum TaskCommand {
    /// Create a task. Without --run, a new manual run is created.
    Create {
        /// Short task title.
        title: String,
        /// Full task description.
        #[arg(long, default_value = "")]
        description: String,
        /// Add the task to an existing run.
        #[arg(long)]
        run: Option<String>,
        /// The owner must approve this task before it runs.
        #[arg(long)]
        requires_approval: bool,
        /// Higher values run first.
        #[arg(long)]
        priority: Option<u8>,
    },
    /// List tasks for a run. Default: latest run.
    List {
        /// Run ID. Default: latest run.
        #[arg(long)]
        run: Option<String>,
    },
    /// Show all stored fields for a task.
    Inspect {
        /// Task ID.
        task_id: String,
    },
}

#[derive(Subcommand)]
enum TeamCommand {
    /// List configured employees.
    List,
    /// Add an employee to the config file.
    Add {
        /// Unique employee ID.
        id: String,
        /// Role label, such as developer or reviewer.
        #[arg(long)]
        role: String,
        /// Agent adapter: fake, opencode, codex, claude, gemini, freebuff, or a custom adapter name.
        #[arg(long)]
        agent: String,
        /// Capability this employee can use. Repeat for more. Default: the role.
        #[arg(long = "capability")]
        capabilities: Vec<String>,
    },
}

#[derive(Subcommand)]
enum RunsCommand {
    /// List stored runs (newest first).
    List,
    /// Show one run with its tasks.
    Inspect {
        /// Run ID.
        run_id: String,
    },
    /// Continue an unfinished run.
    Resume {
        /// Run ID.
        run_id: String,
    },
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    if let Err(error) = run(cli).await {
        eprintln!("error: {error:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    let config_path = cli.config.clone();
    let Some(command) = cli.command else {
        let mut command = Cli::command();
        command.print_help()?;
        println!();
        return Ok(());
    };

    match command {
        Command::Init { force } => cmd_init(&config_path, force),
        Command::Doctor => {
            let ok = cmd_doctor(&config_path).await?;
            if !ok {
                std::process::exit(1);
            }
            Ok(())
        }
        Command::Config { command } => match command {
            ConfigCommand::Check { path } | ConfigCommand::Validate { path } => {
                let target = path.unwrap_or(config_path);
                match run_config_check(&target.to_string_lossy()) {
                    Ok(()) => {
                        println!("config OK: {}", target.display());
                        Ok(())
                    }
                    Err(err) => {
                        eprintln!("config error: {err}");
                        std::process::exit(1);
                    }
                }
            }
        },
        Command::Status => {
            let project = Project::load(&config_path)?;
            cmd_status(&project).await
        }
        Command::Task { command } => {
            let project = Project::load(&config_path)?;
            match command {
                TaskCommand::Create {
                    title,
                    description,
                    run,
                    requires_approval,
                    priority,
                } => {
                    cmd_task_create(
                        &project,
                        title,
                        description,
                        run,
                        requires_approval,
                        priority,
                    )
                    .await
                }
                TaskCommand::List { run } => cmd_task_list(&project, run.as_deref()).await,
                TaskCommand::Inspect { task_id } => cmd_task_inspect(&project, &task_id).await,
            }
        }
        Command::Team { command } => {
            let project = Project::load(&config_path)?;
            match command {
                TeamCommand::List => cmd_team_list(&project),
                TeamCommand::Add {
                    id,
                    role,
                    agent,
                    capabilities,
                } => cmd_team_add(&project, id, role, agent, capabilities),
            }
        }
        Command::Run { objective, file } => {
            let project = Project::load(&config_path)?;
            cmd_run(&project, objective, file).await
        }
        Command::Runs { command } => {
            let project = Project::load(&config_path)?;
            match command {
                RunsCommand::List => cmd_runs_list(&project).await,
                RunsCommand::Inspect { run_id } => cmd_runs_inspect(&project, &run_id).await,
                RunsCommand::Resume { run_id } => cmd_runs_resume(&project, &run_id).await,
            }
        }
        Command::Logs { run_id, limit } => {
            let project = Project::load(&config_path)?;
            cmd_logs(&project, run_id.as_deref(), limit).await
        }
        Command::Report { run_id } => {
            let project = Project::load(&config_path)?;
            cmd_report(&project, run_id.as_deref()).await
        }
        Command::Approve { task_id } => {
            let project = Project::load(&config_path)?;
            cmd_decision(&project, &task_id, true).await
        }
        Command::Reject { task_id } => {
            let project = Project::load(&config_path)?;
            cmd_decision(&project, &task_id, false).await
        }
        Command::Stop { run_id } => {
            let project = Project::load(&config_path)?;
            cmd_stop(&project, &run_id).await
        }
    }
}

/// Project paths and loaded configuration for one CLI call.
struct Project {
    config_path: PathBuf,
    config: Config,
    project_dir: PathBuf,
    db_path: PathBuf,
}

impl Project {
    fn load(config_path: &Path) -> anyhow::Result<Self> {
        let config = Config::load(config_path)
            .with_context(|| format!("cannot load config {}", config_path.display()))?;
        let absolute = if config_path.is_absolute() {
            config_path.to_path_buf()
        } else {
            std::env::current_dir()
                .context("cannot read current directory")?
                .join(config_path)
        };
        let project_dir = absolute
            .parent()
            .map(Path::to_path_buf)
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| PathBuf::from("."));
        let db_path = project_dir.join(".veyqo").join("veyqo.db");
        Ok(Self {
            config_path: absolute,
            config,
            project_dir,
            db_path,
        })
    }

    async fn harness(&self) -> anyhow::Result<Harness> {
        let db = Database::open(&self.db_path)
            .await
            .with_context(|| format!("cannot open database {}", self.db_path.display()))?;
        Ok(Harness::new(
            self.config.clone(),
            db,
            self.project_dir.clone(),
        ))
    }

    fn workspace(&self) -> PathBuf {
        let base = Path::new(&self.config.project.workspace);
        if base.is_absolute() {
            return base.to_path_buf();
        }
        let mut path = self.project_dir.clone();
        for component in base.components() {
            if component != std::path::Component::CurDir {
                path.push(component.as_os_str());
            }
        }
        path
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

fn cmd_init(config_path: &Path, force: bool) -> anyhow::Result<()> {
    if config_path.exists() && !force {
        bail!(
            "{} already exists (use --force to overwrite it)",
            config_path.display()
        );
    }
    if let Some(parent) = config_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(config_path, DEFAULT_CONFIG)
        .with_context(|| format!("cannot write {}", config_path.display()))?;
    println!("Created {}", config_path.display());
    println!("Next steps:");
    println!("  veyqo doctor");
    println!("  veyqo run \"Build a small TODO CLI in Rust\"");
    println!("  veyqo report");
    Ok(())
}

/// Load and validate a configuration file.
///
/// Returns `Ok(())` when the file parses and passes all validation rules,
/// or `Err` with a human-readable message when it does not.
fn run_config_check(path: &str) -> Result<(), String> {
    Config::load(path).map_err(|err| err.to_string())?;
    Ok(())
}

async fn cmd_doctor(config_arg: &Path) -> anyhow::Result<bool> {
    println!("VEYQO doctor");
    let mut failures = 0usize;
    let mut warnings = 0usize;

    let project = match Project::load(config_arg) {
        Ok(project) => project,
        Err(error) => {
            println!("[FAIL] Config: {error:#}");
            println!("\nResult: 1 failure(s), 0 warning(s)");
            return Ok(false);
        }
    };
    println!(
        "[OK]   Config: {} (project {:?})",
        project.config_path.display(),
        project.config.project.name
    );

    let workspace = project.workspace();
    if workspace.is_dir() {
        println!("[OK]   Workspace: {}", workspace.display());
    } else {
        println!(
            "[WARN] Workspace: {} does not exist yet (it is created on the first run)",
            workspace.display()
        );
        warnings += 1;
    }

    match Database::open(&project.db_path).await {
        Ok(db) => match db.list_runs().await {
            Ok(runs) => println!(
                "[OK]   Database: {} ({} run(s))",
                project.db_path.display(),
                runs.len()
            ),
            Err(error) => {
                println!("[FAIL] Database: {error}");
                failures += 1;
            }
        },
        Err(error) => {
            println!("[FAIL] Database: {error}");
            failures += 1;
        }
    }

    match &project.config.boss.provider {
        None => println!(
            "[OK]   Boss planner: deterministic (no model provider; set [boss] provider and model to use a model)"
        ),
        Some(provider) => {
            let model = project.config.boss.model.as_deref().unwrap_or("");
            match provider_for(provider, model, project.config.boss.base_url.as_deref()) {
                Ok(_) => println!("[OK]   Boss model provider: {provider} (model {model})"),
                Err(error) => {
                    println!("[FAIL] Boss model provider: {error}");
                    failures += 1;
                }
            }
            let env = provider_env(provider);
            if !env.key_vars.is_empty() {
                let set: Vec<&str> = env
                    .key_vars
                    .iter()
                    .copied()
                    .filter(|name| {
                        std::env::var(name)
                            .map(|value| !value.trim().is_empty())
                            .unwrap_or(false)
                    })
                    .collect();
                if !set.is_empty() {
                    println!("[OK]   API key: set in environment ({})", set.join(", "));
                } else if env.optional {
                    println!(
                        "[WARN] API key: none of {} is set (optional for this provider)",
                        env.key_vars.join(", ")
                    );
                    warnings += 1;
                }
            }
        }
    }

    let mut adapter_names: BTreeSet<String> = BTreeSet::new();
    if !project.config.boss.agent.trim().is_empty() {
        adapter_names.insert(project.config.boss.agent.clone());
    }
    for employee in project
        .config
        .employees
        .iter()
        .filter(|employee| employee.enabled)
    {
        adapter_names.insert(employee.agent.clone());
    }
    for name in adapter_names {
        match resolve_adapter(&name, &project.config.adapters) {
            Ok(spec) => match spec.program {
                None => println!("[OK]   Adapter {name}: built-in fake agent"),
                Some(program) if program_on_path(&program) => {
                    println!("[OK]   Adapter {name}: program {program:?} found on PATH");
                }
                Some(program) => {
                    println!(
                        "[FAIL] Adapter {name}: program {program:?} not found on PATH (install it or set adapters.{name}.command)"
                    );
                    failures += 1;
                }
            },
            Err(error) => {
                println!("[FAIL] Adapter {name}: {error}");
                failures += 1;
            }
        }
    }

    let count = project.config.verification.commands.len();
    if count == 0 {
        println!(
            "[WARN] Verification: no commands configured (add [verification] commands so the harness can check results)"
        );
        warnings += 1;
    } else {
        println!("[OK]   Verification: {count} harness command(s) configured");
    }

    println!("\nResult: {failures} failure(s), {warnings} warning(s)");
    Ok(failures == 0)
}

async fn latest_run(db: &Database) -> anyhow::Result<Option<Run>> {
    let mut runs = db.list_runs().await?;
    runs.sort_by_key(|a| std::cmp::Reverse(a.created_at));
    Ok(runs.into_iter().next())
}

async fn require_run(db: &Database, run_id: &str) -> anyhow::Result<Run> {
    let id: RunId = run_id
        .parse()
        .map_err(|error| anyhow!("invalid run ID {run_id:?}: {error}"))?;
    db.get_run(id)
        .await?
        .ok_or_else(|| anyhow!("run not found: {id}"))
}

async fn resolve_run(db: &Database, run_id: Option<&str>) -> anyhow::Result<Run> {
    match run_id {
        Some(run_id) => require_run(db, run_id).await,
        None => latest_run(db)
            .await?
            .ok_or_else(|| anyhow!("no runs yet; start one with: veyqo run \"your objective\"")),
    }
}

async fn cmd_status(project: &Project) -> anyhow::Result<()> {
    let harness = project.harness().await?;
    let db = harness.db();
    let runs = db.list_runs().await?;
    println!("VEYQO status");
    println!(
        "Config: {} (project {:?})",
        project.config_path.display(),
        project.config.project.name
    );
    println!("Database: {}", project.db_path.display());
    println!(
        "Employees: {} configured, {} enabled",
        project.config.employees.len(),
        project
            .config
            .employees
            .iter()
            .filter(|employee| employee.enabled)
            .count()
    );

    if runs.is_empty() {
        println!("Runs: 0");
        println!("\nNo runs yet. Start one with: veyqo run \"your objective\"");
        return Ok(());
    }

    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for run in &runs {
        *counts.entry(run.status.as_str()).or_insert(0) += 1;
    }
    let summary: Vec<String> = counts
        .iter()
        .map(|(status, count)| format!("{status}: {count}"))
        .collect();
    println!("Runs: {} ({})", runs.len(), summary.join(", "));

    let latest = latest_run(db).await?.expect("runs is not empty");
    let tasks = db.list_tasks(latest.id).await?;
    println!(
        "\nLatest run: {} [{}] {}",
        latest.id,
        latest.status.as_str(),
        short(&latest.objective, 70)
    );
    if let Some(error) = &latest.error {
        println!("Error: {}", short(error, 200));
    }
    if tasks.is_empty() {
        println!("Tasks: 0");
    } else {
        let mut task_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for task in &tasks {
            *task_counts.entry(task.status.as_str()).or_insert(0) += 1;
        }
        let task_summary: Vec<String> = task_counts
            .iter()
            .map(|(status, count)| format!("{status}: {count}"))
            .collect();
        println!("Tasks: {} ({})", tasks.len(), task_summary.join(", "));
    }
    Ok(())
}

async fn cmd_task_create(
    project: &Project,
    title: String,
    description: String,
    run: Option<String>,
    requires_approval: bool,
    priority: Option<u8>,
) -> anyhow::Result<()> {
    let title = title.trim();
    if title.is_empty() {
        bail!("task title must not be empty");
    }
    let harness = project.harness().await?;
    let db = harness.db();

    let run = match run {
        Some(run_id) => require_run(db, &run_id).await?,
        None => {
            let mut new_run = Run::new(format!("Manual task: {title}"));
            db.save_run(&new_run).await?;
            let created = Event::new(new_run.id, "run_created")
                .with_data(serde_json::json!({ "objective": new_run.objective }).to_string());
            db.append_event(&created).await?;
            new_run.transition_to(RunStatus::Running)?;
            db.save_run(&new_run).await?;
            let started = Event::new(new_run.id, "run_started");
            db.append_event(&started).await?;
            new_run
        }
    };

    let mut task = Task::new(run.id, title, description);
    task.requires_approval = requires_approval;
    if let Some(priority) = priority {
        task.priority = priority;
    }
    task.max_retries = project.config.resources.max_retries_per_task;
    task.timeout_seconds = Some(project.config.resources.task_timeout_seconds);
    db.save_task(&task).await?;
    let created = Event::new(run.id, "task_created")
        .with_task(task.id)
        .with_data(
            serde_json::json!({
                "title": task.title,
                "requires_approval": task.requires_approval,
            })
            .to_string(),
        );
    db.append_event(&created).await?;

    println!("Task created: {}", task.id);
    println!("Run: {} [{}]", run.id, run.status.as_str());
    if !run.status.is_terminal() {
        println!("Execute it with: veyqo runs resume {}", run.id);
    }
    Ok(())
}

async fn cmd_task_list(project: &Project, run_id: Option<&str>) -> anyhow::Result<()> {
    let harness = project.harness().await?;
    let db = harness.db();
    let run = resolve_run(db, run_id).await?;
    let tasks = db.list_tasks(run.id).await?;
    println!("Run: {} [{}]", run.id, run.status.as_str());
    if tasks.is_empty() {
        println!("No tasks in this run.");
        return Ok(());
    }
    println!("{:<22} {:<6} STATUS / TITLE", "TASK", "PRIO");
    for task in &tasks {
        println!(
            "{:<22} {:<6} {}",
            task.id,
            task.priority,
            task.status.as_str()
        );
        println!("  {}", task.title);
    }
    Ok(())
}

async fn cmd_task_inspect(project: &Project, task_id: &str) -> anyhow::Result<()> {
    let harness = project.harness().await?;
    let db = harness.db();
    let id: TaskId = task_id
        .parse()
        .map_err(|error| anyhow!("invalid task ID {task_id:?}: {error}"))?;
    let Some(task) = db.get_task(id).await? else {
        bail!("task not found: {id}");
    };
    println!("Task: {}", task.id);
    println!("Run: {}", task.run_id);
    println!("Title: {}", task.title);
    println!("Description: {}", task.description);
    println!("Status: {}", task.status.as_str());
    println!("Priority: {}", task.priority);
    println!(
        "Requires approval: {} (approved: {})",
        task.requires_approval, task.approved
    );
    if let Some(employee_id) = task.assigned_employee_id {
        println!("Assigned employee: {employee_id}");
    } else {
        println!("Assigned employee: (none)");
    }
    if !task.required_capabilities.is_empty() {
        println!(
            "Required capabilities: {}",
            task.required_capabilities.join(", ")
        );
    }
    if !task.dependencies.is_empty() {
        let deps: Vec<String> = task
            .dependencies
            .iter()
            .map(|dependency| dependency.to_string())
            .collect();
        println!("Depends on: {}", deps.join(", "));
    }
    if !task.acceptance_criteria.is_empty() {
        println!("Acceptance criteria:");
        for criterion in &task.acceptance_criteria {
            println!("  - {criterion}");
        }
    }
    println!(
        "Failed attempts: {} (max retries: {})",
        task.retry_count, task.max_retries
    );
    println!(
        "Agent claim: {}",
        task.agent_reported_result.as_deref().unwrap_or("(none)")
    );
    println!(
        "Harness observed: {}",
        task.harness_observed_result.as_deref().unwrap_or("(none)")
    );
    if task.verification_evidence.is_empty() {
        println!("Verification: (none recorded)");
    } else {
        println!("Verification:");
        for line in &task.verification_evidence {
            println!("  - {line}");
        }
    }
    if let Some(error) = &task.error {
        println!("Error: {error}");
    }
    println!(
        "Created: {}",
        task.created_at.format("%Y-%m-%d %H:%M:%S UTC")
    );
    if let Some(started) = task.started_at {
        println!("Started: {}", started.format("%Y-%m-%d %H:%M:%S UTC"));
    }
    if let Some(finished) = task.finished_at {
        println!("Finished: {}", finished.format("%Y-%m-%d %H:%M:%S UTC"));
    }

    let sessions = db.list_sessions(task.id).await?;
    if sessions.is_empty() {
        println!("Sessions: (none)");
    } else {
        println!("Sessions:");
        for session in &sessions {
            println!(
                "  - {} adapter={} pid={} exit={} finished={}",
                session.id,
                session.adapter,
                session
                    .process_id
                    .map(|pid| pid.to_string())
                    .unwrap_or_else(|| "-".to_owned()),
                session
                    .exit_code
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "-".to_owned()),
                session
                    .finished_at
                    .map(|time| time.format("%H:%M:%S").to_string())
                    .unwrap_or_else(|| "-".to_owned())
            );
        }
    }
    Ok(())
}

fn cmd_team_list(project: &Project) -> anyhow::Result<()> {
    if project.config.employees.is_empty() {
        println!(
            "No employees configured. Add one with: veyqo team add <id> --role <role> --agent <agent>"
        );
        return Ok(());
    }
    println!(
        "{:<16} {:<14} {:<12} {:<8} CAPABILITIES",
        "ID", "ROLE", "AGENT", "ENABLED"
    );
    for employee in &project.config.employees {
        let mut capabilities = if employee.capabilities.is_empty() {
            vec![employee.role.clone()]
        } else {
            employee.capabilities.clone()
        };
        if !capabilities.contains(&employee.role) {
            capabilities.push(employee.role.clone());
        }
        println!(
            "{:<16} {:<14} {:<12} {:<8} {}",
            employee.id,
            employee.role,
            employee.agent,
            if employee.enabled { "yes" } else { "no" },
            capabilities.join(", ")
        );
    }
    Ok(())
}

fn cmd_team_add(
    project: &Project,
    id: String,
    role: String,
    agent: String,
    capabilities: Vec<String>,
) -> anyhow::Result<()> {
    let id = id.trim();
    let role = role.trim();
    let agent = agent.trim();
    if id.is_empty() || role.is_empty() || agent.is_empty() {
        bail!("id, role, and agent must not be empty");
    }
    if project
        .config
        .employees
        .iter()
        .any(|employee| employee.id == id)
    {
        bail!("employee {id:?} already exists in the config");
    }
    if project.config.employees.len() as u32 >= project.config.workforce.max_employees {
        bail!(
            "workforce.max_employees ({}) is reached; raise it in the config first",
            project.config.workforce.max_employees
        );
    }

    let quote = |value: &str| serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_owned());
    let mut text = std::fs::read_to_string(&project.config_path)
        .with_context(|| format!("cannot read {}", project.config_path.display()))?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str("\n[[employees]]\n");
    text.push_str(&format!("id = {}\n", quote(id)));
    text.push_str(&format!("role = {}\n", quote(role)));
    text.push_str(&format!("agent = {}\n", quote(agent)));
    if !capabilities.is_empty() {
        let list: Vec<String> = capabilities
            .iter()
            .map(|value| quote(value.trim()))
            .collect();
        text.push_str(&format!("capabilities = [{}]\n", list.join(", ")));
    }
    text.push_str("enabled = true\n");

    let updated = Config::from_toml_str(&text)
        .context("the updated config is not valid; the file was not changed")?;
    if !updated.employees.iter().any(|employee| employee.id == id) {
        bail!("the updated config does not contain employee {id:?}; the file was not changed");
    }
    std::fs::write(&project.config_path, text)
        .with_context(|| format!("cannot write {}", project.config_path.display()))?;
    println!(
        "Employee {id:?} added to {}. Run `veyqo doctor` to check its adapter.",
        project.config_path.display()
    );
    Ok(())
}

async fn cmd_run(
    project: &Project,
    objective: Option<String>,
    file: Option<PathBuf>,
) -> anyhow::Result<()> {
    let objective = match (objective, file) {
        (Some(text), None) => text,
        (None, Some(path)) => std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read objective file {}", path.display()))?,
        (None, None) => bail!("give an objective in quotes or with --file <path>"),
        (Some(_), Some(_)) => bail!("give either an objective or --file, not both"),
    };
    let harness = project.harness().await?;
    println!("Running objective. This can take a while with real agents...");
    let result = harness.run_objective(&objective).await?;
    let tasks = harness.db().list_tasks(result.run.id).await?;
    println!("{}", render_report(&result.run, &tasks));
    print_outcome_hint(&result);
    if result.outcome == RunOutcome::Failed {
        std::process::exit(1);
    }
    Ok(())
}

fn print_outcome_hint(result: &RunResult) {
    match &result.outcome {
        RunOutcome::WaitingForApproval { task_id } => {
            println!("Next step: veyqo approve {task_id}");
            println!("       or: veyqo reject {task_id}");
        }
        RunOutcome::Failed => {
            println!("Run: {}", result.run.id);
        }
        _ => {}
    }
}

async fn cmd_runs_list(project: &Project) -> anyhow::Result<()> {
    let harness = project.harness().await?;
    let mut runs = harness.db().list_runs().await?;
    if runs.is_empty() {
        println!("No runs yet. Start one with: veyqo run \"your objective\"");
        return Ok(());
    }
    runs.sort_by_key(|a| std::cmp::Reverse(a.created_at));
    println!(
        "{:<38} {:<20} {:<20} OBJECTIVE",
        "RUN", "STATUS", "CREATED (UTC)"
    );
    for run in &runs {
        println!(
            "{:<38} {:<20} {:<20} {}",
            run.id,
            run.status.as_str(),
            run.created_at.format("%Y-%m-%d %H:%M:%S"),
            short(&run.objective, 50)
        );
    }
    Ok(())
}

async fn cmd_runs_inspect(project: &Project, run_id: &str) -> anyhow::Result<()> {
    let harness = project.harness().await?;
    let db = harness.db();
    let run = require_run(db, run_id).await?;
    println!("Run: {}", run.id);
    println!("Objective: {}", run.objective);
    println!("Status: {}", run.status.as_str());
    println!(
        "Created: {}",
        run.created_at.format("%Y-%m-%d %H:%M:%S UTC")
    );
    if let Some(started) = run.started_at {
        println!("Started: {}", started.format("%Y-%m-%d %H:%M:%S UTC"));
    }
    if let Some(finished) = run.finished_at {
        println!("Finished: {}", finished.format("%Y-%m-%d %H:%M:%S UTC"));
    }
    if let Some(error) = &run.error {
        println!("Error: {error}");
    }
    let tasks = db.list_tasks(run.id).await?;
    println!("\nTasks ({}):", tasks.len());
    for task in &tasks {
        println!(
            "  {:<22} {:<22} {}",
            task.id,
            task.status.as_str(),
            task.title
        );
    }
    let events = db.list_events(run.id).await?;
    println!("\nEvents: {}", events.len());
    if !run.status.is_terminal() && run.status != RunStatus::WaitingForApproval {
        println!("\nContinue it with: veyqo runs resume {}", run.id);
    }
    Ok(())
}

async fn cmd_runs_resume(project: &Project, run_id: &str) -> anyhow::Result<()> {
    let harness = project.harness().await?;
    let id: RunId = run_id
        .parse()
        .map_err(|error| anyhow!("invalid run ID {run_id:?}: {error}"))?;
    let result = harness.execute_run(id).await?;
    let tasks = harness.db().list_tasks(result.run.id).await?;
    println!("{}", render_report(&result.run, &tasks));
    print_outcome_hint(&result);
    if result.outcome == RunOutcome::Failed {
        std::process::exit(1);
    }
    Ok(())
}

async fn cmd_logs(project: &Project, run_id: Option<&str>, limit: usize) -> anyhow::Result<()> {
    let harness = project.harness().await?;
    let db = harness.db();
    let run = resolve_run(db, run_id).await?;
    let events = db.list_events(run.id).await?;
    if events.is_empty() {
        println!("No events for run {}.", run.id);
        return Ok(());
    }
    let start = events.len().saturating_sub(limit.max(1));
    for event in &events[start..] {
        let task = event
            .task_id
            .map(|task_id| format!(" task={task_id}"))
            .unwrap_or_default();
        let data = event
            .data
            .as_deref()
            .map(|data| format!(" {data}"))
            .unwrap_or_default();
        println!(
            "{} {}{}{}",
            event.created_at.format("%Y-%m-%d %H:%M:%S"),
            event.kind,
            task,
            data
        );
    }
    Ok(())
}

async fn cmd_report(project: &Project, run_id: Option<&str>) -> anyhow::Result<()> {
    let harness = project.harness().await?;
    let db = harness.db();
    let run = resolve_run(db, run_id).await?;
    let tasks = db.list_tasks(run.id).await?;
    print!("{}", render_report(&run, &tasks));
    Ok(())
}

async fn cmd_decision(project: &Project, task_id: &str, approve: bool) -> anyhow::Result<()> {
    let id: TaskId = task_id
        .parse()
        .map_err(|error| anyhow!("invalid task ID {task_id:?}: {error}"))?;
    let harness = project.harness().await?;
    let result = if approve {
        harness.approve_task(id).await?
    } else {
        harness.reject_task(id).await?
    };
    let tasks = harness.db().list_tasks(result.run.id).await?;
    println!("{}", render_report(&result.run, &tasks));
    print_outcome_hint(&result);
    if approve && result.outcome == RunOutcome::Failed {
        std::process::exit(1);
    }
    Ok(())
}

async fn cmd_stop(project: &Project, run_id: &str) -> anyhow::Result<()> {
    let id: RunId = run_id
        .parse()
        .map_err(|error| anyhow!("invalid run ID {run_id:?}: {error}"))?;
    let harness = project.harness().await?;
    let run = harness.cancel_run(id).await?;
    println!("Run {} cancelled.", run.id);
    if let Some(error) = &run.error {
        println!("Note: {error}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_config_passes_check() {
        // An empty TOML string uses safe defaults and is valid.
        let path =
            std::env::temp_dir().join(format!("veyqo-test-valid-{}.toml", std::process::id()));
        std::fs::write(&path, "").expect("write temp config");

        let result = run_config_check(path.to_str().expect("valid path"));
        assert!(result.is_ok(), "empty config should be valid");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn invalid_config_fails_check() {
        let path =
            std::env::temp_dir().join(format!("veyqo-test-invalid-{}.toml", std::process::id()));
        // `max_concurrent_agents = 0` is rejected by validation.
        std::fs::write(&path, "[workforce]\nmax_concurrent_agents = 0\n")
            .expect("write temp config");

        let result = run_config_check(path.to_str().expect("valid path"));
        assert!(result.is_err(), "zero concurrency should be rejected");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn missing_config_file_fails_check() {
        let result = run_config_check("/nonexistent/path/to/config.toml");
        assert!(result.is_err(), "missing file should be rejected");
    }

    #[test]
    fn unknown_field_is_rejected() {
        let path =
            std::env::temp_dir().join(format!("veyqo-test-unknown-{}.toml", std::process::id()));
        std::fs::write(&path, "[project]\nnaem = \"typo\"\n").expect("write temp config");

        let result = run_config_check(path.to_str().expect("valid path"));
        assert!(result.is_err(), "unknown field should be rejected");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
