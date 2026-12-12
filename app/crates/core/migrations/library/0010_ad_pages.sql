CREATE TABLE ad_signatures (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  hash INTEGER NOT NULL,
  group_tag_id INTEGER REFERENCES tags(id) ON DELETE SET NULL,
  sample_edition_id INTEGER REFERENCES editions(id) ON DELETE SET NULL,
  sample_page INTEGER,
  created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX ad_hash ON ad_signatures(hash);
CREATE TABLE page_marks (
  edition_id INTEGER NOT NULL REFERENCES editions(id) ON DELETE CASCADE,
  page_index INTEGER NOT NULL CHECK(page_index >= 0),
  kind TEXT NOT NULL CHECK(kind IN ('ad','not_ad')),
  source TEXT NOT NULL CHECK(source IN ('manual','auto')),
  created_at INTEGER NOT NULL,
  signature_id INTEGER REFERENCES ad_signatures(id) ON DELETE SET NULL,
  PRIMARY KEY(edition_id,page_index,kind)
) STRICT, WITHOUT ROWID;
CREATE INDEX mark_signature ON page_marks(signature_id);
