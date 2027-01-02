//! 暂存及最终落点仅由已核对的登记和操作号推导。进入业务状态后不再要求单文件。
use super::*;
use benzi_core::db::check_database_files;

struct Destination<'a> {
    stage: PathBuf,
    final_dir: PathBuf,
    expected: &'a Candidate,
}

fn check_tree(dir: &Path, depth: u8) -> Result<()> {
    paths::check_directory(dir)?;
    if !dir.try_exists().map_err(io)? {
        return Ok(());
    }
    for item in fs::read_dir(dir).map_err(io)? {
        let path = item.map_err(io)?.path();
        let meta = fs::symlink_metadata(&path).map_err(io)?;
        if paths::is_link(&meta) {
            return Err(error(ErrorCode::PathNotAllowed));
        }
        if meta.is_dir() && depth > 0 {
            check_tree(&path, depth - 1)?;
        } else {
            check_database_files(&path).map_err(|_| error(ErrorCode::PathNotAllowed))?;
        }
    }
    Ok(())
}

/// 每个文件按自己的名字核验，空偏好回执与缺失回执语义不同。
fn verify_one(
    dir: &Path,
    candidate: &Candidate,
    plan: &Plan,
) -> Result<std::collections::BTreeMap<String, String>> {
    let mut expected = vec!["library.db", "roots.json"];
    if let Plan::Restore(p) = plan {
        if p.has_preferences() {
            expected.push(crate::backup::PREFS);
        }
        if p.has_thumbnails() {
            expected.push("thumbs.db");
        }
    }
    paths::check_directory(dir)?;
    let mut assets = std::collections::BTreeMap::new();
    for item in fs::read_dir(dir).map_err(io)? {
        let entry = item.map_err(io)?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .filter(|name| expected.contains(name))
            .ok_or_else(|| recovery("候选目录出现其他文件"))?;
        check_database_files(&entry.path()).map_err(database)?;
        assets.insert(name.to_owned(), restore::revision(&entry.path())?);
    }
    if assets.len() != expected.len() {
        return Err(recovery("候选库或其伴随文件缺失"));
    }
    partition::verify_candidate(dir, candidate).map_err(database)?;
    Ok(assets)
}

impl Operation {
    fn check_snapshot(&self, data: &Path) -> Result<()> {
        let out = self.outcome()?;
        if let Some(snapshot) = &out.snapshot {
            let revision = snapshot_revision(&self.work(data), snapshot)?;
            if out.snapshot_revision.as_ref() != Some(&revision) {
                return Err(recovery("快照内容已变化"));
            }
        }
        Ok(())
    }

    fn verify_files(&self, dir: &Path, candidate: &Candidate) -> Result<()> {
        let revision = verify_one(dir, candidate, &self.plan)?;
        if self.outcome()?.assets.get(&candidate.uid) != Some(&revision) {
            return Err(recovery("根清单、偏好或缩略图已改变"));
        }
        Ok(())
    }
    fn destinations<'a>(&'a self, data: &Path, after: &Registry) -> Result<Vec<Destination<'a>>> {
        let results = self.outcome()?;
        let mut dirs = vec![];
        for (entry, side) in [(&results.retained, "retained"), (&results.added, "moved")] {
            let Some(expected) = entry else { continue };
            let record = after
                .find(&expected.uid)
                .ok_or_else(|| recovery("候选未登记"))?;
            let name = if matches!(self.plan, Plan::Restore(_)) {
                "result"
            } else {
                side
            };
            dirs.push(Destination {
                stage: self.work(data).join(name),
                final_dir: record.directory(data)?,
                expected,
            });
        }
        Ok(dirs)
    }

    pub(super) fn place(
        &mut self,
        data: &Path,
        probe: &dyn VolumeProbe,
        after: &Registry,
    ) -> Result<()> {
        let mut assets = self.outcome()?.assets.clone();
        for dest in self.destinations(data, after)? {
            if dest.final_dir.try_exists().map_err(io)? {
                return Err(recovery("发布目录已被占用"));
            }
            paths::check_directory(&dest.stage)?;
            let roots = paths::inspect_source(&dest.stage, |conn| {
                registry::checked_roots(conn, &dest.stage, data, probe)
            })?;
            paths::write_roots_file(&dest.stage, &roots)?;
            let revision = verify_one(&dest.stage, dest.expected, &self.plan)?;
            assets.insert(dest.expected.uid.clone(), revision);
        }
        self.results
            .as_mut()
            .ok_or_else(|| recovery("核验结果缺失"))?
            .assets = assets;
        self.advance(data, Phase::Staged)?;
        self.advance(data, Phase::Installing)?;
        for dest in self.destinations(data, after)? {
            let parent = dest
                .final_dir
                .parent()
                .ok_or_else(|| recovery("发布目录无效"))?;
            paths::check_directory(parent)?;
            fs::create_dir_all(parent).map_err(io)?;
            paths::check_directory(parent)?;
            paths::check_directory(&dest.stage)?;
            if dest.final_dir.try_exists().map_err(io)? {
                return Err(recovery("发布目录已被占用"));
            }
            fs::rename(dest.stage, dest.final_dir).map_err(io)?;
            #[cfg(test)]
            crash("placed_one");
        }
        Ok(())
    }

    pub(super) fn verify(
        &self,
        data: &Path,
        probe: &dyn VolumeProbe,
        after: &Registry,
        publishing: bool,
    ) -> Result<()> {
        self.before.require_idle(data)?;
        after.check_archives(data, probe)?;
        for dest in self.destinations(data, after)? {
            self.verify_files(&dest.final_dir, dest.expected)?;
            let record = after
                .find(&dest.expected.uid)
                .ok_or_else(|| recovery("候选未登记"))?;
            // 切换点前必须在线。已经生效的登记仍允许用户掉盘后进入索引。
            if publishing {
                after.require_online(record, data, probe)?;
            } else {
                record.read_roots(data, probe)?;
            }
        }
        Ok(())
    }

    // 只在旧登记仍完整、撤回且失败回执已落盘之后尝试回收，任一错误都保留剩余材料。
    pub(super) fn reclaim(&self, data: &Path, probe: &dyn VolumeProbe) -> Result<()> {
        if !matches!(
            self.phase,
            Phase::Staged | Phase::Installing | Phase::Verified
        ) || Registry::load(data)?.as_ref() != Some(&self.before)
        {
            return Ok(());
        }
        self.check_snapshot(data)?;
        if let Some(source) = self.plan.source() {
            let record = self
                .before
                .find(&source.uid)
                .ok_or_else(|| recovery("原登记已变化"))?;
            record.read_roots(data, probe)?;
            let db = record.directory(data)?;
            paths::inspect_source(&db, |conn| registration::inspect(conn).map_err(database))?;
        }
        if let Plan::Restore(plan) = &self.plan {
            // 原包可能已不在外部路径，须保留可单独取回的完整副本。
            let package = if self.legacy {
                data.join(format!("failed-{}.bzbak", plan.operation_id))
            } else {
                data.join(format!("confirmed-{}.bzbak", plan.operation_id))
            };
            check_database_files(&package).map_err(database)?;
            plan.check_package(&package)?;
        }
        let after = self.after()?;
        let dirs = self.destinations(data, &after)?;
        for dest in &dirs {
            if dest.final_dir.try_exists().map_err(io)? {
                return Err(recovery("候选尚未撤回"));
            }
            self.verify_files(&dest.stage, dest.expected)?;
        }
        for dest in dirs {
            // 路径只能来自上面的固定目录与文件白名单，不直接拼接未经核对的日志键。
            let files = self
                .outcome()?
                .assets
                .get(&dest.expected.uid)
                .ok_or_else(|| recovery("缺少文件清单"))?;
            for (name, revision) in files {
                paths::check_directory(&dest.stage)?;
                let file = dest.stage.join(name);
                check_database_files(&file).map_err(database)?;
                if restore::revision(&file)? != *revision {
                    return Err(recovery("候选已改变"));
                }
                fs::remove_file(file).map_err(io)?;
                #[cfg(test)]
                crash("cleanup");
            }
            fs::remove_dir(dest.stage).map_err(io)?;
        }
        Ok(())
    }

    pub(super) fn withdraw(&self, data: &Path, probe: &dyn VolumeProbe) -> Result<()> {
        let after = self.after()?;
        for dest in self.destinations(data, &after)? {
            if !dest.final_dir.try_exists().map_err(io)? {
                continue;
            }
            if dest.stage.try_exists().map_err(io)? {
                return Err(recovery("暂存与发布目录同时存在"));
            }
            self.verify_files(&dest.final_dir, dest.expected)?;
            after
                .find(&dest.expected.uid)
                .ok_or_else(|| recovery("候选未登记"))?
                .read_roots(data, probe)?;
            paths::check_directory(&self.work(data))?;
            fs::rename(dest.final_dir, dest.stage).map_err(io)?;
        }
        Ok(())
    }
}

pub(crate) fn preflight(
    data: &Path,
    current: &Registry,
    probe: &dyn VolumeProbe,
) -> Result<Option<String>> {
    check_tree(&data.join(OPERATIONS), 6)?;
    check_tree(&data.join("registration-snapshots"), 2)?;
    let Some(Journal::Active(op)) = read(data)? else {
        current.check_generations(data, None)?;
        return Ok(None);
    };
    op.plan.validate(&op.before)?;
    let installing =
        matches!(op.phase, Phase::Installing | Phase::Verified) && op.plan.source().is_some();
    current.check_generations(data, installing.then(|| op.plan.id()))?;
    if let Plan::Restore(plan) = &op.plan {
        paths::check_file_destination(
            &data.join(format!("confirmed-{}.bzbak", plan.operation_id)),
        )?;
    }
    if matches!(op.phase, Phase::Pending | Phase::Prepared) != op.results.is_none() {
        return Err(recovery("操作阶段与核验结果不匹配"));
    }
    if &op.before != current {
        if !matches!(op.phase, Phase::Verified | Phase::Published) || op.after()? != *current {
            return Err(recovery("登记与中断操作不符"));
        }
        op.verify(data, probe, current, false)?;
        return Ok(None);
    }
    if op.phase == Phase::Published {
        return Err(recovery("发布后登记被回退"));
    }
    if let Some(results) = &op.results {
        op.check_snapshot(data)?;
        if let Some(snapshot) = &results.snapshot {
            registration::verify_snapshot(&op.work(data), snapshot).map_err(database)?;
        }
        let after = op.after()?;
        for dest in op.destinations(data, &after)? {
            let installed = dest.final_dir.try_exists().map_err(io)?;
            if installed && !matches!(op.phase, Phase::Installing | Phase::Verified) {
                return Err(recovery("操作未发布但目标目录已存在"));
            }
            let dir = if installed {
                &dest.final_dir
            } else {
                &dest.stage
            };
            op.verify_files(dir, dest.expected)?;
            paths::inspect_source(dir, |conn| registry::checked_roots(conn, dir, data, probe))?;
        }
        return Ok(results.added.as_ref().map(|c| c.uid.clone()));
    }
    Ok(None)
}
