use super::{list_folder_pages, mtime, zip, PageError, PageFile, ZipIndex};
use std::{
    collections::VecDeque,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

#[derive(Clone)]
enum Catalog {
    Folder(Arc<Vec<PageFile>>),
    Zip(Arc<ZipIndex>),
}
type Stamp = (i64, Option<u64>);
type Slot = Arc<Mutex<Option<(Stamp, Catalog)>>>;

/// 最近使用的 64 个版本。只在相同路径上串行构建索引。
#[derive(Default)]
pub struct CatalogCache {
    slots: Mutex<VecDeque<(PathBuf, Slot)>>,
    parses: AtomicUsize,
}
impl CatalogCache {
    /// 实际启动的目录枚举和中央目录解析总次数。
    pub fn parse_count(&self) -> usize {
        self.parses.load(Ordering::Relaxed)
    }

    /// 卷状态改变时丢弃可能已被其他卷占用的路径。
    pub fn clear(&self) {
        self.slots.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn slot(&self, path: &Path) -> Slot {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let slot = slots
            .iter()
            .position(|(key, _)| key == path)
            .and_then(|i| slots.remove(i))
            .unwrap_or_else(|| (path.to_owned(), Slot::default()));
        let result = slot.1.clone();
        slots.push_front(slot);
        slots.truncate(64);
        result
    }

    fn load(&self, path: &Path, archive: bool) -> Result<(Option<File>, Catalog), PageError> {
        let slot = self.slot(path);
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        // 校验失败也清除旧记录。压缩包用实际读取的句柄校验。
        let old = guard.take();
        let meta = fs::metadata(path)?;
        if (archive && !meta.is_file()) || (!archive && !meta.is_dir()) {
            return Err(PageError::NotFound);
        }
        let mut file = archive.then(|| File::open(path)).transpose()?;
        let stamp = if let Some(f) = &file {
            let meta = f.metadata()?;
            (mtime(&meta)?, Some(meta.len()))
        } else {
            (mtime(&meta)?, None)
        };
        let catalog = match old {
            Some((s, c)) if s == stamp => c,
            _ => {
                self.parses.fetch_add(1, Ordering::Relaxed);
                match &mut file {
                    Some(f) => Catalog::Zip(Arc::new(zip::index_file(f)?)),
                    None => Catalog::Folder(Arc::new(list_folder_pages(path)?)),
                }
            }
        };
        *guard = Some((stamp, catalog.clone()));
        Ok((file, catalog))
    }

    pub(super) fn folder(&self, path: &Path) -> Result<Arc<Vec<PageFile>>, PageError> {
        match self.load(path, false)? {
            (_, Catalog::Folder(pages)) => Ok(pages),
            _ => Err(PageError::Corrupt),
        }
    }
    pub(super) fn archive(&self, path: &Path) -> Result<(File, Arc<ZipIndex>), PageError> {
        match self.load(path, true)? {
            (Some(file), Catalog::Zip(index)) => Ok((file, index)),
            _ => Err(PageError::Corrupt),
        }
    }
}
