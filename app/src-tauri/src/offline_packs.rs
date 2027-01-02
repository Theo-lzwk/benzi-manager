//! 离线数据包的宿主路径边界和管理命令。
use super::*;
use crate::{error::io, paths};
use benzi_core::{
    offline_packs::{self as packs, PackError, OFFLINE_EH_ID},
    plugins,
};
use benzi_ipc::{OfflinePackArgs, OfflinePackDto, OfflinePackImportArgs};

fn failure(e: PackError) -> IpcError {
    match e {
        PackError::InvalidArgument => error(ErrorCode::InvalidArgument),
        PackError::CorruptFile => error(ErrorCode::CorruptFile),
        PackError::Io(e) => io(e),
    }
}

fn check(data: &Path, id: &str) -> Result<(), IpcError> {
    let file = packs::path(data, id).map_err(failure)?;
    let dir = data.join("offline_packs");
    match fs::symlink_metadata(&dir) {
        Ok(m) if paths::is_link(&m) || !m.is_dir() => return Err(error(ErrorCode::PathNotAllowed)),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
        _ => {}
    }
    paths::check_file_destination(&file)?;
    for suffix in ["-shm", "-wal", "-journal"] {
        paths::check_file_destination(&dir.join(format!("{id}.db{suffix}")))?;
    }
    Ok(())
}

pub(super) fn installed(data: &Path, id: &str) -> Result<(), IpcError> {
    check(data, id)?;
    if !packs::path(data, id)
        .map_err(failure)?
        .try_exists()
        .map_err(io)?
    {
        let mut e = error(ErrorCode::NotFound);
        e.message = "尚未导入离线数据包".into();
        return Err(e);
    }
    Ok(())
}

fn dto(s: packs::Status) -> Result<OfflinePackDto, IpcError> {
    let info = plugins::find(OFFLINE_EH_ID)
        .ok_or_else(|| error(ErrorCode::InvalidArgument))?
        .info();
    Ok(OfflinePackDto {
        id: info.id.into(),
        name: info.name.into(),
        installed: s.installed,
        version: s.version,
        item_count: s.item_count,
        bytes: s.bytes,
        imported_at: s.imported_at.map(|n| n as f64),
        source_format: s.source_format,
    })
}
impl Service {
    /// 读取已登记包的安装状态。
    pub(crate) fn offline_packs_list(&self) -> Result<Vec<OfflinePackDto>, IpcError> {
        check(&self.data_dir, OFFLINE_EH_ID)?;
        Ok(vec![dto(
            packs::status(&self.data_dir, OFFLINE_EH_ID).map_err(failure)?
        )?])
    }
    /// 仅导入本机普通文件，禁止从包管理目录覆盖自身。
    pub(crate) fn offline_packs_import(
        &self,
        args: OfflinePackImportArgs,
    ) -> Result<OfflinePackDto, IpcError> {
        let _guard = self
            .offline_pack_change
            .try_lock()
            .map_err(|_| error(ErrorCode::Busy))?;
        check(&self.data_dir, &args.pack_id)?;
        let source = Path::new(&args.path);
        let m = fs::symlink_metadata(source).map_err(io)?;
        if !m.is_file()
            || paths::is_link(&m)
            || paths::within(
                &paths::resolve(source).map_err(io)?,
                &paths::resolve(&self.data_dir.join("offline_packs")).map_err(io)?,
            )
        {
            return Err(error(ErrorCode::PathNotAllowed));
        }
        dto(packs::import(&self.data_dir, &args.pack_id, source).map_err(failure)?)
    }
    /// 卸载不会访问主库。
    pub(crate) fn offline_packs_uninstall(
        &self,
        args: OfflinePackArgs,
    ) -> Result<OfflinePackDto, IpcError> {
        let _guard = self
            .offline_pack_change
            .try_lock()
            .map_err(|_| error(ErrorCode::Busy))?;
        check(&self.data_dir, &args.pack_id)?;
        packs::uninstall(&self.data_dir, &args.pack_id).map_err(failure)?;
        dto(packs::Status::default())
    }
}

#[test]
fn imports_and_uninstalls_are_exclusive_only_within_the_selected_library() {
    let temp = tempfile::tempdir().unwrap();
    let (host, b) = crate::state::selection_tests::pair(temp.path());
    let a = host.service().unwrap();
    let source = temp.path().join("synthetic.json");
    let bytes = br#"[{"gid":42,"title":"Synthetic","tags":[]}]"#;
    fs::write(&source, bytes).unwrap();
    let import = || OfflinePackImportArgs {
        pack_id: OFFLINE_EH_ID.to_owned(),
        path: source.to_string_lossy().into_owned(),
    };
    let remove = || OfflinePackArgs {
        pack_id: OFFLINE_EH_ID.to_owned(),
    };
    let guard = a.offline_pack_change.lock().unwrap();
    assert_eq!(
        a.offline_packs_import(import()).unwrap_err().code,
        benzi_ipc::ErrorCode::Busy
    );
    assert_eq!(
        a.offline_packs_uninstall(remove()).unwrap_err().code,
        benzi_ipc::ErrorCode::Busy
    );
    std::thread::scope(|scope| {
        let other = scope.spawn(|| b.offline_packs_import(import()));
        assert!(other.join().unwrap().unwrap().installed);
    });
    assert!(!a.offline_packs_list().unwrap()[0].installed);
    assert!(b.offline_packs_list().unwrap()[0].installed);
    drop(guard);
    a.offline_packs_import(import()).unwrap();
    b.offline_packs_uninstall(remove()).unwrap();
    assert!(a.offline_packs_list().unwrap()[0].installed);
    assert!(!b.offline_packs_list().unwrap()[0].installed);
    assert_eq!(fs::read(source).unwrap(), bytes);
    host.shutdown();
}
