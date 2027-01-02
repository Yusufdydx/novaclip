-- Kaggle face-tracking runs for Narrate Direct (signed bundle links).
-- One row per dispatch: token gates the bundle download (24h), row tracks
-- the kernel lifecycle. Additive only.
CREATE TABLE IF NOT EXISTS kaggle_runs (
    token TEXT PRIMARY KEY,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    kernel_slug TEXT,
    status TEXT NOT NULL DEFAULT 'created',
    layout TEXT,
    error TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_kaggle_runs_task ON kaggle_runs(task_id);
