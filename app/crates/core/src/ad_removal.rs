//! S001 D1.11 §3.1：仅在用户请求后回收已标广告的图片，或校验新包后回收原包。
use crate::{
    ads,
    db::repo::{
        editions::{self, Edition, EditionFormat, Fingerprint},
        jobs, recycle, EditionId, VolumeId, WorkId,
    },
    error::{DbError, ErrorCode},
    fingerprint::{self, FP_ALGO},
    pages::{self, PageFile},
    thumbs,
};
use benzi_platform::recycle::Recycle;
use rusqlite::{params, Connection, Transaction};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use zip::{ZipArchive, ZipWriter};

const CHANGED: DbError = DbError::Recycle(
    ErrorCode::Conflict,
    "版本或广告标记已变化，请重新扫描后确认",
);
const MISSING_IDENTITY: DbError = DbError::Recycle(
    ErrorCode::Conflict,
    "广告页标记缺少页面校验信息，请重新检查并确认广告页后再删除",
);
const PAGE_CHANGED: DbError = DbError::Recycle(
    ErrorCode::Conflict,
    "广告页内容或顺序已变化，请重新检查并确认后再删除",
);
const INVALID: DbError = DbError::Recycle(ErrorCode::InvalidArgument, "广告页路径或页码无效");
const BAD: DbError = DbError::Recycle(ErrorCode::Io, "压缩包复制或校验失败，未替换原包");

fn writable_index(path: &Path) -> Result<pages::ZipIndex, DbError> {
    match pages::zip_index(path) {
        Ok(index) if !index.recovered => Ok(index),
        Err(crate::scan::ScanError::Io(_)) => Err(BAD),
        _ => Err(DbError::Recycle(
            ErrorCode::InvalidArgument,
            "压缩包受保护、损坏或仅可恢复读取，不能改写",
        )),
    }
}

/// 只供界面核对，实际操作始终重新从数据库生成完整计划。
#[derive(PartialEq, Debug, Clone)]
pub struct Plan {
    pub id: EditionId,
    pub path: PathBuf,
    pub folder: bool,
    pub pages: Vec<u32>,
    pub revision: String,
}

fn snapshot(
    path: &Path,
    folder_files: Option<&[PageFile]>,
) -> Result<([u8; 16], i64, i64, i64), DbError> {
    let time = pages::mtime(&path.metadata()?).map_err(|_| CHANGED)?;
    let (fp, size, count) = if let Some(files) = folder_files {
        // 指纹按文件名排序，回收仍使用同一批图片的阅读顺序。
        (
            fingerprint::hash_pages(path, &mut files.to_vec()).map_err(|_| CHANGED)?,
            files.iter().map(|p| p.size as i64).sum(),
            files.len(),
        )
    } else {
        let index = writable_index(path)?;
        (
            fingerprint::index_fp(&index),
            index.file_size as i64,
            index.pages.len(),
        )
    };
    Ok((fp, size, count as i64, time))
}

fn check(path: &Path, e: &Edition, folder_files: Option<&[PageFile]>) -> Result<(), DbError> {
    let fp = e.fingerprint.ok_or(DbError::Recycle(
        ErrorCode::Busy,
        "版本指纹尚未生成，请等待扫描完成或执行校验",
    ))?;
    if fp.algorithm != FP_ALGO
        || snapshot(path, folder_files)?
            != (
                fp.bytes,
                e.file.size_bytes,
                e.file.page_count,
                e.file.mtime_ns,
            )
    {
        return Err(CHANGED);
    }
    Ok(())
}

/// 验证挂载位置、版本、扫描指纹和标记集合。
pub fn preview(
    conn: &Connection,
    id: EditionId,
    mount: impl FnOnce(u32) -> Option<PathBuf>,
) -> Result<Plan, DbError> {
    Ok(checked_plan(conn, id, mount)?.plan)
}

struct CheckedPlan {
    plan: Plan,
    edition: Edition,
    images: Vec<PageFile>,
    targets: Vec<Target>,
}

struct Target {
    page: u32,
    name: String,
    hash: String,
}

fn folder_files(path: &Path, folder: bool) -> Result<Option<Vec<PageFile>>, DbError> {
    folder
        .then(|| pages::list_folder_pages(path).map_err(|_| CHANGED))
        .transpose()
}

fn checked_plan(
    conn: &Connection,
    id: EditionId,
    mount: impl FnOnce(u32) -> Option<PathBuf>,
) -> Result<CheckedPlan, DbError> {
    let (_, _, path) = recycle::checked_target(conn, id, mount)?;
    let e = editions::get(conn, id)?.ok_or(CHANGED)?;
    let folder = e.format == EditionFormat::Folder;
    if !folder
        && !path
            .extension()
            .and_then(|v| v.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case(e.format.as_str()))
    {
        return Err(DbError::Recycle(
            ErrorCode::InvalidArgument,
            "只支持 ZIP / CBZ",
        ));
    }
    let name = if folder {
        path.file_name()
    } else {
        path.file_stem()
    };
    if name.and_then(|n| n.to_str()) != Some(&e.location.name) {
        return Err(CHANGED);
    }
    let mut stmt = conn.prepare(
        "SELECT page_index,page_name,page_hash FROM page_marks
        WHERE edition_id=?1 AND kind='ad' ORDER BY page_index",
    )?;
    let mut rows = stmt.query([id])?;
    let mut targets = Vec::new();
    while let Some(row) = rows.next()? {
        targets.push(Target {
            page: row.get(0)?,
            name: row.get::<_, Option<String>>(1)?.ok_or(MISSING_IDENTITY)?,
            hash: row.get::<_, Option<String>>(2)?.ok_or(MISSING_IDENTITY)?,
        });
    }
    if targets.is_empty() {
        return Err(INVALID);
    }
    let files = folder_files(&path, folder)?;
    let location = pages::EditionLocation {
        path: path.clone(),
        format: e.format,
    };
    let mut images = Vec::new();
    let mut pages = Vec::new();
    let mut hashes = String::new();
    for target in &targets {
        if i64::from(target.page) >= e.file.page_count {
            return Err(PAGE_CHANGED);
        }
        if let Some(files) = &files {
            let file = files.get(target.page as usize).ok_or(PAGE_CHANGED)?;
            if file.name != target.name {
                return Err(PAGE_CHANGED);
            }
            checked_image(&path, file)?;
            images.push(file.clone());
        }
        check_page_identity(&location, target)?;
        pages.push(target.page);
        hashes.push_str(&target.hash);
    }
    check(&path, &e, files.as_deref())?;
    let image_times: Vec<_> = images.iter().map(|file| file.mtime_ns).collect();
    let revision = format!(
        "{}:{}:{:?}:{}:{image_times:?}:{hashes}",
        e.location.root_id.0,
        e.file.mtime_ns,
        e.fingerprint.ok_or(CHANGED)?.bytes,
        e.file.size_bytes
    );
    Ok(CheckedPlan {
        plan: Plan {
            id,
            path,
            folder,
            pages,
            revision,
        },
        edition: e,
        images,
        targets,
    })
}

fn check_page_identity(location: &pages::EditionLocation, target: &Target) -> Result<(), DbError> {
    let raw = pages::read_raw_page(location, target.page, pages::PageRead::Full)
        .map_err(|_| PAGE_CHANGED)?;
    if raw.name != target.name || ads::page_content_hash(&raw.bytes) != target.hash {
        return Err(PAGE_CHANGED);
    }
    Ok(())
}

fn image(dir: &Path, name: &str) -> Result<(PathBuf, fs::Metadata), DbError> {
    if name.is_empty()
        || name.contains(['/', '\\', ':'])
        || name.ends_with([' ', '.'])
        || !pages::is_page(name)
    {
        return Err(INVALID);
    }
    let path = dir.join(name);
    let meta = path.symlink_metadata().map_err(|_| INVALID)?;
    if !meta.is_file() || crate::scan::linked(&meta) || path.canonicalize()?.parent() != Some(dir) {
        return Err(INVALID);
    }
    Ok((path, meta))
}

fn checked_image(dir: &Path, file: &PageFile) -> Result<PathBuf, DbError> {
    let (path, meta) = image(dir, &file.name)?;
    if meta.len() != file.size || pages::mtime(&meta).map_err(|_| CHANGED)? != file.mtime_ns {
        return Err(CHANGED);
    }
    Ok(path)
}

fn checked_image_content(dir: &Path, file: &PageFile, target: &Target) -> Result<PathBuf, DbError> {
    let path = checked_image(dir, file)?;
    // 按原文件名读取，先前回收的图片会改变剩余图片的页码。
    let mut bytes = Vec::new();
    File::open(&path)?
        .take(file.size.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 != file.size || ads::page_content_hash(&bytes) != target.hash {
        return Err(PAGE_CHANGED);
    }
    Ok(path)
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            if let Err(err) = fs::remove_file(&self.0) {
                log::warn!("清理广告页临时包失败: {err}")
            }
        }
    }
}
fn replace_archive(
    plan: &Plan,
    bin: &dyn Recycle,
    validate: impl FnOnce(&Path) -> Result<(), DbError>,
) -> Result<(), DbError> {
    let path = &plan.path;
    let index = writable_index(path)?;
    let skip = plan
        .pages
        .iter()
        .map(|&p| index.pages.get(p as usize).copied().ok_or(INVALID))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let original = File::open(path)?;
    let mut source = ZipArchive::new(&original).map_err(|_| BAD)?;
    if source.len() != index.entries.len() {
        return Err(BAD);
    }
    let mut name = path.as_os_str().to_owned();
    name.push(".benzi-tmp");
    let mut options = File::options();
    options.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // 校验完成前禁止写入、删除或替换临时包。
        options.share_mode(1);
    }
    let output = options.open(&name).map_err(|err| {
        if err.kind() == io::ErrorKind::AlreadyExists {
            DbError::Recycle(ErrorCode::Busy, "临时文件已存在，请先检查")
        } else {
            err.into()
        }
    })?;
    let mut temp = Temp(PathBuf::from(name));
    let mut output = output;
    let mut writer = ZipWriter::new(&mut output);
    for (i, item) in index.entries.iter().enumerate() {
        let entry = source.by_index_raw(i).map_err(|_| BAD)?;
        if entry.name() != item.name || entry.crc32() != item.crc32 {
            return Err(BAD);
        }
        if !skip.contains(&i) {
            // raw copy 不保留加密标记或符号链接类型，保留这些条目时必须中止。
            if entry.encrypted() || entry.is_symlink() {
                return Err(DbError::Recycle(
                    ErrorCode::InvalidArgument,
                    "压缩包含有无法原样保留的加密或符号链接条目",
                ));
            }
            writer.raw_copy_file(entry).map_err(|_| BAD)?;
        }
    }
    writer.finish().map_err(|_| BAD)?.sync_all()?;

    let result = writable_index(&temp.0)?;
    if result.entries.len() + skip.len() != index.entries.len()
        || result.pages.len() + skip.len() != index.pages.len()
    {
        return Err(BAD);
    }
    for (a, b) in index
        .entries
        .iter()
        .enumerate()
        .filter(|(i, _)| !skip.contains(i))
        .map(|(_, a)| a)
        .zip(&result.entries)
    {
        if a.name != b.name
            || a.is_directory != b.is_directory
            || a.method != b.method
            || a.size != b.size
            || a.compressed_size != b.compressed_size
            || a.crc32 != b.crc32
            || a.modified_at != b.modified_at
        {
            return Err(BAD);
        }
    }
    // 中央目录的 CRC 是复制的字段，另逐字节核对压缩数据，防止静默写坏。
    let mut copied = ZipArchive::new(File::open(&temp.0)?).map_err(|_| BAD)?;
    if copied.len() != result.entries.len() {
        return Err(BAD);
    }
    let mut left = vec![0; 65536];
    let mut right = vec![0; 65536];
    for (out, i) in (0..source.len()).filter(|i| !skip.contains(i)).enumerate() {
        let mut a = source.by_index_raw(i).map_err(|_| BAD)?;
        let mut b = copied.by_index_raw(out).map_err(|_| BAD)?;
        let mut remaining = a.compressed_size();
        while remaining > 0 {
            let size = remaining.min(left.len() as u64) as usize;
            a.read_exact(&mut left[..size]).map_err(|_| BAD)?;
            b.read_exact(&mut right[..size]).map_err(|_| BAD)?;
            if left[..size] != right[..size] {
                return Err(BAD);
            }
            remaining -= size as u64;
        }
    }
    validate(path)?;
    drop(copied);
    drop(source);
    drop(original);
    drop(output);

    if bin.recycle(path).is_err() {
        if path.symlink_metadata().is_ok() {
            return Err(DbError::Recycle(
                ErrorCode::Io,
                "无法回收原压缩包，请检查占用或回收站状态",
            ));
        }
        // 回收接口返回错误，但无法确认原包仍在，不能再清理新包。
        temp.0.clear();
        return Err(DbError::Recycle(
            ErrorCode::Io,
            "无法确认原包回收结果，校验通过的新包保留为 <原名>.benzi-tmp，请检查原位置和回收站",
        ));
    }
    let verified = std::mem::take(&mut temp.0);
    benzi_platform::recycle::rename_no_replace(&verified, path).map_err(|_| {
        DbError::Recycle(
            ErrorCode::Io,
            "原压缩包已在回收站，校验通过的新包保留为 <原名>.benzi-tmp，请从回收站还原或手动改名",
        )
    })
}

/// 写事务应先提交，再将部分成功转换成界面错误。
#[derive(Debug)]
pub struct Removal {
    pub work: WorkId,
    completed: u32,
    total: u32,
}

impl Removal {
    /// 已提交的实际回收数，或需要用户核对的部分失败提示。
    pub fn result(&self) -> Result<u32, String> {
        if self.completed == self.total {
            Ok(self.completed)
        } else {
            Err(format!("已移入回收站 {} / {} 张广告页，其余回收失败。已刷新版本索引，请勿直接重试，可核对或从回收站还原", self.completed, self.total))
        }
    }
}

/// 在写事务中再次核对确认快照。路径和删除清单均取自重新核对的结果。
pub fn execute(
    tx: &Transaction<'_>,
    confirmed: Plan,
    mount: impl FnOnce(u32) -> Option<PathBuf>,
    bin: &dyn Recycle,
) -> Result<Removal, DbError> {
    let id = confirmed.id;
    let CheckedPlan {
        plan,
        edition: e,
        images,
        targets,
    } = checked_plan(tx, id, mount)?;
    if plan != confirmed {
        return Err(CHANGED);
    }
    let volume: VolumeId = tx.query_row(
        "SELECT volume_id FROM roots WHERE id=?1",
        [e.location.root_id],
        |r| r.get(0),
    )?;
    let mut completed = Vec::new();
    if plan.folder {
        for (target, file) in targets.iter().zip(&images) {
            let result = checked_image_content(&plan.path, file, target)
                .and_then(|p| bin.recycle(&p).map_err(DbError::from));
            match result {
                Ok(()) => completed.push(target.page),
                Err(err) if completed.is_empty() => return Err(err),
                Err(_) => break,
            }
        }
    } else {
        let location = pages::EditionLocation {
            path: plan.path.clone(),
            format: e.format,
        };
        replace_archive(&plan, bin, |path| {
            check(path, &e, None)?;
            for target in &targets {
                check_page_identity(&location, target)?;
            }
            Ok(())
        })?;
        completed.extend_from_slice(&plan.pages);
    }
    let files = folder_files(&plan.path, plan.folder)?;
    let (bytes, size, count, mtime) = snapshot(&plan.path, files.as_deref())?;
    let time = crate::jobs::now_ms();
    tx.execute(
        "UPDATE editions SET size_bytes=?2,page_count=?3,mtime_ns=?4 WHERE id=?1",
        params![id, size, count, mtime],
    )?;
    editions::set_fingerprint(
        tx,
        id,
        Some(Fingerprint {
            bytes,
            algorithm: FP_ALGO,
        }),
        time,
    )?;
    if let Some(mut progress) = editions::get_progress(tx, id)? {
        if count == 0 {
            tx.execute("DELETE FROM progress WHERE edition_id=?1", [id])?;
        } else {
            progress.page = (progress.page
                - completed
                    .iter()
                    .filter(|&&p| i64::from(p) < progress.page)
                    .count() as i64)
                .clamp(0, count - 1);
            progress.page_count = count;
            editions::set_progress(tx, progress)?;
        }
    }
    tx.execute("DELETE FROM page_marks WHERE edition_id=?1", [id])?;
    tx.execute(
        "UPDATE jobs SET dedupe_key=NULL WHERE state='running' AND dedupe_key=?1",
        [format!("cover:{}", id.0)],
    )?;
    jobs::enqueue(tx, &thumbs::cover_job(id, volume, 2), time)?;
    if ads::enabled(tx)? {
        ads::enqueue_change(tx, &ads::job(id, volume, 3), time)?;
    }
    Ok(Removal {
        work: e.work_id,
        completed: completed.len() as u32,
        total: plan.pages.len() as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Never;
    impl Recycle for Never {
        fn recycle(&self, _: &Path) -> io::Result<()> {
            panic!("校验失败不可回收")
        }
    }

    #[test]
    fn outside_names_and_validation_failure() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let path = dir.join("sample.zip");
        for invalid in ["../x.jpg", r"..\x.jpg", r"C:\x.jpg", "/x.jpg"] {
            assert!(image(&dir, invalid).is_err());
        }
        let mut zip = ZipWriter::new(File::create_new(&path).unwrap());
        for name in ["1.jpg", "2.jpg"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"test").unwrap();
        }
        drop(zip.finish().unwrap());
        let before = fs::read(&path).unwrap();
        let plan = Plan {
            id: EditionId(1),
            path: path.clone(),
            pages: vec![0],
            folder: false,
            revision: String::new(),
        };
        assert!(replace_archive(&plan, &Never, |_| Err(BAD)).is_err());
        assert_eq!(before, fs::read(&path).unwrap());
        assert!(!dir.join("sample.zip.benzi-tmp").exists());
        let mut stale = before.clone();
        stale.extend_from_slice(&[0; 256]);
        fs::write(&path, &stale).unwrap();
        assert!(pages::zip_index(&path).unwrap().recovered);
        assert!(replace_archive(&plan, &Never, |_| panic!("恢复包禁止改写")).is_err());
        assert_eq!(fs::read(&path).unwrap(), stale);
        assert!(!dir.join("sample.zip.benzi-tmp").exists());
        fs::write(&path, &before).unwrap();
        struct LateError;
        impl Recycle for LateError {
            fn recycle(&self, path: &Path) -> io::Result<()> {
                fs::rename(path, path.with_extension("late"))?;
                Err(io::Error::other("回收完成后返回失败"))
            }
        }
        let tmp = dir.join("sample.zip.benzi-tmp");
        assert!(replace_archive(&plan, &LateError, |_| Ok(())).is_err());
        assert_eq!(before, fs::read(path.with_extension("late")).unwrap());
        assert_eq!(pages::zip_index(&tmp).unwrap().entries.len(), 1);
        fs::rename(&tmp, dir.join("saved.zip")).unwrap();
        fs::rename(path.with_extension("late"), &path).unwrap();

        struct Collision;
        impl Recycle for Collision {
            fn recycle(&self, path: &Path) -> io::Result<()> {
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    for p in [path.to_owned(), path.with_extension("zip.benzi-tmp")] {
                        drop(File::options().read(true).share_mode(0).open(p)?);
                    }
                }
                fs::rename(path, path.with_extension("recycled"))?;
                fs::write(path, b"occupied")
            }
        }
        let err = replace_archive(&plan, &Collision, |_| {
            #[cfg(windows)]
            assert!(fs::rename(&tmp, dir.join("swapped")).is_err());
            Ok(())
        })
        .unwrap_err();
        assert!(err.to_string().contains("benzi-tmp"));
        assert_eq!(before, fs::read(path.with_extension("recycled")).unwrap());
        assert_eq!(fs::read(path).unwrap(), b"occupied");
        let index = pages::zip_index(&tmp).unwrap();
        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].name, "2.jpg");
    }

    #[test]
    fn refuses_to_rewrite_encrypted_or_symlink_entries() {
        use std::io::Write;
        use zip::{unstable::write::FileOptionsExt, write::SimpleFileOptions};

        for encrypted in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("sample.cbz");
            let mut zip = ZipWriter::new(File::create_new(&path).unwrap());
            let options = SimpleFileOptions::default();
            zip.start_file("1.jpg", options).unwrap();
            zip.write_all(b"ad").unwrap();
            if encrypted {
                zip.start_file("notes.txt", options.with_deprecated_encryption(b"sample"))
                    .unwrap();
                zip.write_all(b"synthetic").unwrap();
            } else {
                zip.add_symlink("notes.txt", "target.txt", options).unwrap();
            }
            drop(zip.finish().unwrap());
            let before = fs::read(&path).unwrap();
            let plan = Plan {
                id: EditionId(1),
                path: path.clone(),
                pages: vec![0],
                folder: false,
                revision: String::new(),
            };
            let err = replace_archive(&plan, &Never, |_| Ok(())).unwrap_err();
            assert_eq!(err.code(), ErrorCode::InvalidArgument);
            assert_eq!(fs::read(&path).unwrap(), before);
            assert!(!temp.path().join("sample.cbz.benzi-tmp").exists());
        }
    }
}
