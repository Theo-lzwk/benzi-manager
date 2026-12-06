use crate::{
    error::{core_code, error, io as io_error},
    paths,
};
use benzi_core::{
    clock::{valid_compact_date, LocalTime},
    error::ErrorCode,
};
use benzi_ipc::{AppLogArgs, AppLogLevel, IpcError};
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Mutex, OnceLock,
    },
};

const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
const RETENTION_DAYS: u32 = 14;
const MAX_MESSAGE_CHARS: usize = 2_000;
static LOGGER: OnceLock<FileLogger> = OnceLock::new();

struct LogTime {
    date: String,
    timestamp: String,
    retain_from: Option<String>,
}

impl LogTime {
    fn now() -> Self {
        let time = LocalTime::now();
        Self {
            date: time.date(),
            timestamp: time.timestamp(),
            retain_from: time.date_days_ago(RETENTION_DAYS),
        }
    }
}

struct DailyFile {
    date: String,
    file: File,
    bytes: u64,
}

struct FileLogger {
    directory: PathBuf,
    clock: Box<dyn Fn() -> LogTime + Send + Sync>,
    level: AtomicU8,
    max_file_bytes: u64,
    daily: Mutex<Option<DailyFile>>,
    reported_io_failure: AtomicBool,
}

impl FileLogger {
    fn new(
        directory: PathBuf,
        clock: impl Fn() -> LogTime + Send + Sync + 'static,
        level: LevelFilter,
        max_file_bytes: u64,
    ) -> Self {
        Self {
            directory,
            clock: Box::new(clock),
            level: AtomicU8::new(level as u8),
            max_file_bytes,
            daily: Mutex::new(None),
            reported_io_failure: AtomicBool::new(false),
        }
    }

    fn warn_once(&self) {
        if !self.reported_io_failure.swap(true, Ordering::Relaxed) {
            let _ = writeln!(io::stderr().lock(), "无法写入或清理应用日志");
        }
    }

    fn cleanup(&self) -> Result<(), IpcError> {
        prepare_directory(&self.directory)?;
        let Some(cutoff) = (self.clock)().retain_from else {
            return Ok(());
        };
        for entry in fs::read_dir(&self.directory).map_err(io_error)? {
            let entry = entry.map_err(io_error)?;
            let name = entry.file_name();
            let date = name
                .to_str()
                .and_then(|name| name.strip_prefix("benzi-"))
                .and_then(|name| name.strip_suffix(".log"));
            if date.is_some_and(|date| date < cutoff.as_str() && valid_compact_date(date)) {
                let metadata = fs::symlink_metadata(entry.path()).map_err(io_error)?;
                if metadata.is_file()
                    && !paths::is_link(&metadata)
                    && fs::remove_file(entry.path()).is_err()
                {
                    self.warn_once();
                }
            }
        }
        Ok(())
    }

    fn write_record(&self, level: Level, target: &str, message: &str) -> Result<(), IpcError> {
        let mut current_file = self.daily.lock().unwrap_or_else(|e| e.into_inner());
        let time = (self.clock)();
        if current_file
            .as_ref()
            .is_none_or(|daily| daily.date != time.date)
        {
            prepare_directory(&self.directory)?;
            let path = self.directory.join(format!("benzi-{}.log", time.date));
            paths::check_file_destination(&path)?;
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(io_error)?;
            let bytes = file.metadata().map_err(io_error)?.len();
            *current_file = Some(DailyFile {
                date: time.date,
                file,
                bytes,
            });
        }
        if let Some(daily) = current_file.as_mut() {
            if daily.bytes >= self.max_file_bytes && level > Level::Warn {
                return Ok(());
            }
            let line = format!(
                "{} {:<5} {}: {}\n",
                time.timestamp,
                level.as_str(),
                target,
                message
            );
            if let Err(err) = daily.file.write_all(line.as_bytes()) {
                // 部分写入后重新读取长度，也允许重新打开暂时不可用的文件。
                *current_file = None;
                return Err(io_error(err));
            }
            daily.bytes += line.len() as u64;
        }
        Ok(())
    }
}

impl Log for FileLogger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        let target = metadata.target();
        metadata.level() as u8 <= self.level.load(Ordering::Relaxed)
            && (target.starts_with("benzi_") || matches!(target, "ui" | "panic" | "scan"))
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = record.args().to_string().replace(['\r', '\n'], " ");
        let target = record
            .target()
            .rsplit("::")
            .next()
            .unwrap_or(record.target());
        if self.write_record(record.level(), target, &message).is_err() {
            self.warn_once();
        }
    }

    fn flush(&self) {}
}

fn parse_level(value: Option<&str>) -> LevelFilter {
    match value.map(str::trim) {
        Some(value) if value.eq_ignore_ascii_case("error") => LevelFilter::Error,
        Some(value) if value.eq_ignore_ascii_case("warn") => LevelFilter::Warn,
        Some(value) if value.eq_ignore_ascii_case("debug") => LevelFilter::Debug,
        _ => LevelFilter::Info,
    }
}

fn prepare_directory(directory: &Path) -> Result<(), IpcError> {
    match fs::create_dir(directory) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(directory).map_err(io_error)?;
            if paths::is_link(&metadata) || !metadata.is_dir() {
                return Err(error(ErrorCode::PathNotAllowed));
            }
            Ok(())
        }
        Err(e) => Err(io_error(e)),
    }
}

pub(crate) fn install(data: &Path) {
    let level = parse_level(std::env::var("BENZI_LOG").ok().as_deref());
    let logger = LOGGER
        .get_or_init(|| FileLogger::new(data.join("logs"), LogTime::now, level, MAX_FILE_BYTES));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(level);
        if logger.cleanup().is_err() {
            logger.warn_once();
        }
    }
}

pub(crate) fn set_level(level: benzi_core::db::repo::settings::LogLevel) {
    use benzi_core::db::repo::settings::LogLevel;
    if let Some(logger) = LOGGER.get() {
        let level = match level {
            LogLevel::Info => LevelFilter::Info,
            LogLevel::Debug => LevelFilter::Debug,
        };
        logger.level.store(level as u8, Ordering::Relaxed);
        log::set_max_level(level);
    }
}

// 预检之前无法确认数据目录可写。只在独立且确认不与配置目录重叠的位置记日志。
fn fallback_error(target: &str, message: &str) {
    let _ = writeln!(io::stderr().lock(), "ERROR {target} {message}");
    let Ok(temp) = std::env::temp_dir().canonicalize() else {
        return;
    };
    let directory = temp.join("benzi-manager-startup");
    for variable in ["BENZI_LIBRARY", "BENZI_DATA_DIR"] {
        if let Some(path) = std::env::var_os(variable).filter(|path| !path.is_empty()) {
            let path = PathBuf::from(path);
            let resolved = paths::resolve(&path).or_else(|_| std::path::absolute(&path));
            if !resolved.is_ok_and(|path| !paths::overlaps(&directory, &path)) {
                return;
            }
        }
    }
    if prepare_directory(&directory).is_ok() {
        let logger = FileLogger::new(
            directory.join("logs"),
            LogTime::now,
            LevelFilter::Error,
            MAX_FILE_BYTES,
        );
        let _ = logger.write_record(Level::Error, target, message);
    }
}

fn error_record(target: &str, message: &str) {
    let message = message.replace(['\r', '\n'], " ");
    if LOGGER
        .get()
        .is_none_or(|logger| logger.write_record(Level::Error, target, &message).is_err())
    {
        fallback_error(target, &message);
    }
}

pub(crate) fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let position = info.location().map(|location| {
            let source = location.file().rsplit(['/', '\\']).next().unwrap_or("?");
            format!("{source}:{}:{}", location.line(), location.column())
        });
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("未知异常");
        let position = position.as_deref().unwrap_or("?");
        let message = private_text(message);
        error_record("panic", &format!("位置={position} 消息={message}"));
    }));
}

// IPC 和 panic 的自由文字可能含路径。应用自身的 IPC 消息使用固定文案。
fn private_text(message: &str) -> &str {
    if message.contains(['/', '\\'])
        || message.split_whitespace().any(|word| {
            word.split_once('.').is_some_and(|(name, suffix)| {
                !name.is_empty() && suffix.starts_with(|ch: char| ch.is_ascii_alphabetic())
            })
        })
    {
        "已省略可能包含路径的消息"
    } else {
        message
    }
}

fn report_with(args: AppLogArgs, emit: impl FnOnce(Level, &str)) {
    let level = match args.level {
        AppLogLevel::Error => Level::Error,
        AppLogLevel::Warn => Level::Warn,
        AppLogLevel::Info => Level::Info,
    };
    let message = private_text(&args.message);
    let end = message
        .char_indices()
        .nth(MAX_MESSAGE_CHARS)
        .map_or(message.len(), |(index, _)| index);
    emit(level, &message[..end]);
}

pub(crate) fn report(args: AppLogArgs) {
    report_with(
        args,
        |level, message| log::log!(target: "ui", level, "{message}"),
    );
}

#[cfg(any(windows, test))]
pub(crate) fn open_with(
    data: &Path,
    launch: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), IpcError> {
    let directory = data.join("logs");
    prepare_directory(&directory)?;
    launch(&directory).map_err(io_error)
}

pub(crate) type LogsOpener = fn(&Path) -> Result<(), IpcError>;

#[cfg(windows)]
pub(crate) fn open_logs(data: &Path) -> Result<(), IpcError> {
    open_with(data, |directory| {
        std::process::Command::new("explorer.exe")
            .arg(directory)
            .spawn()
            .map(drop)
    })
}

#[cfg(not(windows))]
pub(crate) fn open_logs(_data: &Path) -> Result<(), IpcError> {
    Err(error(ErrorCode::NotImplemented))
}

pub(crate) fn startup_error(step: &str, error: &IpcError) {
    let code = core_code(error.code).as_str();
    error_record(
        "startup",
        &format!("启动失败 步骤={step} code={code} {}", error.message),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn emit(logger: &FileLogger, level: Level, message: &str) {
        logger.log(
            &Record::builder()
                .level(level)
                .target("benzi_manager::tests")
                .args(format_args!("{message}"))
                .build(),
        );
    }

    fn clock(day: &str, time: &str) -> LogTime {
        LogTime {
            date: day.to_owned(),
            timestamp: format!("2026-12-{} {time} +10:30", &day[6..]),
            retain_from: Some("20261121".to_owned()),
        }
    }

    #[test]
    fn rotates_on_local_midnight_and_prunes_only_old_log_files() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        fs::create_dir(&logs).unwrap();
        for file in [
            "benzi-20261120.log",
            "benzi-20261121.log",
            "benzi-20261300.log",
            "other-20261120.log",
            "benzi-20261101.log.bak",
        ] {
            fs::write(logs.join(file), b"synthetic").unwrap();
        }
        fs::create_dir(logs.join("benzi-20261101.log")).unwrap();
        let next_day = Arc::new(AtomicBool::new(false));
        let after_midnight = next_day.clone();
        let logger = FileLogger::new(
            logs.clone(),
            move || {
                if after_midnight.load(Ordering::Relaxed) {
                    clock("20261206", "00:00:00.001")
                } else {
                    clock("20261205", "23:59:59.999")
                }
            },
            LevelFilter::Info,
            MAX_FILE_BYTES,
        );

        logger.cleanup().unwrap();
        assert!(!logs.join("benzi-20261120.log").exists());
        for file in [
            "benzi-20261121.log",
            "benzi-20261300.log",
            "other-20261120.log",
            "benzi-20261101.log.bak",
            "benzi-20261101.log",
        ] {
            assert!(logs.join(file).exists());
        }
        emit(&logger, Level::Info, "午夜前");
        next_day.store(true, Ordering::Relaxed);
        emit(&logger, Level::Warn, "午夜后\n下一行");
        assert_eq!(
            fs::read_to_string(logs.join("benzi-20261205.log")).unwrap(),
            "2026-12-05 23:59:59.999 +10:30 INFO  tests: 午夜前\n"
        );
        assert_eq!(
            fs::read_to_string(logs.join("benzi-20261206.log")).unwrap(),
            "2026-12-06 00:00:00.001 +10:30 WARN  tests: 午夜后 下一行\n"
        );

        let now = LogTime::now();
        assert!(valid_compact_date(&now.date));
        assert!(now.retain_from.is_some_and(|date| date < now.date));
    }

    #[test]
    fn stops_verbose_records_after_limit_but_keeps_warnings_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("benzi-20261205.log");
        fs::write(&path, "已存在的记录").unwrap();
        let logger = FileLogger::new(
            dir.path().to_owned(),
            || clock("20261205", "12:00:00.000"),
            LevelFilter::Debug,
            10,
        );
        emit(&logger, Level::Debug, "被抑制的调试记录");
        emit(&logger, Level::Info, "被抑制的信息记录");
        emit(&logger, Level::Warn, "保留警告");
        emit(&logger, Level::Error, "保留错误");
        let data = fs::read_to_string(path).unwrap();
        assert!(!data.contains("被抑制"));
        assert!(data.contains("保留警告"));
        assert!(data.contains("保留错误"));
    }

    #[test]
    fn parses_log_levels_and_tolerates_unwritable_destination() {
        for (value, expected) in [
            (None, LevelFilter::Info),
            (Some("invalid"), LevelFilter::Info),
            (Some("error"), LevelFilter::Error),
            (Some("warn"), LevelFilter::Warn),
            (Some("info"), LevelFilter::Info),
            (Some(" DEBUG "), LevelFilter::Debug),
        ] {
            assert_eq!(parse_level(value), expected);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("logs");
        fs::write(&path, b"keep").unwrap();
        let logger = FileLogger::new(
            path.clone(),
            || clock("20261205", "12:00:00.000"),
            LevelFilter::Info,
            10,
        );
        emit(&logger, Level::Info, "写入失败");
        emit(&logger, Level::Error, "再次失败");
        assert!(logger.reported_io_failure.load(Ordering::Relaxed));
        assert_eq!(fs::read(path).unwrap(), b"keep");
    }

    #[test]
    fn app_log_truncates_unicode_and_removes_possible_paths() {
        report_with(
            AppLogArgs {
                level: AppLogLevel::Warn,
                message: "字".repeat(2_001),
            },
            |level, message| {
                assert_eq!(level, Level::Warn);
                assert_eq!(message, "字".repeat(2_000));
            },
        );
        for private in [r"X:\synthetic\page.png", "page.png", "/synthetic/path"] {
            report_with(
                AppLogArgs {
                    level: AppLogLevel::Error,
                    message: private.into(),
                },
                |_, message| assert!(!message.contains(private)),
            );
        }
    }

    #[test]
    fn app_open_logs_creates_directory_and_passes_it_to_injected_launcher() {
        let dir = tempfile::tempdir().unwrap();
        let data = (0..10).fold(dir.path().to_path_buf(), |path, _| {
            path.join("合成データ".repeat(6))
        });
        fs::create_dir_all(&data).unwrap();
        let data = data.canonicalize().unwrap();
        let directory = data.join("logs");
        assert!(!directory.exists());
        let mut opened = None;
        open_with(&data, |path| {
            assert!(path.is_dir());
            opened = Some(path.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(opened.as_deref(), Some(directory.as_path()));

        let logger = FileLogger::new(
            directory.clone(),
            || clock("20261205", "12:00:00.000"),
            LevelFilter::Info,
            MAX_FILE_BYTES,
        );
        emit(&logger, Level::Info, "长路径日志");
        let log = fs::read_to_string(directory.join("benzi-20261205.log")).unwrap();
        assert!(log.contains("长路径日志"));
    }
}
