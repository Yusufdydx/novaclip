-- P10 Colab tracking: dense per-frame crop rectangles (novaclip_tracking JSON)
-- imported per clip, rendered on the VPS. NULL = no tracking imported yet.
ALTER TABLE generated_clips ADD COLUMN tracking_json TEXT;
