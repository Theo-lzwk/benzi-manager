//! 阅读管理请求和单作品动作的回执结构不同。摘要不可反推目标，只核实实际保留的键和证据。
use super::{names::Names, policy, Connection, DbError};
use crate::{
    db::{registration, repo::tags::TagNamespace},
    local_metadata::mapping,
};
use serde::Deserialize;
use serde_json::Value;

const BAD: DbError = DbError::Conflict("无法核实阅读标签的历史记录，已保留原标签");
const USED: DbError = DbError::Conflict("阅读标签的历史选择或提示仍引用这个标签");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    operation_id: String,
    revision: String,
    command: Option<Value>,
    action: Option<Action>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
enum Action {
    Automatic,
    Select {
        action: String,
        ids: Vec<String>,
    },
    Respond {
        original: String,
        tag: i64,
        answer: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    namespace: TagNamespace,
    name: String,
    alias: Option<String>,
    #[serde(rename = "id")]
    _id: i64,
    #[serde(rename = "origin")]
    _origin: String,
    #[serde(rename = "provider")]
    _provider: Option<String>,
    #[serde(rename = "state")]
    _state: String,
    #[serde(rename = "updated_at")]
    _updated_at: i64,
}

#[derive(Deserialize)]
struct EvidenceRow(
    String,
    Option<i64>,
    Option<String>,
    Vec<mapping::Key>,
    Vec<i64>,
    Vec<Pending>,
);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    base: String,
    editions: Vec<Value>,
    rows: Vec<EvidenceRow>,
    prompts: Vec<String>,
}

fn request_target(
    request: Request,
    work: i64,
    op: &str,
    evidence: &str,
) -> Result<Option<i64>, DbError> {
    if request.operation_id != op || op.is_empty() || !registration::is_id(&request.revision) {
        return Err(BAD);
    }
    match (request.command, request.action) {
        (Some(value), None) if work == 0 && request.revision == evidence => {
            let command: policy::Command =
                serde_json::from_value(value.clone()).map_err(|_| BAD)?;
            if serde_json::to_value(&command).map_err(|_| BAD)? != value {
                return Err(BAD);
            }
            Ok(match command {
                policy::Command::Favorite { tag, .. }
                | policy::Command::Later { tag }
                | policy::Command::Never { tag } => Some(tag),
                policy::Command::Unblock { .. } | policy::Command::Configure { .. } => None,
            })
        }
        (None, Some(action)) if work > 0 => match action {
            Action::Automatic => Ok(None),
            Action::Select { action, ids }
                if !ids.is_empty()
                    && ids.iter().all(|s| !s.is_empty())
                    && matches!(
                        action.as_str(),
                        "Add" | "Ignore" | "Block" | "AddAndFavorite"
                    ) =>
            {
                Ok(None)
            }
            Action::Respond {
                original,
                tag,
                answer,
            } if !original.is_empty()
                && tag > 0
                && matches!(answer.as_str(), "Favorite" | "Never" | "Later") =>
            {
                Ok(Some(tag))
            }
            _ => Err(BAD),
        },
        _ => Err(BAD),
    }
}

fn check_evidence(raw: &str, names: &mut Names<'_>, identity: &str) -> Result<(), DbError> {
    // 已由另一入口完成的同一动作只保存空对象；不会把建议号、版本号当成标签号。
    if raw == "{}" {
        return Ok(());
    }
    let evidence: Evidence = serde_json::from_str(raw).map_err(|_| BAD)?;
    if !registration::is_id(&evidence.base)
        || evidence.prompts.iter().any(|id| !registration::is_id(id))
        || evidence.editions.iter().any(|entry| {
            entry.as_object().is_none_or(|fields| {
                fields.len() != 6
                    || fields.iter().any(|(key, value)| match key.as_str() {
                        "edition_id" => !value.is_i64(),
                        "source_revision" => !value.is_null() && !value.is_string(),
                        "revision" | "source" | "status" | "reason" => !value.is_string(),
                        _ => true,
                    })
            })
        })
    {
        return Err(BAD);
    }
    if evidence.prompts.iter().any(|id| id == identity) {
        return Err(USED);
    }
    for EvidenceRow(item, target, issued, keys, editions, pending) in evidence.rows {
        if item.is_empty()
            || target.is_some_and(|id| id <= 0)
            || target.is_some() != issued.is_some()
            || issued.as_deref().is_some_and(|v| !registration::is_id(v))
            || editions.iter().any(|id| *id <= 0)
        {
            return Err(BAD);
        }
        if target == Some(names.tag.id.0)
            || issued.as_deref() == Some(identity)
            || keys.iter().any(|(ns, key)| names.key(ns, key))
            || pending.iter().any(|row| {
                names.same(row.namespace, &row.name)
                    || row
                        .alias
                        .as_ref()
                        .is_some_and(|name| names.same(row.namespace, name))
            })
        {
            return Err(USED);
        }
    }
    Ok(())
}

pub(super) fn check(db: &Connection, names: &mut Names<'_>, identity: &str) -> Result<(), DbError> {
    let mut stmt = db.prepare_cached(
        "SELECT operation,work_id,request,evidence,result,selection,generation FROM reading_receipts",
    )?;
    // Value 解码会静默覆盖重复键。先逐层核实原始请求与证据，包括版本数组内部。
    let mut duplicates =
        db.prepare_cached("SELECT 1 FROM json_tree(?) GROUP BY parent,key HAVING count(*)>1")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let op: String = row.get(0)?;
        let work: i64 = row.get(1)?;
        let raw: String = row.get(2)?;
        let evidence: String = row.get(3)?;
        if duplicates.exists([&raw]).map_err(|_| BAD)?
            || work > 0 && duplicates.exists([&evidence]).map_err(|_| BAD)?
            || !registration::is_id(&row.get::<_, String>(4)?)
            || !registration::is_id(&row.get::<_, String>(5)?)
            || row.get::<_, i64>(6)? <= 0
        {
            return Err(BAD);
        }
        let request = serde_json::from_str(&raw).map_err(|_| BAD)?;
        if request_target(request, work, &op, &evidence)? == Some(names.tag.id.0) {
            return Err(USED);
        }
        if work > 0 {
            check_evidence(&evidence, names, identity)?;
        }
    }
    Ok(())
}
