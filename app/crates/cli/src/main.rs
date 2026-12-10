#![forbid(unsafe_code)]
mod bench;
mod history_bench;
mod mutate;
mod naming_stats;
mod query_bench;
mod stats_bench;
mod suggestions_bench;
mod thumbs_bench;
mod watch_bench;

use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs, io,
    path::{Component, Path, PathBuf},
};

struct Args(BTreeMap<String, OsString>);
impl Args {
    fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self> {
        let mut opts = BTreeMap::new();
        while let Some(key) = args.next() {
            let key = key.into_string().map_err(|_| anyhow::anyhow!("无效选项"))?;
            ensure!(key.starts_with("--"), "需要选项名");
            let value = if matches!(key.as_str(), "--fresh-db" | "--prepare-fingerprints") {
                "1".into()
            } else {
                args.next().context("缺少选项值")?
            };
            ensure!(opts.insert(key, value).is_none(), "选项重复");
        }
        Ok(Self(opts))
    }
    fn path(&mut self, key: &str) -> Option<PathBuf> {
        self.0.remove(key).map(PathBuf::from)
    }
    fn string(&mut self, key: &str, default: &str) -> Result<String> {
        self.0.remove(key).map_or_else(
            || Ok(default.into()),
            |s| {
                s.into_string()
                    .map_err(|_| anyhow::anyhow!("参数不是 Unicode"))
            },
        )
    }
    fn finish(&self) -> Result<()> {
        ensure!(self.0.is_empty(), "含未知选项");
        Ok(())
    }
}
fn env_path(key: &str) -> Result<PathBuf> {
    Ok(std::env::var_os(key)
        .filter(|s| !s.is_empty())
        .context(format!("缺少 {key}"))?
        .into())
}

fn read_database(path: &Path) -> Result<rusqlite::Connection> {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    #[cfg(windows)]
    let db = rusqlite::Connection::open_with_flags_and_vfs(path, flags, "win32-longpath")?;
    #[cfg(not(windows))]
    let db = rusqlite::Connection::open_with_flags(path, flags)?;
    Ok(db)
}

fn identity(path: &Path) -> Result<same_file::Handle> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // 查询目录身份只需属性访问权。请求通用读权限会在可穿越的祖先目录上失败。
        let file = fs::OpenOptions::new()
            .read(true)
            .access_mode(0)
            .custom_flags(0x02000000)
            .open(path)?;
        Ok(same_file::Handle::from_file(file)?)
    }
    #[cfg(not(windows))]
    {
        Ok(same_file::Handle::from_path(path)?)
    }
}

fn existing_ancestor(mut path: &Path) -> Result<&Path> {
    loop {
        match fs::symlink_metadata(path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                path = path.parent().context("无法定位路径的已有祖先")?;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

// 两个参数均已规范化。目录身份还能识别同一目录在不同盘符下的路径。
fn require_outside(path: &Path, protected: &Path) -> Result<()> {
    let protected_id = identity(protected).context("无法确认只读资料库身份")?;
    for p in path.ancestors() {
        if p != protected && protected.starts_with(p) {
            break;
        }
        ensure!(identity(p)? != protected_id, "禁止写入资料库");
    }
    Ok(())
}

// 分别核对已有祖先的文件身份和解析后的真实祖先，覆盖盘符别名与联接点。
fn safe_output(path: &Path, protected: &[PathBuf]) -> Result<PathBuf> {
    let path = std::path::absolute(path)?;
    for part in path.components() {
        ensure!(part != Component::ParentDir, "输出路径含上级目录");
        #[cfg(windows)]
        if let Component::Normal(s) = part {
            let s = s.to_string_lossy();
            ensure!(
                !s.contains(':') && !s.ends_with(['.', ' ']),
                "输出路径含歧义组件"
            );
        }
    }
    let ancestor = existing_ancestor(&path)?;
    let resolved = fs::canonicalize(ancestor)?;
    for library in protected {
        ensure!(
            !path.starts_with(std::path::absolute(library)?),
            "禁止写入资料库"
        );
        require_outside(&resolved, &fs::canonicalize(library)?)?;
    }
    let suffix = path.strip_prefix(ancestor)?;
    if suffix.as_os_str().is_empty() {
        Ok(resolved)
    } else {
        Ok(resolved.join(suffix))
    }
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let cmd = args.next();
    if cmd
        .as_deref()
        .and_then(|s| s.to_str())
        .is_none_or(|s| matches!(s, "--help" | "-h"))
    {
        println!("benzi scan-bench --library <目录> [--threads 1,8,12] [--mode full|incremental|both] [--rounds 5] [--cache hot|cold] [--fresh-db] [--prepare-fingerprints] [--out <新 JSON>]
benzi synth-mutate --library <合成目录> [--percent 1] [--seed 42]
benzi watch-bench --dir <合成库下的空目录> [--books 100] [--quiet-ms 3000]");
        println!("benzi thumbs-bench --library <目录> [--books 500] [--threads 1,10] [--seed 42]");
        println!("benzi query-bench [--rounds 5]");
        println!("benzi history-bench");
        println!("benzi stats-bench");
        println!("benzi suggestions-bench [--sample-count 数量]");
        println!("benzi naming-stats <文件>");
        return Ok(());
    }
    if cmd.as_deref().and_then(|s| s.to_str()) == Some("naming-stats") {
        let path = PathBuf::from(args.next().context("缺少待统计文件")?);
        ensure!(args.next().is_none(), "只接受一个待统计文件");
        return naming_stats::run(&path);
    }
    let mut opts = Args::parse(args)?;
    match cmd.as_deref().and_then(|s| s.to_str()) {
        Some("scan-bench") => bench::run(opts.path("--library").context("缺少 --library")?, opts),
        Some("thumbs-bench") => {
            thumbs_bench::run(opts.path("--library").context("缺少 --library")?, opts)
        }
        Some("synth-mutate") => {
            mutate::run(opts.path("--library").context("缺少 --library")?, opts)
        }
        Some("watch-bench") => watch_bench::run(opts),
        Some("query-bench") => query_bench::run(opts),
        Some("history-bench") => history_bench::run(opts),
        Some("stats-bench") => stats_bench::run(opts),
        Some("suggestions-bench") => suggestions_bench::run(opts),
        _ => bail!("未知命令"),
    }
}
