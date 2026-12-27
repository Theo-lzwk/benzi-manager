ALTER TABLE tag_suggestions RENAME TO previous_suggestions;
DROP INDEX tag_suggestions_pending;
DROP INDEX tag_suggestions_label;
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
  origin     TEXT NOT NULL CHECK (origin IN ('filename','title','online','local')),
  state      TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','rejected')),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  online_alias TEXT,
  source_provider TEXT,
  UNIQUE (work_id, namespace, name_norm)
) STRICT;
CREATE INDEX tag_suggestions_pending ON tag_suggestions(state, namespace, confidence);
CREATE INDEX tag_suggestions_pending_work ON tag_suggestions(work_id) WHERE state='pending';

INSERT INTO tag_suggestions SELECT * FROM previous_suggestions;
-- 保留已删除建议占用的自增编号。
INSERT INTO sqlite_sequence(name,seq)
SELECT 'tag_suggestions',seq FROM sqlite_sequence WHERE name='previous_suggestions'
 AND NOT EXISTS(SELECT 1 FROM sqlite_sequence WHERE name='tag_suggestions');
UPDATE sqlite_sequence SET seq=max(seq,coalesce((SELECT seq FROM sqlite_sequence WHERE name='previous_suggestions'),0)) WHERE name='tag_suggestions';
DROP TABLE previous_suggestions;
CREATE INDEX tag_suggestions_label ON tag_suggestions(namespace, name_norm);


-- 当前仅开放单库。身份与授权、作业和证据随库备份，不能从外部配置推导。
CREATE TABLE local_options (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 uid TEXT NOT NULL UNIQUE CHECK(length(uid)=32 AND uid NOT GLOB '*[^0-9a-f]*'),
 enabled INTEGER NOT NULL DEFAULT 0, on_scan INTEGER NOT NULL DEFAULT 0,
 auto_confirmed INTEGER NOT NULL DEFAULT 0,
 rules TEXT, revision INTEGER NOT NULL DEFAULT 1, watermark INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT INTO local_options(singleton,uid) VALUES(1,(SELECT lower(replace(value,'-','')) FROM meta WHERE key='db_uuid'));

CREATE TABLE local_batches (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 uid TEXT NOT NULL REFERENCES local_options(uid),
 revision INTEGER NOT NULL, rules TEXT NOT NULL,
 root_id INTEGER, scope TEXT NOT NULL, state TEXT NOT NULL, created_at INTEGER NOT NULL,
 total INTEGER NOT NULL DEFAULT 0, counts TEXT NOT NULL, job_id INTEGER
) STRICT;
CREATE TABLE local_scopes (
 batch INTEGER NOT NULL REFERENCES local_batches(id) ON DELETE CASCADE,
 dir TEXT NOT NULL, PRIMARY KEY(batch,dir)
) STRICT, WITHOUT ROWID;
CREATE INDEX local_queued ON local_batches(root_id,scope,state);
CREATE TABLE local_items (
 batch INTEGER NOT NULL REFERENCES local_batches(id) ON DELETE CASCADE,
 work INTEGER NOT NULL, state TEXT NOT NULL DEFAULT 'queued',
 stamp TEXT, counts TEXT, reason TEXT, attempts INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(batch,work)
) STRICT, WITHOUT ROWID;
CREATE INDEX local_next ON local_items(batch,state,work);
CREATE INDEX local_previous ON local_items(work,batch);

CREATE TABLE local_evidence (
 batch INTEGER NOT NULL, work INTEGER NOT NULL,
 edition INTEGER NOT NULL, revision TEXT NOT NULL, parser INTEGER NOT NULL,
 source TEXT NOT NULL, gallery INTEGER, raw TEXT NOT NULL, ns TEXT NOT NULL, norm TEXT NOT NULL,
 active INTEGER NOT NULL DEFAULT 1,
 PRIMARY KEY(batch,work,edition,ns,norm),
 FOREIGN KEY(batch,work) REFERENCES local_items(batch,work) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX local_origin ON local_evidence(work,ns,norm,edition,revision);
CREATE TABLE local_changes (
 batch INTEGER NOT NULL, work INTEGER NOT NULL, ns TEXT NOT NULL, norm TEXT NOT NULL,
 kind TEXT NOT NULL, target INTEGER NOT NULL, stamp INTEGER NOT NULL,
 protected INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(batch,work,ns,norm),
 FOREIGN KEY(batch,work) REFERENCES local_items(batch,work) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX local_tag_changes ON local_changes(target,work,kind);
-- 修改过再改回也不能撤销。对手改、合并、接受和删除都作保守保护。

CREATE TRIGGER local_protect_work_tags_UPDATE AFTER UPDATE ON work_tags
BEGIN
 UPDATE local_changes SET protected=1 WHERE target=OLD.tag_id AND work=OLD.work_id AND kind='auto';
END;

CREATE TRIGGER local_protect_work_tags_DELETE AFTER DELETE ON work_tags
BEGIN
 UPDATE local_changes SET protected=1 WHERE target=OLD.tag_id AND work=OLD.work_id AND kind='auto';
END;

CREATE TRIGGER local_protect_tag_suggestions_UPDATE AFTER UPDATE ON tag_suggestions
BEGIN
 UPDATE local_changes SET protected=1 WHERE target=OLD.id AND kind='pending';
END;

CREATE TRIGGER local_protect_tag_suggestions_DELETE AFTER DELETE ON tag_suggestions
BEGIN
 UPDATE local_changes SET protected=1 WHERE target=OLD.id AND kind='pending';
END;

CREATE TRIGGER local_protect_tags_UPDATE AFTER UPDATE ON tags
BEGIN
 UPDATE local_changes SET protected=1 WHERE target=OLD.id AND kind='auto';
END;

CREATE TRIGGER local_protect_tags_DELETE AFTER DELETE ON tags
BEGIN
 UPDATE local_changes SET protected=1 WHERE target=OLD.id AND kind='auto';
END;
CREATE TRIGGER local_job_end AFTER UPDATE OF state ON jobs
WHEN NEW.kind='local_import' AND NEW.state IN ('cancelled','failed')
BEGIN
 UPDATE local_batches SET state=CASE WHEN NEW.state='failed' THEN 'partial' ELSE 'cancelled' END
 WHERE job_id=NEW.id AND uid=json_extract(NEW.payload,'$.uid') AND state IN ('queued','running');
END;
