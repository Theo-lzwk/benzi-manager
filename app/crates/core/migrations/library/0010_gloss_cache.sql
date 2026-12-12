CREATE TABLE gloss_cache (
    word TEXT PRIMARY KEY,
    gloss TEXT,
    fetched_at INTEGER NOT NULL
) STRICT;
