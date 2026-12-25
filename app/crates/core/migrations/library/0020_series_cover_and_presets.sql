ALTER TABLE series ADD COLUMN cover_edition_id INTEGER REFERENCES editions(id) ON DELETE SET NULL;

-- 查询使用桌面分值，包含下一颗整心之前的半分。
WITH presets(star, low, high) AS (VALUES (3,6,7.5),(4,8,9.5),(5,10,10))
INSERT OR IGNORE INTO smart_collections(name,query,position,created_at,updated_at)
SELECT star || '星喜欢', json_object('version',1,'ratingMin',low,'ratingMax',high),
       (SELECT coalesce(max(position),-1) FROM smart_collections) + row_number() OVER (ORDER BY star),
       unixepoch()*1000, unixepoch()*1000
FROM presets
WHERE NOT EXISTS (SELECT 1 FROM smart_collections WHERE name=star || '星喜欢');
