use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{ensure, Context, Result};
use rand::{rngs::StdRng, seq::index, SeedableRng};
use rusqlite::{params, Connection};
use serde::Serialize;

pub(crate) const DB_NAME: &str = "thumbs.db";
pub(crate) const FS_NAME: &str = "thumbs_fs";
const TRANSACTION_SIZE: usize = 1000;

#[derive(Serialize)]
pub(crate) struct StorageTiming {
    pub(crate) write_ms: f64,
    pub(crate) read_ms: Vec<f64>,
    pub(crate) allocated_bytes: u64,
}

#[derive(Serialize)]
pub(crate) struct StorageRound {
    pub(crate) db: StorageTiming,
    pub(crate) fs: StorageTiming,
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn test_db(
    directory: &Path,
    thumbs: &[Vec<u8>],
    items: usize,
    read_indices: &[usize],
) -> Result<StorageTiming> {
    let start = Instant::now();
    let mut connection = Connection::open(directory.join(DB_NAME))?;
    let mode: String = connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    ensure!(mode.eq_ignore_ascii_case("wal"), "SQLite 未启用 WAL");
    connection.execute_batch(
        "PRAGMA synchronous = NORMAL;
         PRAGMA wal_autocheckpoint = 0;
         CREATE TABLE thumbs (id INTEGER PRIMARY KEY, data BLOB NOT NULL);",
    )?;
    for start_id in (0..items).step_by(TRANSACTION_SIZE) {
        let transaction = connection.transaction()?;
        {
            let mut insert =
                transaction.prepare("INSERT INTO thumbs (id, data) VALUES (?1, ?2)")?;
            for index in start_id..(start_id + TRANSACTION_SIZE).min(items) {
                insert.execute(params![index + 1, &thumbs[index % thumbs.len()]])?;
            }
        }
        transaction.commit()?;
    }
    let busy: i64 =
        connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    ensure!(busy == 0, "SQLite WAL checkpoint 未完成");
    let write_ms = elapsed_ms(start);
    let mut query = connection.prepare("SELECT data FROM thumbs WHERE id = ?1")?;
    let read_ms = test_reads(thumbs, read_indices, |index| {
        Ok(query.query_row([index + 1], |row| row.get(0))?)
    })?;
    drop(query);
    connection.close().map_err(|(_, error)| error)?;
    Ok(StorageTiming {
        write_ms,
        read_ms,
        allocated_bytes: 0,
    })
}

fn test_reads(
    thumbs: &[Vec<u8>],
    read_indices: &[usize],
    mut read: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<Vec<f64>> {
    read_indices
        .iter()
        .map(|&index| {
            let start = Instant::now();
            let content = black_box(read(index)?);
            let ms = elapsed_ms(start);
            ensure!(
                content == thumbs[index % thumbs.len()],
                "缩略图读取校验失败"
            );
            Ok(ms)
        })
        .collect()
}

fn fs_paths(root: &Path, items: usize) -> Vec<PathBuf> {
    let digits = items.ilog10().max(4) as usize + 1;
    (1..=items)
        .map(|id| {
            let id = format!("{id:0digits$}");
            root.join(&id[..2]).join(format!("{id}.webp"))
        })
        .collect()
}

fn test_fs(paths: &[PathBuf], thumbs: &[Vec<u8>], read_indices: &[usize]) -> Result<StorageTiming> {
    let start = Instant::now();
    let mut current_parent = None;
    for (index, path) in paths.iter().enumerate() {
        let parent = path.parent();
        if parent != current_parent {
            fs::create_dir_all(parent.context("缩略图路径缺少父目录")?)?;
            current_parent = parent;
        }
        fs::write(path, &thumbs[index % thumbs.len()])?;
    }
    let write_ms = elapsed_ms(start);
    let read_ms = test_reads(thumbs, read_indices, |index| Ok(fs::read(&paths[index])?))?;
    Ok(StorageTiming {
        write_ms,
        read_ms,
        allocated_bytes: 0,
    })
}

#[cfg(windows)]
fn allocated_bytes(directory: &Path, db: &[PathBuf], files: &[PathBuf]) -> Result<[u64; 2]> {
    use std::io::{BufWriter, Write};
    use std::process::{Command, Stdio};

    use base64::prelude::{Engine, BASE64_STANDARD};

    // 通过标准输入传入长路径，编译器临时文件留在本轮输出目录。
    let command = BASE64_STANDARD.encode(
        include_str!("allocation.ps1")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    // Windows PowerShell 5 的 CodeDom 临时目录需要普通 Win32 路径。
    let temporary = directory
        .to_str()
        .context("计量临时目录不是 Unicode 路径")?;
    let temporary = if let Some(unc) = temporary.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        temporary
            .strip_prefix(r"\\?\")
            .unwrap_or(temporary)
            .to_owned()
    };
    let mut child = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &command])
        .env("TEMP", &temporary)
        .env("TMP", &temporary)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let sent = (|| -> Result<()> {
        let mut writer = BufWriter::new(child.stdin.take().context("磁盘计量子进程无标准输入")?);
        for (index, group) in [db, files].into_iter().enumerate() {
            for path in group {
                writeln!(writer, "{index}{}", path.display())?;
            }
        }
        writer.flush()?;
        Ok(())
    })();
    let result = child.wait_with_output()?;
    ensure!(
        result.status.success(),
        "Windows 簇占用查询失败：{}",
        String::from_utf8_lossy(&result.stderr)
    );
    sent?;
    let values = std::str::from_utf8(&result.stdout)?
        .split_whitespace()
        .map(str::parse)
        .collect::<std::result::Result<Vec<u64>, _>>()?;
    values
        .try_into()
        .ok()
        .context("Windows 簇占用查询未返回两项结果")
}

#[cfg(unix)]
fn allocated_bytes(_directory: &Path, db: &[PathBuf], files: &[PathBuf]) -> Result<[u64; 2]> {
    use std::os::unix::fs::MetadataExt;
    let sum = |paths: &[PathBuf]| -> Result<u64> {
        paths
            .iter()
            .map(|path| Ok(fs::metadata(path)?.blocks() * 512))
            .sum()
    };
    Ok([sum(db)?, sum(files)?])
}

pub(crate) fn run_round(
    directory: &Path,
    thumbs: &[Vec<u8>],
    items: usize,
    reads: usize,
    seed: u64,
    round: usize,
) -> Result<StorageRound> {
    let mut rng = StdRng::seed_from_u64(seed.wrapping_add(round as u64));
    let read_indices = index::sample(&mut rng, items, reads).into_vec();
    let paths = fs_paths(&directory.join(FS_NAME), items);
    let (mut db, mut fs);
    if round.is_multiple_of(2) {
        db = test_db(directory, thumbs, items, &read_indices).context("SQLite 存储测量失败")?;
        fs = test_fs(&paths, thumbs, &read_indices).context("散文件存储测量失败")?;
    } else {
        fs = test_fs(&paths, thumbs, &read_indices).context("散文件存储测量失败")?;
        db = test_db(directory, thumbs, items, &read_indices).context("SQLite 存储测量失败")?;
    }
    let mut db_paths = vec![directory.join(DB_NAME)];
    for sidecar in ["thumbs.db-wal", "thumbs.db-shm"] {
        let path = directory.join(sidecar);
        if path.try_exists()? {
            db_paths.push(path);
        }
    }
    [db.allocated_bytes, fs.allocated_bytes] = allocated_bytes(directory, &db_paths, &paths)?;
    Ok(StorageRound { db, fs })
}
