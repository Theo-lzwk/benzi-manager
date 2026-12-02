#![forbid(unsafe_code)]
mod bench;
mod mutate;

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
    let mut ancestor = path.as_path();
    let mut suffix = Vec::new();
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                suffix.push(ancestor.file_name().context("缺少输出文件名")?);
                ancestor = ancestor.parent().context("输出卷不可用")?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    let mut resolved = fs::canonicalize(ancestor)?;
    for library in protected {
        let canonical_library = fs::canonicalize(library)?;
        let absolute_library = std::path::absolute(library)?;
        let library_id = identity(library).context("无法确认只读资料库身份")?;
        ensure!(!path.starts_with(&absolute_library), "禁止写入资料库");
        for p in resolved.ancestors() {
            if p != canonical_library && canonical_library.starts_with(p) {
                break;
            }
            ensure!(identity(p)? != library_id, "禁止写入资料库");
        }
    }
    for s in suffix.into_iter().rev() {
        resolved.push(s);
    }
    Ok(resolved)
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let cmd = args.next();
    if cmd
        .as_deref()
        .and_then(|s| s.to_str())
        .is_none_or(|s| matches!(s, "--help" | "-h"))
    {
        println!("benzi scan-bench --library <目录> [--threads 1,8,12] [--mode full|incremental|both] [--rounds 5] [--cache hot|cold] [--fresh-db] [--prepare-fingerprints] [--out <新 JSON>]\nbenzi synth-mutate --library <合成目录> [--percent 1] [--seed 42]");
        return Ok(());
    }
    let mut opts = Args::parse(args)?;
    let library = opts.path("--library").context("缺少 --library")?;
    match cmd.as_deref().and_then(|s| s.to_str()) {
        Some("scan-bench") => bench::run(library, opts),
        Some("synth-mutate") => mutate::run(library, opts),
        _ => bail!("未知命令"),
    }
}
