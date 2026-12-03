use super::{env_path, existing_ancestor, read_database, require_outside, safe_output, Args};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

fn reparse(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.is_symlink()
    }
}

fn children(p: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for item in fs::read_dir(p)? {
        let item = item?;
        if !reparse(&fs::symlink_metadata(item.path())?) {
            out.push(item.path());
        }
    }
    out.sort();
    Ok(out)
}
fn name(p: &Path) -> &str {
    p.file_name().and_then(|s| s.to_str()).unwrap_or("")
}
fn generated(s: &str) -> bool {
    s.split_once('－')
        .is_some_and(|(n, _)| n.len() == 6 && n.bytes().all(|b| b.is_ascii_digit()))
}

fn catalog(root: &Path) -> Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut books = Vec::new();
    let mut authors = Vec::new();
    for cat in children(root)?
        .into_iter()
        .filter(|p| p.is_dir() && name(p).starts_with("分類－"))
    {
        for shelf in children(&cat)?
            .into_iter()
            .filter(|p| p.is_dir() && name(p).starts_with("棚－"))
        {
            for author in children(&shelf)?
                .into_iter()
                .filter(|p| p.is_dir() && generated(name(p)))
            {
                for book in children(&author)?
                    .into_iter()
                    .filter(|p| generated(name(p)))
                {
                    if book.is_file() && book.extension().is_some_and(|e| e == "zip") {
                        books.push(book);
                    } else if book.is_dir() {
                        let entries = children(&book)?;
                        if entries
                            .iter()
                            .any(|p| p.extension().is_some_and(|e| e == "jpg"))
                        {
                            books.push(book);
                        } else {
                            books.extend(
                                entries.into_iter().filter(|p| {
                                    p.is_dir() && matches!(name(p), "第01巻" | "第02卷")
                                }),
                            );
                        }
                    }
                }
                authors.push(author);
            }
        }
    }
    ensure!(!books.is_empty(), "没有找到 synthlib 生成的本");
    Ok((books, authors))
}

fn random(state: &mut u64) -> usize {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut v = *state;
    v = (v ^ (v >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94d049bb133111eb);
    (v ^ (v >> 31)) as usize
}
fn delete_book(book: &Path) -> Result<()> {
    if book.is_file() {
        fs::remove_file(book)?;
        return Ok(());
    }
    let items = fs::read_dir(book)?.collect::<std::io::Result<Vec<_>>>()?;
    ensure!(
        items
            .iter()
            .all(|e| e.file_type().is_ok_and(|f| f.is_file())
                && e.path().extension().is_some_and(|s| s == "jpg")
                && fs::symlink_metadata(e.path()).is_ok_and(|m| !reparse(&m))),
        "合成本含未知条目"
    );
    for page in items {
        fs::remove_file(page.path())?;
    }
    fs::remove_dir(book)?;
    Ok(())
}

fn disjoint(root: &Path, protected: &Path) -> Result<()> {
    // 先判定受保护路径是否落在目标内，也覆盖数据库中尚不存在的子目录。
    let ancestor = existing_ancestor(protected)?;
    let resolved = fs::canonicalize(ancestor)?;
    require_outside(&resolved, root)?;
    if ancestor == protected {
        require_outside(root, &resolved)?;
    }
    Ok(())
}

fn mutation_root(path: &Path) -> Result<PathBuf> {
    let data = fs::canonicalize(env_path("BENZI_DATA_DIR")?)?;
    let library = fs::canonicalize(env_path("BENZI_LIBRARY")?)?;
    let root = safe_output(path, std::slice::from_ref(&library))?;
    ensure!(
        root.is_dir() && root != data && root.starts_with(&data),
        "合成库必须位于 BENZI_DATA_DIR 的子目录内"
    );
    require_outside(&library, &root)?;
    let database = data.join("library.db");
    if !database.try_exists()? {
        return Ok(root);
    }
    let db = read_database(&database)?;
    let mut stmt = db.prepare(
        "SELECT v.serial,v.last_mount,r.rel_path FROM roots r
        JOIN volumes v ON v.id=r.volume_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, u32>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    #[cfg(windows)]
    let target_volume = benzi_platform::volume_of(&root)?;
    for row in rows {
        let (serial, last_mount, rel) = row?;
        #[cfg(windows)]
        let mount = if serial == target_volume.serial {
            // 根目录以卷序列号定位，即使盘符已变也保护当前挂载点。
            target_volume.mount.clone()
        } else if let Some(mount) = benzi_platform::find_mount_by_serial(serial)? {
            mount
        } else if let Some(mount) = last_mount {
            let mount = PathBuf::from(mount);
            if !mount.try_exists()? {
                continue;
            }
            mount
        } else {
            continue;
        };
        #[cfg(not(windows))]
        let mount = {
            let _ = serial;
            PathBuf::from(last_mount.context("无法确认已登记根目录的挂载点")?)
        };
        ensure!(mount.is_absolute(), "已登记根目录的挂载点无效");
        let mut protected = fs::canonicalize(mount)?;
        if !rel.is_empty() {
            for part in rel.split('/') {
                ensure!(
                    !matches!(part, "" | "." | "..") && !part.contains(['\\', ':', '\0']),
                    "已登记根目录的相对路径无效"
                );
                protected.push(part);
            }
        }
        disjoint(&root, &protected).context("合成库与已登记根目录重叠或无法确认边界")?;
    }
    Ok(root)
}

pub(super) fn run(path: PathBuf, mut opts: Args) -> Result<()> {
    let percent = opts.string("--percent", "1")?.parse::<f64>()?;
    let seed = opts.string("--seed", "42")?.parse::<u64>()?;
    opts.finish()?;
    ensure!(percent > 0. && percent <= 100., "变更比例须在 (0,100] 内");
    let root = mutation_root(&path)?;
    let (mut books, authors) = catalog(&root)?;
    let n = ((books.len() as f64 * percent / 100.).round() as usize).max(1);
    let mut state = seed;
    let mut counts = [0; 4];
    for i in 0..n {
        let ix = i + random(&mut state) % (books.len() - i);
        books.swap(i, ix);
        let book = &books[i];
        let parent = book.parent().context("无父目录")?;
        let mut op = i % 4;
        let target = if op == 3 {
            let dest: Vec<_> = authors.iter().filter(|p| p.as_path() != parent).collect();
            if dest.is_empty() {
                op = 2;
                parent
            } else {
                dest[random(&mut state) % dest.len()].as_path()
            }
        } else {
            parent
        };
        let mut dest = target.join(format!("000000－变更{seed}-{i}"));
        if book.is_file() && op >= 2 {
            dest.set_extension("zip");
        }
        ensure!(!dest.try_exists()?, "变更目的地已存在");
        match op {
            0 => {
                fs::create_dir(&dest)?;
                let mut file = fs::File::create_new(dest.join(format!("新增{seed}-{i}.jpg")))?;
                // 合成 JPEG 使用 synthlib 自带的公开样本。
                file.write_all(include_bytes!("../../../spikes/synthlib/src/page.jpg"))?;
            }
            1 => delete_book(book)?,
            _ => fs::rename(book, &dest)?,
        }
        counts[op] += 1;
    }
    println!(
        "新增={} 删除={} 改名={} 移动={} 预期重新关联={}",
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        counts[2] + counts[3]
    );
    Ok(())
}
