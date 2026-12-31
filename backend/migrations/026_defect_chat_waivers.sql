-- Defect chat + waivers: per-job chat threads for blocking defects and
-- user-approved waivers (script marker mismatch, unclosed interval).
ALTER TABLE narrate_direct_plans ADD COLUMN defect_chat_json TEXT;
