CREATE TABLE online_tag_prefs (
  namespace TEXT NOT NULL,
  raw TEXT NOT NULL,
  pref TEXT NOT NULL CHECK(pref IN ('skip','favorite')),
  PRIMARY KEY(namespace, raw)
) STRICT, WITHOUT ROWID;

CREATE TABLE online_tags (
  namespace TEXT NOT NULL,
  raw TEXT NOT NULL,
  alias_id INTEGER REFERENCES tag_aliases(id) ON DELETE SET NULL,
  encounters INTEGER NOT NULL DEFAULT 0 CHECK(encounters >= 0),
  PRIMARY KEY(namespace, raw)
) STRICT, WITHOUT ROWID;
