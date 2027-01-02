//! 仅消费本库连接。变更由动作层在完成宿主鉴权和修订核对后的同一写事务调用。
mod decisions;
#[cfg(test)]
mod tests;
use crate::{
    db::repo::tags::TagNamespace as Ns,
    error::DbError,
    local_import,
    local_metadata::{self, mapping, Rules},
};
pub(crate) use decisions::{
    choose, hidden_pending, merge, name_keys, protect_target, protected, reject, remove, restore,
    PendingProtection,
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Manual,
    Learning,
    Curated,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub mode: Mode,
    pub authorized: Vec<String>,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Threshold {
    pub works: u32,
    pub cooldown_ms: i64,
}

impl Default for Threshold {
    fn default() -> Self {
        // 试用初值，宿主可按试用反馈替换。
        Self {
            works: 3,
            cooldown_ms: 7 * 86_400_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    Configure { mode: Mode, authorized: Vec<String> },
    Favorite { tag: i64, value: bool },
    Never { tag: i64 },
    Later { tag: i64 },
    Unblock { id: i64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub tag: i64,
    pub identity: String,
    pub namespace: String,
    pub name: String,
    pub favorite: bool,
    pub silenced: bool,
    pub next_prompt: i64,
    pub works: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub id: i64,
    pub tag: Option<i64>,
    pub namespace: String,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Management {
    pub policy: Policy,
    pub rules: Option<Rules>,
    pub targets: Vec<Target>,
    pub blocks: Vec<Block>,
}

const INVALID: DbError = DbError::InvalidArgument("阅读标签策略无效");

/// 按已核验的本库目标读取持久身份，含尚无学习贡献的正式标签。
pub fn identity(c: &Connection, tag: i64) -> Result<String, DbError> {
    Ok(
        c.prepare_cached("SELECT identity FROM reading_targets WHERE tag_id=?1")?
            .query_row([tag], |r| r.get(0))?,
    )
}

/// 本库阅读规则版本，标签身份和授权范围变更时同步更新。
pub fn revision(c: &Connection) -> Result<u64, DbError> {
    Ok(c.query_row(
        "SELECT revision FROM reading_policy WHERE singleton=1",
        [],
        |r| r.get(0),
    )?)
}

/// 不隐式开启授权。分类还需与本地规则、来源和当前角色取交集。
pub fn load(c: &Connection) -> Result<Policy, DbError> {
    let (mode, authorized, revision): (String, String, u64) = c.query_row(
        "SELECT mode,authorized,revision FROM reading_policy WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok(Policy {
        mode: match mode.as_str() {
            "manual" => Mode::Manual,
            "learning" => Mode::Learning,
            "curated" => Mode::Curated,
            _ => return Err(INVALID),
        },
        authorized: serde_json::from_str(&authorized).map_err(|_| INVALID)?,
        revision,
    })
}

/// 仅供桌面管理。候选响应不得复用此列表。
pub(crate) fn manage(c: &Connection) -> Result<Management, DbError> {
    let targets = c
        .prepare(
            "SELECT t.id,r.identity,t.namespace,t.name,r.favorite,r.silenced,r.next_prompt,
         (SELECT count(*) FROM reading_choices WHERE tag_id=t.id AND active=1)
         FROM reading_targets r JOIN tags t ON t.id=r.tag_id
         WHERE r.favorite OR r.silenced OR r.next_prompt<>0
           OR EXISTS(SELECT 1 FROM reading_choices WHERE tag_id=t.id AND active=1)
         ORDER BY t.namespace,t.name_norm,t.id",
        )?
        .query_map([], |r| {
            Ok(Target {
                tag: r.get(0)?,
                identity: r.get(1)?,
                namespace: r.get(2)?,
                name: r.get(3)?,
                favorite: r.get(4)?,
                silenced: r.get(5)?,
                next_prompt: r.get(6)?,
                works: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let blocks = c
        .prepare("SELECT id,tag_id,namespace,key FROM reading_blocks ORDER BY id")?
        .query_map([], |r| {
            Ok(Block {
                id: r.get(0)?,
                tag: r.get(1)?,
                namespace: r.get(2)?,
                key: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Management {
        policy: load(c)?,
        rules: local_import::reading_rules(c)?,
        targets,
        blocks,
    })
}

pub(crate) fn bump(c: &Connection) -> Result<(), DbError> {
    c.execute("UPDATE reading_policy SET revision=revision+1", [])?;
    Ok(())
}

fn allowed(rules: Option<&Rules>, namespace: &str) -> bool {
    Ns::parse(namespace).is_some_and(|n| {
        mapping::supported(n) && rules.is_some_and(|r| r.mode(n) == local_metadata::Mode::Auto)
    })
}

pub(crate) fn can_auto(c: &Connection, tag: i64, namespace: &str) -> Result<bool, DbError> {
    let policy = load(c)?;
    if policy.mode == Mode::Manual
        || !policy.authorized.iter().any(|n| n == namespace)
        || !allowed(local_import::reading_rules(c)?.as_ref(), namespace)
    {
        return Ok(false);
    }
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM tags t JOIN reading_targets r ON r.tag_id=t.id
        WHERE t.id=?1 AND t.namespace=?2 AND r.favorite
        AND NOT EXISTS(SELECT 1 FROM reading_blocks WHERE tag_id=t.id))",
        params![tag, namespace],
        |r| r.get(0),
    )?)
}

fn promptable(c: &Connection, tag: i64, now: i64, config: Threshold) -> Result<bool, DbError> {
    if config.works == 0 || config.cooldown_ms <= 0 {
        return Err(INVALID);
    }
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM reading_targets t WHERE tag_id=?1
 AND favorite=0 AND silenced=0 AND next_prompt<=?2
 AND NOT EXISTS(SELECT 1 FROM reading_blocks WHERE tag_id=t.tag_id)
 AND (SELECT count(*) FROM reading_choices WHERE tag_id=t.tag_id AND active=1)>=?3)",
        params![tag, now, config.works],
        |r| r.get(0),
    )?)
}

/// 只返回本作主动选择过且当前达到提示条件的目标，不写阅读轨迹。
pub fn prompts(
    c: &Connection,
    work: i64,
    now: i64,
    config: Threshold,
) -> Result<Vec<i64>, DbError> {
    let mut out = Vec::new();
    if load(c)?.mode != Mode::Learning || local_import::reading_rules(c)?.is_none() {
        return Ok(out);
    }
    let mut stmt = c.prepare(
        "SELECT tag_id FROM reading_choices WHERE work_id=?1 AND active=1 ORDER BY tag_id",
    )?;
    for tag in stmt.query_map([work], |r| r.get::<_, i64>(0))? {
        let tag = tag?;
        if promptable(c, tag, now, config)? {
            out.push(tag)
        }
    }
    Ok(out)
}

pub(crate) fn apply_with(
    c: &Connection,
    cmd: &Command,
    now: i64,
    config: Threshold,
) -> Result<(), DbError> {
    match cmd {
        Command::Configure { mode, authorized } => {
            let mut scope = authorized.clone();
            scope.sort();
            scope.dedup();
            let rules = local_import::reading_rules(c)?;
            if scope.len() != authorized.len()
                || (*mode == Mode::Manual && !scope.is_empty())
                || scope.iter().any(|s| !allowed(rules.as_ref(), s))
            {
                return Err(INVALID);
            }
            let mode = match mode {
                Mode::Manual => "manual",
                Mode::Learning => "learning",
                Mode::Curated => "curated",
            };
            c.execute(
                "UPDATE reading_policy SET mode=?1,authorized=?2",
                params![mode, serde_json::to_string(&scope).map_err(|_| INVALID)?],
            )?;
        }
        Command::Favorite { tag, value } => {
            if c.execute(
                "UPDATE reading_targets SET favorite=?1 WHERE tag_id=?2",
                params![value, tag],
            )? == 0
            {
                return Err(DbError::NotFound);
            }
        }
        Command::Later { tag } | Command::Never { tag } => {
            if load(c)?.mode != Mode::Learning
                || local_import::reading_rules(c)?.is_none()
                || !promptable(c, *tag, now, config)?
            {
                return Err(DbError::Conflict("提示已失效"));
            }
            c.execute(
                "UPDATE reading_targets SET silenced=?1,next_prompt=?2 WHERE tag_id=?3",
                params![
                    matches!(cmd, Command::Never { .. }),
                    now.saturating_add(config.cooldown_ms),
                    tag
                ],
            )?;
        }
        Command::Unblock { id } => {
            if c.execute("DELETE FROM reading_blocks WHERE id=?1", [id])? == 0 {
                return Err(DbError::NotFound);
            }
        }
    }
    bump(c)
}
