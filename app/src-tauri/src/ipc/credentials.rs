//! 保留原有字段和 JSON 类型。返回不含业务 ID 的短期句柄，只有原选择的同类请求可还原。
use super::*;
use crate::selection::Context;
use benzi_core::db::repo::tags::selection;
use std::{
    collections::VecDeque,
    hash::{BuildHasher, RandomState},
    ops::Deref,
    sync::Mutex,
    time::SystemTime,
};

#[cfg(test)]
#[path = "tag_credentials_tests.rs"]
mod tag_credentials_tests;

type Result<T> = std::result::Result<T, IpcError>;

fn stale() -> IpcError {
    error(CoreCode::Conflict).with_detail("选择或预览已过期，请重新获取")
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Backup,
    Import,
    Discovery,
    TagChange,
    AdRemoval,
}

enum Proof {
    Preview(Kind, String),
    Revision(i64),
    History(HistoryCursor),
    Tags(Option<TagNamespace>, Option<String>, i64),
    Candidates(CandidatePage),
    DeleteTag(Box<DeleteTag>),
    Suggestions(Option<TagNamespace>, bool, i64),
    Metadata(WorkId, MetadataPreviewDto),
}

// 原 1024 个凭据还要留给其他预览。仅新候选最多 128 页，再限制长名称和查询的常驻预算。
const TAG_PAGE_LIMIT: usize = 128;
const TAG_MEMORY_LIMIT: usize = 8 * 1024 * 1024;

struct CandidatePage {
    items: Vec<selection::Choice>,
    cursor: Option<selection::Cursor>,
    bytes: usize,
}

impl CandidatePage {
    fn new(items: Vec<selection::Choice>, cursor: Option<selection::Cursor>) -> Self {
        let bytes = items
            .iter()
            .map(selection::Choice::retained_bytes)
            .sum::<usize>()
            + cursor.as_ref().map_or(0, selection::Cursor::retained_bytes);
        Self {
            items,
            cursor,
            bytes,
        }
    }
}

struct DeleteTag {
    selection: TagSelection,
    issued: std::time::Instant,
    preview: benzi_core::db::repo::tags::deletion::Preview,
}

struct Entry {
    context: Context,
    serial: i64,
    proof: Proof,
}

struct Store {
    next: i64,
    entries: VecDeque<Entry>,
}

impl Default for Store {
    fn default() -> Self {
        // 兼容旧的数值游标和建议页的递减检查，保留 52 位不回绕空间。
        let seed = RandomState::new().hash_one(SystemTime::now()) >> 12;
        Self {
            next: (1_i64 << 52) + seed as i64,
            entries: VecDeque::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct Credentials(Mutex<Store>);

impl Credentials {
    pub(super) fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .clear();
    }
}

pub(super) struct Receipt {
    pub(super) context: Context,
    store: Arc<Credentials>,
}

impl Receipt {
    pub(super) fn new(context: Context, store: Arc<Credentials>) -> Self {
        Self { context, store }
    }

    pub(super) fn remember_metadata(
        &self,
        work: WorkId,
        preview: &MetadataPreviewDto,
    ) -> Result<()> {
        self.issue(Proof::Metadata(work, preview.clone())).map(drop)
    }

    fn issue(&self, proof: Proof) -> Result<i64> {
        let mut store = self.store.0.lock().map_err(|_| error(CoreCode::Internal))?;
        if let Proof::Revision(revision) = &proof {
            if let Some(entry) = store.entries.iter().rev().find(|e| {
                e.context == self.context && matches!(&e.proof, Proof::Revision(r) if r == revision)
            }) {
                return Ok(entry.serial);
            }
        }
        if let Proof::Candidates(page) = &proof {
            let mut bytes = page.bytes;
            if bytes > TAG_MEMORY_LIMIT {
                return Err(error(CoreCode::InvalidArgument)
                    .with_detail("候选内容过长，请减少每页数量或缩短查询"));
            }
            let mut pages = 1;
            for older in store.entries.iter().rev() {
                if let Proof::Candidates(previous) = &older.proof {
                    pages += 1;
                    bytes += previous.bytes;
                    if pages > TAG_PAGE_LIMIT || bytes > TAG_MEMORY_LIMIT {
                        let cutoff = older.serial;
                        // 序号递减。只丢弃这个边界及更早的候选页。
                        store.entries.retain(|entry| {
                            entry.serial < cutoff || !matches!(entry.proof, Proof::Candidates(_))
                        });
                        break;
                    }
                }
            }
        }
        if let Proof::DeleteTag(new) = &proof {
            // 同一窗口、同一标签只保留最近一次预检。
            store.entries.retain(|entry| {
                entry.context != self.context ||
                !matches!(&entry.proof, Proof::DeleteTag(old) if old.selection.tag_id == new.selection.tag_id)
            });
        }
        let serial = store.next;
        if serial <= 0 {
            return Err(error(CoreCode::Internal));
        }
        store.next -= 1;
        // 有界保留，允许仍在当前窗口的不同页面独立翻页或重试。
        if store.entries.len() >= 1024 {
            store.entries.pop_front();
        }
        store.entries.push_back(Entry {
            context: self.context.clone(),
            serial,
            proof,
        });
        Ok(serial)
    }

    fn lookup<T>(&self, serial: i64, read: impl FnOnce(&Proof) -> Option<T>) -> Result<T> {
        let store = self.store.0.lock().map_err(|_| error(CoreCode::Internal))?;
        store
            .entries
            .iter()
            .rev()
            .find(|entry| entry.serial == serial && entry.context == self.context)
            .and_then(|entry| read(&entry.proof))
            .ok_or_else(stale)
    }

    fn seal(&self, kind: Kind, value: &mut String) -> Result<()> {
        *value = self
            .issue(Proof::Preview(kind, std::mem::take(value)))?
            .to_string();
        Ok(())
    }

    fn open(&self, kind: Kind, value: &mut String) -> Result<()> {
        let serial = value
            .parse::<i64>()
            .ok()
            .filter(|s| s.to_string() == *value)
            .ok_or_else(stale)?;
        *value = self.lookup(serial, |p| match p {
            Proof::Preview(k, text) if *k == kind => Some(text.clone()),
            _ => None,
        })?;
        Ok(())
    }

    fn revision(&self, revision: &mut Option<i64>) -> Result<()> {
        if let Some(serial) = revision {
            *serial = self.lookup(*serial, |p| match p {
                Proof::Revision(value) => Some(*value),
                _ => None,
            })?;
        }
        Ok(())
    }

    fn take_deletion(&self, args: TagDeleteArgs) -> Result<Box<DeleteTag>> {
        let mut store = self.store.0.lock().map_err(|_| error(CoreCode::Internal))?;
        let pos = store
            .entries
            .iter()
            .position(|entry| {
                entry.context == self.context
                    && entry.serial.to_string() == args.token
                    && matches!(entry.proof, Proof::DeleteTag(_))
            })
            .ok_or_else(stale)?;
        // 取出即消费。失败、取消、重复点击都不能沿用旧的危险确认。
        let Some(Entry {
            proof: Proof::DeleteTag(proof),
            ..
        }) = store.entries.remove(pos)
        else {
            return Err(stale());
        };
        if !args.confirmed
            || proof.selection != args.selection
            || proof.issued.elapsed() > std::time::Duration::from_secs(300)
        {
            return Err(stale());
        }
        Ok(proof)
    }

    pub(super) fn consume_backup(&self, args: &mut RestoreBackupArgs) -> Result<()> {
        let mut store = self.store.0.lock().map_err(|_| error(CoreCode::Internal))?;
        let pos = store
            .entries
            .iter()
            .position(|entry| {
                entry.context == self.context
                    && entry.serial.to_string() == args.token
                    && matches!(entry.proof, Proof::Preview(Kind::Backup, _))
            })
            .ok_or_else(stale)?;
        let Some(Entry {
            proof: Proof::Preview(Kind::Backup, token),
            ..
        }) = store.entries.remove(pos)
        else {
            return Err(stale());
        };
        args.token = token;
        Ok(())
    }
}

/// 无凭据的命令直接转发到请求固定的服务，下面的同名方法处理有后续步骤的命令。
pub(super) struct Operation<'a> {
    pub(super) service: &'a Arc<Service>,
    pub(super) receipt: &'a Receipt,
}

impl Deref for Operation<'_> {
    type Target = Arc<Service>;

    fn deref(&self) -> &Self::Target {
        self.service
    }
}

impl Operation<'_> {
    pub(super) fn history_list(&self, mut args: HistoryArgs) -> Result<HistoryPage> {
        if let Some(cursor) = &mut args.before {
            *cursor = self.receipt.lookup(cursor.id, |p| match p {
                Proof::History(original) if original.ended_at == cursor.ended_at => {
                    Some(original.clone())
                }
                _ => None,
            })?;
        }
        let mut page = self.service.history_list(args)?;
        if let Some(next) = &mut page.next {
            next.id = self.receipt.issue(Proof::History(next.clone()))?;
        }
        Ok(page)
    }

    pub(super) fn tags_usage(&self, mut args: TagsUsageArgs) -> Result<TagUsagePage> {
        if let Some(cursor) = &mut args.cursor {
            *cursor = self.receipt.lookup(*cursor, |p| match p {
                Proof::Tags(ns, query, original)
                    if *ns == args.namespace && *query == args.query =>
                {
                    Some(*original)
                }
                _ => None,
            })?;
        }
        let (namespace, query) = (args.namespace, args.query.clone());
        let mut page = self.service.tags_usage(args)?;
        if let Some(next) = &mut page.next {
            *next = self.receipt.issue(Proof::Tags(namespace, query, *next))?;
        }
        Ok(page)
    }

    // 每页一份凭据，游标与行选择分用途校验；不把持久身份交给调用方。
    pub(super) fn tags_candidates(&self, args: TagsUsageArgs) -> Result<TagCandidatePage> {
        let cursor = args
            .cursor
            .map(|serial| {
                self.receipt.lookup(serial, |proof| match proof {
                    Proof::Candidates(page) => page.cursor.clone(),
                    _ => None,
                })
            })
            .transpose()?;
        let ctx = &self.receipt.context;
        let library = selection::Library {
            uid: ctx.library_uid.clone(),
            generation: ctx.data_generation,
        };
        let page = self.service.candidate_page(args, library, cursor)?;
        if !self.events.selected(ctx) {
            return Err(stale());
        }
        let mut choices = Vec::with_capacity(page.items.len());
        let mut items = Vec::with_capacity(page.items.len());
        for item in page.items {
            choices.push(item.choice);
            let usage = crate::library::tag_operations::usage_dto(item.usage)?;
            items.push(TagCandidate {
                selection: TagSelection {
                    tag_id: usage.tag.id,
                    namespace: usage.tag.namespace,
                    name: usage.tag.name.clone(),
                    token: String::new(),
                },
                usage,
                raw_tags: item.raw_tags,
                matched_name: item.matched_name,
                matched_exact_name: item.matched_exact_name,
                matched_aliases: item.matched_aliases,
                matched_raw_tags: item.matched_raw_tags,
                matched_translations: item.matched_translations,
            });
        }
        let has_next = page.next.is_some();
        let next = if items.is_empty() {
            None
        } else {
            let token = self
                .receipt
                .issue(Proof::Candidates(CandidatePage::new(choices, page.next)))?;
            for (index, item) in items.iter_mut().enumerate() {
                item.selection.token = format!("{token}.{index}");
            }
            has_next.then_some(token)
        };
        Ok(TagCandidatePage { items, next })
    }

    fn selected_tag(&self, args: &TagSelection) -> Result<selection::Choice> {
        let (page, row) = args.token.split_once('.').ok_or_else(stale)?;
        let serial = page.parse::<i64>().map_err(|_| stale())?;
        let index = row.parse::<usize>().map_err(|_| stale())?;
        if format!("{serial}.{index}") != args.token {
            return Err(stale());
        }
        let id = benzi_core::db::repo::TagId(args.tag_id.0);
        let ns = crate::library::core_namespace(args.namespace);
        self.receipt.lookup(serial, |proof| match proof {
            Proof::Candidates(page) => page
                .items
                .get(index)
                .filter(|choice| choice.matches(id, ns, &args.name))
                .cloned(),
            _ => None,
        })
    }

    pub(super) fn work_add_existing_tag(&self, args: AddExistingTagArgs) -> Result<WorkTagDto> {
        let choice = self.selected_tag(&args.selection)?;
        self.service
            .add_existing_to_work(self.receipt.context.clone(), args.work_id, choice)
    }

    pub(super) fn works_add_existing_tag(&self, args: WorksExistingTagArgs) -> Result<TagDto> {
        let choice = self.selected_tag(&args.selection)?;
        self.service
            .add_existing_to_works(self.receipt.context.clone(), args.work_ids, choice)
    }

    pub(super) fn tags_delete_preview(&self, selection: TagSelection) -> Result<TagDeletePreview> {
        let choice = self.selected_tag(&selection)?;
        let preview = self.service.preview_tag_deletion(choice)?;
        if !self.events.selected(&self.receipt.context) {
            return Err(stale());
        }
        let token = self
            .receipt
            .issue(Proof::DeleteTag(Box::new(DeleteTag {
                selection: selection.clone(),
                issued: std::time::Instant::now(),
                preview,
            })))?
            .to_string();
        Ok(TagDeletePreview { selection, token })
    }

    pub(super) fn tags_delete(&self, args: TagDeleteArgs) -> Result<()> {
        let proof = self.receipt.take_deletion(args)?;
        self.service
            .delete_unused_tag(self.receipt.context.clone(), proof.preview)
    }

    pub(super) fn suggestions_list(
        &self,
        mut args: SuggestionsListArgs,
    ) -> Result<sourced::SuggestionsPage> {
        if let Some(cursor) = &mut args.cursor {
            *cursor = self.receipt.lookup(*cursor, |p| match p {
                Proof::Suggestions(ns, high, original)
                    if *ns == args.namespace && *high == args.high_only =>
                {
                    Some(*original)
                }
                _ => None,
            })?;
        }
        let (namespace, high_only) = (args.namespace, args.high_only);
        let mut page =
            crate::dto::sourced_page(self.service, self.service.suggestions_list(args)?)?;
        if let Some(next) = &mut page.next {
            *next = self
                .receipt
                .issue(Proof::Suggestions(namespace, high_only, *next))?;
        }
        Ok(page)
    }

    pub(super) fn suggestions_for_work(
        &self,
        args: WorkArgs,
    ) -> Result<Vec<sourced::SuggestionDto>> {
        crate::dto::sourced_items(self.service, self.service.suggestions_for_work(args)?)
    }

    pub(super) fn backup_preview(&self, args: BackupPath) -> Result<BackupPreview> {
        let mut preview = self.service.backup_preview(args)?;
        self.receipt.seal(Kind::Backup, &mut preview.token)?;
        Ok(preview)
    }

    pub(super) fn ads_removal_preview(&self, args: EditionArgs) -> Result<AdRemoval> {
        let mut preview = self.service.ads_removal_preview(args)?;
        self.receipt.seal(Kind::AdRemoval, &mut preview.revision)?;
        Ok(preview)
    }

    pub(super) fn ads_remove_pages(&self, mut args: AdRemoval) -> Result<u32> {
        self.receipt.open(Kind::AdRemoval, &mut args.revision)?;
        self.service.ads_remove_pages(args)
    }

    pub(super) fn tags_change(&self, mut args: TagsChangeArgs) -> Result<TagsChange> {
        if let Some(token) = &mut args.token {
            self.receipt.open(Kind::TagChange, token)?;
        }
        let mut result = self.service.tags_change(args)?;
        self.receipt.seal(Kind::TagChange, &mut result.token)?;
        Ok(result)
    }

    pub(super) fn local_import_preview(&self, args: LocalImportScope) -> Result<LocalImportSample> {
        let mut sample = self.service.local_import_preview(args)?;
        self.receipt.seal(Kind::Import, &mut sample.token)?;
        Ok(sample)
    }

    pub(super) fn local_import_start(
        &self,
        mut args: LocalImportStart,
    ) -> Result<LocalImportStarted> {
        self.receipt.open(Kind::Import, &mut args.token)?;
        self.service.local_import_start(args)
    }

    pub(super) fn local_import_discover(
        &self,
        args: LocalImportSelection,
    ) -> Result<LocalImportDiscovery> {
        let mut discovery = self.service.local_import_discover(args)?;
        self.receipt
            .seal(Kind::Discovery, &mut discovery.sample.token)?;
        Ok(discovery)
    }

    pub(super) fn local_import_recalculate(
        &self,
        mut args: LocalImportRecalculate,
    ) -> Result<LocalImportDiscovery> {
        self.receipt.open(Kind::Discovery, &mut args.token)?;
        let mut discovery = self.service.local_import_recalculate(args)?;
        self.receipt
            .seal(Kind::Discovery, &mut discovery.sample.token)?;
        Ok(discovery)
    }

    pub(super) fn local_import_execute(
        &self,
        mut args: LocalImportExecute,
    ) -> Result<LocalImportStarted> {
        self.receipt.open(Kind::Discovery, &mut args.token)?;
        self.service.local_import_execute(args)
    }

    fn status(&self, mut status: LocalImportStatus) -> Result<LocalImportStatus> {
        if let Some(revision) = &mut status.revision {
            *revision = self.receipt.issue(Proof::Revision(*revision))?;
        }
        Ok(status)
    }

    pub(super) fn local_import_status(&self) -> Result<LocalImportStatus> {
        self.status(self.service.local_import_status()?)
    }

    pub(super) fn local_import_save(
        &self,
        mut args: LocalImportSettings,
    ) -> Result<LocalImportStatus> {
        self.receipt.revision(&mut args.revision)?;
        self.status(self.service.local_import_save(args)?)
    }

    pub(super) fn local_vocabulary(&self, args: LocalMappingList) -> Result<LocalVocabulary> {
        let mut value = self.service.local_vocabulary(args)?;
        value.revision = self.receipt.issue(Proof::Revision(value.revision))?;
        Ok(value)
    }

    pub(super) fn local_mapping_save(
        &self,
        mut args: LocalMappingSave,
    ) -> Result<Vec<LocalMapping>> {
        self.receipt.revision(&mut args.revision)?;
        self.service.local_mapping_save(args)
    }

    pub(super) fn metadata_preview(&self, args: MetadataPreviewArgs) -> Result<MetadataPreviewDto> {
        let work = args.work_id;
        let preview = self.service.metadata_preview(args)?;
        self.receipt.remember_metadata(work, &preview)?;
        Ok(preview)
    }

    pub(super) fn metadata_apply(&self, args: MetadataApplyArgs) -> Result<MetadataApplyResult> {
        // 旧契约按外部编号确认，没有单独 token。只允许本次选择实际预览过的作品和原始标签。
        let authorized = self.receipt.store.0.lock().map_err(|_| error(CoreCode::Internal))?
            .entries.iter().rev().any(|entry| entry.context == self.receipt.context
                && matches!(&entry.proof, Proof::Metadata(work, preview)
                    if *work == args.work_id && preview.provider == args.provider
                    && preview.external_id == args.external_id && preview.extra_json == args.extra_json
                    && args.tags.iter().all(|tag| preview.tags.iter().any(|t| t.raw_tag == tag.raw_tag))));
        if !authorized {
            return Err(stale());
        }
        self.service.metadata_apply(args)
    }
}
