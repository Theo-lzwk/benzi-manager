-- 按原词精确索引；同一升级事务内用既有规范化算法回填。
ALTER TABLE local_evidence ADD COLUMN raw_ns TEXT NOT NULL DEFAULT '';
ALTER TABLE local_evidence ADD COLUMN raw_norm TEXT NOT NULL DEFAULT '';
CREATE INDEX local_raw_key ON local_evidence(raw_ns,raw_norm) WHERE active=1;

CREATE TABLE reading_policy (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 mode TEXT NOT NULL DEFAULT 'learning' CHECK(mode IN ('manual','learning','curated')),
 authorized TEXT NOT NULL DEFAULT '[]' CHECK(json_type(authorized)='array'),
 revision INTEGER NOT NULL DEFAULT 1 CHECK(revision>0)
) STRICT;
INSERT INTO reading_policy(singleton) VALUES(1);

CREATE TABLE reading_targets (
 tag_id INTEGER PRIMARY KEY REFERENCES tags(id) ON DELETE CASCADE,
 identity TEXT NOT NULL UNIQUE DEFAULT(lower(hex(randomblob(16)))),
 favorite INTEGER NOT NULL DEFAULT 0 CHECK(favorite IN (0,1)),
 silenced INTEGER NOT NULL DEFAULT 0 CHECK(silenced IN (0,1)),
 next_prompt INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT INTO reading_targets(tag_id) SELECT id FROM tags;
CREATE TRIGGER reading_target_added AFTER INSERT ON tags
BEGIN
 INSERT INTO reading_targets(tag_id) VALUES(NEW.id);
 UPDATE reading_policy SET revision=revision+1;
END;
CREATE TRIGGER reading_target_deleted AFTER DELETE ON tags
BEGIN
 DELETE FROM settings WHERE key GLOB 'local.renamed.*' AND value=CAST(OLD.id AS TEXT);
 UPDATE reading_policy SET revision=revision+1;
END;
CREATE TRIGGER reading_target_renamed AFTER UPDATE OF name,namespace ON tags
BEGIN UPDATE reading_policy SET revision=revision+1; END;
CREATE TRIGGER reading_options AFTER UPDATE OF enabled,rules,revision ON local_options
BEGIN
 UPDATE reading_policy SET revision=revision+1,authorized=CASE
  WHEN NEW.enabled<>OLD.enabled OR NEW.rules IS NOT OLD.rules THEN '[]' ELSE authorized END;
END;

-- active=-1 为拆分后的人工凭据，active=0 仅阅读自动来源，active=1 仅明确添加。移除关联同步撤回贡献。
CREATE TABLE reading_choices (
 work_id INTEGER NOT NULL, tag_id INTEGER NOT NULL,
 active INTEGER NOT NULL CHECK(active IN (-1,0,1)),
 PRIMARY KEY(work_id,tag_id),
 FOREIGN KEY(work_id,tag_id) REFERENCES work_tags(work_id,tag_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX reading_counts ON reading_choices(tag_id,active);
CREATE TABLE reading_keys (
 work_id INTEGER NOT NULL, tag_id INTEGER NOT NULL,
 namespace TEXT NOT NULL, key TEXT NOT NULL,
 PRIMARY KEY(work_id,tag_id,namespace,key),
 FOREIGN KEY(work_id,tag_id) REFERENCES reading_choices(work_id,tag_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE TABLE reading_denials (
 work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
 namespace TEXT NOT NULL, key TEXT NOT NULL,
 tag_id INTEGER REFERENCES tags(id) ON DELETE SET NULL,
 decision TEXT NOT NULL DEFAULT '',
 PRIMARY KEY(work_id,namespace,key)
) STRICT, WITHOUT ROWID;
CREATE INDEX reading_denial_target ON reading_denials(tag_id);
CREATE TABLE reading_blocks (
 id INTEGER PRIMARY KEY AUTOINCREMENT, tag_id INTEGER REFERENCES tags(id) ON DELETE SET NULL,
 namespace TEXT NOT NULL, key TEXT NOT NULL
) STRICT;
CREATE INDEX reading_block_targets ON reading_blocks(tag_id);
CREATE TABLE reading_block_keys (
 block_id INTEGER NOT NULL REFERENCES reading_blocks(id) ON DELETE CASCADE,
 namespace TEXT NOT NULL, key TEXT NOT NULL,
 PRIMARY KEY(block_id,namespace,key)
) STRICT, WITHOUT ROWID;
CREATE INDEX reading_block_names ON reading_block_keys(namespace,key);

CREATE TABLE reading_receipts (
 operation TEXT PRIMARY KEY, generation INTEGER NOT NULL, selection TEXT NOT NULL,
 work_id INTEGER NOT NULL, request TEXT NOT NULL, evidence TEXT NOT NULL,
 result TEXT NOT NULL, created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX reading_receipts_work ON reading_receipts(work_id,generation);
