//! 未建目标也能否决。保留原词和当时的规范名，不从阅读轨迹推算偏好。
use super::{bump, Connection, DbError, Ns, INVALID};
use crate::{
    db::repo::{suggestions::comparison_key, tag_aliases::Aliases},
    local_metadata::mapping::{self, Key},
    naming, online,
};
use rusqlite::params;
use std::collections::BTreeSet;

pub(crate) fn name_keys(aliases: &Aliases, ns: Ns, name: &str) -> Vec<Key> {
    let canonical = match ns {
        Ns::Content => naming::dictionary::canonical_content(name),
        Ns::Language => naming::local_language(name),
        _ => naming::canonical_tag(ns, name),
    };
    let mut keys = BTreeSet::new();
    for word in std::iter::once(name).chain(canonical) {
        keys.insert((ns.as_str().into(), comparison_key(ns, word)));
        if let Some((target, label)) = aliases
            .resolve_tag(ns, word)
            .filter(|(target, _)| *target == ns)
        {
            keys.insert((target.as_str().into(), comparison_key(target, label)));
        }
    }
    keys.into_iter().collect()
}

fn target_keys(c: &Connection, tag: i64) -> Result<Vec<Key>, DbError> {
    let (ns, name): (Ns, String) = c
        .prepare_cached("SELECT namespace,name FROM tags WHERE id=?1")?
        .query_row([tag], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(name_keys(&Aliases::load(c)?, ns, &name))
}

pub(crate) fn protect_target(c: &Connection, work: i64, tag: i64) -> Result<bool, DbError> {
    if !c
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM reading_blocks
            UNION ALL SELECT 1 FROM reading_denials WHERE work_id=?1)",
        )?
        .query_row([work], |r| r.get::<_, bool>(0))?
    {
        return Ok(false);
    }
    protected(c, work, &target_keys(c, tag)?, Some(tag))
}

pub(crate) fn protected(
    c: &Connection,
    work: i64,
    keys: &[Key],
    target: Option<i64>,
) -> Result<bool, DbError> {
    if let Some(tag) = target {
        if c.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM reading_blocks WHERE tag_id=?1
            UNION ALL SELECT 1 FROM tag_vetoes WHERE work_id=?2 AND tag_id=?1
            UNION ALL SELECT 1 FROM reading_denials WHERE work_id=?2 AND tag_id=?1)",
        )?
        .query_row(params![tag, work], |r| r.get::<_, bool>(0))?
        {
            return Ok(true);
        }
    }
    let mut stmt = c.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM reading_denials
            WHERE work_id=?1 AND namespace=?2 AND key=?3
 UNION ALL SELECT 1 FROM reading_block_keys WHERE namespace=?2 AND key=?3
 UNION ALL SELECT 1 FROM tags t JOIN reading_blocks b ON b.tag_id=t.id
      WHERE t.namespace=?2 AND t.name_norm=?3
 UNION ALL SELECT 1 FROM tags t JOIN reading_denials d ON d.tag_id=t.id
      WHERE d.work_id=?1 AND t.namespace=?2 AND t.name_norm=?3)",
    )?;
    for (ns, key) in keys {
        if stmt.query_row(params![work, ns, key], |r| r.get::<_, bool>(0))? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn reject(
    c: &Connection,
    work: i64,
    keys: &[Key],
    target: Option<i64>,
    block: bool,
    now: i64,
) -> Result<(), DbError> {
    let mut names = keys.to_vec();
    if let Some(tag) = target {
        names.extend(target_keys(c, tag)?);
    }
    let (ns, key) = names.first().ok_or(INVALID)?;
    if block {
        let id: i64 = c.query_row(
            "INSERT INTO reading_blocks(tag_id,namespace,key) VALUES(?1,?2,?3) RETURNING id",
            params![target, ns, key],
            |r| r.get(0),
        )?;
        let mut stmt =
            c.prepare_cached("INSERT OR IGNORE INTO reading_block_keys VALUES(?1,?2,?3)")?;
        for (ns, key) in names {
            stmt.execute(params![id, ns, key])?;
        }
        bump(c)?;
    } else {
        if let Some(tag) = target {
            c.execute(
                "INSERT OR IGNORE INTO tag_vetoes(work_id,tag_id,created_at) VALUES(?1,?2,?3)",
                params![work, tag, now],
            )?;
        }
        // 同一次操作只用随机分组号关联。手动恢复未知词时也能只解除同组否决。
        let decision: String =
            c.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let mut stmt = c.prepare_cached(
            "INSERT OR IGNORE INTO reading_denials(work_id,namespace,key,tag_id,decision)
            VALUES(?1,?2,?3,?4,?5)",
        )?;
        for (ns, key) in names {
            stmt.execute(params![work, ns, key, target, decision])?;
        }
    }
    Ok(())
}

pub(crate) fn choose(
    c: &Connection,
    work: i64,
    tag: i64,
    keys: &[Key],
    favorite: bool,
    active: bool,
    _now: i64,
) -> Result<(), DbError> {
    c.prepare_cached(
        "INSERT INTO reading_choices(work_id,tag_id,active) VALUES(?1,?2,?3)
        ON CONFLICT(work_id,tag_id) DO UPDATE SET active=1
        WHERE excluded.active=1 AND reading_choices.active<>1",
    )?
    .execute(params![work, tag, active])?;
    let mut stmt = c.prepare_cached("INSERT OR IGNORE INTO reading_keys VALUES(?1,?2,?3,?4)")?;
    for (ns, key) in keys {
        stmt.execute(params![work, tag, ns, key])?;
    }
    if favorite
        && c.execute(
            "UPDATE reading_targets SET favorite=1 WHERE tag_id=?1 AND favorite=0",
            [tag],
        )? > 0
    {
        bump(c)?
    }
    Ok(())
}

pub(crate) fn remove(c: &Connection, work: i64, tag: i64, now: i64) -> Result<(), DbError> {
    let mut keys = c
        .prepare_cached("SELECT namespace,key FROM reading_keys WHERE work_id=?1 AND tag_id=?2")?
        .query_map(params![work, tag], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<Key>>>()?;
    // 旧批次创建的关联也应保护原词，不能因更新词表绕过移除。
    for (ns, key) in target_keys(c, tag)? {
        keys.extend(
            c.prepare_cached(
                "SELECT raw_ns,raw_norm FROM local_evidence
        WHERE work=?1 AND ns=?2 AND norm=?3 AND raw_norm<>''",
            )?
            .query_map(params![work, ns, key], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<Key>>>()?,
        );
    }
    reject(c, work, &keys, Some(tag), false, now)
}

pub(crate) fn restore(
    c: &Connection,
    work: i64,
    tag: i64,
    clear_pending: bool,
) -> Result<(), DbError> {
    c.prepare_cached("DELETE FROM tag_vetoes WHERE work_id=?1 AND tag_id=?2")?
        .execute(params![work, tag])?;
    c.prepare_cached(
        "DELETE FROM reading_denials WHERE work_id=?1 AND (tag_id=?2
          OR decision IN (SELECT decision FROM reading_denials
            WHERE work_id=?1 AND tag_id=?2 AND decision<>''))",
    )?
    .execute(params![work, tag])?;
    let keys = target_keys(c, tag)?;
    let aliases = Aliases::load(c)?;
    let decided = c
        .prepare_cached(
            "SELECT id,namespace,name,CASE WHEN state='rejected' THEN online_alias END
             FROM tag_suggestions WHERE work_id=?1 AND (state='rejected' OR ?2)",
        )?
        .query_map(params![work, clear_pending], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Ns>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, ns, name, raw) in decided {
        if std::iter::once(name).chain(raw).any(|word| {
            name_keys(&aliases, ns, &word)
                .iter()
                .any(|k| keys.contains(k))
        }) {
            c.execute(
                "DELETE FROM tag_suggestions WHERE id=?1 AND work_id=?2 AND (state='rejected' OR ?3)",
                params![id, work,clear_pending],
            )?;
        }
    }
    for (ns, key) in keys {
        c.prepare_cached(
            "DELETE FROM reading_denials WHERE work_id=?1 AND ((namespace=?2 AND key=?3)
              OR decision IN (SELECT decision FROM reading_denials
                WHERE work_id=?1 AND namespace=?2 AND key=?3 AND decision<>''))",
        )?
        .execute(params![work, ns, key])?;
    }
    Ok(())
}

pub(crate) fn merge(c: &Connection, from: i64, to: i64) -> Result<(), DbError> {
    c.execute(
        "UPDATE reading_targets
        SET favorite=max(reading_targets.favorite,s.favorite),
        silenced=max(reading_targets.silenced,s.silenced),
        next_prompt=max(reading_targets.next_prompt,s.next_prompt)
        FROM (SELECT favorite,silenced,next_prompt FROM reading_targets WHERE tag_id=?1) s
        WHERE tag_id=?2",
        params![from, to],
    )?;
    c.execute(
        "UPDATE reading_blocks SET tag_id=?2 WHERE tag_id=?1",
        params![from, to],
    )?;
    c.execute(
        "UPDATE reading_denials SET tag_id=?2 WHERE tag_id=?1",
        params![from, to],
    )?;
    c.execute(
        "INSERT INTO reading_choices SELECT work_id,?2,active FROM reading_choices WHERE tag_id=?1
        ON CONFLICT(work_id,tag_id) DO UPDATE SET active=CASE
        WHEN reading_choices.active=1 OR excluded.active=1 THEN 1
        ELSE min(reading_choices.active,excluded.active) END",
        params![from, to],
    )?;
    c.execute(
        "INSERT OR IGNORE INTO reading_keys
        SELECT work_id,?2,namespace,key FROM reading_keys WHERE tag_id=?1",
        params![from, to],
    )?;
    Ok(())
}

/// 旧入口全库计数、分页和筛选接受共享一次性保护集合。按作品读取时仅取本作否决。
#[derive(Default)]
pub(crate) struct PendingProtection {
    library: BTreeSet<Key>,
    source_skips: BTreeSet<Key>,
    local_labels: BTreeSet<Key>,
    local_ids: BTreeSet<i64>,
    denied: std::collections::BTreeMap<i64, BTreeSet<Key>>,
}

impl PendingProtection {
    pub(crate) fn library(c: &Connection, aliases: &Aliases) -> Result<Self, DbError> {
        let mut state = Self::default();
        for ((source, word), rule) in mapping::load(c, None)? {
            if rule.action != mapping::Action::Block {
                continue;
            }
            state.source_skips.insert((source.clone(), word.clone()));
            if let (Some(n), Some(name)) = (rule.namespace, rule.name) {
                state.library.extend(name_keys(aliases, n, &name));
            } else if let Some(n) = online::namespace(&source, &word) {
                // 在线原词的跳过仅以来源及原词为键。没有明确对照时，不应扩散到另一个来源。
                let label = (n.as_str().into(), comparison_key(n, &word));
                state.local_labels.insert(label);
            }
        }
        let mut stmt=c.prepare_cached(
            "SELECT namespace,key FROM reading_block_keys
             UNION ALL SELECT t.namespace,t.name FROM reading_blocks b JOIN tags t ON t.id=b.tag_id")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let ns: String = row.get(0)?;
            let name: String = row.get(1)?;
            if let Some(n) = Ns::parse(&ns) {
                state.library.extend(name_keys(aliases, n, &name));
            }
            state.library.insert((ns, name));
        }
        Ok(state)
    }
    pub(crate) fn load(
        c: &Connection,
        aliases: &Aliases,
        work: Option<i64>,
        explicit_ids: bool,
    ) -> Result<Self, DbError> {
        let mut state = Self::library(c, aliases)?;
        let mut stmt = c.prepare_cached(if work.is_some() {
            "SELECT work_id,namespace,key FROM reading_denials WHERE work_id=?1
             UNION ALL SELECT d.work_id,t.namespace,t.name FROM reading_denials d
             JOIN tags t ON t.id=d.tag_id WHERE d.work_id=?1"
        } else {
            "SELECT work_id,namespace,key FROM reading_denials WHERE ?1 IS NULL
             UNION ALL SELECT d.work_id,t.namespace,t.name FROM reading_denials d
             JOIN tags t ON t.id=d.tag_id"
        })?;
        let mut rows = stmt.query([work])?;
        while let Some(row) = rows.next()? {
            let keys = state.denied.entry(row.get(0)?).or_default();
            let ns: String = row.get(1)?;
            let name: String = row.get(2)?;
            if let Some(n) = Ns::parse(&ns) {
                keys.extend(name_keys(aliases, n, &name));
            }
            keys.insert((ns, name));
        }
        // 旧库允许通过明确的建议编号恢复旧否决。新否决还有原词键，不能走该例外。
        if !explicit_ids {
            let mut stmt = c.prepare_cached(if work.is_some() {
                "SELECT v.work_id,t.namespace,t.name FROM tag_vetoes v
                 JOIN tags t ON t.id=v.tag_id WHERE v.work_id=?1"
            } else {
                "SELECT v.work_id,t.namespace,t.name FROM tag_vetoes v
                 JOIN tags t ON t.id=v.tag_id WHERE ?1 IS NULL"
            })?;
            let mut rows = stmt.query([work])?;
            while let Some(row) = rows.next()? {
                state
                    .denied
                    .entry(row.get(0)?)
                    .or_default()
                    .extend(name_keys(aliases, row.get(1)?, &row.get::<_, String>(2)?));
            }
        }
        if !state.source_skips.is_empty() || !state.library.is_empty() || !state.denied.is_empty() {
            state.match_local(c, work)?;
        }
        Ok(state)
    }

    // 按作品和规范目标核实旧待选。只查有本地待选的作品，一次读取相关证据，
    // 不将 A 作某原词的旧译名扩散到使用另一原词的 B 作。
    fn match_local(&mut self, c: &Connection, work: Option<i64>) -> Result<(), DbError> {
        use std::collections::BTreeMap;
        let mut pending = BTreeMap::<(i64, Key), Vec<i64>>::new();
        let mut works = BTreeSet::new();
        let mut fallback = BTreeSet::new();
        let mut stmt = c.prepare_cached(if work.is_some() {
            "SELECT id,work_id,namespace,name FROM tag_suggestions
             WHERE state='pending' AND origin='local' AND work_id=?1"
        } else {
            "SELECT id,work_id,namespace,name FROM tag_suggestions
             WHERE state='pending' AND origin='local' AND ?1 IS NULL"
        })?;
        let mut rows = stmt.query([work])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let work: i64 = row.get(1)?;
            let ns: Ns = row.get(2)?;
            let key = (
                ns.as_str().into(),
                comparison_key(ns, &row.get::<_, String>(3)?),
            );
            if self.local_labels.contains(&key) {
                fallback.insert(id);
            }
            works.insert(work);
            pending.entry((work, key)).or_default().push(id);
        }
        if works.is_empty() {
            return Ok(());
        }
        let mut stmt=c.prepare_cached(
            "SELECT e.work,e.ns,e.norm,e.raw_ns,e.raw_norm,t.target_ns,t.target_norm
             FROM json_each(?1) w CROSS JOIN local_evidence e
             LEFT JOIN local_history_targets t ON t.batch=e.batch AND t.work=e.work
               AND t.edition=e.edition AND t.ns=e.ns AND t.norm=e.norm
             WHERE e.work=w.value AND (e.active=1 OR EXISTS(
               SELECT 1 FROM local_changes x JOIN tag_suggestions s ON s.id=x.target
               WHERE x.batch=e.batch AND x.work=e.work AND x.ns=e.ns AND x.norm=e.norm
                 AND x.kind='pending' AND s.work_id=e.work AND s.state='pending' AND s.origin='local'))")?;
        let mut rows = stmt.query([serde_json::json!(works).to_string()])?;
        while let Some(row) = rows.next()? {
            let work: i64 = row.get(0)?;
            let raw = (row.get::<_, String>(3)?, row.get::<_, String>(4)?);
            let ns: String = row.get(1)?;
            let key = if let Some(target) = row.get::<_, Option<String>>(5)? {
                (target, row.get(6)?)
            } else if ns.is_empty() {
                // 同义词和单纯观察项沿用 ledger::record 的编码，未确定目标不挂到同名建议上。
                let (_, target): (String, Option<Key>) =
                    serde_json::from_str(&row.get::<_, String>(2)?)
                        .map_err(|_| DbError::MigrationHistory)?;
                let Some(target) = target else { continue };
                target
            } else {
                (ns, row.get(2)?)
            };
            let Some(ids) = pending.get(&(work, key)) else {
                continue;
            };
            let blocked = self.source_skips.contains(&raw)
                || self.library.contains(&raw)
                || self
                    .denied
                    .get(&work)
                    .is_some_and(|keys| keys.contains(&raw));
            for &id in ids {
                fallback.remove(&id);
                if blocked {
                    self.local_ids.insert(id);
                }
            }
        }
        // 旧库无原词证据的本地待选才退回同分类原名，绝不据此隐藏其他来源建议。
        self.local_ids.extend(fallback);
        Ok(())
    }
    pub(crate) fn hides_id(&self, id: i64) -> bool {
        self.local_ids.contains(&id)
    }
    pub(crate) fn hides(
        &self,
        aliases: &Aliases,
        work: i64,
        ns: Ns,
        name: &str,
        raw: Option<&str>,
    ) -> bool {
        let denied = self.denied.get(&work);
        if self.library.is_empty() && denied.is_none() {
            return false;
        }
        std::iter::once(name).chain(raw).any(|word| {
            name_keys(aliases, ns, word).iter().any(|key| {
                self.library.contains(key) || denied.is_some_and(|set| set.contains(key))
            })
        })
    }
}

// 保留原 ID 与撤销归属。解除屏蔽无须重建旧建议。
pub(crate) fn hidden_pending(c: &Connection, work: Option<i64>) -> Result<BTreeSet<i64>, DbError> {
    let aliases = Aliases::load(c)?;
    let mut state = PendingProtection::load(c, &aliases, work, false)?;
    let mut hidden = std::mem::take(&mut state.local_ids);
    if state.library.is_empty() && state.denied.is_empty() {
        return Ok(hidden);
    }
    let mut stmt = c.prepare_cached(if work.is_some() {
        "SELECT id,work_id,namespace,name,online_alias FROM tag_suggestions
         WHERE state='pending' AND work_id=?1"
    } else {
        "SELECT id,work_id,namespace,name,online_alias FROM tag_suggestions
         WHERE state='pending' AND ?1 IS NULL"
    })?;
    let mut rows = stmt.query([work])?;
    while let Some(row) = rows.next()? {
        if state.hides(
            &aliases,
            row.get(1)?,
            row.get(2)?,
            &row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?.as_deref(),
        ) {
            hidden.insert(row.get(0)?);
        }
    }
    Ok(hidden)
}
