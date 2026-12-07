-- SPDX-License-Identifier: AGPL-3.0-only

ALTER TABLE scan_events ADD COLUMN completion_id BLOB;
CREATE UNIQUE INDEX scan_events_completion ON scan_events(completion_id);

CREATE TABLE plugin_events (
    sequence    INTEGER PRIMARY KEY AUTOINCREMENT,
    id          BLOB NOT NULL UNIQUE CHECK (length(id) = 16),
    topic       TEXT NOT NULL,
    library_id  BLOB NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    occurred_at INTEGER NOT NULL,
    payload     TEXT NOT NULL CHECK (length(CAST(payload AS BLOB)) <= 16384)
);
CREATE INDEX plugin_events_topic ON plugin_events(topic, sequence);
CREATE INDEX plugin_events_expiry ON plugin_events(occurred_at);
CREATE INDEX plugin_events_library ON plugin_events(library_id);

CREATE TABLE plugin_event_cursors (
    plugin      TEXT NOT NULL CHECK (length(plugin) BETWEEN 1 AND 128),
    topic       TEXT NOT NULL,
    acked       INTEGER NOT NULL DEFAULT 0,
    pending     INTEGER NOT NULL,
    generation  INTEGER NOT NULL,
    failures    INTEGER NOT NULL,
    lease_until INTEGER NOT NULL,
    retry_at    INTEGER NOT NULL,
    touched_at  INTEGER NOT NULL,
    PRIMARY KEY(plugin, topic)
);
CREATE INDEX plugin_event_cursors_idle ON plugin_event_cursors(touched_at);
