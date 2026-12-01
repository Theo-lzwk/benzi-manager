use crate::walk::{Directory, Entry};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::ffi::{c_void, OsStr, OsString};
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use windows::core::{w, HRESULT, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::IO::DeviceIoControl;

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn until_nul(wide: &[u16]) -> &[u16] {
    let end = wide
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(wide.len());
    &wide[..end]
}

/// 检查文件属性是否标记为重解析点。
pub fn is_reparse(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

struct FindHandle(HANDLE);

impl Drop for FindHandle {
    fn drop(&mut self) {
        // SAFETY: 句柄已由 FindFirstFileExW 成功返回，仅在此释放一次。
        let _ = unsafe { FindClose(self.0) };
    }
}

/// 用大批量 Win32 枚举读取单个目录。
pub fn list(path: &Path) -> Result<Directory> {
    let wildcard = wide(path.join("*").as_os_str());
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: wildcard 以 NUL 结尾，data 是可写且正确对齐的 WIN32_FIND_DATAW。
    let handle = match unsafe {
        FindFirstFileExW(
            PCWSTR(wildcard.as_ptr()),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    } {
        Ok(handle) => FindHandle(handle),
        Err(error) if error.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) => {
            return Ok(Directory {
                path: path.to_owned(),
                entries: vec![],
            });
        }
        Err(error) => return Err(error.into()),
    };

    let mut entries = Vec::new();
    loop {
        let name = until_nul(&data.cFileName);
        if name != [46] && name != [46, 46] && !is_reparse(data.dwFileAttributes) {
            let directory = data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
            entries.push(Entry {
                name: OsString::from_wide(name),
                directory,
                bytes: if directory {
                    0
                } else {
                    (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow)
                },
            });
        }
        // SAFETY: 枚举句柄仍有效，data 在调用期间独占可写。
        if let Err(error) = unsafe { FindNextFileW(handle.0, &mut data) } {
            if error.code() != HRESULT::from_win32(ERROR_NO_MORE_FILES.0) {
                return Err(error.into());
            }
            break;
        }
    }
    Ok(Directory {
        path: path.to_owned(),
        entries,
    })
}

struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn open(path: &OsStr, flags: FILE_FLAGS_AND_ATTRIBUTES) -> Result<Self> {
        let path = wide(path);
        // SAFETY: path 以 NUL 结尾且活到调用完成。OPEN_EXISTING、访问权 0 仅查询。
        let handle = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                flags,
                None,
            )
        }?;
        Ok(Self(handle))
    }

    fn ioctl(&self, code: u32, query: Option<&[u8]>, output: &mut [u8]) -> Result<usize> {
        let (input, length) = query.map_or((None, 0), |bytes| {
            (Some(bytes.as_ptr().cast()), bytes.len() as u32)
        });
        let mut returned = 0;
        // SAFETY: 输入、输出缓冲区的地址和尺寸匹配，句柄有效且为同步调用，returned 可写。
        unsafe {
            DeviceIoControl(
                self.0,
                code,
                input,
                length,
                Some(output.as_mut_ptr().cast()),
                output.len() as u32,
                Some(&mut returned),
                None,
            )
        }?;
        let returned = returned as usize;
        ensure!(returned <= output.len(), "设备返回了无效的响应长度");
        Ok(returned)
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: 句柄由 CreateFileW 成功返回，仅在此释放一次。
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[derive(Serialize)]
pub struct Volume {
    pub serial: u32,
    pub volume_guid_path: String,
    pub file_system: String,
    pub incurs_seek_penalty: Option<bool>,
    pub bus_type: Option<String>,
    pub storage_query_error: Vec<String>,
}

/// 根据目录句柄读取卷标识和存储设备属性。
pub fn volume(path: &Path) -> Result<Volume> {
    let dir = OwnedHandle::open(path.as_os_str(), FILE_FLAG_BACKUP_SEMANTICS)?;
    let mut guid_path = vec![0; 32768];
    // SAFETY: dir 是有效目录句柄，guid_path 为可写缓冲区。
    let len =
        unsafe { GetFinalPathNameByHandleW(dir.0, &mut guid_path, VOLUME_NAME_GUID) } as usize;
    ensure!(
        len > 0 && len < guid_path.len(),
        "无法解析卷 GUID（Win32 错误或缓冲区不足）"
    );
    let guid_path = String::from_utf16(&guid_path[..len])?;
    let end = guid_path.find("}\\").context("卷 GUID 格式异常")? + 1;
    let guid = &guid_path[..end];
    ensure!(guid.starts_with(r"\\?\Volume{"), "卷 GUID 格式异常");

    let mut serial = 0;
    let mut fs = [0; 64];
    // SAFETY: dir 仍有效，序列号和文件系统缓冲区在调用期间可写。
    unsafe {
        GetVolumeInformationByHandleW(dir.0, None, Some(&mut serial), None, None, Some(&mut fs))
    }?;

    let mut state = Volume {
        serial,
        volume_guid_path: format!("{guid}\\"),
        file_system: String::from_utf16(until_nul(&fs))?,
        incurs_seek_penalty: None,
        bus_type: None,
        storage_query_error: Vec::new(),
    };
    match OwnedHandle::open(OsStr::new(guid), FILE_FLAGS_AND_ATTRIBUTES(0)) {
        Ok(volume) => {
            query_properties(&volume, &mut state);
            if state.incurs_seek_penalty.is_none() || state.bus_type.is_none() {
                match physical_disk(&volume) {
                    Ok(disk) => query_properties(&disk, &mut state),
                    Err(error) => state
                        .storage_query_error
                        .push(format!("物理磁盘回退：{error}")),
                }
            }
        }
        Err(error) => state
            .storage_query_error
            .push(format!("打开卷设备：{error}")),
    }
    Ok(state)
}

fn physical_disk(volume: &OwnedHandle) -> Result<OwnedHandle> {
    let mut reply = [0; 4096];
    let len = volume.ioctl(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None, &mut reply)?;
    let reply = &reply[..len];
    ensure!(word(reply, 0)? == 1, "卷包含多个或零个磁盘区段");
    let number = word(reply, offset_of!(VOLUME_DISK_EXTENTS, Extents))?;
    OwnedHandle::open(
        OsStr::new(&format!(r"\\.\PhysicalDrive{number}")),
        FILE_FLAGS_AND_ATTRIBUTES(0),
    )
}

fn word(bytes: &[u8], offset: usize) -> Result<u32> {
    let field = bytes
        .get(offset..offset + 4)
        .context("设备描述符长度不足")?;
    Ok(u32::from_le_bytes(field.try_into()?))
}

fn property(device: &OwnedHandle, id: STORAGE_PROPERTY_ID, output: &mut [u8]) -> Result<usize> {
    let mut query = [0; size_of::<STORAGE_PROPERTY_QUERY>()];
    query[..4].copy_from_slice(&id.0.to_le_bytes());
    query[4..8].copy_from_slice(&PropertyStandardQuery.0.to_le_bytes());
    device.ioctl(IOCTL_STORAGE_QUERY_PROPERTY, Some(&query), output)
}

fn query_properties(device: &OwnedHandle, state: &mut Volume) {
    let mut reply = [0; 4096];
    if state.incurs_seek_penalty.is_none() {
        match property(device, StorageDeviceSeekPenaltyProperty, &mut reply).and_then(|len| {
            reply[..len]
                .get(offset_of!(
                    DEVICE_SEEK_PENALTY_DESCRIPTOR,
                    IncursSeekPenalty
                ))
                .map(|&value| value != 0)
                .context("寻道惩罚描述符长度不足")
        }) {
            Ok(value) => state.incurs_seek_penalty = Some(value),
            Err(error) => state
                .storage_query_error
                .push(format!("IncursSeekPenalty：{error}")),
        }
    }
    if state.bus_type.is_none() {
        match property(device, StorageDeviceProperty, &mut reply).and_then(|len| {
            word(
                &reply[..len],
                offset_of!(STORAGE_DEVICE_DESCRIPTOR, BusType),
            )
        }) {
            Ok(value) => state.bus_type = Some(bus_name(value)),
            Err(error) => state.storage_query_error.push(format!("BusType：{error}")),
        }
    }
}

fn bus_name(value: u32) -> String {
    const TYPES: &[&str] = &[
        "Unknown",
        "SCSI",
        "ATAPI",
        "ATA",
        "IEEE 1394",
        "SSA",
        "Fibre",
        "USB",
        "RAID",
        "iSCSI",
        "SAS",
        "SATA",
        "SD",
        "MMC",
        "Virtual",
        "File-backed virtual",
        "Storage Spaces",
        "NVMe",
        "SCM",
        "UFS",
    ];
    TYPES
        .get(value as usize)
        .map_or_else(|| format!("Unknown ({value})"), |&name| name.to_owned())
}

#[derive(Serialize)]
pub struct Machine {
    cpu: String,
    logical_parallelism: Option<usize>,
    memory_bytes: u64,
    os: String,
}

/// 读取测试机器的 CPU、内存和操作系统。
pub fn machine() -> Result<Machine> {
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: memory 正确初始化，长度字段和可写缓冲区的大小一致。
    unsafe { GlobalMemoryStatusEx(&mut memory) }?;
    let cpu = registry_string(
        w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
        w!("ProcessorNameString"),
    )
    .or_else(|| std::env::var("PROCESSOR_IDENTIFIER").ok())
    .unwrap_or_else(|| "未知".to_owned());
    let version_key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let version = registry_string(version_key, w!("DisplayVersion")).unwrap_or_default();
    let build = registry_string(version_key, w!("CurrentBuildNumber")).unwrap_or_default();
    Ok(Machine {
        cpu: cpu.trim().to_owned(),
        logical_parallelism: std::thread::available_parallelism().ok().map(usize::from),
        memory_bytes: memory.ullTotalPhys,
        os: format!(
            "Windows {version} (build {build}, {})",
            std::env::consts::ARCH
        ),
    })
}

fn registry_string(key: PCWSTR, value: PCWSTR) -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut length = size_of::<[u16; 256]>() as u32;
    // SAFETY: key 和 value 由 w! 生成并以 NUL 结尾，buffer 和 length 可写。
    unsafe {
        RegGetValueW(
            HKEY(HKEY_LOCAL_MACHINE.0),
            key,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            Some(&mut length),
        )
    }
    .ok()
    .ok()?;
    String::from_utf16(until_nul(&buffer)).ok()
}
