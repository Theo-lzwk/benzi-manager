ALTER TABLE work_online_refs RENAME TO previous_work_online_refs;
CREATE TABLE work_online_refs (
    work_id INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
    provider TEXT NOT NULL,
    external_id TEXT NOT NULL,
    extra_json TEXT,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (work_id, provider, external_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX work_online_refs_work ON work_online_refs(work_id, fetched_at DESC);
INSERT INTO work_online_refs(work_id, provider, external_id, extra_json, fetched_at)
SELECT work_id, site, CAST(gid AS TEXT), json_object('token', token), fetched_at
FROM previous_work_online_refs;
DROP TABLE previous_work_online_refs;

ALTER TABLE tag_suggestions ADD COLUMN source_provider TEXT;
UPDATE tag_suggestions SET source_provider = 'eh' WHERE origin = 'online';
