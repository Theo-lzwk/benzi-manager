CREATE TABLE reading_sessions (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  edition_id   INTEGER NOT NULL REFERENCES editions(id) ON DELETE CASCADE,
  started_at   INTEGER NOT NULL,
  ended_at     INTEGER NOT NULL,
  start_page   INTEGER NOT NULL,
  end_page     INTEGER NOT NULL,
  max_page     INTEGER NOT NULL,
  page_count   INTEGER NOT NULL,
  pages_turned INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX reading_sessions_ended ON reading_sessions(ended_at DESC, id DESC);
CREATE INDEX reading_sessions_edition ON reading_sessions(edition_id, ended_at DESC);
