ALTER TABLE remote_sessions ADD COLUMN role TEXT NOT NULL DEFAULT 'admin' CHECK (role IN ('admin', 'reader'));
ALTER TABLE remote_sessions ADD COLUMN user_id INTEGER NOT NULL DEFAULT 1;
