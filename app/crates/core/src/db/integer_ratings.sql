-- 替换旧 CHECK，保留作品标识和外键。
ALTER TABLE works RENAME COLUMN rating TO legacy_rating;
ALTER TABLE works ADD COLUMN rating INTEGER CHECK (rating BETWEEN 1 AND 10);
UPDATE works SET rating = nullif((legacy_rating + 1) / 2, 0),
    rating_source = CASE WHEN legacy_rating > 0 THEN rating_source END
WHERE legacy_rating IS NOT NULL OR rating_source IS NOT NULL;
ALTER TABLE works DROP COLUMN legacy_rating;

UPDATE folder_rules SET
    meaning = CASE WHEN CAST(value AS INTEGER) = 0 THEN 'none' ELSE meaning END,
    value = nullif((CAST(value AS INTEGER) + 1) / 2, 0)
WHERE meaning = 'rating';

-- 预设必须是有效分数，旧零分回退到对应默认值。
UPDATE settings SET value = json_array(
    coalesce(nullif((json_extract(value,'$[0]') + 1) / 2,0),6),
    coalesce(nullif((json_extract(value,'$[1]') + 1) / 2,0),8),
    coalesce(nullif((json_extract(value,'$[2]') + 1) / 2,0),10))
WHERE key = 'folders.heart_ratings' AND json_valid(value);

-- v1 合集存显示分，上下界与作品同步四舍五入，保留半分边界上的成员。
UPDATE smart_collections SET query = json_set(query, '$.version', 2,
    '$.ratingMin', CASE WHEN json_extract(query,'$.ratingMin') IS NOT NULL
        THEN max(1, CAST(json_extract(query,'$.ratingMin') + 0.5 AS INTEGER)) END,
    '$.ratingMax', CASE WHEN json_extract(query,'$.ratingMax') IS NOT NULL
        THEN max(1, CAST(json_extract(query,'$.ratingMax') + 0.5 AS INTEGER)) END)
WHERE json_valid(query) AND coalesce(json_extract(query,'$.version'),1) = 1;
