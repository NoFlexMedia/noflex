-- SPDX-License-Identifier: AGPL-3.0-only
--
-- Bind watch rooms to an `edition_id` by default, with an optional
-- `media_file_id` lock controlled by the host.

CREATE TABLE watch_rooms_new (
    id            BLOB PRIMARY KEY,
    host_user_id  BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    edition_id    BLOB NOT NULL REFERENCES editions(id) ON DELETE CASCADE,
    media_file_id BLOB REFERENCES media_files(id) ON DELETE SET NULL,
    state         TEXT NOT NULL CHECK (state IN ('waiting', 'playing', 'paused', 'ended')),
    position_ms   INTEGER NOT NULL CHECK (position_ms >= 0),
    sequence      INTEGER NOT NULL CHECK (sequence >= 0),
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);

INSERT INTO watch_rooms_new (
    id, host_user_id, edition_id, media_file_id,
    state, position_ms, sequence, created_at, updated_at
)
SELECT
    w.id, w.host_user_id, m.edition_id, w.media_file_id,
    w.state, w.position_ms, w.sequence, w.created_at, w.updated_at
FROM watch_rooms w
JOIN media_files m ON m.id = w.media_file_id;

CREATE TABLE watch_room_members_bak (
    room_id   BLOB NOT NULL,
    user_id   BLOB NOT NULL,
    joined_at TEXT NOT NULL
);

INSERT INTO watch_room_members_bak (room_id, user_id, joined_at)
SELECT room_id, user_id, joined_at FROM watch_room_members;

DROP TABLE watch_room_members;
DROP TABLE watch_rooms;

ALTER TABLE watch_rooms_new RENAME TO watch_rooms;
CREATE INDEX IF NOT EXISTS watch_rooms_host ON watch_rooms(host_user_id);

CREATE TABLE watch_room_members (
    room_id   BLOB NOT NULL REFERENCES watch_rooms(id) ON DELETE CASCADE,
    user_id   BLOB NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    joined_at TEXT NOT NULL,
    PRIMARY KEY (room_id, user_id)
);

CREATE INDEX IF NOT EXISTS watch_room_members_user ON watch_room_members(user_id);

INSERT INTO watch_room_members (room_id, user_id, joined_at)
SELECT b.room_id, b.user_id, b.joined_at
FROM watch_room_members_bak b
JOIN watch_rooms w ON w.id = b.room_id;

DROP TABLE watch_room_members_bak;
