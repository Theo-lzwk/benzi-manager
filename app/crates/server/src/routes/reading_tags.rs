//! 仅在 Hosted 的会话锁内执行。客户端只提交选择意图，证据由本库重算。
use super::*;
use benzi_core::{
    db::repo::VolumeId,
    query::search_fold,
    reading_tags::{self as core, Action, Answer, Applied, Identity, Operation, Role, Submission},
    remote_access::{AccessSession, Grant},
};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Command {
    revision: String,
    operation_id: String,
    action: Intent,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Intent {
    Automatic {},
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

impl Command {
    fn submission(self) -> Result<Submission, ApiError> {
        let action = match self.action {
            Intent::Automatic {} => Operation::Automatic,
            Intent::Select { action, ids } => Operation::Select {
                ids,
                action: match action.as_str() {
                    "add" => Action::Add,
                    "addAndFavorite" => Action::AddAndFavorite,
                    "block" => Action::Block,
                    "ignore" => Action::Ignore,
                    _ => return Err(ApiError::Bad),
                },
            },
            Intent::Respond {
                original,
                tag,
                answer,
            } => Operation::Respond {
                original,
                tag,
                answer: match answer.as_str() {
                    "favorite" => Answer::Favorite,
                    "later" => Answer::Later,
                    "never" => Answer::Never,
                    _ => return Err(ApiError::Bad),
                },
            },
        };
        Ok(Submission {
            operation_id: self.operation_id,
            revision: self.revision,
            action,
        })
    }
}

pub(super) struct Request {
    work: WorkId,
    submission: Option<Submission>,
}

fn failure(err: DbError) -> ApiError {
    match err {
        DbError::Conflict(_) => ApiError::ReadingConflict,
        _ => err.into(),
    }
}

impl Request {
    pub(super) fn parse(path: &str, body: &Value, empty: bool) -> Result<Self, ApiError> {
        let segments = path.split('/').collect::<Vec<_>>();
        let (id, submission) = match segments.as_slice() {
            ["", "works", id, "reading-tags"] if empty => (id, None),
            ["", "works", id, "reading-tags", "actions"] => {
                let cmd = Command::deserialize(body).map_err(|_| ApiError::Bad)?;
                (id, Some(cmd.submission()?))
            }
            _ => return Err(ApiError::Bad),
        };
        Ok(Self {
            work: WorkId(parse(id)?),
            submission,
        })
    }

    pub(super) fn run(
        self,
        app: &Business<'_>,
        s: &AccessSession,
        grant: &Grant,
        verify: impl Fn() -> Result<(), ApiError>,
    ) -> Reply {
        let admin = grant.role == "admin";
        let identity = Identity {
            library_uid: grant.library_uid.clone(),
            generation: grant.data_generation,
            selection: s.epoch,
            scope: format!("http.{}.{}", app.shared.uuid, s.session.id),
            role: if admin { Role::Admin } else { Role::Reader },
        };
        let expires = s.session.expires_at;
        let shared = app.shared.clone();
        let backend = app.backend.clone();
        // 外层 gate 排斥改选、授权变更和登出。事务中只复查失效时间与原子关闭标志。
        let access = core::Access::bind(
            move || {
                if now() >= expires
                    || shared.closing.load(Ordering::Acquire)
                    || !backend.reading_active()
                {
                    return Err(DbError::Conflict("服务已失效"));
                }
                Ok(identity.clone())
            },
            Default::default(),
        )
        .map_err(failure)?;
        let db = app.backend.db();
        let dict = app.backend.reading_dictionary();
        let work = self.work;
        let volumes = db.read(|c| {
            let mut stmt = c.prepare_cached("SELECT DISTINCT v.serial,v.id FROM editions e JOIN roots r ON r.id=e.root_id JOIN volumes v ON v.id=r.volume_id WHERE e.work_id=?")?;
            let rows = stmt.query_map([work], |r| Ok((r.get::<_,u32>(0)?,r.get::<_,VolumeId>(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        // 不在借出的只读连接或写线程内调用宿主。
        let mounts: HashMap<_, _> = volumes
            .into_iter()
            .filter_map(|(serial, id)| app.backend.volume_mount(id).map(|p| (serial, p)))
            .collect();
        let mount = move |serial| mounts.get(&serial).cloned();
        if let Some(request) = self.submission {
            let result = core::submit(&db, &access, work, request, dict, mount).map_err(failure)?;
            verify()?;
            if !app.backend.reading_active() {
                return Err(ApiError::Stale);
            }
            let applied = match result.applied {
                Applied::Committed => {
                    app.backend.notify_work_updated(work);
                    app.backend.notify_suggestions_changed();
                    "committed"
                }
                Applied::Replay => "replay",
                Applied::AlreadyAdded => "alreadyAdded",
            };
            Ok(output(
                json!({"snapshot":snapshot(result.snapshot,admin),"applied":applied,"prompts":result.prompts}),
            ))
        } else {
            let view = db
                .read(|c| core::read(c, &access, work, &dict, mount))
                .map_err(failure)?;
            Ok(output(snapshot(view, admin)))
        }
    }
}

// 只发显示用名称。来源里的路径可能伪装成标签，且可能带有命名空间前缀。
fn label(name: &str) -> &str {
    if name.contains('\\')
        || name.trim_start().starts_with('/')
        || name.contains(":/")
        || name.contains("../")
        || name.contains("//")
        || name.contains(" /")
    {
        "[路径已隐藏]"
    } else {
        name
    }
}

fn candidate_name(candidate: &core::Candidate, admin: bool) -> &str {
    const PRIVATE: &str = "待确认标签";
    if admin {
        return label(&candidate.name);
    }
    if candidate.state == core::State::Clarify {
        return PRIVATE;
    }
    // 已有目标的正式名可从本库标签页查看。新目标即使分类明确，也可能只是
    // Resolver::infer 原样返回正文。和核心一样先切第一个冒号，再折叠整段文本。
    if candidate.target_id.is_none() {
        let name = search_fold(&candidate.name);
        if name.is_empty()
            || candidate.raw_tags.is_empty()
            || candidate.raw_tags.iter().any(|raw| {
                search_fold(raw) == name
                    || raw
                        .split_once(':')
                        .is_some_and(|(_, word)| search_fold(word) == name)
            })
        {
            return PRIVATE;
        }
    }
    label(&candidate.name)
}

fn snapshot(view: core::Snapshot, admin: bool) -> Value {
    let pending = view.visible_pending;
    let visible: HashSet<_> = pending.iter().map(|i| i.id).collect();
    let suggestions = pending
        .iter()
        .filter(|item| view.excluded_pending_ids.binary_search(&item.id).is_err())
        .map(|item| {
            json!({"id":item.id,"namespace":item.namespace,"name":label(&item.name),
            "source":item.origin.as_str(),"confidence":item.confidence})
        })
        .collect::<Vec<_>>();
    let formal = view
        .formal
        .iter()
        .map(|t| {
            json!({
                "id":t.id,"name":label(&t.name),"namespace":t.namespace,
                "source":t.source,"confirmed":t.confirmed
            })
        })
        .collect::<Vec<_>>();
    let candidates = view
        .candidates
        .iter()
        .map(|c| {
            let ns = (!c.namespace.is_empty()).then_some(&c.namespace);
            let state = match c.state {
                core::State::Eligible => "eligible",
                core::State::Manual => "manual",
                _ => "clarify",
            };
            let actions = c
                .actions
                .iter()
                .filter(|_| admin)
                .filter_map(|a| {
                    Some(match a {
                        Action::Clarify => return None,
                        Action::Add => "add",
                        Action::AddAndFavorite => "addAndFavorite",
                        Action::Block => "block",
                        Action::Ignore => "ignore",
                    })
                })
                .collect::<Vec<_>>();
            let raw = c
                .raw_tags
                .iter()
                .filter(|_| admin)
                .map(|s| label(s))
                .collect::<Vec<_>>();
            let ids = c
                .pending_ids
                .iter()
                .filter(|id| admin && visible.contains(id))
                .collect::<Vec<_>>();
            let name = candidate_name(c, admin);
            json!({"id":c.id,"namespace":ns,"name":name,"targetId":c.target_id,
            "rawTags":raw,"pendingIds":ids,"singleOnly":c.single_only,
            "state":state,"reason":if admin {&c.reason} else {""},"actions":actions})
        })
        .collect::<Vec<_>>();
    let mode = admin.then_some(match view.mode {
        core::policy::Mode::Manual => "manual",
        core::policy::Mode::Learning => "learning",
        core::policy::Mode::Curated => "curated",
    });
    let any = |status: &str| view.editions.iter().any(|e| e.status == status);
    let issues = view
        .editions
        .iter()
        .map(|e| e.reason.as_str())
        .filter(|r| !r.is_empty())
        .collect::<BTreeSet<_>>();
    let status = if view.editions.is_empty() {
        "disabled"
    } else if any("conflict") {
        "conflict"
    } else if any("failed") || issues.contains("inactive") {
        "unavailable"
    } else if any("ok") {
        "ready"
    } else {
        "empty"
    };
    json!({
        "libraryUid":view.context.library_uid,"dataGeneration":view.context.generation.to_string(),
        "selectionEpoch":view.context.selection.to_string(),"workId":view.work_id,
        "revision":view.revision,"formal":formal,"candidates":candidates,
        "remaining":view.remaining,"counts":view.counts,"mode":mode,
        "canAutomatic":admin && !view.automatic.is_empty(),"status":status,"issues":issues,
        "suggestions":suggestions
    })
}
