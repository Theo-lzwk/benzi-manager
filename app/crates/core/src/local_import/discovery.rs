//! 显式检查只缓存样本和异常明细。执行时重读整个范围，队列仅接受本次核对过的有效作品。
use super::*;
use crate::{local_metadata::Inspection, scan::valid_relative};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

fn checkpoint(cancelled: &AtomicBool) -> Result<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(DbError::Conflict("检查已取消"));
    }
    Ok(())
}

dto! {
    /// 书架选择与根范围互斥。目录为空串表示根本层，None 表示整个根。
    #[derive(Default)]
    Selection { library_uid: String, root_id: Option<i64>, directory: Option<String>, recursive: bool,
        work_ids: BTreeSet<i64>, excluded_raw_tags: BTreeSet<String> }
}
dto! {
    /// 统计单位为作品。有效与异常版本共存时计有效，同时提供异常明细。
    Discovery { sample: Sample, valid_works: i64, missing: i64, abnormal: i64, skipped: i64, issues: Vec<Preview> }
}

impl Selection {
    fn whole(uid: &str, root_id: Option<i64>) -> Self {
        Self {
            library_uid: uid.into(),
            root_id,
            recursive: true,
            ..Self::default()
        }
    }

    fn checked(&self, c: &Connection) -> Result<Options> {
        let o = options(c)?;
        o.checked(&self.library_uid)?;
        if !o.enabled {
            return Err(DbError::InvalidArgument("请先启用本地元数据"));
        }
        if self
            .directory
            .as_ref()
            .is_some_and(|s| self.root_id.is_none() || !valid_relative(s))
            || self.directory.is_none() && !self.recursive
            || self.root_id.is_some() && !self.work_ids.is_empty()
            || self.work_ids.first().is_some_and(|id| *id <= 0)
        {
            return Err(DbError::InvalidArgument("范围无效"));
        }
        if let Some(id) = self.root_id {
            verify_root(c, id)?;
        }
        Ok(o)
    }

    pub(super) fn contains(&self, path: &str) -> bool {
        let Some(dir) = &self.directory else {
            return true;
        };
        let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
        parent == dir
            || self.recursive
                && (dir.is_empty()
                    || parent
                        .strip_prefix(dir)
                        .is_some_and(|tail| tail.starts_with('/')))
    }

    fn members(&self, c: &Connection, cancelled: &AtomicBool) -> Result<Vec<i64>> {
        // 从索引取已登记版本，仅以路径段匹配，用户输入不参与路径拼接或 LIKE。
        let mut stmt = c.prepare(
            "SELECT e.work_id,e.rel_path FROM editions e JOIN roots r ON r.id=e.root_id
             WHERE (?1 IS NULL OR e.root_id=?1) AND e.status='ok' AND r.enabled ORDER BY e.work_id",
        )?;
        let mut rows = stmt.query([self.root_id])?;
        let mut ids = Vec::new();
        while let Some(row) = rows.next()? {
            checkpoint(cancelled)?;
            let id: i64 = row.get(0)?;
            if ids.last() != Some(&id)
                && (self.work_ids.is_empty() || self.work_ids.contains(&id))
                && self.contains(&row.get::<_, String>(1)?)
            {
                ids.push(id);
            }
        }
        if !self.work_ids.is_empty() && ids.len() != self.work_ids.len() {
            return Err(STALE);
        }
        Ok(ids)
    }

    pub(super) fn diff(
        &self,
        c: &Connection,
        input: &Inspection,
        o: &Options,
        dict: &Dictionary,
        history: &local_metadata::mapping::HistoryIndex,
        scan: bool,
    ) -> Result<Preview> {
        let mut p = local_metadata::preview_with_history(c, input, &o.rules, dict, history, scan)?;
        // 在去重、别名和上限判定后变更动作，避免排除后其他同义词补位。
        for d in &mut p.tags {
            if self.excluded_raw_tags.contains(&d.raw_tag) {
                d.action = "excluded".into();
                d.reason = "excluded".into();
            }
        }
        Ok(p)
    }
}

fn verify_root(c: &Connection, id: i64) -> Result<()> {
    if !c.query_row(
        "SELECT EXISTS(SELECT 1 FROM roots WHERE id=?1 AND enabled)",
        [id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(STALE);
    }
    Ok(())
}

/// 已登记版本的上级目录，含中间节点。不会列出磁盘上的其他目录。
pub fn folders(db: &LibraryDb, uid: &str, root: i64) -> Result<Vec<String>> {
    db.read(|c| {
        options(c)?.checked(uid)?;
        verify_root(c, root)?;
        let mut dirs = BTreeSet::new();
        let mut q = c.prepare("SELECT rel_path FROM editions WHERE root_id=?1 AND status='ok'")?;
        let mut rows = q.query([root])?;
        while let Some(row) = rows.next()? {
            let rel: String = row.get(0)?;
            let mut path = rel.as_str();
            if !valid_relative(path) {
                continue;
            }
            while let Some((parent, _)) = path.rsplit_once('/') {
                if !dirs.insert(parent.to_owned()) {
                    break;
                }
                path = parent;
            }
        }
        Ok(dirs.into_iter().collect())
    })
}

// 发现阶段避免为每部作品枚举所有卷。复用挂载点前仍校验当前卷身份。
#[derive(Default)]
struct Mounts(BTreeMap<u32, PathBuf>);
impl Mounts {
    fn resolve(&mut self, serial: u32) -> Option<PathBuf> {
        if let Some(path) = self.0.get(&serial) {
            if benzi_platform::volume_of(path).is_ok_and(|v| v.serial == serial) {
                return Some(path.clone());
            }
        }
        let path = benzi_platform::find_mount_by_serial(serial)
            .ok()
            .flatten()?;
        self.0.insert(serial, path.clone());
        Some(path)
    }
}

/// 当前服务最近一次发现的只读快照。仅重算展示时使用，不能作为队列写入依据。
pub struct Snapshot {
    selection: Selection,
    archives: bool,
    members: Vec<i64>,
    valid: Vec<(i64, String)>,
    fingerprint: String,
    sample: Vec<Inspection>,
    issues: Vec<Inspection>,
    missing: i64,
    abnormal: i64,
}

impl Snapshot {
    fn read(
        c: &Connection,
        selection: Selection,
        o: &Options,
        progress: impl Fn(i64, i64),
        cancelled: &AtomicBool,
    ) -> Result<Self> {
        let members = selection.members(c, cancelled)?;
        let total = members.len() as i64;
        progress(0, total);
        let mut valid = vec![];
        let mut issues = vec![];
        let mut missing = 0;
        let mut abnormal = 0;
        let mut mounts = Mounts::default();
        let mut fingerprint = twox_hash::XxHash3_128::new();
        let mut groups = [BTreeMap::new(), BTreeMap::new()];
        let mut folder = c.prepare_cached("SELECT format='folder' FROM editions WHERE id=?1")?;
        let mut conflict=c.prepare_cached("SELECT EXISTS(SELECT 1 FROM work_online_refs WHERE work_id=?1 AND provider='eh' AND external_id<>?2)")?;
        for (i, &id) in members.iter().enumerate() {
            checkpoint(cancelled)?;
            let mut input = local_metadata::inspect_selected(
                c,
                WorkId(id),
                &o.rules,
                selection.root_id,
                |p| selection.contains(p),
                |serial| mounts.resolve(serial),
            )?;
            let stamp = digest(&input)?;
            fingerprint.write(stamp.as_bytes());
            // 复用预览相同的编号保护。其余标签映射只在样本、异常明细和实际提交时执行。
            if let Some(gid) = input.editions.iter().find_map(|e| e.gallery_id) {
                if conflict.query_row(params![id, gid.to_string()], |r| r.get::<_, bool>(0))? {
                    for e in input.editions.iter_mut().filter(|e| e.status == "ok") {
                        e.status = "conflict".into();
                        e.reason = "gallery_conflict".into();
                    }
                }
            }
            let issue = input
                .editions
                .iter()
                .any(|e| matches!(e.status.as_str(), "failed" | "conflict"));
            if issue && issues.len() < 100 {
                issues.push(input.clone())
            }
            if let Some(e) = input.editions.iter().find(|e| e.status == "ok") {
                valid.push((id, stamp));
                // 以稳定次序分两组各保留最多 30 条，再交替取样。规则和勾选不改变样本。
                let is_folder: bool = folder.query_row([e.edition_id], |r| r.get(0))?;
                let group = &mut groups[usize::from(!is_folder)];
                let rank = twox_hash::xxhash3_128::Hasher::oneshot(&id.to_le_bytes());
                group.insert((rank, id), input);
                if group.len() > 30 {
                    group.pop_last();
                }
            } else if issue {
                abnormal += 1;
            } else if input.editions.iter().any(|e| e.reason == "no_metadata") {
                missing += 1;
            }
            progress(i as i64 + 1, total);
        }
        let mut sample = vec![];
        while sample.len() < 30 && groups.iter().any(|g| !g.is_empty()) {
            for group in &mut groups {
                if let Some((_, item)) = group.pop_first() {
                    sample.push(item);
                }
                if sample.len() == 30 {
                    break;
                }
            }
        }
        Ok(Self {
            selection,
            archives: o.rules.archives,
            members,
            valid,
            fingerprint: format!("{:032x}", fingerprint.finish_128()),
            sample,
            issues,
            missing,
            abnormal,
        })
    }

    fn render(
        &self,
        c: &Connection,
        o: &Options,
        dict: &Dictionary,
        cancelled: &AtomicBool,
    ) -> Result<Discovery> {
        checkpoint(cancelled)?;
        let history = local_metadata::mapping::HistoryIndex::load(c)?;
        let render = |input: &Inspection| {
            checkpoint(cancelled)?;
            self.selection.diff(c, input, o, dict, &history, false)
        };
        let works = self.sample.iter().map(render).collect::<Result<Vec<_>>>()?;
        let issues = self.issues.iter().map(render).collect::<Result<Vec<_>>>()?;
        let total = self.members.len() as i64;
        let valid_works = self.valid.len() as i64;
        let token = digest(&(
            &self.selection,
            o.revision,
            &o.rules,
            &self.fingerprint,
            &self.valid,
            &works,
        ))?;
        let mut counts = Counts::default();
        for p in &works {
            counts.add(&Counts::summarize(p));
        }
        Ok(Discovery {
            sample: Sample {
                token,
                total,
                works,
                counts,
            },
            valid_works,
            missing: self.missing,
            abnormal: self.abnormal,
            skipped: total - valid_works - self.missing - self.abnormal,
            issues,
        })
    }
}

/// 检查全范围。回调只传已检查作品及总数。
pub fn discover(
    db: &LibraryDb,
    selection: Selection,
    dict: &Dictionary,
    progress: impl Fn(i64, i64),
) -> Result<(Discovery, Snapshot)> {
    discover_cancellable(db, selection, dict, progress, &AtomicBool::new(false))
}

/// 只读检查，在列举、检查作品和生成样本时响应取消，不返回部分结果。
pub fn discover_cancellable(
    db: &LibraryDb,
    selection: Selection,
    dict: &Dictionary,
    progress: impl Fn(i64, i64),
    cancelled: &AtomicBool,
) -> Result<(Discovery, Snapshot)> {
    db.read(|c| {
        let options = selection.checked(c)?;
        let snapshot = Snapshot::read(c, selection, &options, progress, cancelled)?;
        let result = snapshot.render(c, &options, dict, cancelled)?;
        checkpoint(cancelled)?;
        Ok((result, snapshot))
    })
}

/// 复用上次检查的内容，按当前规则重算同一批样本，不替代执行前复核。
pub fn recalculate(
    db: &LibraryDb,
    snapshot: &mut Snapshot,
    selection: Selection,
    dict: &Dictionary,
) -> Result<Discovery> {
    db.read(|c| {
        let o = selection.checked(c)?;
        let old = &snapshot.selection;
        if o.rules.archives != snapshot.archives
            || old.library_uid != selection.library_uid
            || old.root_id != selection.root_id
            || old.directory != selection.directory
            || old.recursive != selection.recursive
            || old.work_ids != selection.work_ids
            || selection.members(c, &AtomicBool::new(false))? != snapshot.members
        {
            return Err(STALE);
        }
        snapshot.selection = selection;
        snapshot.render(c, &o, dict, &AtomicBool::new(false))
    })
}

/// 最多抽取 30 部有有效标签证据的作品。既不落库也不改偏好。
pub fn preview(
    db: &LibraryDb,
    uid: &str,
    root_id: Option<i64>,
    dict: &Dictionary,
) -> Result<Sample> {
    Ok(
        discover(db, Selection::whole(uid, root_id), dict, |_, _| {})?
            .0
            .sample,
    )
}

/// 兼容旧范围。full 只在用户另行确认扩大范围后传入。
pub fn start(
    db: &LibraryDb,
    uid: &str,
    root_id: Option<i64>,
    token: &str,
    full: bool,
    dict: &Dictionary,
) -> Result<i64> {
    submit(
        db,
        Selection::whole(uid, root_id),
        token,
        full,
        dict,
        |_, _| {},
        false,
    )
}

/// 按发现凭据复核范围、规则及全部版本后入队。full 只接受另行确认的扩围请求。
pub fn execute(
    db: &LibraryDb,
    selection: Selection,
    token: &str,
    full: bool,
    dict: &Dictionary,
    progress: impl Fn(i64, i64),
) -> Result<i64> {
    submit(db, selection, token, full, dict, progress, true)
}

fn submit(
    db: &LibraryDb,
    selection: Selection,
    token: &str,
    full: bool,
    dict: &Dictionary,
    progress: impl Fn(i64, i64),
    strict: bool,
) -> Result<i64> {
    let (snapshot, revision) = db.read(|c| {
        let o = selection.checked(c)?;
        let cancelled = AtomicBool::new(false);
        let snapshot = Snapshot::read(c, selection, &o, progress, &cancelled)?;
        if snapshot.valid.is_empty()
            || token != snapshot.render(c, &o, dict, &cancelled)?.sample.token
        {
            return Err(STALE);
        }
        Ok((snapshot, o.revision))
    })?;
    db.write(move |tx| {
        let scope = &snapshot.selection;
        let o = scope.checked(tx)?;
        if o.revision != revision || scope.members(tx, &AtomicBool::new(false))? != snapshot.members
        {
            return Err(STALE);
        }
        let batch = create(tx, &o, scope.root_id, if full { "full" } else { "sample" })?;
        if strict {
            // 只保留范围和本次排除，绝不修改偏好。旧作业仍按原有规则快照处理。
            let raw = encode(&serde_json::json!({"rules":o.rules,"selection":scope}))?;
            tx.execute(
                "UPDATE local_batches SET rules=?1 WHERE id=?2",
                params![raw, batch],
            )?;
        }
        let mut insert =
            tx.prepare("INSERT INTO local_items(batch,work,stamp) VALUES(?1,?2,?3)")?;
        for (id, stamp) in &snapshot.valid {
            if full || snapshot.sample.iter().any(|item| item.work_id == *id) {
                insert.execute(params![batch, id, stamp])?;
            }
        }
        finalize_scope(tx, batch)?;
        Ok(batch)
    })
}
