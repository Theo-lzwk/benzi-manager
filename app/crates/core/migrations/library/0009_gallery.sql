ALTER TABLE tag_suggestions RENAME TO previous_suggestions;
DROP INDEX tag_suggestions_pending;
DROP INDEX tag_suggestions_pending_work;
CREATE TABLE tag_suggestions (
  -- 已处理的 ID 不得被新建议复用。
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  work_id    INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
  namespace  TEXT NOT NULL CHECK (namespace IN
             ('author','circle','ip','character','content','language','group','attribute','source','type','personal')),
  name       TEXT NOT NULL,
  name_norm  TEXT NOT NULL,
  confidence REAL NOT NULL CHECK (confidence BETWEEN 0 AND 1),
  origin     TEXT NOT NULL CHECK (origin IN ('filename','title','online')),
  state      TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','rejected')),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  online_alias TEXT,
  UNIQUE (work_id, namespace, name_norm)
) STRICT;
CREATE INDEX tag_suggestions_pending ON tag_suggestions(state, namespace, confidence);
CREATE INDEX tag_suggestions_pending_work ON tag_suggestions(work_id) WHERE state='pending';

INSERT INTO tag_suggestions SELECT *,NULL FROM previous_suggestions;
-- 保留已删除建议占用的自增编号。
UPDATE sqlite_sequence SET seq=max(seq,coalesce((SELECT seq FROM sqlite_sequence WHERE name='previous_suggestions'),0)) WHERE name='tag_suggestions';
DROP TABLE previous_suggestions;
CREATE INDEX tag_suggestions_label ON tag_suggestions(namespace, name_norm);

CREATE TABLE work_online_refs (
  work_id INTEGER PRIMARY KEY REFERENCES works(id) ON DELETE CASCADE,
  site TEXT NOT NULL CHECK(site='eh'),
  gid INTEGER NOT NULL,
  token TEXT NOT NULL,
  fetched_at INTEGER NOT NULL
) STRICT;
