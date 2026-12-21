CREATE TABLE tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL,
    path_key TEXT NOT NULL,
    source TEXT NOT NULL,
    size INTEGER NOT NULL CHECK(size >= 0),
    sha256 TEXT NOT NULL,
    chunk_size INTEGER NOT NULL CHECK(chunk_size BETWEEN 1 AND 67108864),
    state TEXT NOT NULL CHECK(state IN ('queued','uploading','paused','failed','completed','cancelled')),
    last_error TEXT
);
CREATE UNIQUE INDEX active_destination ON tasks(path_key)
    WHERE state NOT IN ('completed', 'cancelled');
CREATE TABLE chunks (
    task_id INTEGER NOT NULL REFERENCES tasks(id),
    ordinal INTEGER NOT NULL CHECK(ordinal >= 0),
    size INTEGER NOT NULL CHECK(size > 0),
    sha256 TEXT NOT NULL,
    PRIMARY KEY(task_id, ordinal)
);
CREATE TABLE files (
    id INTEGER PRIMARY KEY REFERENCES tasks(id),
    path TEXT NOT NULL,
    path_key TEXT NOT NULL UNIQUE,
    size INTEGER NOT NULL CHECK(size >= 0),
    sha256 TEXT NOT NULL
);
PRAGMA user_version = 1;
