CREATE TABLE page_hashes (
  edition_id INTEGER NOT NULL,
  page_index INTEGER NOT NULL,
  rev TEXT NOT NULL,
  hash INTEGER NOT NULL,
  PRIMARY KEY(edition_id,page_index)
) STRICT, WITHOUT ROWID;
