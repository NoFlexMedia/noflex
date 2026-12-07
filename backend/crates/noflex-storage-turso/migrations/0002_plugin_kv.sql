-- SPDX-License-Identifier: AGPL-3.0-only

-- The empty scope blob denotes plugin-wide keys. NULL alone could not enforce
-- uniqueness for those keys; the nullable user_id provides the cascade.
CREATE TABLE IF NOT EXISTS plugin_kv (
    plugin_id  TEXT NOT NULL,
    scope      BLOB NOT NULL,
    user_id    BLOB REFERENCES users(id) ON DELETE CASCADE,
    key        BLOB NOT NULL,
    value      BLOB NOT NULL,
    revision   TEXT NOT NULL,
    expires_at TEXT,
    size_bytes INTEGER NOT NULL CHECK (size_bytes = length(key) + length(value)),
    CHECK ((user_id IS NULL AND scope = X'') OR (user_id IS NOT NULL AND scope = user_id)),
    PRIMARY KEY (plugin_id, scope, key)
);

CREATE INDEX IF NOT EXISTS plugin_kv_user ON plugin_kv(user_id);
CREATE INDEX IF NOT EXISTS plugin_kv_usage ON plugin_kv(plugin_id, expires_at, size_bytes);
