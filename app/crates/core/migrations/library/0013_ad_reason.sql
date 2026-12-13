ALTER TABLE page_marks ADD COLUMN reason TEXT CHECK(reason IN ('signature','filename','qr','run'));
UPDATE page_marks SET reason='signature' WHERE source='auto';
ALTER TABLE editions ADD COLUMN ad_rev TEXT;
