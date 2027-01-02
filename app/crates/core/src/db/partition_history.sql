-- 历史证据仍属于本作及其版本，不在另存或迁出的库中充当用户新选择。
-- 只标记实际保留的旧批次，之后正常导入的批次不受此限制。
CREATE TABLE local_history (
  batch INTEGER PRIMARY KEY REFERENCES local_batches(id) ON DELETE CASCADE
) STRICT;

-- 一份证据只记录同一作品上仍可核对的改名结果。活动证据保留原有授权语义。
-- 已归档的记录还须随归档标记一起删除。两者都不保存全局对照、标签 ID 或执行权限。
CREATE TABLE local_history_targets (
  batch INTEGER NOT NULL,
  work INTEGER NOT NULL,
  edition INTEGER NOT NULL,
  ns TEXT NOT NULL,
  norm TEXT NOT NULL,
  target_ns TEXT NOT NULL CHECK(length(target_ns)>0),
  target_norm TEXT NOT NULL CHECK(length(target_norm)>0),
  archived_batch INTEGER REFERENCES local_history(batch) ON DELETE CASCADE
    CHECK(archived_batch IS NULL OR archived_batch=batch),
  PRIMARY KEY(batch,work,edition,ns,norm),
  FOREIGN KEY(batch,work,edition,ns,norm)
    REFERENCES local_evidence(batch,work,edition,ns,norm) ON DELETE CASCADE ON UPDATE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TRIGGER local_history_targets_insert BEFORE INSERT ON local_history_targets
WHEN NEW.archived_batch IS NOT (SELECT batch FROM local_history WHERE batch=NEW.batch)
BEGIN SELECT RAISE(ABORT,'local history mismatch'); END;

-- 统一改名会变更证据的规范键，不能借更新证据把绑定迁给不同作品、版本或批次。
CREATE TRIGGER local_history_targets_update BEFORE UPDATE OF batch,work,edition,archived_batch ON local_history_targets
WHEN NEW.batch<>OLD.batch OR NEW.work<>OLD.work OR NEW.edition<>OLD.edition
  OR NEW.archived_batch IS NOT (SELECT batch FROM local_history WHERE batch=NEW.batch)
BEGIN SELECT RAISE(ABORT,'local history mismatch'); END;

CREATE TRIGGER local_history_targets_archive AFTER INSERT ON local_history
BEGIN
  UPDATE local_history_targets SET archived_batch=NEW.batch WHERE batch=NEW.batch AND archived_batch IS NULL;
END;

-- 同一规范键的失效证据被另一个原词重新占用，不能沿用前一个原词的手改目标。
CREATE TRIGGER local_history_targets_raw AFTER UPDATE OF raw ON local_evidence
WHEN NEW.raw<>OLD.raw
BEGIN
  DELETE FROM local_history_targets WHERE batch=NEW.batch AND work=NEW.work
    AND edition=NEW.edition AND ns=NEW.ns AND norm=NEW.norm;
END;
