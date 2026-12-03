CREATE TABLE covers (
  edition_id INTEGER PRIMARY KEY,           -- library.db 的 editions.id（跨库，没有外键）
  rev        TEXT    NOT NULL,              -- §2.1，16 位十六进制
  page_index INTEGER NOT NULL,              -- 用的是第几页（0 起）
  width      INTEGER NOT NULL,
  height     INTEGER NOT NULL,
  bytes      BLOB    NOT NULL,              -- WebP
  created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE cover_failures (
  edition_id INTEGER PRIMARY KEY,
  rev        TEXT    NOT NULL,
  code       TEXT    NOT NULL,              -- §6 的错误码
  failed_at  INTEGER NOT NULL
) STRICT;
