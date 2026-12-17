CREATE TABLE IF NOT EXISTS books (
    book_hash TEXT PRIMARY KEY NOT NULL,
    record TEXT NOT NULL,
    dirty INTEGER NOT NULL,
    local_path TEXT
);
CREATE TABLE IF NOT EXISTS book_configs (
    book_hash TEXT PRIMARY KEY NOT NULL,
    record TEXT NOT NULL,
    dirty INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS book_cloud_files (
    book_hash TEXT PRIMARY KEY NOT NULL,
    file_key TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS book_notes (
    book_hash TEXT NOT NULL,
    id TEXT NOT NULL,
    record TEXT NOT NULL,
    dirty INTEGER NOT NULL,
    PRIMARY KEY (book_hash, id)
);
CREATE TABLE IF NOT EXISTS stat_pages (
    book_hash TEXT NOT NULL,
    page INTEGER NOT NULL,
    start_time INTEGER NOT NULL,
    record TEXT NOT NULL,
    dirty INTEGER NOT NULL,
    PRIMARY KEY (book_hash, page, start_time)
);
CREATE TABLE IF NOT EXISTS sync_cursors (
    stream TEXT PRIMARY KEY NOT NULL,
    since_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS auth_session (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    account_id TEXT NOT NULL,
    api_base TEXT NOT NULL,
    auth_base TEXT NOT NULL,
    session TEXT
);
