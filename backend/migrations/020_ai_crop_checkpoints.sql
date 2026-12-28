-- AI crop (P8) per-clip checkpoints. Survives the generated_clips wipe on
-- standard-task resume (lib.rs deletes clips before re-running), so a task
-- paused by an AI error never re-bills already-placed clips.
CREATE TABLE IF NOT EXISTS ai_crop_checkpoints (
    task_id TEXT NOT NULL,
    clip_order INTEGER NOT NULL,
    start_time TEXT NOT NULL,
    end_time TEXT NOT NULL,
    keyframes_json TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    PRIMARY KEY (task_id, clip_order)
);
