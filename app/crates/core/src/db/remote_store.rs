//! 独立认证库只在宿主持有数据目录锁时打开。旧库只在首次接管时提供输入。
use super::{
    check_connection_files, check_database_files, open_sqlite, registration,
    repo::{remote, settings},
    LibraryDb,
};
use crate::{error::DbError, remote_access::Grant};
use rusqlite::{Connection, OpenFlags, Transaction};
use std::{fs, io::Write, path::Path};

const DATABASE: &str = "remote-access.db";
const MARKER: &str = "remote-access.json";
const SCHEMA: &str = "
CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL,updated_at INTEGER NOT NULL) STRICT;
CREATE TABLE authority(
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    instance TEXT NOT NULL,server_id TEXT NOT NULL,revision INTEGER NOT NULL,
    source TEXT,original_uid TEXT,original_generation TEXT
) STRICT;
CREATE TABLE scopes(
    session INTEGER PRIMARY KEY REFERENCES remote_sessions(id) ON DELETE CASCADE,
    negotiated INTEGER NOT NULL DEFAULT 0 CHECK(negotiated IN (0,1)),
    selected TEXT,epoch TEXT NOT NULL UNIQUE
) STRICT;
CREATE TABLE grants(
    session INTEGER NOT NULL,uid TEXT NOT NULL,generation TEXT NOT NULL,
    role TEXT NOT NULL CHECK(role IN ('admin','reader')),
    PRIMARY KEY(session,uid)
) STRICT;
CREATE TRIGGER remove_grants AFTER DELETE ON remote_sessions BEGIN
    DELETE FROM grants WHERE session=OLD.id;
END;";

type Legacy<'a> = (&'a LibraryDb, &'a str, u64);

fn identifier() -> Result<String, DbError> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(DbError::Random)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

fn check_directory(data: &Path) -> Result<(), DbError> {
    let metadata = fs::symlink_metadata(data)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(DbError::WrongApplication);
        }
    }
    if !metadata.is_dir() {
        return Err(DbError::WrongApplication);
    }
    Ok(())
}

// 首次建库先持久化意图，再在该随机身份专属的临时库中完成事务。
// 最后分别重命名数据库和意图。已发布的标记丢失后，不存在允许补发的意图。
const PENDING: &str = "remote-access.pending";
#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Marker {
    instance: String,
    source: Option<String>,
}

impl Marker {
    fn read(path: &Path) -> Result<Self, DbError> {
        check_database_files(path)?;
        if fs::metadata(path)?.len() > 256 {
            return Err(DbError::MigrationHistory);
        }
        let value: Self =
            serde_json::from_slice(&fs::read(path)?).map_err(|_| DbError::MigrationHistory)?;
        if !registration::is_id(&value.instance)
            || value
                .source
                .as_ref()
                .is_some_and(|s| !registration::is_id(s))
        {
            return Err(DbError::MigrationHistory);
        }
        Ok(value)
    }
    fn begin(data: &Path, legacy: Option<Legacy<'_>>) -> Result<Self, DbError> {
        let value = Self {
            instance: identifier()?,
            source: legacy.map(|l| l.1.to_owned()),
        };
        let bytes = serde_json::to_vec(&value).map_err(|_| DbError::MigrationHistory)?;
        let temp = data.join(format!("remote-access-{}.tmp", value.instance));
        let mut file = fs::File::create_new(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(temp, data.join(PENDING))?;
        Ok(value)
    }
    fn stage(&self, data: &Path) -> std::path::PathBuf {
        data.join(format!("remote-access-{}.db", self.instance))
    }
    fn verify(&self, c: &Connection) -> Result<(), DbError> {
        registration::check_integrity(c)?;
        let valid: bool = c.query_row(
            "SELECT instance=?1 AND source IS ?2 FROM authority WHERE singleton=1",
            (&self.instance, &self.source),
            |r| r.get(0),
        )?;
        if !valid {
            return Err(DbError::MigrationHistory);
        }
        remote::get(c)?;
        Ok(())
    }
}

fn connect(path: &Path) -> Result<Connection, DbError> {
    let c = open_sqlite(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    check_connection_files(&c)?;
    c.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA synchronous=EXTRA; PRAGMA trusted_schema=OFF;",
    )?;
    Ok(c)
}

fn no_sidecars(path: &Path) -> Result<(), DbError> {
    for suffix in super::DATABASE_SUFFIXES.iter().filter(|s| !s.is_empty()) {
        if super::database_path(path, suffix).try_exists()? {
            return Err(DbError::MigrationHistory);
        }
    }
    Ok(())
}

fn prepare(
    data: &Path,
    marker: &Marker,
    legacy: Option<Legacy<'_>>,
    now: i64,
) -> Result<(), DbError> {
    let stage = marker.stage(data);
    check_database_files(&stage)?;
    if !stage.try_exists()? {
        no_sidecars(&stage)?;
        fs::File::create_new(&stage)?;
    }
    let mut c = connect(&stage)?;
    // SQLite 自动回滚中断的建表事务。仅自己的空暂存库可继续初始化。
    if !c.prepare("SELECT 1 FROM sqlite_schema")?.exists([])? {
        let tx = c.transaction()?;
        tx.execute_batch(include_str!(
            "../../migrations/library/0017_remote_sessions.sql"
        ))?;
        tx.execute_batch(include_str!(
            "../../migrations/library/0018_remote_device_id.sql"
        ))?;
        tx.execute_batch(include_str!(
            "../../migrations/library/0019_remote_roles.sql"
        ))?;
        tx.execute_batch(SCHEMA)?;
        let server = if let Some((source, uid, generation)) = legacy {
            source.read(|conn| import(&tx, conn, uid, generation, now))?
        } else {
            identifier()?
        };
        tx.execute(
            "INSERT INTO authority VALUES(1,?1,?2,1,?3,?3,?4)",
            (
                &marker.instance,
                server,
                &marker.source,
                legacy.map(|s| s.2.to_string()),
            ),
        )?;
        tx.commit()?;
    }
    marker.verify(&c)?;
    drop(c);
    check_database_files(&stage)?;
    no_sidecars(&stage)?;
    Ok(())
}

pub(crate) struct Store {
    pub connection: Connection,
    marker: Marker,
}

impl Store {
    pub fn open(
        data: &Path,
        legacy: Option<Legacy<'_>>,
        now: i64,
        existing: bool,
    ) -> Result<Self, DbError> {
        check_directory(data)?;
        let data = fs::canonicalize(data)?;
        let path = data.join(DATABASE);
        let marker = data.join(MARKER);
        let pending = data.join(PENDING);
        check_database_files(&path)?;
        check_database_files(&marker)?;
        check_database_files(&pending)?;
        if let Some((source, uid, generation)) = legacy {
            let revoking = data.join("revoking-remote.json");
            check_database_files(&revoking)?;
            if generation != 1
                || source.path() != data.join("library.db")
                || revoking.try_exists()?
                || source.read(registration::identity)? != uid
            {
                return Err(DbError::MigrationHistory);
            }
        }
        if !marker.try_exists()? {
            if existing {
                return Err(DbError::MigrationHistory);
            }
            let intent = if pending.try_exists()? {
                Marker::read(&pending)?
            } else {
                if path.try_exists()? {
                    return Err(DbError::MigrationHistory);
                }
                no_sidecars(&path)?;
                Marker::begin(&data, legacy)?
            };
            if intent.source.as_deref() != legacy.map(|l| l.1) {
                return Err(DbError::MigrationHistory);
            }
            let stage = intent.stage(&data);
            if !path.try_exists()? {
                no_sidecars(&path)?;
                prepare(&data, &intent, legacy, now)?;
                fs::rename(stage, &path)?;
            } else if stage.try_exists()? {
                return Err(DbError::MigrationHistory);
            }
            intent.verify(&connect(&path)?)?;
            fs::rename(&pending, &marker)?;
        }
        if pending.try_exists()? || !path.try_exists()? {
            return Err(DbError::MigrationHistory);
        }
        let marker = Marker::read(&marker)?;
        if !existing && marker.source.as_deref() != legacy.map(|l| l.1) {
            return Err(DbError::MigrationHistory);
        }
        let connection = connect(&path)?;
        marker.verify(&connection)?;
        // 首次无来源的启动只可能产生空库；带凭据或历史修改的文件必须匹配宿主登记。
        if !existing
            && legacy.is_none()
            && connection
                .prepare(
                    "SELECT 1 FROM settings UNION ALL SELECT 1 FROM remote_sessions
             UNION ALL SELECT 1 FROM grants UNION ALL SELECT 1 FROM authority WHERE revision<>1",
                )?
                .exists([])?
        {
            return Err(DbError::MigrationHistory);
        }
        let store = Self { connection, marker };
        store.verify()?;
        if let Some((source, _, _)) = legacy {
            // 标记落盘后才能清理旧登录材料。崩溃重试只重复清理，不再覆盖全局状态。
            source.write_checkpointed(|tx| {
                remote::revoke(tx, None)?;
                tx.execute("DELETE FROM settings WHERE key LIKE 'remote.%'", [])?;
                Ok(())
            })?;
        }
        Ok(store)
    }

    pub(crate) fn instance(&self) -> &str {
        &self.marker.instance
    }

    pub fn verify(&self) -> Result<(), DbError> {
        check_connection_files(&self.connection)?;
        let dir = self
            .connection
            .path()
            .and_then(|p| Path::new(p).parent())
            .ok_or(DbError::WrongApplication)?;
        check_directory(dir)?;
        if Marker::read(&dir.join(MARKER))? != self.marker {
            return Err(DbError::MigrationHistory);
        }
        Ok(())
    }
}
fn import(
    tx: &Transaction<'_>,
    source: &Connection,
    uid: &str,
    generation: u64,
    now: i64,
) -> Result<String, DbError> {
    let snapshot = source.unchecked_transaction()?;
    if registration::identity(&snapshot)? != uid {
        return Err(DbError::MigrationHistory);
    }
    let config = remote::get(&snapshot)?;
    let original = Grant {
        library_uid: uid.to_owned(),
        data_generation: generation,
        role: "admin".into(),
    };
    if config.password_hash.is_some()
        || (config.guest_enabled && config.guest_password_hash.is_some())
    {
        original.insert(tx, 0)?;
    }
    {
        let mut stmt = snapshot.prepare(
            "SELECT id,token_hash,device_name,user_agent,created_at,last_seen_at,
                    expires_at,device_id,role,user_id FROM remote_sessions
             WHERE expires_at>?1 AND (role='admin' OR ?2)",
        )?;
        let mut rows = stmt.query((now, config.guest_enabled))?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            if id <= 0 {
                return Err(DbError::MigrationHistory);
            }
            let fields = (0..10)
                .map(|i| r.get::<_, rusqlite::types::Value>(i))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            tx.execute(
                "INSERT INTO remote_sessions(id,token_hash,device_name,user_agent,created_at,
                    last_seen_at,expires_at,device_id,role,user_id)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                rusqlite::params_from_iter(fields),
            )?;
            original.insert(tx, id)?;
            tx.execute(
                "INSERT INTO scopes(session,selected,epoch) VALUES(?1,?2,?3)",
                (id, uid, crate::remote_access::epoch()?),
            )?;
        }
    }
    remote::set(tx, config, now)?;
    Ok(settings::get_meta(&snapshot)?.db_uuid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    #[test]
    fn remote_access_resumes_only_its_own_unpublished_stage() {
        for boundary in 0..4 {
            let dir = tempdir().unwrap();
            let data = dir.path();
            let db = LibraryDb::open(data).unwrap();
            let uid = db.read(registration::identity).unwrap();
            db.write(|tx| remote::create_session(tx, [1; 32], "", "", None, 1).map(|_| ()))
                .unwrap();
            let legacy = Some((&db, uid.as_str(), 1));
            let intent = Marker::begin(data, legacy).unwrap();
            let stage = intent.stage(data);
            if boundary == 1 {
                fs::File::create_new(&stage).unwrap();
            }
            if boundary >= 2 {
                prepare(data, &intent, legacy, 2).unwrap();
                // 已经提交时，重新打开只能续做发布和清理，不能再读取源会话。
                db.write(|tx| remote::create_session(tx, [2; 32], "", "", None, 2).map(|_| ()))
                    .unwrap();
            }
            if boundary == 3 {
                fs::rename(&stage, data.join(DATABASE)).unwrap();
            }
            assert!(Store::open(data, None, 3, false).is_err());
            assert!(Store::open(data, legacy, 3, true).is_err());
            let s = Store::open(data, legacy, 3, false).unwrap();
            assert_eq!(remote::list(&s.connection, 3).unwrap().len(), 1);
            assert!(remote::lookup(&s.connection, [1; 32], 3).unwrap().is_some());
            assert!(db.read(|c| remote::list(c, 3)).unwrap().is_empty());
            assert!(!stage.exists());
            assert!(!data.join(PENDING).exists());
            assert!(data.join(MARKER).exists());
        }
    }
}
