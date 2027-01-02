//! 从路径预检到登记发布。成功前不构造 Service、不启动后台工作。
use crate::{
    backup,
    error::{database, io},
    paths::{self, RegisteredRoot},
    registry::{self, recovery, Catalog, Record, Registry},
};
use benzi_core::{
    db::{
        registration::{self, Inspection},
        LibraryDb,
    },
    volumes::VolumeProbe,
};
use benzi_ipc::IpcError;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

mod runtime;
pub(crate) use runtime::{ReadReservation, ReadTarget, RuntimePool, Shutdown};

type Result<T> = std::result::Result<T, IpcError>;
pub(crate) const JOURNAL: &str = "register-library.json";

#[derive(Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Registration {
    before: Inspection,
    generation: u64,
    restoring: bool,
}

// 区分首建中断与丢失登记的空根清单。初始化对象不允许出现在任何已有业务库。
const INITIAL: paths::RootPaths = paths::RootPaths::Initializing {
    format_version: 1,
    initializing: true,
    roots: [],
};

fn first_install(data: &Path) -> Result<bool> {
    Ok(registry::load::<paths::RootPaths>(&data.join("roots.json"))? == Some(INITIAL))
}

pub(crate) fn has_legacy_assets(data: &Path) -> Result<bool> {
    has_assets(data, false)
}

fn has_assets(data: &Path, initializing: bool) -> Result<bool> {
    for asset in [
        "library.db",
        "library.db-shm",
        "library.db-wal",
        "library.db-journal",
        "thumbs.db",
        "thumbs.db-wal",
        "thumbs.db-shm",
        "thumbs.db-journal",
        "roots.json",
        "ui-prefs.json",
        "auto-backups.json",
        "backups",
        backup::PENDING,
        crate::remote::REVOKING,
        JOURNAL,
    ] {
        if asset == "roots.json"
            && (initializing
                || (data.join("registry.json").is_file()
                    && (first_install(data)?
                        || matches!(registry::load(&data.join(asset))?,Some(paths::RootPaths::Versioned{format_version:1,roots:Some(roots)}) if roots.is_empty()))))
        {
            continue;
        }
        if data.join(asset).try_exists().map_err(io)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn preflight(data: &Path, probe: &dyn VolumeProbe) -> Result<Option<Registry>> {
    paths::check_file_destination(&data.join(JOURNAL))?;
    paths::check_file_destination(&data.join(crate::remote::REVOKING))?;
    paths::check_file_destination(&data.join("create-library.json"))?;
    let index = Registry::load(data)?;
    if first_install(data)? {
        // 只容许启动自身带来的非业务资产。不能凭一张标记接管其他已初始化目录。
        for entry in fs::read_dir(data).map_err(io)? {
            let entry = entry.map_err(io)?;
            if !matches!(
                entry.file_name().to_str(),
                Some("roots.json" | "registry.json" | "benzi.lock" | "logs" | "webview2")
            ) {
                return Err(recovery("首建目录包含未登记资产"));
            }
        }
        if index
            .as_ref()
            .is_some_and(|i| i != &Registry::initial(None))
            || has_assets(data, true)?
        {
            return Err(recovery("首建标记与现有资产冲突"));
        }
        return Ok(index);
    }
    if let Some(index) = &index {
        index.preflight(data, probe)?;
        if data
            .join(crate::remote::REVOKING)
            .try_exists()
            .map_err(io)?
        {
            let record = index
                .legacy()
                .ok_or_else(|| recovery("待撤销的共享缺少有效原库登记"))?;
            crate::remote::revoking(data, record)?;
        }
    } else {
        if data
            .join(crate::remote::REVOKING)
            .try_exists()
            .map_err(io)?
            || data.join("libraries").try_exists().map_err(io)?
            || data.join("generations").try_exists().map_err(io)?
            || data
                .join(crate::partition::OPERATIONS)
                .try_exists()
                .map_err(io)?
            || data
                .join(crate::partition::JOURNAL)
                .try_exists()
                .map_err(io)?
            || data.join("create-library.json").try_exists().map_err(io)?
        {
            return Err(recovery("注册表丢失"));
        }
        if !data.join("library.db").try_exists().map_err(io)?
            && (has_legacy_assets(data)?
                || data
                    .join("registration-snapshots")
                    .try_exists()
                    .map_err(io)?)
        {
            return Err(recovery("只找到残缺的旧库资产"));
        }
    }
    Ok(index)
}

pub(crate) fn set_generation(db: &LibraryDb, generation: u64) -> Result<()> {
    db.write(move |tx| {
        tx.execute(
            "INSERT INTO meta(key,value) VALUES('data_generation',?1)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [generation.to_string()],
        )?;
        Ok(())
    })
    .map_err(database)
}

fn generation(db: &Connection) -> Result<Option<u64>> {
    let value = db
        .query_row(
            "SELECT value FROM meta WHERE key='data_generation'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| database(e.into()))?;
    value
        .map(|v| {
            v.parse::<u64>()
                .ok()
                .filter(|n| *n != 0)
                .ok_or_else(|| recovery("数据代次无效"))
        })
        .transpose()
}

pub(crate) fn verify_binding(db: &Connection, record: &Record) -> Result<()> {
    if registration::identity(db).map_err(database)? != record.library_uid
        || generation(db)? != Some(record.data_generation)
    {
        return Err(recovery("登记与数据库身份或代次不同"));
    }
    Ok(())
}

pub(crate) struct Opened {
    pub(crate) record: Record,
    pub(crate) dir: PathBuf,
    pub(crate) db: LibraryDb,
    pub(crate) roots: Vec<RegisteredRoot>,
    pub(crate) restore_failed: bool,
}

pub(crate) fn open(
    data: &Path,
    mut index: Option<Registry>,
    probe: &dyn VolumeProbe,
    report: &impl Fn(&str, &IpcError),
) -> Result<(Registry, Option<Opened>)> {
    if let Some(index) = &mut index {
        index.resume_create(data, probe)?;
        index.preflight(data, probe)?;
        index.protect_layouts(data, probe)?;
    } else if !data.join("library.db").try_exists().map_err(io)? {
        let empty = Registry::initial(None);
        let marker = data.join("roots.json");
        if !first_install(data)? {
            if marker.try_exists().map_err(io)? {
                return Err(recovery("空目录出现未登记清单"));
            }
            registry::write(&marker, &INITIAL)?;
        }
        #[cfg(test)]
        crate::partition::crash("initial_marker");
        empty.save(data)?;
        #[cfg(test)]
        crate::partition::crash("initial_registry");
        paths::write_roots_file(data, &[])?;
        return Ok((empty, None));
    }
    let selected = index
        .as_ref()
        .map(Registry::selected)
        .transpose()?
        .flatten()
        .cloned();
    if let (None, Some(existing)) = (&selected, &index) {
        return Ok((existing.clone(), None));
    }
    let dir = selected
        .as_ref()
        .map(|r| r.directory(data))
        .transpose()?
        .unwrap_or_else(|| data.to_path_buf());
    let marker = dir.join(backup::PENDING);
    paths::check_file_destination(&marker)?;
    let pending = marker.try_exists().map_err(io)?;
    let journal = dir.join(JOURNAL);
    let mut operation: Option<Registration> = registry::load(&journal)?;
    let mut owners = index.clone().unwrap_or_else(|| Registry::initial(None));
    let (record, entries, already_restored, legacy) = paths::inspect_source(&dir, |conn| {
        let entries = registry::checked_roots(conn, &dir, data, probe)?;
        let mut restored = false;
        if let Some(op) = &operation {
            registration::verify_snapshot(&dir, &op.before).map_err(database)?;
            if op.generation == 0
                || selected
                    .as_ref()
                    .is_some_and(|r| r.library_uid != op.before.normalized_uuid)
            {
                return Err(recovery("登记日志指向错误的库"));
            }
            restored = op.restoring
                && !pending
                && generation(conn)?
                    == Some(
                        op.generation
                            .checked_add(1)
                            .ok_or_else(|| recovery("代次溢出"))?,
                    );
            if !restored && pending != op.restoring {
                return Err(recovery("恢复标志和登记日志不一致"));
            }
        }
        let mut record = if let Some(record) = &selected {
            record.clone()
        } else {
            let source = registration::inspect(conn).map_err(database)?;
            if operation.is_none() && generation(conn)?.is_some() {
                return Err(recovery("旧库已登记但注册表缺失"));
            }
            Record::legacy(source.normalized_uuid, 1)
        };
        if let Some(op) = &operation {
            let stored = generation(conn)?;
            if record.library_uid != op.before.normalized_uuid
                || (!restored && stored.is_some_and(|generation| generation != op.generation))
                || (restored
                    && record.data_generation != op.generation
                    && Some(record.data_generation) != stored)
            {
                return Err(recovery("登记日志与数据库身份或代次不符"));
            }
        }
        if restored {
            record.data_generation =
                generation(conn)?.ok_or_else(|| recovery("恢复目标代次缺失"))?;
        }
        if selected.is_some() || restored {
            verify_binding(conn, &record)?;
        }
        owners.verify_roots(&record.library_uid, &entries, data, probe, false)?;
        let legacy = if pending {
            backup::check_legacy(&dir, probe, &record, &owners, data)?
        } else {
            None
        };
        if let Some(op) = &operation {
            if !restored {
                let source = registration::inspect(conn).map_err(database)?;
                if !op.before.matches_upgrade(&source) || record.data_generation != op.generation {
                    return Err(recovery("中断后库身份、代次或业务计数改变"));
                }
            }
        } else if index.is_none() {
            let before = registration::snapshot(conn, &dir).map_err(database)?;
            let op = Registration {
                before,
                generation: record.data_generation,
                restoring: legacy.is_some(),
            };
            registry::write(&journal, &op)?;
            operation = Some(op);
        }
        Ok((record, entries, restored, legacy))
    })?;
    // 原库身份、归属与快照均确认后，先禁止旧程序打开，再开始实际迁移。
    paths::write_roots_file(&dir, &entries)?;
    let restore_failed = pending && legacy.is_none();
    let db = LibraryDb::open(&dir).map_err(database)?;
    if !already_restored {
        if let Some(op) = &operation {
            let uid = db
                .read(|c| registration::verify(c, &op.before))
                .map_err(database)?;
            if uid != record.library_uid {
                return Err(recovery("升级后身份无效"));
            }
        }
        if index.is_none() {
            set_generation(&db, record.data_generation)?;
        }
    }
    db.read(|conn| Ok(verify_binding(conn, &record)))
        .map_err(database)??;
    let after = db
        .read(|conn| Ok(registry::checked_roots(conn, &dir, data, probe)))
        .map_err(database)??;
    if entries != after {
        return Err(recovery("升级前后登记根不一致"));
    }
    paths::write_roots_file(&dir, &entries).inspect_err(|e| report("同步根目录清单", e))?;
    if index.is_none() {
        owners = Registry::initial(Some(record.clone()));
        owners.save(data)?;
    } else if selected.as_ref() != Some(&record) {
        owners.restored(&record.library_uid, record.data_generation, data)?;
    }
    if operation.is_some() {
        fs::remove_file(journal).map_err(io)?;
    }
    if let Some(digest) = legacy {
        drop(db);
        let published = crate::partition::legacy(data, owners, &record, probe, &digest)?;
        return open(data, Some(published), probe, report);
    }
    Ok((
        owners,
        Some(Opened {
            record,
            dir,
            db,
            roots: entries,
            restore_failed,
        }),
    ))
}

impl Opened {
    /// 这里只接受已预留且通过只读预检的现有登记。新建、迁移登记及恢复仍限进程启动入口。
    pub(crate) fn registered(
        catalog: &Catalog,
        record: &Record,
        expected: &[RegisteredRoot],
    ) -> Result<Self> {
        let dir = record.directory(&catalog.data)?;
        record.check_pending(&catalog.data)?;
        paths::check_databases(&dir)?;
        if !dir.join("library.db").is_file() {
            return Err(recovery("已登记的库文件缺失"));
        }
        let db = LibraryDb::open(&dir).map_err(database)?;
        let roots = db
            .read(|conn| {
                Ok(verify_binding(conn, record).and_then(|_| {
                    registry::checked_roots(conn, &dir, &catalog.data, catalog.probe.as_ref())
                }))
            })
            .map_err(database)??;
        if expected != roots {
            return Err(recovery("准备期间根目录登记改变"));
        }
        Ok(Self {
            record: record.clone(),
            dir,
            db,
            roots,
            restore_failed: false,
        })
    }

    pub(crate) fn info(&self, info: &benzi_core::config::AppInfo) -> benzi_core::config::AppInfo {
        let mut scoped = info.clone();
        scoped.data_dir.clone_from(&self.dir);
        if !self.record.is_original_layout() {
            scoped.library = None;
            scoped.library_readable = false;
        }
        scoped
    }
}
