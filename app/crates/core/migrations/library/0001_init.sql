-- 程序自身信息：db_uuid（建库时随机生成）、created_at、created_by_version
CREATE TABLE meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;

CREATE TABLE schema_migrations (
  version     INTEGER PRIMARY KEY,
  name        TEXT    NOT NULL,
  checksum    TEXT    NOT NULL,
  applied_at  INTEGER NOT NULL,
  app_version TEXT    NOT NULL
) STRICT;

-- 卷（§8）。identity = 卷序列号
CREATE TABLE volumes (
  id           INTEGER PRIMARY KEY,
  serial       INTEGER NOT NULL UNIQUE,      -- 卷序列号（u32）
  guid_path    TEXT,                         -- \\?\Volume{…}\，辅助识别
  label        TEXT,
  fs_name      TEXT,                         -- NTFS / exFAT …
  bus_type     TEXT    NOT NULL DEFAULT 'unknown'
               CHECK (bus_type IN ('usb','sata','nvme','sas','scsi','virtual','unknown')),
  seek_penalty INTEGER CHECK (seek_penalty IN (0,1)),   -- 1 = 机械硬盘；NULL = 未知
  last_mount   TEXT,                         -- 最近一次挂载点，例如 'J:\'
  last_seen_at INTEGER NOT NULL
) STRICT;

CREATE TABLE roots (
  id                INTEGER PRIMARY KEY AUTOINCREMENT,   -- D1.3：删除后 id 不复用，旧任务不会指向新根
  volume_id         INTEGER NOT NULL REFERENCES volumes(id),
  rel_path          TEXT    NOT NULL,         -- 相对卷根
  display_name      TEXT    NOT NULL,
  enabled           INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  added_at          INTEGER NOT NULL,
  last_full_scan_at INTEGER,
  last_check_at     INTEGER,
  UNIQUE (volume_id, rel_path)
) STRICT;

-- 目录快照：增量检查用（R002 D8）。只记目录，不记文件
CREATE TABLE dirs (
  id           INTEGER PRIMARY KEY,
  root_id      INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
  parent_id    INTEGER REFERENCES dirs(id) ON DELETE CASCADE,
  rel_path     TEXT    NOT NULL,
  mtime_ns     INTEGER NOT NULL,
  kind         TEXT    NOT NULL CHECK (kind IN ('book','category','multivolume','other')),
  image_count  INTEGER NOT NULL DEFAULT 0,   -- 直接包含的页面图片数
  subdir_count INTEGER NOT NULL DEFAULT 0,
  seen_scan_id INTEGER NOT NULL,
  UNIQUE (root_id, rel_path)
) STRICT;
CREATE INDEX dirs_parent ON dirs(parent_id);

CREATE TABLE works (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  kind          TEXT    NOT NULL DEFAULT 'comic' CHECK (kind IN ('comic','audio','video','game')),
  title         TEXT    NOT NULL,
  title_norm    TEXT    NOT NULL,            -- P1：NFKC + 小写；P2 换成完整归一化管线
  rating        INTEGER CHECK (rating BETWEEN 0 AND 20),   -- 单位 0.5 分：0–20 对应 0–10 分
  rating_source TEXT    CHECK (rating_source IN ('manual','folder')),
  acquired_at   INTEGER,                      -- 文件夹「入库时间段」推出的时间
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL
) STRICT;
CREATE INDEX works_title_norm ON works(title_norm);

CREATE TABLE editions (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  work_id       INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
  root_id       INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
  dir_id        INTEGER REFERENCES dirs(id) ON DELETE SET NULL,  -- 文件夹本：自身目录；压缩包：所在目录
  rel_path      TEXT    NOT NULL,
  name          TEXT    NOT NULL,            -- 目录名 / 压缩包文件名去掉扩展名
  format        TEXT    NOT NULL CHECK (format IN ('folder','zip','cbz')),
  size_bytes    INTEGER NOT NULL,            -- 文件夹本：页面文件大小之和
  mtime_ns      INTEGER NOT NULL,            -- 文件夹本：目录的修改时间
  page_count    INTEGER NOT NULL,
  fp            BLOB    CHECK (fp IS NULL OR length(fp) = 16),   -- §7
  fp_algo       INTEGER,
  fp_at         INTEGER,
  status        TEXT    NOT NULL DEFAULT 'ok' CHECK (status IN ('ok','missing','unreadable')),
  missing_since INTEGER,
  error_code    TEXT,                         -- status = 'unreadable' 时的错误码（§6）
  added_at      INTEGER NOT NULL,            -- 第一次入库时间
  updated_at    INTEGER NOT NULL,
  seen_scan_id  INTEGER NOT NULL,
  UNIQUE (root_id, rel_path)
) STRICT;
CREATE INDEX editions_work ON editions(work_id);
CREATE INDEX editions_dir ON editions(dir_id);
CREATE INDEX editions_fp ON editions(fp) WHERE fp IS NOT NULL;
CREATE INDEX editions_added ON editions(added_at);

-- 简易查看器的阅读进度（P1）。P3 的阅读会话另建表
CREATE TABLE progress (
  edition_id INTEGER PRIMARY KEY REFERENCES editions(id) ON DELETE CASCADE,
  page       INTEGER NOT NULL,               -- 0 起
  page_count INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE tags (
  id         INTEGER PRIMARY KEY,
  namespace  TEXT    NOT NULL CHECK (namespace IN
             ('author','circle','ip','character','content','language','group','attribute','source','type','personal')),
  name       TEXT    NOT NULL,
  name_norm  TEXT    NOT NULL,               -- NFKC + 小写 + 去首尾空白
  created_at INTEGER NOT NULL,
  UNIQUE (namespace, name_norm)
) STRICT;

CREATE TABLE work_tags (
  work_id    INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
  tag_id     INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  source     TEXT    NOT NULL CHECK (source IN ('manual','plugin','rule','folder','filename')),
  confidence REAL    NOT NULL DEFAULT 1.0 CHECK (confidence BETWEEN 0 AND 1),
  confirmed  INTEGER NOT NULL DEFAULT 0 CHECK (confirmed IN (0,1)),
  created_at INTEGER NOT NULL,
  PRIMARY KEY (work_id, tag_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX work_tags_tag ON work_tags(tag_id);

-- 被手动删除过的自动标签：之后的自动规则不再加回（R001 4.3）
CREATE TABLE tag_vetoes (
  work_id    INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
  tag_id     INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (work_id, tag_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE series (
  id         INTEGER PRIMARY KEY,
  name       TEXT    NOT NULL,
  name_norm  TEXT    NOT NULL UNIQUE,
  source     TEXT    NOT NULL CHECK (source IN ('manual','folder','rule')),
  created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE work_series (
  work_id   INTEGER NOT NULL REFERENCES works(id) ON DELETE CASCADE,
  series_id INTEGER NOT NULL REFERENCES series(id) ON DELETE CASCADE,
  ordinal   REAL,                             -- 系列内序号，可以是 2.5 这类
  source    TEXT    NOT NULL CHECK (source IN ('manual','folder','rule')),
  PRIMARY KEY (work_id, series_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX work_series_series ON work_series(series_id, ordinal);

-- 文件夹含义映射（R001 5.2，§1.6）
CREATE TABLE folder_rules (
  id         INTEGER PRIMARY KEY,
  root_id    INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
  rel_path   TEXT    NOT NULL,
  meaning    TEXT    NOT NULL CHECK (meaning IN
             ('none','acquired','event','rating','author','circle','type','personal_tag',
              'series','single','author_container','topic_container','ignore')),
  value      TEXT,                            -- 含义相关的值，见 §1.6
  source     TEXT    NOT NULL CHECK (source IN ('manual','suggested')),
  updated_at INTEGER NOT NULL,
  UNIQUE (root_id, rel_path)
) STRICT;

-- 后台任务队列（R002 D10，§1.5）
CREATE TABLE jobs (
  id           INTEGER PRIMARY KEY,
  kind         TEXT    NOT NULL,
  priority     INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 3),
  state        TEXT    NOT NULL CHECK (state IN ('queued','running','done','failed','cancelled')),
  resource     TEXT    NOT NULL,              -- 'cpu' | 'io:<volume_id>' | 'db'
  target_kind  TEXT,                          -- 'edition' | 'root' | 'work' | NULL
  target_id    INTEGER,
  dedupe_key   TEXT,                          -- 例如 'cover:123'
  payload      TEXT,                          -- JSON
  checkpoint   TEXT,                          -- JSON，断点继续用
  attempts     INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 3,
  not_before   INTEGER,                       -- 重试退避：此时间之前不取
  last_error   TEXT,                          -- 错误码（§6），不含文件名
  created_at   INTEGER NOT NULL,
  updated_at   INTEGER NOT NULL,
  started_at   INTEGER,
  finished_at  INTEGER
) STRICT;
CREATE UNIQUE INDEX jobs_dedupe ON jobs(dedupe_key) WHERE state IN ('queued','running');
CREATE INDEX jobs_pick ON jobs(state, priority, id);

CREATE TABLE scan_runs (
  id                INTEGER PRIMARY KEY,
  root_id           INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
  mode              TEXT    NOT NULL CHECK (mode IN ('full','incremental','watch','verify')),
  status            TEXT    NOT NULL CHECK (status IN ('running','ok','partial','failed','cancelled')),
  threads           INTEGER NOT NULL,
  started_at        INTEGER NOT NULL,
  finished_at       INTEGER,
  duration_ms       INTEGER,
  dirs_checked      INTEGER NOT NULL DEFAULT 0,
  dirs_changed      INTEGER NOT NULL DEFAULT 0,
  editions_added    INTEGER NOT NULL DEFAULT 0,
  editions_updated  INTEGER NOT NULL DEFAULT 0,
  editions_missing  INTEGER NOT NULL DEFAULT 0,
  editions_relinked INTEGER NOT NULL DEFAULT 0,
  issues            INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE TABLE scan_issues (
  id       INTEGER PRIMARY KEY,
  scan_id  INTEGER NOT NULL REFERENCES scan_runs(id) ON DELETE CASCADE,
  rel_path TEXT    NOT NULL,                  -- 相对根目录；只存在本地数据库里
  code     TEXT    NOT NULL,                  -- §6 的错误码
  detail   TEXT
) STRICT;
CREATE INDEX scan_issues_scan ON scan_issues(scan_id);

-- 设置：值为 JSON（§1.7）
CREATE TABLE settings (
  key        TEXT PRIMARY KEY,
  value      TEXT    NOT NULL,
  updated_at INTEGER NOT NULL
) STRICT;
