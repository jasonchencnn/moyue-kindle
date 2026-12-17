CREATE TABLE users (
    id TEXT PRIMARY KEY,
    email TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    sync_clock BIGINT NOT NULL DEFAULT 0
);

CREATE TABLE refresh_tokens (
    session_id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    expires_at BIGINT NOT NULL
);
CREATE INDEX refresh_tokens_user_expiry ON refresh_tokens (user_id, expires_at);

CREATE TABLE device_pairs (
    pair_code TEXT PRIMARY KEY,
    poll_hash TEXT NOT NULL UNIQUE,
    expires_at BIGINT NOT NULL,
    user_id TEXT REFERENCES users(id) ON DELETE CASCADE
);
CREATE INDEX device_pairs_expiry ON device_pairs (expires_at);

CREATE TABLE books (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    book_hash TEXT NOT NULL,
    meta_hash TEXT,
    cursor_ms BIGINT NOT NULL,
    record TEXT NOT NULL,
    PRIMARY KEY (user_id, book_hash)
);
CREATE INDEX books_cursor ON books (user_id, cursor_ms);

CREATE TABLE book_configs (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    book_hash TEXT NOT NULL,
    meta_hash TEXT,
    cursor_ms BIGINT NOT NULL,
    record TEXT NOT NULL,
    PRIMARY KEY (user_id, book_hash)
);
CREATE INDEX book_configs_cursor ON book_configs (user_id, cursor_ms);

CREATE TABLE book_notes (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    book_hash TEXT NOT NULL,
    id TEXT NOT NULL,
    meta_hash TEXT,
    cursor_ms BIGINT NOT NULL,
    record TEXT NOT NULL,
    PRIMARY KEY (user_id, book_hash, id)
);
CREATE INDEX book_notes_cursor ON book_notes (user_id, cursor_ms);

CREATE TABLE stat_books (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    book_hash TEXT NOT NULL,
    meta_hash TEXT,
    cursor_ms BIGINT NOT NULL,
    record TEXT NOT NULL,
    PRIMARY KEY (user_id, book_hash)
);
CREATE INDEX stat_books_cursor ON stat_books (user_id, cursor_ms);

CREATE TABLE stat_pages (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    book_hash TEXT NOT NULL,
    page BIGINT NOT NULL,
    start_time BIGINT NOT NULL,
    meta_hash TEXT,
    cursor_ms BIGINT NOT NULL,
    record TEXT NOT NULL,
    PRIMARY KEY (user_id, book_hash, page, start_time)
);
CREATE INDEX stat_pages_cursor ON stat_pages (user_id, cursor_ms);

CREATE TABLE files (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    file_key TEXT NOT NULL,
    object_id TEXT NOT NULL UNIQUE,
    book_hash TEXT,
    replica_kind TEXT,
    replica_id TEXT,
    is_book BIGINT NOT NULL CHECK (is_book IN (0, 1)),
    file_size BIGINT NOT NULL CHECK (file_size > 0),
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (user_id, file_key)
);
CREATE INDEX files_book ON files (user_id, book_hash);
