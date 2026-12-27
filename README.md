<div align="center">

<img src="assets/logo/veyqo-logo.png" alt="VEYQO logo" width="140" />

<h1>VEYQO</h1>

<p><strong>One owner. One AI boss. An entire workforce of agents.</strong></p>

<p>A local-first Rust control plane for coordinating AI agents.</p>

</div>

---

VEYQO gives one objective to a **Boss** agent. The Boss plans the work,
delegates subtasks to AI employees, checks the results, and returns one final
report. VEYQO runs around the agents, not as another model: it controls tasks,
sessions, permissions, approvals, events, and reports.

## Features

- **Agent-neutral:** Connect coding agents, custom agents, and model workflows
  through adapters.
- **Verified results:** Separate what the harness observed from what an agent
  claims.
- **Policy-enforced autonomy:** The Boss plans freely; the harness enforces
  limits and waits for approval on sensitive actions.
- **Human authority:** Set objectives, budgets, and policies. Approve, pause,
  cancel, or accept work.
- **Lightweight:** Runs on a laptop with hosted model APIs. No GPU or Docker.
- **Auditable:** Stored state and events show what ran, why, and the evidence
  behind each completed task.
- **CLI-first:** Use the terminal for everything. Start the optional web
  dashboard when you need remote control.

## Architecture

```mermaid
flowchart TD
    Owner(["Owner"])
    UI["CLI / Web dashboard"]
    Boss["Boss agent<br/>plans and delegates"]
    Graph["Task graph + scheduler"]
    Employees["AI employees"]
    Adapters["Adapters<br/>coding agents · custom agents · model workflows"]
    Control["Policy · approvals · audit"]
    Records["Events · reports"]
    DB[("SQLite on your machine")]

    Owner --> UI
    UI --> Boss
    Boss --> Graph
    Graph --> Employees
    Employees --> Adapters
    UI -. approve / cancel .-> Control
    Control -. enforces .-> Graph
    Employees --> Records
    Graph --> Records
    Records --> DB
    Control --> DB
```

You submit an objective. The Boss builds a task graph. The scheduler assigns
tasks to employees by capability and policy. VEYQO runs the agents, records
events, verifies results, and pauses gated actions for your decision.

## Quick start

```bash
cargo build --release
./target/release/veyqo init          # create a starter veyqo.toml
./target/release/veyqo doctor        # check config, database, and adapters
./target/release/veyqo run "Build a small TODO CLI in Rust"
./target/release/veyqo report        # claims, evidence, unresolved items
```

Run state, events, and reports live in `.veyqo/veyqo.db` next to `veyqo.toml`.

Common commands:

| Command | What it does |
| --- | --- |
| `veyqo init` | Create a starter `veyqo.toml` |
| `veyqo doctor` | Check config, storage, adapters, and model keys |
| `veyqo config check` | Validate a config file |
| `veyqo run [OBJECTIVE] [--file FILE]` | Plan and run an objective |
| `veyqo status` | Show the latest run at a glance |
| `veyqo task create/list/inspect` | Manage tasks by hand |
| `veyqo team list/add` | List or add employees in `veyqo.toml` |
| `veyqo runs list/inspect/resume` | List, inspect, or continue runs |
| `veyqo logs [RUN_ID]` | Show stored events for a run |
| `veyqo report [RUN_ID]` | Print the execution report |
| `veyqo approve <TASK_ID>` / `reject <TASK_ID>` | Decide tasks that wait for approval |
| `veyqo stop <RUN_ID>` | Cancel a run and its unfinished tasks |

## Connect an agent

Set an employee's `agent` field to a built-in preset:

| Preset | Command it runs |
| --- | --- |
| `fake` | Built-in fake agent for tests and offline runs |
| `opencode` | `opencode run "{prompt}"` |
| `codex` | `codex exec "{prompt}"` |
| `claude` | `claude -p "{prompt}"` |
| `gemini` | `gemini -p "{prompt}"` |
| `freebuff` | `freebuff --print --prompt "{prompt}"` (needs a Freebuff version with print mode) |

Any other agent CLI can be added as an adapter. Use `{prompt}` and
`{workspace}` as placeholders. If no argument contains `{prompt}`, the prompt
is sent on stdin.

```toml
[adapters.my-agent]
command = "my-agent"
args = ["run", "{prompt}"]
```

To let the Boss plan with a model, set a model provider. Providers are
`openai`, `openrouter`, `ollama`, and any OpenAI-compatible endpoint
(`openai-compatible` with `base_url`). API keys come from environment
variables such as `VEYQO_OPENAI_API_KEY`.

```toml
[boss]
provider = "openai"
model = "gpt-4o-mini"
```

Harness-run checks go in `[verification]`. Each command runs in the workspace
after a task succeeds; a non-zero exit fails the task.

```toml
[verification]
commands = ["cargo test"]
```

## Technology

Rust · Tokio · SQLite · TOML · Clap · reqwest

## Status

Early development. The CLI harness runs end to end: planning, scheduling,
agent adapters, approvals, retries, verification commands, events, and
reports. The optional web dashboard is not built yet.

## AI Usage

VEYQO is built with help from AI coding tools. The project owner sets the
direction, reviews each change, and approves what ships. AI-generated code is
held to the same standard as any other code: it must be tested, documented,
and reviewed.

## License

Apache-2.0. See [LICENSE](LICENSE).

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md) before you open a pull request.
Report security issues as described in [SECURITY.md](SECURITY.md), and follow
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

<div align="center">

<img src="assets/logo/veyqo-icon-64.png" alt="" width="36" />

<p><strong>VEYQO</strong> — One owner. One AI boss. An entire workforce of agents.</p>

</div>
