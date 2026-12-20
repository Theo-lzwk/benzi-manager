ALTER TABLE remote_sessions ADD COLUMN device_id TEXT;
CREATE INDEX remote_sessions_device ON remote_sessions(device_id) WHERE device_id IS NOT NULL;
