CREATE TABLE smart_collections (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  query TEXT NOT NULL,
  position INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
) STRICT;

-- tags 的整数主键可复用。删除时标记旧引用，避免同号新标签误入合集。
CREATE TRIGGER smart_collections_tag_deleted AFTER DELETE ON tags
BEGIN
  UPDATE smart_collections
     SET query = json_set(query, '$.deletedTags.' || OLD.id, 1)
   WHERE json_extract(query, '$.tagNames.' || OLD.id) IS NOT NULL;
END;
