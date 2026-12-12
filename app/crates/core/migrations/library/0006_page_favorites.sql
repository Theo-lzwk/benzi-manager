CREATE TABLE page_favorites (
  id INTEGER PRIMARY KEY,
  work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
  edition_id INTEGER REFERENCES editions(id) ON DELETE SET NULL,
  page_name TEXT NOT NULL,
  page_index INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  UNIQUE (work_id, page_name)
) STRICT;
CREATE INDEX page_favorites_created ON page_favorites(created_at DESC);
