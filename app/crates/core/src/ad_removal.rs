//! S001 D1.11 §3.1：仅在用户请求后回收已标广告的图片，或校验新包后回收原包。
use crate::{
    ads,
    db::repo::{
        editions::{self, Edition, EditionFormat, Fingerprint},
        jobs, recycle, EditionId, VolumeId, WorkId,
    },
    error::{DbError, ErrorCode},
    fingerprint::{self, FP_ALGO},
    pages, thumbs,
};
use benzi_platform::recycle::Recycle;
use rusqlite::{params, Connection, Transaction};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};
use zip::{ZipArchive, ZipWriter};

const CHANGED: DbError = DbError::Recycle(
    ErrorCode::Conflict,
    "版本或广告标记已变化，请重新扫描后确认",
);
const INVALID: DbError = DbError::Recycle(ErrorCode::InvalidArgument, "广告页路径或页码无效");
const BAD: DbError = DbError::Recycle(ErrorCode::Io, "压缩包复制或校验失败，未替换原包");

/// 只供界面核对，实际操作始终重新从数据库生成完整计划。
#[derive(PartialEq, Debug, Clone)]
pub struct Plan {
    pub id: EditionId,
    pub path: PathBuf,
    pub folder: bool,
    pub pages: Vec<u32>,
    pub revision: String,
}

fn snapshot(path: &Path, folder: bool) -> Result<([u8; 16], i64, i64, i64), DbError> {
    let time = pages::mtime(&path.metadata()?).map_err(|_| CHANGED)?;
    let (fp, size, count) = if folder {
        let mut files = pages::list_folder_pages(path).map_err(|_| CHANGED)?;
        (
            fingerprint::hash_pages(path, &mut files).map_err(|_| CHANGED)?,
            files.iter().map(|p| p.size as i64).sum(),
            files.len(),
        )
    } else {
        let index = pages::zip_index(path).map_err(|_| BAD)?;
        (
            fingerprint::index_fp(&index),
            index.file_size as i64,
            index.pages.len(),
        )
    };
    Ok((fp, size, count as i64, time))
}

fn check(path: &Path, e: &Edition, folder: bool) -> Result<(), DbError> {
    let fp = e.fingerprint.ok_or(DbError::Recycle(
        ErrorCode::Busy,
        "版本指纹尚未生成，请等待扫描完成或执行校验",
    ))?;
    if fp.algorithm != FP_ALGO
        || snapshot(path, folder)?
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
    let pages = ads::pages(conn, id)?;
    if pages.is_empty() || pages.iter().any(|&p| i64::from(p) >= e.file.page_count) {
        return Err(INVALID);
    }
    check(&path, &e, folder)?;
    let revision = format!(
        "{}:{}:{:?}:{}",
        e.location.root_id.0,
        e.file.mtime_ns,
        e.fingerprint.ok_or(CHANGED)?.bytes,
        e.file.size_bytes
    );
    Ok(Plan {
        id,
        path,
        folder,
        pages,
        revision,
    })
}

fn image(dir: &Path, name: &str) -> Result<PathBuf, DbError> {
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
    let index = pages::zip_index(path).map_err(|_| BAD)?;
    let skip = plan
        .pages
        .iter()
        .map(|&p| index.pages.get(p as usize).copied().ok_or(INVALID))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let mut original = File::open(path)?;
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
        // 校验期间不允许另一进程写入临时包。允许我们自己改名。
        options.share_mode(1 | 4);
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

    let result = pages::zip_index(&temp.0).map_err(|_| BAD)?;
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
        use std::io::Read;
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
    drop(copied);
    drop(source);
    validate(path)?;
    // 保留打开的原包句柄。即使回收后最后的改名失败，也能从原句柄恢复内容。
    use io::Seek;
    original.rewind()?;
    let recycled = bin.recycle(path);
    if !matches!(path.symlink_metadata(),Err(err) if err.kind()==io::ErrorKind::NotFound) {
        return Err(DbError::Recycle(
            ErrorCode::Io,
            "无法回收原压缩包，请检查占用或回收站状态",
        ));
    }
    if let Err(err) = recycled.and_then(|()| fs::rename(&temp.0, path)) {
        // 只使用自己创建的临时文件恢复，不在原路径另建或覆盖文件。
        let restored = (|| -> io::Result<()> {
            output.rewind()?;
            output.set_len(0)?;
            io::copy(&mut original, &mut output)?;
            output.sync_all()?;
            if path.try_exists()? {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(&temp.0, path)?;
            temp.0.clear();
            Ok(())
        })();
        if restored.is_err() {
            return Err(DbError::Recycle(
                ErrorCode::Io,
                "替换失败，原包已在回收站，请还原",
            ));
        }
        return Err(err.into());
    }
    temp.0.clear();
    Ok(())
}

/// 在写事务中再次核对确认快照。路径和删除清单均取自重新核对的结果。
pub fn execute(
    tx: &Transaction<'_>,
    confirmed: Plan,
    mount: impl FnOnce(u32) -> Option<PathBuf>,
    bin: &dyn Recycle,
) -> Result<WorkId, DbError> {
    let id = confirmed.id;
    let plan = preview(tx, id, mount)?;
    if plan != confirmed {
        return Err(CHANGED);
    }
    let e = editions::get(tx, id)?.ok_or(CHANGED)?;
    let volume: VolumeId = tx.query_row(
        "SELECT volume_id FROM roots WHERE id=?1",
        [e.location.root_id],
        |r| r.get(0),
    )?;
    if plan.folder {
        let files = pages::list_folder_pages(&plan.path).map_err(|_| CHANGED)?;
        let names = plan
            .pages
            .iter()
            .map(|&p| {
                let f = files.get(p as usize).ok_or(INVALID)?;
                image(&plan.path, &f.name)?;
                Ok(&f.name)
            })
            .collect::<Result<Vec<_>, DbError>>()?;
        for name in names {
            bin.recycle(&image(&plan.path, name)?)?
        }
    } else {
        replace_archive(&plan, bin, |path| check(path, &e, false))?
    }
    let (bytes, size, count, mtime) = snapshot(&plan.path, plan.folder)?;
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
                - plan
                    .pages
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
    Ok(e.work_id)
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
        struct LateError;
        impl Recycle for LateError {
            fn recycle(&self, path: &Path) -> io::Result<()> {
                fs::rename(path, path.with_extension("recycled"))?;
                Err(io::Error::other("回收完成后返回失败"))
            }
        }
        assert!(replace_archive(&plan, &LateError, |_| Ok(())).is_err());
        assert_eq!(before, fs::read(path).unwrap());
        assert!(!dir.join("sample.zip.benzi-tmp").exists());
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
