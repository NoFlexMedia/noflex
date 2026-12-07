-- SPDX-License-Identifier: AGPL-3.0-only

CREATE TABLE IF NOT EXISTS plugin_analysis_jobs (
    id BLOB PRIMARY KEY,
    revision BLOB NOT NULL,
    user_id BLOB REFERENCES users(id) ON DELETE CASCADE,
    work_id BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    edition_id BLOB NOT NULL REFERENCES editions(id) ON DELETE CASCADE,
    file_id BLOB NOT NULL REFERENCES media_files(id) ON DELETE CASCADE,
    due_at TEXT,
    expires_at TEXT NOT NULL,
    state_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS plugin_analysis_due ON plugin_analysis_jobs(due_at, id);
CREATE INDEX IF NOT EXISTS plugin_analysis_expiry ON plugin_analysis_jobs(expires_at, id);
CREATE INDEX IF NOT EXISTS plugin_analysis_user ON plugin_analysis_jobs(user_id);
CREATE INDEX IF NOT EXISTS plugin_analysis_work ON plugin_analysis_jobs(work_id);
CREATE INDEX IF NOT EXISTS plugin_analysis_edition ON plugin_analysis_jobs(edition_id);
CREATE INDEX IF NOT EXISTS plugin_analysis_file ON plugin_analysis_jobs(file_id);
