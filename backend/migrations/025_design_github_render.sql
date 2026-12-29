-- Design full-video renders dispatched to GitHub Actions: which mode ran
-- the render (local design service vs GitHub-hosted runner), the GitHub
-- workflow run bound via OIDC claims at bundle download, and its URL.
ALTER TABLE design_jobs ADD COLUMN render_mode TEXT;
ALTER TABLE design_jobs ADD COLUMN gh_run_id TEXT;
ALTER TABLE design_jobs ADD COLUMN gh_run_url TEXT;
