//! 仅处理 Bound 已固定的本库，写入成功才按原有事件路径通知。
use super::*;
use crate::selection::Context;
use benzi_core::online::Dictionary;
use std::{io::Read, sync::Arc};
use tags::selection::{self, Choice};

#[cfg(test)]
mod tests;

pub(crate) fn usage_dto(item: tags::TagUsage) -> Result<wire::TagUsageDto, IpcError> {
    Ok(wire::TagUsageDto {
        works: item.tag.work_count as u64,
        tag: dto::tag(item.tag)?,
        alias_of: item.alias_of,
        other_names: item.other_names,
        aliases: item
            .aliases
            .into_iter()
            .map(alias_dto)
            .collect::<Result<_, _>>()?,
        ip_names: item.ip_names.map(|n| wire::IpNames {
            en: n.en,
            zh: n.zh,
            ja: n.ja,
        }),
    })
}

const BAD_DICTIONARY: DbError = DbError::Conflict("无法核实本地词表，请检查词表后刷新重试");
const CHANGED_DICTIONARY: DbError = DbError::Conflict("本地词表已变化，请刷新后重新选择");
const MAX_DICTIONARY_BYTES: u64 = 16 * 1024 * 1024;
const RECHECK_BUDGET: std::time::Duration = std::time::Duration::from_millis(50);

// Windows 即便以共享删除方式打开文件，仍可能阻碍原有原子更新。不在排队、解析或等待时持有句柄。
#[derive(PartialEq)]
struct FileStamp {
    identity: u64,
    size: u64,
    modified: std::time::SystemTime,
}

impl FileStamp {
    // 仅在 Service::local_dictionary 校验原目录与目标路径后调用。
    fn open(path: &Path) -> Result<(std::fs::File, Self), DbError> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // 无法与已有原地写入者取得一致快照时，本次删除拒绝。允许其他读取。
            const FILE_SHARE_READ_DELETE: u32 = 0x01 | 0x04;
            const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            options
                .share_mode(FILE_SHARE_READ_DELETE)
                .custom_flags(OPEN_REPARSE_POINT);
        }
        let file = options.open(path).map_err(|_| BAD_DICTIONARY)?;
        let metadata = file.metadata().map_err(|_| BAD_DICTIONARY)?;
        let size = metadata.len();
        if !metadata.is_file() || crate::paths::is_link(&metadata) || size > MAX_DICTIONARY_BYTES {
            return Err(BAD_DICTIONARY);
        }
        let modified = metadata.modified().map_err(|_| BAD_DICTIONARY)?;
        // 同一文件的身份摘要只用于尽早识别路径替换。最终核对逐字节执行，不依赖摘要。
        let mut hash = DefaultHasher::new();
        same_file::Handle::from_file(file.try_clone().map_err(|_| BAD_DICTIONARY)?)
            .map_err(|_| BAD_DICTIONARY)?
            .hash(&mut hash);
        Ok((
            file,
            Self {
                identity: hash.finish(),
                size,
                modified,
            },
        ))
    }
}

struct DictionaryFile {
    stamp: FileStamp,
    bytes: Vec<u8>,
}

impl DictionaryFile {
    fn capture(path: &Path, published: &Dictionary) -> Result<Self, DbError> {
        let (file, stamp) = FileStamp::open(path)?;
        let mut bytes = Vec::with_capacity(stamp.size as usize + 1);
        file.take(MAX_DICTIONARY_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| BAD_DICTIONARY)?;
        if bytes.len() as u64 != stamp.size {
            return Err(CHANGED_DICTIONARY);
        }
        let installed = Dictionary::parse(&bytes).map_err(|_| BAD_DICTIONARY)?;
        if !installed.same_contents(published) {
            return Err(CHANGED_DICTIONARY);
        }
        Ok(Self { stamp, bytes })
    }

    fn check(&self, path: &Path, compare: bool) -> Result<(), DbError> {
        let start = std::time::Instant::now();
        let (mut file, stamp) = FileStamp::open(path)?;
        if self.stamp != stamp {
            return Err(CHANGED_DICTIONARY);
        }
        if compare {
            // 文件可能同长同时间原地改写。仅在末尾分块核对刚读过的字节，事务内不解析词表。
            let mut buf = [0_u8; 32 * 1024];
            for part in self.bytes.chunks(buf.len()) {
                if start.elapsed() > RECHECK_BUDGET {
                    return Err(BAD_DICTIONARY);
                }
                let current = &mut buf[..part.len()];
                file.read_exact(current).map_err(|_| BAD_DICTIONARY)?;
                if current != part {
                    return Err(CHANGED_DICTIONARY);
                }
            }
            if file.read(&mut [0]).map_err(|_| BAD_DICTIONARY)? != 0 {
                return Err(CHANGED_DICTIONARY);
            }
        }
        if start.elapsed() > RECHECK_BUDGET {
            return Err(BAD_DICTIONARY);
        }
        Ok(())
    }
}

struct TagVocabulary {
    published: Arc<Dictionary>,
    deleting: bool,
    file: Option<DictionaryFile>,
}

impl TagVocabulary {
    fn current(
        service: &Service,
        deleting: bool,
    ) -> Result<(Arc<Dictionary>, Option<std::path::PathBuf>), DbError> {
        let (dict, status) = service.local_dictionary().map_err(|_| BAD_DICTIONARY)?;
        if !deleting {
            return Ok((dict, None));
        }
        let path = service.catalog.data.join("ehtag").join("db.text.json");
        let installed = path.try_exists().map_err(|_| BAD_DICTIONARY)?;
        // failed 还表示下载失败，不能因此拒绝仍有效的旧表或从未安装的空表。
        if status.version.is_some() != installed || installed && status.downloaded_at.is_none() {
            return Err(BAD_DICTIONARY);
        }
        Ok((dict, installed.then_some(path)))
    }

    fn capture(service: &Service, deleting: bool) -> Result<Self, DbError> {
        let (published, path) = Self::current(service, deleting)?;
        let file = path
            .map(|path| DictionaryFile::capture(&path, &published))
            .transpose()?;
        Ok(Self {
            published,
            deleting,
            file,
        })
    }

    fn check(&self, service: &Service, compare: bool) -> Result<(), DbError> {
        // 发布在缓存锁内更换 Arc。短取当前快照，不持锁排队、解析或等待写入。
        let (dict, path) = Self::current(service, self.deleting)?;
        if !Arc::ptr_eq(&dict, &self.published) {
            return Err(CHANGED_DICTIONARY);
        }
        match (&self.file, path) {
            (None, None) => Ok(()),
            (Some(file), Some(path)) => {
                file.check(&path, compare)?;
                if !Arc::ptr_eq(&Self::current(service, true)?.0, &self.published) {
                    return Err(CHANGED_DICTIONARY);
                }
                Ok(())
            }
            _ => Err(CHANGED_DICTIONARY),
        }
    }

    // 选择锁可能等待，不能沿用等待前的路径检查。直接复核本机目录和文件，
    // 不再经 local_dictionary 等待缓存或重新发布词表。
    fn final_file_check(&self, data: &Path) -> Result<(), DbError> {
        let dir = data.join("ehtag");
        crate::paths::check_directory(&dir).map_err(|_| BAD_DICTIONARY)?;
        let path = dir.join("db.text.json");
        crate::paths::check_file_destination(&path).map_err(|_| BAD_DICTIONARY)?;
        match &self.file {
            Some(file) => file.check(&path, true),
            None if !path.try_exists().map_err(|_| BAD_DICTIONARY)? => Ok(()),
            None => Err(CHANGED_DICTIONARY),
        }
    }
}

impl Service {
    // Bound 保留切库写屏障。排队期间窗口文档也可能单独换代，故在事务首尾再核对。
    fn write_tags<T: Send + 'static>(
        self: &Arc<Self>,
        context: Context,
        deleting: bool,
        write: impl FnOnce(&Transaction<'_>, &Dictionary) -> Result<T, DbError> + Send + 'static,
    ) -> Result<T, IpcError> {
        let snapshot = TagVocabulary::capture(self, deleting).map_err(database)?;
        self.write_checked_tags(context, snapshot, write)
    }

    fn write_checked_tags<T: Send + 'static>(
        self: &Arc<Self>,
        context: Context,
        snapshot: TagVocabulary,
        write: impl FnOnce(&Transaction<'_>, &Dictionary) -> Result<T, DbError> + Send + 'static,
    ) -> Result<T, IpcError> {
        let service = Arc::downgrade(self);
        selection::write_selected(&self.db, snapshot.published.clone(), move |tx| {
            let live = service.upgrade().ok_or(DbError::Closed)?;
            const STALE_CONTEXT: DbError = DbError::Conflict("资料库选择已变化，请刷新后重试");
            let check = || {
                snapshot.check(&live, false)?;
                if !live.events.selected(&context) || live.is_stopping() {
                    return Err(STALE_CONTEXT);
                }
                Ok(())
            };
            check()?;
            let result = write(tx, &snapshot.published)?;
            check()?;
            // 最后一次选择后不再取路由和缓存锁。写线程核对已发布实例并保护实际提交。
            if snapshot.deleting {
                snapshot.final_file_check(&live.catalog.data)?;
                if live.is_stopping() {
                    return Err(STALE_CONTEXT);
                }
            }
            Ok(result)
        })
        .map_err(database)
    }

    pub(crate) fn candidate_page(
        &self,
        args: wire::TagsUsageArgs,
        library: selection::Library,
        cursor: Option<selection::Cursor>,
    ) -> Result<selection::Page, IpcError> {
        let (dict, _) = self.local_dictionary()?;
        self.db
            .read(|conn| {
                selection::candidates(
                    conn,
                    library,
                    &dict,
                    args.namespace.map(core_namespace),
                    args.query,
                    cursor,
                    args.limit,
                )
            })
            .map_err(database)
    }

    pub(crate) fn add_existing_to_work(
        self: &Arc<Self>,
        context: Context,
        work: wire::WorkId,
        choice: Choice,
    ) -> Result<wire::WorkTagDto, IpcError> {
        let selected = work_selection(vec![work])?;
        let tag = self.write_tags(context.clone(), false, move |tx, dict| {
            let (target, _) = works::add_existing_tag(tx, &selected, &choice, dict, now_ms())?;
            query::work_tags(tx, WorkId(work.0))?
                .into_iter()
                .find(|tag| tag.tag.id == target.id)
                .ok_or(DbError::NotFound)
        })?;
        self.events.reading_changed(&self.db, &context, Some(work));
        dto::work_tag(tag)
    }

    pub(crate) fn add_existing_to_works(
        self: &Arc<Self>,
        context: Context,
        works: Vec<wire::WorkId>,
        choice: Choice,
    ) -> Result<wire::TagDto, IpcError> {
        let selected = work_selection(works)?;
        let (tag, ids) = self.write_tags(context.clone(), false, move |tx, dict| {
            works::add_existing_tag(tx, &selected, &choice, dict, now_ms())
        })?;
        self.events.existing_tags_changed(
            &self.db,
            &context,
            ids.into_iter().map(|id| wire::WorkId(id.0)).collect(),
        );
        dto::tag(tag)
    }
}

impl Service {
    pub(crate) fn preview_tag_deletion(
        &self,
        choice: Choice,
    ) -> Result<tags::deletion::Preview, IpcError> {
        let snapshot = TagVocabulary::capture(self, true).map_err(database)?;
        let preview = self
            .db
            .read(|conn| tags::deletion::preview(conn, &snapshot.published, choice))
            .map_err(database)?;
        snapshot.check(self, true).map_err(database)?;
        Ok(preview)
    }

    pub(crate) fn delete_unused_tag(
        self: &Arc<Self>,
        context: Context,
        preview: tags::deletion::Preview,
    ) -> Result<(), IpcError> {
        self.write_tags(context.clone(), true, move |tx, dict| {
            tags::deletion::delete(tx, dict, preview)
        })?;
        self.events.tag_deleted(&context);
        Ok(())
    }
}
