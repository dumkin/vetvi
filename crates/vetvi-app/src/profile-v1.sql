CREATE TABLE prefs (
    k TEXT PRIMARY KEY,
    v TEXT NOT NULL
);
CREATE TABLE repos (
    path TEXT PRIMARY KEY,
    identity TEXT NOT NULL,
    opened INTEGER NOT NULL,
    active INTEGER NOT NULL
);
CREATE TABLE events (
    id INTEGER PRIMARY KEY,
    repo TEXT NOT NULL,
    started TEXT NOT NULL,
    kind TEXT NOT NULL,
    outcome TEXT NOT NULL
);
CREATE TABLE pins (path TEXT PRIMARY KEY);
PRAGMA user_version = 1;
