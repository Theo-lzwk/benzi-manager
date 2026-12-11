use std::ffi::{OsStr, OsString};
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};

use windows::core::{Error, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_BAD_NETPATH, ERROR_BAD_NET_NAME,
    ERROR_DEVICE_NOT_CONNECTED, ERROR_FILE_NOT_FOUND, ERROR_INVALID_DRIVE, ERROR_INVALID_NAME,
    ERROR_NETWORK_ACCESS_DENIED, ERROR_NOT_READY, ERROR_NO_MEDIA_IN_DRIVE, ERROR_PATH_NOT_FOUND,
    ERROR_PRIVILEGE_NOT_HELD, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    BusTypeFileBackedVirtual, BusTypeNvme, BusTypeSas, BusTypeSata, BusTypeScsi, BusTypeUsb,
    BusTypeVirtual, CreateFileW, GetDriveTypeW, GetFinalPathNameByHandleW, GetLogicalDrives,
    GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW, QueryDosDeviceW,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING,
    STORAGE_BUS_TYPE, VOLUME_NAME_GUID,
};
use windows::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX,
    THREAD_ERROR_MODE,
};
use windows::Win32::System::Ioctl::{
    PropertyStandardQuery, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DISK_EXTENT, IOCTL_STORAGE_QUERY_PROPERTY,
    STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY, VOLUME_DISK_EXTENTS,
};
use windows::Win32::System::WindowsProgramming::DRIVE_REMOTE;
use windows::Win32::System::IO::DeviceIoControl;

use crate::{BusType, MountedVolume, MountedVolumes, PlatformError, VolumeInfo};

const MAX_PATH_UNITS: usize = 32768;

fn os_error(code: u32, context: &'static str) -> PlatformError {
    match code {
        code if [
            ERROR_FILE_NOT_FOUND,
            ERROR_PATH_NOT_FOUND,
            ERROR_INVALID_DRIVE,
            ERROR_NOT_READY,
            ERROR_NO_MEDIA_IN_DRIVE,
            ERROR_DEVICE_NOT_CONNECTED,
            ERROR_BAD_NETPATH,
            ERROR_BAD_NET_NAME,
        ]
        .iter()
        .any(|error| error.0 == code) =>
        {
            PlatformError::NotFound
        }
        code if [
            ERROR_ACCESS_DENIED,
            ERROR_NETWORK_ACCESS_DENIED,
            ERROR_PRIVILEGE_NOT_HELD,
        ]
        .iter()
        .any(|error| error.0 == code) =>
        {
            PlatformError::PermissionDenied
        }
        code if code == ERROR_INVALID_NAME.0 => {
            PlatformError::InvalidArgument("Windows 路径格式无效")
        }
        code => PlatformError::Os { code, context },
    }
}

fn win_error(error: Error, context: &'static str) -> PlatformError {
    let hresult = error.code().0 as u32;
    let code = if hresult >> 16 == 0x8007 {
        hresult & 0xffff
    } else {
        hresult
    };
    os_error(code, context)
}

fn io_error(error: std::io::Error, context: &'static str) -> PlatformError {
    match error.kind() {
        std::io::ErrorKind::NotFound => PlatformError::NotFound,
        std::io::ErrorKind::PermissionDenied => PlatformError::PermissionDenied,
        std::io::ErrorKind::InvalidInput => PlatformError::InvalidArgument("Windows 路径格式无效"),
        _ => os_error(error.raw_os_error().unwrap_or_default() as u32, context),
    }
}

struct ErrorMode(THREAD_ERROR_MODE);

impl ErrorMode {
    fn suppress_dialogs() -> Result<Self, PlatformError> {
        let mut previous = THREAD_ERROR_MODE(0);
        // SAFETY: 只访问调用线程的错误模式，previous 可写且在调用期间有效。
        unsafe {
            let current = THREAD_ERROR_MODE(GetThreadErrorMode());
            SetThreadErrorMode(
                current | SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX,
                Some(&mut previous),
            )
        }
        .map_err(|error| win_error(error, "设置线程错误模式"))?;
        Ok(Self(previous))
    }
}

impl Drop for ErrorMode {
    fn drop(&mut self) {
        // SAFETY: 此局部守卫在设置错误模式的同一线程释放，值是系统返回的原模式。
        let _ = unsafe { SetThreadErrorMode(self.0, None) };
    }
}

fn until_nul(units: &[u16]) -> &[u16] {
    units.split(|&unit| unit == 0).next().unwrap_or_default()
}

fn optional_text(units: &[u16]) -> Option<String> {
    let units = until_nul(units);
    if units.is_empty() {
        return None;
    }
    String::from_utf16(units).ok()
}

fn wide(text: &OsStr) -> Result<Vec<u16>, PlatformError> {
    let mut units: Vec<_> = text.encode_wide().collect();
    if units.contains(&0) {
        return Err(PlatformError::InvalidArgument("路径含 NUL"));
    }
    units.push(0);
    Ok(units)
}

fn extended_path(path: &Path) -> Result<Vec<u16>, PlatformError> {
    let units = wide(path.as_os_str())?;
    let prefix = match path.components().next() {
        Some(Component::Prefix(prefix)) => prefix.kind(),
        _ => return Err(PlatformError::InvalidArgument("需要卷上的绝对路径")),
    };
    match prefix {
        Prefix::Disk(_) => Ok(r"\\?\".encode_utf16().chain(units).collect()),
        Prefix::UNC(_, _) => Ok(r"\\?\UNC\"
            .encode_utf16()
            .chain(units.into_iter().skip(2))
            .collect()),
        _ => Ok(units),
    }
}

pub(super) fn extended_mount(mount: &Path) -> Result<PathBuf, PlatformError> {
    match mount.components().next() {
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::UNC(_, _)) => {
            let mount: PathBuf = mount.components().collect();
            let mut units = extended_path(&mount)?;
            units.pop();
            Ok(PathBuf::from(OsString::from_wide(&units)))
        }
        Some(Component::Prefix(p)) if p.kind().is_verbatim() => Ok(mount.to_owned()),
        _ => Err(PlatformError::InvalidArgument("需要绝对挂载路径")),
    }
}

fn drive_root(letter: u8) -> PathBuf {
    PathBuf::from(format!("{}:\\", char::from(letter)))
}

fn root_and_parts(path: &Path) -> Result<(PathBuf, std::path::Components<'_>), PlatformError> {
    let mut parts = path.components();
    let root = match parts.next() {
        Some(Component::Prefix(prefix)) if path.is_absolute() => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => drive_root(letter),
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                let mut root = OsString::from(r"\\");
                root.push(server);
                root.push(r"\");
                root.push(share);
                root.push(r"\");
                PathBuf::from(root)
            }
            Prefix::Verbatim(name)
                if name.to_str().is_some_and(|name| {
                    name.get(..7)
                        .is_some_and(|start| start.eq_ignore_ascii_case("Volume{"))
                        && name.ends_with('}')
                }) =>
            {
                let mut root = prefix.as_os_str().to_owned();
                root.push(r"\");
                PathBuf::from(root)
            }
            _ => return Err(PlatformError::InvalidArgument("需要卷盘符、共享或卷 GUID")),
        },
        _ => return Err(PlatformError::InvalidArgument("需要卷上的绝对路径")),
    };
    if parts.clone().next() == Some(Component::RootDir) {
        parts.next();
    }
    Ok((root, parts))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MountKind {
    Local,
    Remote,
    Subst,
}

fn drive_kind(root: &[u16; 4], target: &mut [u16]) -> Result<MountKind, PlatformError> {
    // SAFETY: root 是调用期间有效的 NUL 结尾盘符根路径。
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } == DRIVE_REMOTE {
        return Ok(MountKind::Remote);
    }
    let drive = [root[0], root[1], 0];
    // SAFETY: drive 以 NUL 结尾；target 可写，绑定会传入其长度。
    let len = unsafe { QueryDosDeviceW(PCWSTR(drive.as_ptr()), Some(target)) } as usize;
    if len == 0 {
        // SAFETY: 读取同一线程上刚失败的 QueryDosDeviceW 设置的错误码。
        return Err(os_error(unsafe { GetLastError() }.0, "查询盘符设备映射"));
    }
    let subst_prefix = (*br"\??\").map(u16::from);
    // 多字符串的第一项是当前映射。
    if target[..len].starts_with(&subst_prefix) {
        return Ok(MountKind::Subst);
    }
    Ok(MountKind::Local)
}

fn wide_drive_root(letter: u8) -> [u16; 4] {
    [letter, b':', b'\\', 0].map(u16::from)
}

fn canonicalize(path: &Path) -> Result<PathBuf, PlatformError> {
    match std::fs::canonicalize(path).map_err(|error| io_error(error, "规范化路径")) {
        Err(PlatformError::NotFound) => {}
        result => return result,
    }

    // 未分配盘符的卷可能无法用 DOS 路径表示，改用同一对象的卷 GUID 路径。
    // 两次查询都按原路径的 Win32 规则打开，避免把普通路径改成含义不同的扩展路径。
    let file = std::fs::File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .map_err(|error| io_error(error, "打开待规范化的路径"))?;
    let mut path = vec![0; MAX_PATH_UNITS];
    // SAFETY: 句柄有效，path 独占可写，绑定传入 UTF-16 缓冲区长度。
    let len = unsafe {
        GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut path, VOLUME_NAME_GUID)
    } as usize;
    if len == 0 {
        // SAFETY: 读取同一线程上刚失败的 GetFinalPathNameByHandleW 设置的错误码。
        return Err(os_error(unsafe { GetLastError() }.0, "规范化卷 GUID 路径"));
    }
    let path = path
        .get(..len)
        .filter(|path| path.len() < MAX_PATH_UNITS)
        .ok_or(PlatformError::InvalidArgument("卷 GUID 路径过长"))?;
    Ok(PathBuf::from(OsString::from_wide(path)))
}

fn is_unc(root: &Path) -> bool {
    matches!(root.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(_, _)))
}

fn resolved_mount(path: &Path) -> Result<PathBuf, PlatformError> {
    let (root, _) = root_and_parts(path)?;
    // UNC 共享和 GUID 路径的前缀已经确定了根。
    if !matches!(root.components().next(), Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::Disk(_)))
    {
        return Ok(root);
    }
    let path = extended_path(path)?;
    let mut mount = vec![0; MAX_PATH_UNITS];
    // SAFETY: path 以 NUL 结尾且切片有效，mount 在调用期间独占可写。
    unsafe { GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut mount) }
        .map_err(|error| win_error(error, "查找卷挂载点"))?;
    let mount = PathBuf::from(OsString::from_wide(until_nul(&mount)));
    let (mut root, parts) = root_and_parts(&mount)?;
    root.extend(parts);
    root.push("");
    Ok(root)
}

fn relative_name(part: Component<'_>) -> Result<&str, PlatformError> {
    match part {
        Component::Normal(name) => name
            .to_str()
            .filter(|name| !name.contains([':', '\\', '/']))
            .ok_or(PlatformError::InvalidArgument(
                "相对路径含非法字符或无效 Unicode",
            )),
        _ => Err(PlatformError::InvalidArgument("无效的相对路径段")),
    }
}

fn relative_to_mount(path: &Path, mount: &Path) -> Result<String, PlatformError> {
    let (root, mut parts) = root_and_parts(path)?;
    let (mount_root, mount_parts) = root_and_parts(mount)?;
    if root != mount_root
        || !mount_parts
            .into_iter()
            .all(|part| parts.next() == Some(part))
    {
        return Err(PlatformError::InvalidArgument(
            "挂载点不在规范化路径的前缀中",
        ));
    }
    Ok(parts
        .map(relative_name)
        .collect::<Result<Vec<_>, _>>()?
        .join("/"))
}

pub(super) fn split_volume_path(path: &Path) -> Result<(PathBuf, String), PlatformError> {
    let text = path
        .to_str()
        .ok_or(PlatformError::InvalidArgument("路径不是有效 Unicode"))?;
    if text.contains('\0')
        || text
            .split(['\\', '/'])
            .any(|part| matches!(part, "." | ".."))
    {
        return Err(PlatformError::InvalidArgument("路径含 NUL、'.' 或 '..'"));
    }
    let (_, mut parts) = root_and_parts(path)?;
    parts.try_for_each(|part| relative_name(part).map(|_| ()))?;

    let _mode = ErrorMode::suppress_dialogs()?;
    let resolved = canonicalize(path)?;
    let mount = resolved_mount(&resolved)?;
    let relative = relative_to_mount(&resolved, &mount)?;
    Ok((mount, relative))
}

pub(super) fn mounted_volumes() -> Result<MountedVolumes, PlatformError> {
    let _mode = ErrorMode::suppress_dialogs()?;
    // SAFETY: GetLogicalDrives 无参数，只读取当前逻辑盘符位图。
    let drives = unsafe { GetLogicalDrives() };
    if drives == 0 {
        // SAFETY: 读取同一线程上刚失败的 GetLogicalDrives 设置的错误码。
        return Err(os_error(unsafe { GetLastError() }.0, "枚举逻辑盘符"));
    }

    let mut target = vec![0; MAX_PATH_UNITS];
    Ok(poll_drives(drives, |letter| {
        query_drive(letter, &mut target)
    }))
}

fn poll_drives(
    drives: u32,
    mut query: impl FnMut(u8) -> Result<Option<u32>, PlatformError>,
) -> MountedVolumes {
    let mut result = MountedVolumes::default();
    for letter in b'A'..=b'Z' {
        if drives & (1 << (letter - b'A')) == 0 {
            continue;
        }
        match query(letter) {
            Ok(Some(serial)) if !result.volumes.iter().any(|volume| volume.serial == serial) => {
                result.volumes.push(MountedVolume {
                    mount: drive_root(letter),
                    serial,
                });
            }
            Err(error) => result.skipped.push((drive_root(letter), error.code())),
            Ok(_) => {}
        }
    }
    result
}

fn query_drive(letter: u8, target: &mut [u16]) -> Result<Option<u32>, PlatformError> {
    let root = wide_drive_root(letter);
    if drive_kind(&root, target)? != MountKind::Local {
        return Ok(None);
    }
    let mut serial = 0;
    // SAFETY: root 以 NUL 结尾，serial 可写；只请求序列号。
    unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            None,
            Some(&mut serial),
            None,
            None,
            None,
        )
    }
    .map_err(|error| win_error(error, "读取盘符的卷序列号"))?;
    Ok(Some(serial))
}

pub(super) fn volume_of(path: &Path) -> Result<VolumeInfo, PlatformError> {
    if path.as_os_str().is_empty() {
        return Err(PlatformError::InvalidArgument("路径为空"));
    }
    let _mode = ErrorMode::suppress_dialogs()?;
    let path = std::path::absolute(path).map_err(|error| io_error(error, "解析绝对路径"))?;
    let resolved = canonicalize(&path)?;
    let mount = resolved_mount(&resolved)?;
    let (input_root, _) = root_and_parts(&path)?;
    let query_device = match input_root.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) => {
                let mut target = vec![0; MAX_PATH_UNITS];
                drive_kind(&wide_drive_root(letter), &mut target)? == MountKind::Local
            }
            Prefix::UNC(_, _) => false,
            _ => true,
        },
        _ => true,
    } && !is_unc(&mount);
    let mount_wide = extended_path(&mount)?;
    let mut serial = 0;
    let mut label = [0; 261];
    let mut fs_name = [0; 261];
    // SAFETY: mount_wide 是 NUL 结尾的卷根，serial 以及两个 UTF-16 缓冲区均独占可写。
    unsafe {
        GetVolumeInformationW(
            PCWSTR(mount_wide.as_ptr()),
            Some(&mut label),
            Some(&mut serial),
            None,
            None,
            Some(&mut fs_name),
        )
    }
    .map_err(|error| win_error(error, "读取卷信息"))?;

    let mut info = VolumeInfo {
        mount,
        serial,
        guid_path: None,
        label: optional_text(&label),
        fs_name: optional_text(&fs_name),
        bus_type: BusType::Unknown,
        seek_penalty: None,
    };
    if !is_unc(&info.mount) {
        let mut guid = [0; 261];
        // SAFETY: mount_wide 以 NUL 结尾且活到调用完成，guid 独占可写。
        if unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(mount_wide.as_ptr()), &mut guid) }
            .is_ok()
        {
            info.guid_path = optional_text(&guid);
        }
        if let Some(guid) = info.guid_path.as_ref().filter(|_| query_device) {
            let device = guid.trim_end_matches('\\');
            if let Some(volume) = open_device(device) {
                query_properties(&volume, &mut info);
                if info.bus_type == BusType::Unknown || info.seek_penalty.is_none() {
                    if let Some(disk) = physical_disk(&volume) {
                        query_properties(&disk, &mut info);
                    }
                }
            }
        }
    }
    Ok(info)
}

struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn open(path: &[u16], access: u32, flags: FILE_FLAGS_AND_ATTRIBUTES) -> Result<Self, Error> {
        // SAFETY: path 以 NUL 结尾且在调用期间有效；只打开已有对象，不请求写权限。
        let handle = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                flags,
                None,
            )
        }?;
        Ok(Self(handle))
    }

    fn ioctl<'a>(&self, code: u32, input: &[u8], output: &'a mut [u8]) -> Option<&'a [u8]> {
        let mut returned = 0;
        let input_ptr = (!input.is_empty()).then_some(input.as_ptr().cast());
        // SAFETY: 句柄是同步打开的，缓冲区地址和长度匹配，returned 可写且同步调用期间有效。
        unsafe {
            DeviceIoControl(
                self.0,
                code,
                input_ptr,
                u32::try_from(input.len()).ok()?,
                Some(output.as_mut_ptr().cast()),
                u32::try_from(output.len()).ok()?,
                Some(&mut returned),
                None,
            )
        }
        .ok()?;
        output.get(..returned as usize)
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: 句柄由 CreateFileW 成功返回，由此守卫独占且仅关闭一次。
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn open_device(path: &str) -> Option<OwnedHandle> {
    OwnedHandle::open(
        &wide(OsStr::new(path)).ok()?,
        0,
        FILE_FLAGS_AND_ATTRIBUTES(0),
    )
    .ok()
}

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn physical_disk(volume: &OwnedHandle) -> Option<OwnedHandle> {
    let mut reply = [0; size_of::<VOLUME_DISK_EXTENTS>()];
    let reply = volume.ioctl(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut reply)?;
    if word(reply, offset_of!(VOLUME_DISK_EXTENTS, NumberOfDiskExtents))? != 1 {
        return None;
    }
    let number = word(
        reply,
        offset_of!(VOLUME_DISK_EXTENTS, Extents) + offset_of!(DISK_EXTENT, DiskNumber),
    )?;
    open_device(&format!(r"\\.\PhysicalDrive{number}"))
}

fn property<'a>(
    device: &OwnedHandle,
    id: STORAGE_PROPERTY_ID,
    output: &'a mut [u8],
) -> Option<&'a [u8]> {
    let mut query = [0; size_of::<STORAGE_PROPERTY_QUERY>()];
    let property_offset = offset_of!(STORAGE_PROPERTY_QUERY, PropertyId);
    let query_offset = offset_of!(STORAGE_PROPERTY_QUERY, QueryType);
    query[property_offset..property_offset + 4].copy_from_slice(&id.0.to_le_bytes());
    query[query_offset..query_offset + 4].copy_from_slice(&PropertyStandardQuery.0.to_le_bytes());
    device.ioctl(IOCTL_STORAGE_QUERY_PROPERTY, &query, output)
}

fn query_properties(device: &OwnedHandle, info: &mut VolumeInfo) {
    if info.bus_type == BusType::Unknown {
        let mut reply = [0; 4096];
        if let Some(bus) = property(device, StorageDeviceProperty, &mut reply)
            .and_then(|reply| word(reply, offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType)))
        {
            info.bus_type = bus_type(STORAGE_BUS_TYPE(bus as i32));
        }
    }
    if info.seek_penalty.is_none() {
        let mut reply = [0; size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>()];
        info.seek_penalty = property(device, StorageDeviceSeekPenaltyProperty, &mut reply)
            .and_then(|reply| {
                reply.get(offset_of!(
                    DEVICE_SEEK_PENALTY_DESCRIPTOR,
                    IncursSeekPenalty
                ))
            })
            .map(|&value| value != 0);
    }
}

#[allow(non_upper_case_globals)]
fn bus_type(bus: STORAGE_BUS_TYPE) -> BusType {
    match bus {
        BusTypeUsb => BusType::Usb,
        BusTypeSata => BusType::Sata,
        BusTypeNvme => BusType::Nvme,
        BusTypeSas => BusType::Sas,
        BusTypeScsi => BusType::Scsi,
        BusTypeVirtual | BusTypeFileBackedVirtual => BusType::Virtual,
        _ => BusType::Unknown,
    }
}

/// 给已存在的路径加上隐藏属性（`FILE_ATTRIBUTE_HIDDEN`），保留其他属性。
pub(crate) fn set_hidden(path: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
    let attributes = std::fs::metadata(path)?.file_attributes();
    if attributes & FILE_ATTRIBUTE_HIDDEN.0 != 0 {
        return Ok(());
    }
    // canonicalize 在 Windows 上返回 \\?\ 扩展路径，系统接口不受 260 字符限制。
    let full = std::fs::canonicalize(path)?;
    let wide: Vec<u16> = full.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: wide 以 0 结尾，调用期间一直存活；SetFileAttributesW 只读取这段内存。
    unsafe {
        SetFileAttributesW(
            PCWSTR(wide.as_ptr()),
            FILE_FLAGS_AND_ATTRIBUTES(attributes | FILE_ATTRIBUTE_HIDDEN.0),
        )
    }
    .map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xFFFF))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_windows_paths_without_changing_names() {
        for (input, mount, relative) in [
            (r"C:\", r"C:\", ""),
            (r"\\?\C:\", r"C:\", ""),
            (
                r"C:\synthetic\日本語\中文Ａ\",
                r"C:\",
                "synthetic/日本語/中文Ａ",
            ),
            (
                r"\\?\C:\synthetic\日本語\中文Ａ\",
                r"C:\",
                "synthetic/日本語/中文Ａ",
            ),
            ("c:/synthetic//MixedCase/", r"C:\", "synthetic/MixedCase"),
            (r"\\synthetic-host\share", r"\\synthetic-host\share\", ""),
            (
                r"\\?\UNC\synthetic-host\share\中文\",
                r"\\synthetic-host\share\",
                "中文",
            ),
            (r"\\?\C:\mounted\日本語", r"C:\mounted\", "日本語"),
        ] {
            assert_eq!(
                relative_to_mount(Path::new(input), Path::new(mount)).unwrap(),
                relative,
            );
        }
        assert!(relative_to_mount(Path::new(r"C:\mounted\child"), Path::new(r"C:\other")).is_err());
    }

    #[test]
    fn polling_keeps_other_drives_and_reports_failures() {
        let drives = 0b111111;
        let result = poll_drives(drives, |letter| match letter {
            b'A' => Ok(Some(10)),
            b'B' => Err(os_error(ERROR_NOT_READY.0, "轮询测试")),
            b'C' => Err(PlatformError::PermissionDenied),
            b'D' => Ok(Some(10)),
            b'E' => Ok(None),
            b'F' => Ok(Some(20)),
            _ => panic!("查询了不在位图中的盘符"),
        });
        assert_eq!(
            result.volumes,
            [
                MountedVolume {
                    mount: drive_root(b'A'),
                    serial: 10
                },
                MountedVolume {
                    mount: drive_root(b'F'),
                    serial: 20
                }
            ]
        );
        assert_eq!(
            result.skipped,
            [
                (drive_root(b'B'), "not_found"),
                (drive_root(b'C'), "permission_denied")
            ]
        );
    }

    #[test]
    fn rejects_invalid_path_components() {
        let non_unicode = OsString::from_wide(&[67, 58, 92, 0xd800]);
        for input in [
            Path::new(r"relative\child"),
            Path::new(r"C:relative"),
            Path::new(r"C:\synthetic\..\child"),
            Path::new(r"\\?\C:\synthetic\..\child"),
            Path::new(r"C:\synthetic\.\child"),
            Path::new(r"C:\synthetic\child:stream"),
            Path::new("C:\\synthetic\0child"),
            Path::new(&non_unicode),
        ] {
            let error = split_volume_path(input).unwrap_err();
            assert_eq!(error.code(), "invalid_argument");
        }
    }

    #[test]
    fn maps_windows_bus_types() {
        for (raw, expected) in [
            (BusTypeUsb, BusType::Usb),
            (BusTypeSata, BusType::Sata),
            (BusTypeNvme, BusType::Nvme),
            (BusTypeSas, BusType::Sas),
            (BusTypeScsi, BusType::Scsi),
            (BusTypeVirtual, BusType::Virtual),
            (BusTypeFileBackedVirtual, BusType::Virtual),
            (STORAGE_BUS_TYPE(i32::MAX), BusType::Unknown),
        ] {
            assert_eq!(bus_type(raw), expected);
        }
    }

    #[test]
    fn restores_thread_error_mode() {
        // SAFETY: 只读取当前测试线程的错误模式。
        let previous = unsafe { GetThreadErrorMode() };
        {
            let _mode = ErrorMode::suppress_dialogs().unwrap();
            // SAFETY: 只读取当前测试线程的错误模式。
            let current = unsafe { GetThreadErrorMode() };
            assert_eq!(
                current,
                previous | SEM_FAILCRITICALERRORS.0 | SEM_NOOPENFILEERRORBOX.0
            );
        }
        // SAFETY: 只读取当前测试线程的错误模式。
        assert_eq!(unsafe { GetThreadErrorMode() }, previous);
    }
}
