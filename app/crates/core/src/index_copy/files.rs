use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    sync::RwLockReadGuard,
};

const DIRECTORY: &str = ".benzi";
const INDEX: &str = "index.json.gz";
const TEMP: &str = "index.json.gz.tmp";

/// 记录写入失败的步骤和系统错误码（不含路径），便于定位。
fn step<T>(name: &str, result: io::Result<T>) -> io::Result<T> {
    if let Err(e) = &result {
        log::warn!(
            "索引副本写入步骤失败 步骤={name} kind={:?} os={:?}",
            e.kind(),
            e.raw_os_error()
        );
    }
    result
}

/// 仅读一次副本的元数据，返回 Unix 毫秒时间。
pub fn modified_at(root: &Path) -> Option<i64> {
    let metadata = fs::symlink_metadata(root.join(DIRECTORY).join(INDEX)).ok()?;
    if !metadata.is_file() || linked(&metadata) {
        return None;
    }
    let modified = metadata.modified().ok()?;
    let elapsed = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    elapsed.as_millis().try_into().ok()
}

fn denied() -> io::Error {
    log::error!("拒绝访问索引副本边界之外的路径或重解析点");
    io::Error::from(ErrorKind::PermissionDenied)
}

fn linked(m: &fs::Metadata) -> bool {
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

fn pin(path: &Path, writer: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // 禁止删除/改名，但允许读：资源管理器、搜索索引和杀毒软件会读这个目录，
        // 不允许读会让写入报共享冲突。多个写入者之间由独占创建的临时文件互斥。
        // 打开重解析点本身再验属性。
        options
            .custom_flags(0x02000000 | 0x00200000)
            .access_mode(if writer { 0x81 } else { 0x80 })
            .share_mode(3);
    }
    let f = options.open(path)?;
    let meta = f.metadata()?;
    if !meta.is_dir() || linked(&meta) || linked(&fs::symlink_metadata(path)?) {
        return Err(denied());
    }
    #[cfg(not(windows))]
    if writer {
        f.try_lock().map_err(io::Error::from)?;
    }
    Ok(f)
}

struct Directory {
    path: PathBuf,
    _guards: Vec<File>,
}
impl Directory {
    fn acquire(root: &Path, create: bool) -> io::Result<Self> {
        if !root.is_absolute()
            || root
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(denied());
        }
        // 上级目录可能仅允许穿越；检查重解析属性，只固定已登记根和副本目录。
        for ancestor in root.ancestors() {
            if linked(&fs::symlink_metadata(ancestor)?) {
                return Err(denied());
            }
        }
        let mut guards = vec![pin(root, false)?];
        let root = root.canonicalize()?;
        let path = root.join(DIRECTORY);
        if create {
            match fs::create_dir(&path) {
                Ok(()) => (),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e),
            }
        }
        guards.push(pin(&path, create)?);
        if path.canonicalize()? != path {
            return Err(denied());
        }
        Ok(Self {
            path,
            _guards: guards,
        })
    }

    fn target(&self, name: &str) -> io::Result<PathBuf> {
        if !matches!(name, INDEX | TEMP) || self.path.canonicalize()? != self.path {
            return Err(denied());
        }
        let p = self.path.join(name);
        match fs::symlink_metadata(&p) {
            Ok(meta) if !meta.is_file() || linked(&meta) || p.canonicalize()? != p => Err(denied()),
            Ok(_) => Ok(p),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(p),
            Err(e) => Err(e),
        }
    }
}

#[cfg(windows)]
fn hide(path: &Path) -> io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    // 直接调用系统接口（benzi-platform），不再启动 PowerShell 子进程：
    // 避免无超时等待，也避免安全软件拦截。
    benzi_platform::set_hidden(path)?;
    if fs::metadata(path)?.file_attributes() & 2 == 0 {
        return Err(io::Error::other("无法设置隐藏属性"));
    }
    Ok(())
}

pub(super) fn open(root: &Path) -> io::Result<Option<File>> {
    let result = Directory::acquire(root, false).and_then(|dir| {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x00200000);
        }
        let f = options.open(dir.target(INDEX)?)?;
        let meta = f.metadata()?;
        if !meta.is_file() || linked(&meta) {
            return Err(denied());
        }
        Ok(f)
    });
    match result {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(super) fn replace<'a>(
    root: &Path,
    enter: impl Fn() -> Option<RwLockReadGuard<'a, ()>>,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let (dir, tmp) = {
        let Some(_gate) = enter() else { return Ok(()) };
        let dir = step("acquire", Directory::acquire(root, true))?;
        step("target", dir.target(INDEX))?;
        let tmp = step("target", dir.target(TEMP))?;
        #[cfg(windows)]
        step("hide", hide(&dir.path))?;
        (dir, tmp)
    };
    // 不截断已有临时文件，它可能有指向资料文件的硬链接。
    match fs::remove_file(&tmp) {
        Ok(()) => (),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return step("remove_tmp", Err(e)),
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0);
    }
    let mut file = step("open_tmp", dir.target(TEMP).and_then(|p| opts.open(p)))?;
    let result = step("write", write(&mut file))
        .and_then(|_| file.flush())
        .and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|()| {
        let dest = dir.target(INDEX)?;
        let tmp = dir.target(TEMP)?;
        let Some(_gate) = enter() else {
            return Ok(false);
        };
        step("rename", fs::rename(tmp, dest)).map(|()| true)
    });
    if !matches!(result, Ok(true)) {
        if let Err(e) = dir.target(TEMP).and_then(fs::remove_file) {
            if e.kind() != ErrorKind::NotFound {
                log::warn!("清理索引副本临时文件失败 kind={:?}", e.kind());
            }
        }
    }
    result.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::RwLock;

    static GATE: RwLock<()> = RwLock::new(());

    #[cfg(windows)]
    #[test]
    fn writes_hidden_index_copy_at_long_windows_path() {
        use std::os::windows::fs::MetadataExt;

        let temp = tempfile::tempdir().unwrap();
        let component = "合成目录".repeat(16);
        let root = temp
            .path()
            .join(&component)
            .join(&component)
            .join(&component)
            .join(&component)
            .join(&component);
        assert!(root.as_os_str().to_string_lossy().encode_utf16().count() > 260);
        fs::create_dir_all(&root).unwrap();
        replace(&root, || GATE.read().ok(), |file| file.write_all(b"index")).unwrap();
        let dir = root.join(DIRECTORY);
        assert_ne!(dir.metadata().unwrap().file_attributes() & 2, 0);
        assert_eq!(fs::read(dir.join(INDEX)).unwrap(), b"index");
    }

    #[test]
    fn recovers_stale_hard_link_without_modifying_its_contents() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join(DIRECTORY);
        fs::create_dir(&dir).unwrap();
        let original = temp.path().join("synthetic.page");
        fs::write(&original, b"page").unwrap();
        fs::hard_link(&original, dir.join(TEMP)).unwrap();
        replace(
            temp.path(),
            || GATE.read().ok(),
            |tmp| tmp.write_all(b"index"),
        )
        .unwrap();
        assert_eq!(fs::read(original).unwrap(), b"page");
        assert_eq!(fs::read(dir.join(INDEX)).unwrap(), b"index");
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            assert_ne!(dir.metadata().unwrap().file_attributes() & 2, 0);
        }
    }
    #[test]
    fn rejects_escape_and_failure_preserves_previous_copy() {
        let temp = tempfile::tempdir().unwrap();
        let nested = temp.path().join("nested");
        fs::create_dir(&nested).unwrap();
        let rejected = replace(
            &nested.join(".."),
            || GATE.read().ok(),
            |_| unreachable!("越界路径不应进入写入回调"),
        );
        assert_eq!(rejected.unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
        let d = Directory::acquire(temp.path(), true).unwrap();
        assert!(d.target("../outside").is_err());
        drop(d);
        assert_eq!(
            fs::read_dir(temp.path().join(DIRECTORY)).unwrap().count(),
            0
        );
        replace(temp.path(), || GATE.read().ok(), |f| f.write_all(b"old")).unwrap();
        assert!(replace(
            temp.path(),
            || GATE.read().ok(),
            |f| {
                f.write_all(b"partial")?;
                Err(io::Error::other("模拟中断"))
            }
        )
        .is_err());
        assert!(!temp.path().join(DIRECTORY).join(TEMP).exists());
        assert_eq!(
            fs::read(temp.path().join(DIRECTORY).join(INDEX)).unwrap(),
            b"old"
        );
    }
}
