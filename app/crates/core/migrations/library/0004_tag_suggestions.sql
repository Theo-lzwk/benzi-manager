CREATE TABLE tag_suggestions (
  -- 已处理的 ID 不得被新建议复用。
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  work_id    INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
  namespace  TEXT NOT NULL CHECK (namespace IN
             ('author','circle','ip','character','content','language','group','attribute','source','type','personal')),
  name       TEXT NOT NULL,
  name_norm  TEXT NOT NULL,
  confidence REAL NOT NULL CHECK (confidence BETWEEN 0 AND 1),
  origin     TEXT NOT NULL CHECK (origin IN ('filename','title')),
  state      TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','rejected')),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  UNIQUE (work_id, namespace, name_norm)
) STRICT;
CREATE INDEX tag_suggestions_pending ON tag_suggestions(state, namespace, confidence);
CREATE INDEX tag_suggestions_pending_work ON tag_suggestions(work_id) WHERE state='pending';
