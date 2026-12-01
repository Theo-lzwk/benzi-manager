use crate::fingerprint::{image_entries, images};
use crate::walk::{Directory, Entry, Walker};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;
use synthlib::Random;

struct Stamp<'a> {
    dir: &'a Directory,
    mtime: u64,
}

pub struct Snapshot<'a>(Vec<Stamp<'a>>);

impl<'a> Snapshot<'a> {
    /// 记录每个已知目录的修改时间。
    pub fn capture(dirs: &'a [Directory]) -> Result<Self> {
        let mut stamps = Vec::with_capacity(dirs.len());
        for dir in dirs {
            stamps.push(Stamp {
                dir,
                mtime: fs::metadata(&dir.path)?.last_write_time(),
            });
        }
        Ok(Self(stamps))
    }

    // 单独的本地快照使用 UTF-16 相对路径与 NTFS 时间值，基准 JSON 仅含汇总数字。
    /// 将路径与修改时间写入本地目录快照。
    pub fn save(&self, root: &Path, destination: &Path) -> Result<()> {
        let mut file = BufWriter::new(File::create_new(destination)?);
        file.write_all(b"BENZI_DIRS_V1\0")?;
        file.write_all(&(self.0.len() as u64).to_le_bytes())?;
        for stamp in &self.0 {
            let relative = stamp.dir.path.strip_prefix(root)?.as_os_str().encode_wide();
            file.write_all(&(u32::try_from(relative.clone().count())?).to_le_bytes())?;
            for unit in relative {
                file.write_all(&unit.to_le_bytes())?;
            }
            file.write_all(&stamp.mtime.to_le_bytes())?;
        }
        file.flush()?;
        Ok(())
    }

    /// 比较目录时间并重新枚举有变化的目录。
    pub fn check(&self, walker: &Walker) -> Result<Diff> {
        let start = Instant::now();
        let mut diff = Diff::default();
        for stamp in &self.0 {
            diff.metrics.directories_checked += 1;
            let path = &stamp.dir.path;
            match fs::metadata(path) {
                Ok(meta) if meta.is_dir() && meta.last_write_time() == stamp.mtime => {}
                Ok(meta) if meta.is_dir() => {
                    let listing = walker.list(path)?;
                    diff.metrics.directories_relisted += 1;
                    diff.changed.insert(path.clone());
                    record_entries(path, &stamp.dir.entries, &listing.entries, &mut diff);
                }
                Ok(_) => {
                    diff.removed.insert(path.clone());
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    diff.removed.insert(path.clone());
                }
                Err(error) => return Err(error.into()),
            }
        }
        diff.metrics.added = diff.added.len();
        diff.metrics.removed = diff.removed.len();
        diff.metrics.elapsed_ms = crate::ms(start.elapsed());
        Ok(diff)
    }
}

#[derive(Default)]
pub struct Diff {
    pub metrics: Metrics,
    changed: HashSet<PathBuf>,
    added: HashSet<PathBuf>,
    removed: HashSet<PathBuf>,
}

#[derive(Default, Serialize)]
pub struct Metrics {
    elapsed_ms: f64,
    directories_checked: usize,
    directories_relisted: usize,
    added: usize,
    removed: usize,
}

impl Metrics {
    /// 判断增量检查是否观察到任何变化。
    pub fn is_unchanged(&self) -> bool {
        self.directories_relisted == 0 && self.added == 0 && self.removed == 0
    }

    /// 返回增量检查的毫秒数。
    pub fn elapsed_ms(&self) -> f64 {
        self.elapsed_ms
    }
}

fn record_entries(path: &Path, before: &[Entry], after: &[Entry], diff: &mut Diff) {
    let before: HashSet<_> = before.iter().collect();
    let after: HashSet<_> = after.iter().collect();
    diff.added.extend(
        after
            .difference(&before)
            .map(|entry| path.join(&entry.name)),
    );
    diff.removed.extend(
        before
            .difference(&after)
            .map(|entry| path.join(&entry.name)),
    );
}

#[derive(Serialize)]
pub struct Correctness {
    pub changes_per_operation: usize,
    pub additions_detected: usize,
    pub deletions_detected: usize,
    pub renames_detected: usize,
    pub content_edit_detected: bool,
    pub content_edit_kept_directory_mtime: bool,
    pub content_edit_changed_fingerprint: bool,
    pub same_mtime_content_edit_missed: bool,
    pub renamed_fingerprint_unchanged: bool,
    pub moved_fingerprint_unchanged: bool,
    pub incremental: Metrics,
}

fn digest(dir: &Path, template: &Directory, buffer: &mut [u8]) -> Result<u64> {
    Ok(images(dir, &image_entries(&template.entries), buffer)?.0)
}

/// 在生成的合成库中制造变更，验证检测结果并恢复原状。
pub fn test_changes(
    dirs: &[Directory],
    snapshot: &Snapshot<'_>,
    walker: &Walker,
    staging: &Path,
    nominal_books: usize,
    seed: u64,
) -> Result<Correctness> {
    let mut candidates: Vec<_> = dirs
        .iter()
        .filter(|dir| dir.entries.iter().all(|entry| !entry.directory))
        .filter(|dir| {
            dir.entries
                .iter()
                .any(|entry| crate::walk::is_image(&entry.name))
        })
        .collect();
    candidates.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    let mut rng = Random::new(seed);
    let count = nominal_books.div_ceil(100);
    let required = count * 3 + 1;
    ensure!(
        candidates.len() >= required,
        "合成图片目录不足以进行修改测试"
    );
    for index in 0..required {
        let chosen = index + (rng.next_u64() % (candidates.len() - index) as u64) as usize;
        candidates.swap(index, chosen);
    }
    let added_from = &candidates[..count];
    let deleted_dirs = &candidates[count..count * 2];
    let renamed_dirs = &candidates[count * 2..count * 3];
    let edited = candidates[count * 3];

    let mut buffer = vec![0; 64 * 1024];
    let renamed_digest = digest(&renamed_dirs[0].path, renamed_dirs[0], &mut buffer)?;
    let moved_digest = digest(&deleted_dirs[0].path, deleted_dirs[0], &mut buffer)?;
    let edited_digest = digest(&edited.path, edited, &mut buffer)?;

    let mut additions = Vec::new();
    for (index, template) in added_from.iter().enumerate() {
        let new = template.path.with_file_name(format!("验证－新規－{index}"));
        copy_book(template, &new)?;
        additions.push(new);
    }
    let mut deleted = Vec::new();
    for (index, dir) in deleted_dirs.iter().enumerate() {
        let parked = staging.join(format!("移動－{index}"));
        fs::rename(&dir.path, &parked)?;
        deleted.push((&dir.path, parked));
    }
    let mut renamed = Vec::new();
    for (index, dir) in renamed_dirs.iter().enumerate() {
        let new = dir.path.with_file_name(format!("検証－改名－{index}"));
        ensure!(!new.try_exists()?, "合成改名目标已存在");
        fs::rename(&dir.path, &new)?;
        renamed.push((&dir.path, new));
    }

    let edited_images = image_entries(&edited.entries);
    let first = edited_images.first().context("没有用来修改的图片")?;
    let target = edited.path.join(&first.name);
    let mtime_before = fs::metadata(&edited.path)?.last_write_time();
    let original = update_byte(&target, None)?;
    let mtime_equal = fs::metadata(&edited.path)?.last_write_time() == mtime_before;
    let result = (|| {
        let diff = snapshot.check(walker)?;
        let content_edit_detected = diff.changed.contains(&edited.path);
        let content_edit_changed_fingerprint =
            digest(&edited.path, edited, &mut buffer)? != edited_digest;
        Ok(Correctness {
            changes_per_operation: count,
            additions_detected: additions
                .iter()
                .filter(|path| diff.added.contains(*path))
                .count(),
            deletions_detected: deleted
                .iter()
                .filter(|(path, _)| diff.removed.contains(*path))
                .count(),
            renames_detected: renamed
                .iter()
                .filter(|(old, new)| diff.removed.contains(*old) && diff.added.contains(new))
                .count(),
            content_edit_detected,
            content_edit_kept_directory_mtime: mtime_equal,
            content_edit_changed_fingerprint,
            same_mtime_content_edit_missed: mtime_equal && !content_edit_detected,
            renamed_fingerprint_unchanged: digest(&renamed[0].1, renamed_dirs[0], &mut buffer)?
                == renamed_digest,
            moved_fingerprint_unchanged: digest(&deleted[0].1, deleted_dirs[0], &mut buffer)?
                == moved_digest,
            incremental: diff.metrics,
        })
    })();

    update_byte(&target, Some(original))?;
    for (original, changed) in deleted.into_iter().chain(renamed) {
        fs::rename(changed, original)?;
    }
    for (path, template) in additions.into_iter().zip(added_from) {
        // 删除由本轮逐一创建的文件，再删除目录，避免递归进入任何重解析点。
        for entry in &template.entries {
            fs::remove_file(path.join(&entry.name))?;
        }
        fs::remove_dir(path)?;
    }
    result
}

fn update_byte(path: &Path, value: Option<u8>) -> Result<u8> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let position = file.seek(SeekFrom::End(-3))?;
    let mut original = [0];
    file.read_exact(&mut original)?;
    file.seek(SeekFrom::Start(position))?;
    file.write_all(&[value.unwrap_or(original[0] ^ 1)])?;
    Ok(original[0])
}

/// 将直接包含文件的模板复制到全新目录。
pub fn copy_book(template: &Directory, destination: &Path) -> Result<()> {
    fs::create_dir(destination)?;
    for entry in &template.entries {
        ensure!(!entry.directory, "复制模板必须只包含文件");
        let mut source = File::open(template.path.join(&entry.name))?;
        let mut output = File::create_new(destination.join(&entry.name))?;
        io::copy(&mut source, &mut output)?;
    }
    Ok(())
}
