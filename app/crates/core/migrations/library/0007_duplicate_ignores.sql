CREATE TABLE duplicate_ignores (
  kind TEXT NOT NULL,
  key TEXT NOT NULL,
  members TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY(kind, key)
) STRICT, WITHOUT ROWID;
