//! 仅允许把单个已校验的本地项目移到回收站。
use std::{io, path::Path};

/// 同卷改名，不替换已有目标。没有原子保证的平台拒绝操作。
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use windows::{
            core::HSTRING,
            Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS},
        };
        let from = HSTRING::from(from.as_os_str());
        let to = HSTRING::from(to.as_os_str());
        if from.contains(&0) || to.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // SAFETY: 两个无内嵌 NUL 的 UTF-16 字符串在同步调用期间有效并以 NUL 结尾。
        // 标志为零，由系统在改名时原子拒绝覆盖，不依赖事前检查。
        unsafe { MoveFileExW(&from, &to, MOVE_FILE_FLAGS(0)) }
            .map_err(|err| io::Error::from_raw_os_error(err.code().0 & 0xffff))
    }
    #[cfg(not(windows))]
    {
        let _ = (from, to);
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

#[test]
fn rename_preserves_existing_target() {
    let dir = std::env::temp_dir().join(format!("benzi-rename-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let from = dir.join("新包");
    let to = dir.join("原包");
    std::fs::write(&from, b"new").unwrap();
    std::fs::write(&to, b"existing").unwrap();
    assert_eq!(
        rename_no_replace(&from, &to).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(std::fs::read(from).unwrap(), b"new");
    assert_eq!(std::fs::read(to).unwrap(), b"existing");
    std::fs::remove_dir_all(dir).unwrap();
}

/// 测试只注入记录调用的替身。
pub trait Recycle {
    /// 不支持回收时必须失败。
    fn recycle(&self, path: &Path) -> io::Result<()>;
}

#[cfg(any(windows, test))]
fn succeeded(status: i32, aborted: bool, missing: bool) -> bool {
    status >= 0 && !aborted && missing
}

#[test]
fn recycle_status() {
    for code in [0, 1, 0x00270008] {
        assert!(succeeded(code, false, true));
        assert!(!succeeded(code, true, true));
        assert!(!succeeded(code, false, false));
    }
    assert!(!succeeded(0x80004004u32 as i32, false, true));
}

/// Windows Shell 回收站。
pub struct SystemRecycle;

impl Recycle for SystemRecycle {
    #[cfg(not(windows))]
    fn recycle(&self, _: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[cfg(windows)]
    fn recycle(&self, path: &Path) -> io::Result<()> {
        use windows::{
            core::HSTRING,
            Win32::{System::Com::*, UI::Shell::*},
        };
        // Shell 使用普通盘符路径。拒绝会被 Win32 重新解释的名字和网络路径。
        let original = path;
        let path = path
            .to_str()
            .and_then(|p| p.strip_prefix(r"\\?\"))
            .filter(|p| {
                p.as_bytes().get(1..3) == Some(b":\\")
                    && !p.split('\\').any(|s| s.ends_with([' ', '.']))
            })
            .ok_or(io::ErrorKind::InvalidInput)?;
        let name = HSTRING::from(path);
        // SAFETY: 在当前写线程上配对初始化/释放 STA，所有 COM 对象在释放前
        // 析构。name 在创建 Shell 项期间有效，只提交一个项目且不递归解析联接点。
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let result = (|| -> windows::core::Result<(i32, bool)> {
                let item: IShellItem = SHCreateItemFromParsingName(&name, None)?;
                let op: IFileOperation =
                    CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
                op.SetOperationFlags(
                    FOFX_RECYCLEONDELETE
                        | FOFX_EARLYFAILURE
                        | FOF_NO_UI
                        | FOF_NO_CONNECTED_ELEMENTS
                        | FOF_NORECURSEREPARSE,
                )?;
                let outcome = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(
                    windows::Win32::Foundation::E_ABORT.0,
                ));
                let sink: IFileOperationProgressSink = guard::RecycleOnly(outcome.clone()).into();
                op.DeleteItem(&item, &sink)?;
                op.PerformOperations()?;
                let aborted = op.GetAnyOperationsAborted()?.as_bool();
                let status =
                    windows_core::HRESULT(outcome.load(std::sync::atomic::Ordering::Acquire));
                Ok((status.0, aborted))
            })();
            CoUninitialize();
            let (status, aborted) = result.unwrap_or_else(|e| (e.code().0, true));
            let missing =
                matches!(original.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound);
            if succeeded(status, aborted, missing) {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(status))
            }
        }
    }
}

// Shell 可能因磁盘策略或容量限制改变操作。缺少回收标志时在执行前中止，
// 并单独记录这个项目的结果，不能只依据 PerformOperations 的返回值提交。
#[cfg(windows)]
mod guard {
    use std::sync::{
        atomic::{AtomicI32, Ordering},
        Arc,
    };
    use windows::Win32::{
        Foundation::E_ABORT,
        UI::Shell::{
            IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
            TSF_DELETE_RECYCLE_IF_POSSIBLE,
        },
    };
    use windows_core::{implement, Ref, Result, HRESULT, PCWSTR};

    #[implement(IFileOperationProgressSink)]
    pub(super) struct RecycleOnly(pub(super) Arc<AtomicI32>);

    #[allow(non_snake_case)]
    impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
                return Err(E_ABORT.into());
            }
            Ok(())
        }
        fn PostDeleteItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            status: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            self.0.store(status.0, Ordering::Release);
            Ok(())
        }
        fn StartOperations(&self) -> Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> Result<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
    }
}
