//! 唯一的在线标签请求入口。逐跳检查地址，不向调用方开放 URL 参数。
mod gallery;
#[path = "metadata.rs"]
mod metadata;
#[path = "net.rs"]
mod net;
#[path = "offline_packs.rs"]
mod offline_packs;
#[path = "plugins.rs"]
mod plugins;
use crate::{
    dto,
    error::{database, error},
    state::{now_ms, Service},
};
use benzi_core::{
    db::repo::tags,
    error::ErrorCode,
    online::{self, Classifier, Dictionary, Target},
};
use benzi_ipc::{EhtagStatus, IpcError, OnlineListArgs, OnlineMapArgs, OnlineSettings, OnlineTag};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant, UNIX_EPOCH},
};

const SOURCE: &str =
    "https://github.com/EhTagTranslation/Database/releases/latest/download/db.text.json";
const RELEASE: &str = "/EhTagTranslation/Database/releases/download/";
const ASSETS: [&str; 2] = [
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
];
const LIMIT: u64 = 16 * 1024 * 1024;

/// 更新与插件使用相同的代理和超时配置校验，不合格时不得静默回退为直连。
pub(crate) fn validate_update_config(config: &benzi_core::plugins::Config) -> bool {
    net::validate(config).is_ok()
}

enum Response {
    Redirect(String),
    Bytes(Vec<u8>),
}
trait Http {
    fn timeout(&self) -> Duration {
        Duration::from_secs(15)
    }
    fn get(&self, url: &str, timeout: Duration) -> Result<Response, IpcError>;
}
struct Github(benzi_core::plugins::Config);
impl Http for Github {
    fn timeout(&self) -> Duration {
        Duration::from_secs(self.0.timeout_secs.into())
    }
    fn get(&self, url: &str, timeout: Duration) -> Result<Response, IpcError> {
        let network = |e: reqwest::Error| {
            error(if e.is_timeout() {
                ErrorCode::Timeout
            } else {
                ErrorCode::Io
            })
        };
        let response = net::client(&self.0, "Mozilla/5.0")
            .map_err(|_| error(ErrorCode::Network))?
            .get(url)
            // 请求级超时覆盖整个响应体，阻塞客户端的默认超时会按每次读取重新计时。
            .timeout(timeout)
            .send()
            .map_err(network)?;
        match response.status().as_u16() {
            301 | 302 | 303 | 307 | 308 => response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(|s| Response::Redirect(s.into()))
                .ok_or_else(|| error(ErrorCode::Io)),
            200 => {
                let mut bytes = Vec::new();
                response
                    .take(LIMIT + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| {
                        let timed_out = e.kind() == std::io::ErrorKind::TimedOut
                            || e.get_ref()
                                .and_then(|cause| cause.downcast_ref::<reqwest::Error>())
                                .is_some_and(reqwest::Error::is_timeout);
                        error(if timed_out {
                            ErrorCode::Timeout
                        } else {
                            ErrorCode::Io
                        })
                    })?;
                if bytes.len() as u64 > LIMIT {
                    return Err(error(ErrorCode::CorruptFile));
                }
                Ok(Response::Bytes(bytes))
            }
            _ => Err(error(ErrorCode::Io)),
        }
    }
}

// 数据目录在启动时已验证；子目录和目标文件也不能通过链接指向资料库。
fn check_destination(dir: &Path) -> Result<(), IpcError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if !meta.is_dir() || crate::paths::is_link(&meta) => {
            return Err(error(ErrorCode::PathNotAllowed))
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(error(ErrorCode::Io)),
        _ => {}
    }
    crate::paths::check_file_destination(&dir.join("db.text.json"))
}

fn download(
    dir: &Path,
    http: &impl Http,
    enabled: impl Fn() -> Result<bool, IpcError>,
) -> Result<Dictionary, IpcError> {
    let start = Instant::now();
    let mut url = SOURCE.to_owned();
    for _ in 0..5 {
        if !enabled()? {
            return Err(error(ErrorCode::OnlineDisabled));
        }
        let uri = url
            .parse::<reqwest::Url>()
            .map_err(|_| error(ErrorCode::PathNotAllowed))?;
        let host = uri.host_str().unwrap_or_default();
        let asset = ASSETS.contains(&host);
        if uri.scheme() != "https"
            || !uri.username().is_empty()
            || uri.password().is_some()
            || uri.port().is_some()
            || !(asset
                || url == SOURCE
                || host == "github.com"
                    && uri.path().starts_with(RELEASE)
                    && uri.path().ends_with("/db.text.json")
                    && !uri.path().contains(".."))
        {
            return Err(error(ErrorCode::PathNotAllowed));
        }
        let timeout = http
            .timeout()
            .checked_sub(start.elapsed())
            .ok_or_else(|| error(ErrorCode::Timeout))?;
        match http.get(&url, timeout)? {
            Response::Redirect(next) => url = next,
            Response::Bytes(bytes) => {
                if !asset {
                    return Err(error(ErrorCode::PathNotAllowed));
                }
                if !enabled()? {
                    return Err(error(ErrorCode::OnlineDisabled));
                }
                let io = |_| error(ErrorCode::Io);
                check_destination(dir)?;
                fs::create_dir_all(dir).map_err(io)?;
                check_destination(dir)?;
                let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
                tmp.write_all(&bytes).map_err(io)?;
                tmp.as_file().sync_all().map_err(io)?;
                let dict = Dictionary::parse(&fs::read(tmp.path()).map_err(io)?)
                    .map_err(|_| error(ErrorCode::CorruptFile))?;
                if !enabled()? {
                    return Err(error(ErrorCode::OnlineDisabled));
                }
                tmp.persist(dir.join("db.text.json"))
                    .map_err(|_| error(ErrorCode::Io))?;
                return Ok(dict);
            }
        }
    }
    Err(error(ErrorCode::Io))
}

#[derive(Default)]
pub(crate) struct Vocabulary {
    update: Mutex<()>,
    cache: Mutex<SharedDictionary>,
}

#[derive(Default)]
struct SharedDictionary {
    dict: Option<Arc<Dictionary>>,
    failed: bool,
    readers: Vec<Weak<benzi_core::db::LibraryDb>>,
}

impl SharedDictionary {
    fn publish(&mut self, dict: Arc<Dictionary>) {
        self.readers.retain(|reader| {
            if let Some(db) = reader.upgrade() {
                db.set_search_dictionary(dict.clone());
                true
            } else {
                false
            }
        });
        self.dict = Some(dict);
    }
}

impl Vocabulary {
    /// 只读使用公共词表。冷库只取本次请求的快照，不将连接登记为长期订阅者。
    pub(crate) fn attach_search(
        &self,
        data: &Path,
        db: &benzi_core::db::LibraryDb,
    ) -> Arc<Dictionary> {
        let dir = data.join("ehtag");
        if dir.exists() {
            if let Ok((dict, _)) = self.load_into(&dir, db) {
                return dict;
            }
        }
        Arc::default()
    }

    fn load_into(
        &self,
        dir: &Path,
        db: &benzi_core::db::LibraryDb,
    ) -> Result<(Arc<Dictionary>, EhtagStatus), IpcError> {
        let mut cache = self.cache.lock().map_err(|_| error(ErrorCode::Internal))?;
        check_destination(dir)?;
        let path = dir.join("db.text.json");
        let dict = match &cache.dict {
            Some(dict) => dict.clone(),
            None => {
                let dict = Arc::new(
                    fs::read(&path)
                        .ok()
                        .and_then(|b| Dictionary::parse(&b).ok())
                        .unwrap_or_default(),
                );
                cache.publish(dict.clone());
                dict
            }
        };
        db.set_search_dictionary(dict.clone());
        let version = (dict.version != 0).then(|| dict.version.to_string());
        let downloaded_at = fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64() * 1000.);
        Ok((
            dict,
            EhtagStatus {
                failed: cache.failed || version.is_none() && downloaded_at.is_some(),
                version,
                downloaded_at,
            },
        ))
    }
}

impl Service {
    /// 只共享公开词表，不共享名称对照、搜索缓存或下载授权。弱引用不妨碍空闲回收。
    pub(crate) fn register_dictionary(&self) {
        if let Ok(mut cache) = self.vocabulary.cache.lock() {
            cache.readers.retain(|reader| reader.strong_count() != 0);
            cache.readers.push(Arc::downgrade(&self.db));
        }
        self.vocabulary.attach_search(&self.catalog.data, &self.db);
    }
    pub(crate) fn online_settings_get(&self) -> Result<OnlineSettings, IpcError> {
        let s = self.db.read(online::settings).map_err(database)?;
        Ok(OnlineSettings {
            enabled: s.enabled,
            new_tag_name: s.new_tag_name,
            content_limit: s.content_limit,
        })
    }
    pub(crate) fn online_settings_set(
        &self,
        args: OnlineSettings,
    ) -> Result<OnlineSettings, IpcError> {
        let s = online::Settings {
            enabled: args.enabled,
            new_tag_name: args.new_tag_name.clone(),
            content_limit: args.content_limit,
        };
        self.db
            .write(move |tx| online::save_settings(tx, &s, now_ms()))
            .map_err(database)?;
        Ok(args)
    }
    fn check_online(&self) -> Result<(), IpcError> {
        if self.online_settings_get()?.enabled {
            Ok(())
        } else {
            Err(error(ErrorCode::OnlineDisabled))
        }
    }
    fn vocabulary(&self) -> Result<(Arc<Dictionary>, EhtagStatus), IpcError> {
        self.check_online()?;
        self.local_dictionary()
    }
    pub(crate) fn local_dictionary(&self) -> Result<(Arc<Dictionary>, EhtagStatus), IpcError> {
        self.vocabulary
            .load_into(&self.catalog.data.join("ehtag"), &self.db)
    }
    pub(crate) fn ehtag_status(&self) -> Result<EhtagStatus, IpcError> {
        // 本地补标也需要词表状态。下载和在线查找仍各自验证授权。
        Ok(self.local_dictionary()?.1)
    }
    pub(crate) fn ehtag_update(&self) -> Result<EhtagStatus, IpcError> {
        self.check_online()?;
        self.update_dictionary(&Github(self.plugin_settings()?.1))
    }

    fn update_dictionary(&self, http: &impl Http) -> Result<EhtagStatus, IpcError> {
        let _update = self
            .vocabulary
            .update
            .try_lock()
            .map_err(|_| error(ErrorCode::Busy))?;
        let result = download(&self.catalog.data.join("ehtag"), http, || {
            Ok(!self.is_stopping() && self.online_settings_get()?.enabled)
        });
        let mut cache = self
            .vocabulary
            .cache
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        cache.failed = result.is_err();
        cache.publish(Arc::new(result?));
        drop(cache);
        self.ehtag_status()
    }
    pub(crate) fn online_tags_map_list(
        &self,
        args: OnlineListArgs,
    ) -> Result<Vec<OnlineTag>, IpcError> {
        let (dict, _) = self.local_dictionary()?;
        let rows = self
            .db
            .read(move |conn| {
                let classifier = Classifier::load(conn, &dict)?;
                let keys: Vec<_> = match args.search {
                    Some(q) => dict
                        .search(&q)
                        .filter(|(ns, raw)| {
                            !classifier
                                .entries
                                .contains_key(&(ns.to_string(), raw.to_string()))
                        })
                        .take(50)
                        .map(|(ns, raw)| (ns.into(), raw.into()))
                        .collect(),
                    None => classifier.entries.keys().cloned().collect(),
                };
                let mut rows = Vec::new();
                for key in keys {
                    let entry = classifier.entries.get(&key);
                    let (ns, raw) = key;
                    let target = match classifier.classify(&ns, &raw).target {
                        Target::Existing(id) => Some(tags::get(conn, id)?),
                        _ => None,
                    };
                    let pref = entry.and_then(|e| e.pref.clone());
                    if args.unmapped && (target.is_some() || pref.as_deref() == Some("skip")) {
                        continue;
                    }
                    let zh = dict.zh(&ns, &raw).map(str::to_owned);
                    rows.push((ns, raw, zh, entry.map_or(0, |e| e.encounters), target, pref));
                }
                Ok(rows)
            })
            .map_err(database)?;
        rows.into_iter()
            .map(|(namespace, raw, zh, encounters, target, pref)| {
                Ok(OnlineTag {
                    namespace,
                    raw,
                    zh,
                    encounters,
                    target: target.map(dto::tag).transpose()?,
                    pref,
                })
            })
            .collect()
    }
    pub(crate) fn online_tags_map_set(&self, a: OnlineMapArgs) -> Result<(), IpcError> {
        let n = a
            .namespace_override
            .map(crate::library::core_namespace)
            .or_else(|| online::namespace(&a.namespace, &a.raw));
        self.db
            .write(move |tx| {
                online::set(
                    tx,
                    &a.namespace,
                    &a.raw,
                    &a.action,
                    n.zip(a.target.as_deref()),
                    now_ms(),
                )
            })
            .map_err(|cause| match cause {
                benzi_core::error::DbError::Conflict(message) => {
                    IpcError::new(benzi_ipc::ErrorCode::Conflict, message).with_detail(message)
                }
                other => database(other),
            })?;
        self.wake();
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::Cell;
    const SAMPLE: &[u8] = include_bytes!("../../crates/core/tests/online.json");
    struct Fake<'a> {
        calls: Cell<u32>,
        location: &'a str,
        bytes: &'a [u8],
    }
    impl Http for Fake<'_> {
        fn get(&self, url: &str, timeout: Duration) -> Result<Response, IpcError> {
            assert!(timeout <= Duration::from_secs(15));
            self.calls.set(self.calls.get() + 1);
            if self.location.is_empty() {
                return Err(error(ErrorCode::Timeout));
            }
            if url == SOURCE {
                Ok(Response::Redirect(self.location.into()))
            } else {
                Ok(Response::Bytes(self.bytes.into()))
            }
        }
    }
    pub(crate) fn install_dictionary(service: &Service, bytes: &[u8]) {
        let mut options = service.online_settings_get().unwrap();
        options.enabled = true;
        service.online_settings_set(options).unwrap();
        let fake = Fake {
            calls: Cell::new(0),
            location: "https://release-assets.githubusercontent.com/test",
            bytes,
        };
        service.update_dictionary(&fake).unwrap();
        assert_eq!(fake.calls.get(), 2);
    }
    #[test]
    fn public_dictionary_is_shared_without_copying_library_authorization() {
        let temp = tempfile::tempdir().unwrap();
        let (host, b) = crate::state::selection_tests::pair(temp.path());
        let a = host.service().unwrap();
        assert!(Arc::ptr_eq(&a.vocabulary, &b.vocabulary));
        let mut options = a.online_settings_get().unwrap();
        options.enabled = true;
        a.online_settings_set(options).unwrap();
        let fake = Fake {
            calls: Cell::new(0),
            location: "https://release-assets.githubusercontent.com/test",
            bytes: SAMPLE,
        };
        let lock = a.vocabulary.update.lock().unwrap();
        assert_eq!(
            b.update_dictionary(&fake).unwrap_err().code,
            benzi_ipc::ErrorCode::Busy
        );
        drop(lock);
        assert_eq!(
            b.update_dictionary(&fake).unwrap_err().code,
            benzi_ipc::ErrorCode::OnlineDisabled
        );
        assert_eq!(fake.calls.get(), 0);
        let initial = b.local_dictionary().unwrap().0;
        assert_eq!(
            a.update_dictionary(&fake).unwrap().version.as_deref(),
            Some("6")
        );
        assert_eq!(fake.calls.get(), 2);
        let first = a.local_dictionary().unwrap().0;
        let second = b.local_dictionary().unwrap().0;
        assert!(!Arc::ptr_eq(&initial, &second));
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(second.zh("artist", "synthetic blue"), Some("合成蓝"));
        assert!(a.online_settings_get().unwrap().enabled);
        assert!(!b.online_settings_get().unwrap().enabled);
        assert_eq!(
            fs::read(a.catalog.data.join("ehtag/db.text.json")).unwrap(),
            SAMPLE
        );
        assert!(!b.data_dir.join("ehtag").exists());
        host.shutdown();
    }

    #[test]
    fn disabled_during_validation_preserves_dictionary() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("合成词表");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("db.text.json");
        fs::write(&path, SAMPLE).unwrap();
        let updated = std::str::from_utf8(SAMPLE)
            .unwrap()
            .replace("合成蓝", "合成绿");
        let fake = Fake {
            calls: Cell::new(0),
            location: "https://release-assets.githubusercontent.com/test",
            bytes: updated.as_bytes(),
        };
        let result = download(&dir, &fake, || Ok(fs::read_dir(&dir).unwrap().count() == 1));
        assert!(matches!(result, Err(e) if e.code == benzi_ipc::ErrorCode::OnlineDisabled));
        assert_eq!(fake.calls.get(), 2);
        assert_eq!(fs::read(path).unwrap(), SAMPLE);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
    #[test]
    fn download_is_gated_and_atomic() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut fake = Fake {
            calls: Cell::new(0),
            location: "https://release-assets.githubusercontent.com/test",
            bytes: SAMPLE,
        };
        assert!(
            matches!(download(dir,&fake,||Ok(false)),Err(e) if e.code==benzi_ipc::ErrorCode::OnlineDisabled)
        );
        assert_eq!(fake.calls.get(), 0);
        assert!(download(dir, &fake, || Ok(true)).is_ok());
        fake.bytes = b"invalid";
        assert!(download(dir, &fake, || Ok(true)).is_err());
        fake.calls.set(0);
        fake.location = "https://release-assets.githubusercontent.com.invalid/test";
        assert!(download(dir, &fake, || Ok(true)).is_err());
        assert_eq!(fake.calls.get(), 1);
        fake.location = "";
        assert!(
            matches!(download(dir,&fake,||Ok(true)),Err(e) if e.code==benzi_ipc::ErrorCode::Timeout)
        );
        assert_eq!(fs::read(dir.join("db.text.json")).unwrap(), SAMPLE);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }
}
