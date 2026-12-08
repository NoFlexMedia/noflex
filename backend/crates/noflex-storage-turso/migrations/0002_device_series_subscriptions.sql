-- SPDX-License-Identifier: AGPL-3.0-only

CREATE TABLE IF NOT EXISTS device_series_subscriptions (
    device_id     BLOB NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    series_id     BLOB NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    episode_count INTEGER NOT NULL CHECK (episode_count BETWEEN 1 AND 20),
    paused        INTEGER NOT NULL CHECK (paused IN (0, 1)),
    PRIMARY KEY (device_id, series_id)
);

CREATE INDEX IF NOT EXISTS device_series_subscriptions_series
    ON device_series_subscriptions(series_id);
