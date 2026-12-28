-- Narrate Direct ("clip clip clip") — side-table plan state per task.
-- Additive only: no existing table is altered. tasks.source_type = 'narrate-direct'
-- reuses the tasks row for progress/cancel/history/download (see NARRATE_DIRECT_PLAN.md §14).
CREATE TABLE IF NOT EXISTS narrate_direct_plans (
    task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    source_path TEXT,
    vo_path TEXT,
    vo_version INTEGER NOT NULL DEFAULT 1,
    source_words_json TEXT,
    vo_words_json TEXT,
    vo_sentences_json TEXT,
    aligned_texts_json TEXT,
    source_sentences_json TEXT,
    script_text TEXT,
    script_alignment_json TEXT,
    segment_plan_json TEXT,
    defects_json TEXT,
    matches_json TEXT,
    edl_json TEXT,
    edl_version INTEGER NOT NULL DEFAULT 0,
    provider_error_json TEXT,
    branding_json TEXT,
    status TEXT NOT NULL DEFAULT 'created',
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_narrate_direct_plans_status ON narrate_direct_plans(status);
