-- Design planning chat: persisted conversation ([{role,text}]) for the
-- revise-by-chat loop in the Design review step.
ALTER TABLE design_jobs ADD COLUMN plan_chat_json TEXT;
