//! 转入新身份时不继承个人对照或来源许可。旧身份只保留可核实的本库偏好。
use super::*;
use crate::local_metadata::{mapping::Rule, Rules};
use std::collections::BTreeMap;

type Settings = BTreeMap<String, (String, i64)>;

#[derive(PartialEq)]
struct Options {
    uid: String,
    enabled: i64,
    on_scan: i64,
    confirmed: i64,
    rules: Option<String>,
    revision: i64,
    watermark: i64,
}

#[derive(PartialEq)]
pub(super) struct Policy {
    options: Options,
    settings: Settings,
    prefs: Vec<(String, String, String)>,
    online: Vec<(String, String, Option<i64>, i64)>,
}

impl Policy {
    fn read(db: &Connection) -> Result<Self> {
        let options = db.query_row(
            "SELECT uid,enabled,on_scan,auto_confirmed,rules,revision,watermark
             FROM local_options WHERE singleton=1",
            [],
            |r| {
                Ok(Options {
                    uid: r.get(0)?,
                    enabled: r.get(1)?,
                    on_scan: r.get(2)?,
                    confirmed: r.get(3)?,
                    rules: r.get(4)?,
                    revision: r.get(5)?,
                    watermark: r.get(6)?,
                })
            },
        )?;
        let settings = db
            .prepare("SELECT key,value,updated_at FROM settings")?
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect::<rusqlite::Result<_>>()?;
        let prefs = db
            .prepare("SELECT namespace,raw,pref FROM online_tag_prefs ORDER BY namespace,raw")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let online = db
            .prepare(
                "SELECT namespace,raw,alias_id,encounters FROM online_tags ORDER BY namespace,raw",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            options,
            settings,
            prefs,
            online,
        })
    }

    pub(super) fn project(src: &Connection, dest: &Destination<'_>) -> Result<Self> {
        let mut plan = Self::read(src)?;
        let o = &mut plan.options;
        if o.revision < 1
            || o.watermark < 0
            || [o.enabled, o.on_scan, o.confirmed]
                .iter()
                .any(|v| !matches!(v, 0 | 1))
        {
            return Err(INVALID);
        }
        o.revision = o.revision.checked_add(1).ok_or(INVALID)?;
        o.uid = dest.uid.into();
        if dest.side == Side::Moved {
            o.enabled = 0;
            o.on_scan = 0;
            o.confirmed = 0;
            o.rules = None;
            o.watermark = 0;
            plan.prefs.clear();
            plan.online.clear();
        } else {
            if let Some(raw) = &o.rules {
                let _: Rules = decode(raw)?;
            }
            if let Some(split) = dest.split {
                o.watermark = split
                    .editions(dest.side)
                    .range(..=o.watermark)
                    .next_back()
                    .copied()
                    .unwrap_or(0);
            }
            // encounters 没有逐作品的明细。保留用户主动设置的对照和偏好，不能把全库计数留给任一侧。
            let manual: BTreeSet<_> = plan.prefs.iter().map(|(n, w, _)| (n, w)).collect();
            plan.online.retain_mut(|(n, w, alias, count)| {
                *count = 0;
                alias.is_some() || manual.contains(&(&*n, &*w))
            });
        }
        plan.settings = project_settings(src, dest, plan.settings)?;
        Ok(plan)
    }

    pub(super) fn write(&self, db: &Connection, dest: &Destination<'_>) -> Result<()> {
        db.execute_batch(
            "DELETE FROM remote_sessions;
             DELETE FROM jobs;
             DELETE FROM gloss_cache;
             DELETE FROM settings;
             DELETE FROM online_tags;
             DELETE FROM online_tag_prefs;",
        )?;
        let mut setting =
            db.prepare("INSERT INTO settings(key,value,updated_at) VALUES(?1,?2,?3)")?;
        for (key, (value, at)) in &self.settings {
            setting.execute(params![key, value, at])?;
        }
        let mut pref =
            db.prepare("INSERT INTO online_tag_prefs(namespace,raw,pref) VALUES(?1,?2,?3)")?;
        for (ns, raw, value) in &self.prefs {
            pref.execute(params![ns, raw, value])?;
        }
        let mut term = db.prepare(
            "INSERT INTO online_tags(namespace,raw,alias_id,encounters) VALUES(?1,?2,?3,?4)",
        )?;
        for (ns, raw, alias, count) in &self.online {
            term.execute(params![ns, raw, alias, count])?;
        }
        if dest.side == Side::Moved {
            db.execute(
                "UPDATE meta SET value=?1 WHERE key='db_uuid'",
                [uuid(dest.uid)?],
            )?;
        }
        let o = &self.options;
        db.execute(
            "UPDATE local_options SET uid=?1, enabled=?2, on_scan=?3, auto_confirmed=?4,
             rules=?5, revision=?6, watermark=?7 WHERE singleton=1",
            params![
                o.uid,
                o.enabled,
                o.on_scan,
                o.confirmed,
                o.rules,
                o.revision,
                o.watermark
            ],
        )?;
        Ok(())
    }

    pub(super) fn check(&self, db: &Connection, dest: &Destination<'_>) -> Result<()> {
        if registration::identity(db)? != dest.uid
            || *self != Self::read(db)?
            || db
                .prepare(
                    "SELECT 1 FROM remote_sessions UNION ALL SELECT 1 FROM jobs
                 UNION ALL SELECT 1 FROM local_scopes UNION ALL SELECT 1 FROM gloss_cache
                 UNION ALL SELECT 1 FROM work_online_refs WHERE extra_json IS NOT NULL
                 UNION ALL SELECT 1 FROM settings s WHERE key GLOB 'local.renamed.*'
                    AND NOT EXISTS(SELECT 1 FROM tags t WHERE CAST(t.id AS TEXT)=s.value)",
                )?
                .exists([])?
            || (dest.side == Side::Moved && db.prepare("SELECT 1 FROM tag_aliases")?.exists([])?)
            || plugins::config(db)?.sources.iter().any(|s| s.enabled)
        {
            return Err(DIFFERENT);
        }
        Ok(())
    }
}

fn project_settings(src: &Connection, dest: &Destination<'_>, old: Settings) -> Result<Settings> {
    let mut settings = Settings::new();
    let mut root = src.prepare("SELECT 1 FROM roots WHERE id=?1")?;
    for (key, (value, at)) in old {
        if let Some(id) = key
            .strip_prefix("index.restore.")
            .or_else(|| key.strip_prefix("index.pending."))
        {
            let id = id.parse::<i64>().map_err(|_| INVALID)?;
            if !root.exists([id])? {
                // 已由 Archive 核验上界并列入只保留在原件中的历史。
                continue;
            }
            // pending 在重启时会触发扫描。另存只留下同根的禁止覆盖标记，不复制恢复凭据。
            if dest.owns_root(id) {
                settings.insert(format!("index.restore.{id}"), ("blocked".into(), at));
            }
        } else if dest.side == Side::Retained {
            match key.as_str() {
                "scan.threads"
                | "scan.watch_quiet_secs"
                | "thumbs.threads"
                | "thumbs.size"
                | "thumbs.quality"
                | "folders.heart_ratings"
                | "suggest.auto_accept"
                | "ads.enabled"
                | "ads.qr"
                | "online.newTagName"
                | "online.contentLimit"
                | "log.level" => {}
                _ if key.starts_with("local.mapping.") => {
                    let _: Rule = decode(&value)?;
                }
                _ if key.starts_with("local.renamed.") => {
                    if !src
                        .prepare_cached("SELECT 1 FROM tags WHERE id=?1 AND CAST(id AS TEXT)=?1")?
                        .exists([&value])?
                    {
                        return Err(INVALID);
                    }
                }
                _ => continue,
            }
            settings.insert(key, (value, at));
        }
    }
    // 配置缺失时所有内置来源默认勾选（包含离线插件），所以不能只删除插件配置。
    let mut config = plugins::Config::default();
    for source in &mut config.sources {
        source.enabled = false;
    }
    settings.insert("plugins.config".into(), (encode(&config)?, 0));
    settings.insert("gloss.source".into(), (encode(&"dictionary")?, 0));
    Ok(settings)
}
