CREATE TABLE tag_aliases (
  id           INTEGER PRIMARY KEY,
  pattern      TEXT    NOT NULL,
  pattern_norm TEXT    NOT NULL UNIQUE,
  namespace    TEXT    CHECK (namespace IS NULL OR namespace IN
               ('author','circle','ip','character','content','language','group','attribute','source','type','personal')),
  name         TEXT,
  created_at   INTEGER NOT NULL,
  updated_at   INTEGER NOT NULL,
  CHECK ((namespace IS NULL) = (name IS NULL))
) STRICT;

CREATE INDEX tag_suggestions_label ON tag_suggestions(namespace, name_norm);
CREATE INDEX tag_vetoes_tag ON tag_vetoes(tag_id);
