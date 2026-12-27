-- Add approval fields to tasks and store agent session metadata.

ALTER TABLE tasks ADD COLUMN requires_approval INTEGER NOT NULL DEFAULT 0;
ALTER TABLE tasks ADD COLUMN approved INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS agent_sessions (
    id TEXT PRIMARY KEY NOT NULL,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    employee_id TEXT NOT NULL,
    adapter TEXT NOT NULL,
    external_id TEXT,
    process_id INTEGER,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    exit_code INTEGER
);

CREATE INDEX IF NOT EXISTS idx_agent_sessions_task_id ON agent_sessions(task_id);
