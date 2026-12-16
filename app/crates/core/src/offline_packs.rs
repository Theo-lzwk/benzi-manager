//! 用户自行导入的独立作品库。只在构建期间打开可写连接。
use crate::{
    plugins::{PluginCandidate, PluginError, PluginMetadata},
    query::search_fold,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
};

pub const OFFLINE_EH_ID: &str = "offline_eh";
const MAX: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error("无效的数据包或格式")]
    InvalidArgument,
    #[error("数据包损坏或没有有效作品")]
    CorruptFile,
    #[error("无法读写数据包")]
    Io(#[from] io::Error),
}
use PackError::{CorruptFile, InvalidArgument};
impl From<rusqlite::Error> for PackError {
    fn from(_: rusqlite::Error) -> Self {
        CorruptFile
    }
}
impl From<serde_json::Error> for PackError {
    fn from(_: serde_json::Error) -> Self {
        CorruptFile
    }
}
type Result<T> = std::result::Result<T, PackError>;

#[derive(Debug, Default)]
pub struct Status {
    pub installed: bool,
    pub version: Option<String>,
    pub bytes: u64,
    pub imported_at: Option<i64>,
    pub item_count: u64,
    pub source_format: Option<String>,
}

/// 只允许已登记的固定标识。
pub fn path(data: &Path, id: &str) -> Result<PathBuf> {
    if id != OFFLINE_EH_ID {
        return Err(InvalidArgument);
    }
    Ok(data.join("offline_packs").join(format!("{id}.db")))
}

// immutable 避免 SQLite 在源文件旁创建共享内存或日志文件。只接受独立快照。
fn readonly(file: &Path) -> Result<Connection> {
    let absolute = file.canonicalize()?;
    let name = absolute.to_str().ok_or(InvalidArgument)?;
    #[cfg(windows)]
    let name = name
        .strip_prefix(r"\\?\")
        .unwrap_or(name)
        .replace('\\', "/");
    let escaped = name
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    let db = Connection::open_with_flags(
        format!("file:{escaped}?immutable=1"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; PRAGMA temp_store=MEMORY")?;
    Ok(db)
}
fn inspect(file: &Path, id: &str) -> Result<Status> {
    let db = readonly(file)?;
    let get = |key: &str| {
        db.query_row("SELECT value FROM pack_meta WHERE key=?", [key], |r| {
            r.get::<_, String>(0)
        })
    };
    if get("format_version")? != "1" || get("pack_id")? != id {
        return Err(CorruptFile);
    }
    Ok(Status {
        installed: true,
        version: Some(get("version")?),
        bytes: file.metadata()?.len(),
        imported_at: Some(get("imported_at")?.parse().map_err(|_| CorruptFile)?),
        item_count: get("item_count")?.parse().map_err(|_| CorruptFile)?,
        source_format: Some(get("source_format")?),
    })
}
/// 不创建目录或空库。
pub fn status(data: &Path, id: &str) -> Result<Status> {
    let file = path(data, id)?;
    if !file.try_exists()? {
        return Ok(Status::default());
    }
    inspect(&file, id)
}

fn string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
fn insert(db: &Connection, v: Value) -> Result<()> {
    let get = |keys: &[&str]| keys.iter().find_map(|k| string(&v[*k]));
    let id = get(&["gid", "id", "external_id"]).ok_or(CorruptFile)?;
    let title = v["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(CorruptFile)?;
    let jp = get(&["title_jpn"]);
    let pages = get(&["filecount", "page_count"])
        .map(|s| s.parse::<u32>())
        .transpose()
        .map_err(|_| CorruptFile)?;
    let posted = get(&["posted", "posted_at"])
        .map(|s| s.parse::<i64>())
        .transpose()
        .map_err(|_| CorruptFile)?;
    let tags: Vec<String> = match &v["tags"] {
        Value::Null => vec![],
        Value::String(s) if s.trim_start().starts_with('[') => serde_json::from_str(s)?,
        Value::String(s) => s
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        a => serde_json::from_value(a.clone())?,
    };
    let language = get(&["language"]).or_else(|| {
        tags.iter()
            .find_map(|s| s.strip_prefix("language:").map(str::to_owned))
    });
    db.prepare_cached("INSERT OR REPLACE INTO galleries VALUES(?,?,?,?,?,?,?,?,?,?,?)")?
        .execute(params![
            id,
            get(&["token"]),
            title,
            jp,
            search_fold(title),
            jp.as_deref().map(search_fold),
            get(&["category"]),
            pages,
            language,
            posted,
            serde_json::to_string(&tags)?
        ])?;
    Ok(())
}

// 只拆分外层容器。每个键和值（含整条作品）都有上限，具体语法由 serde_json 校验。
struct Stream<R: Read>(std::iter::Peekable<io::Bytes<BufReader<R>>>);
impl<R: Read> Stream<R> {
    fn peek(&mut self) -> Result<Option<u8>> {
        loop {
            match self.0.peek() {
                Some(Ok(b' ' | b'\t' | b'\r' | b'\n')) => {
                    self.0.next();
                }
                Some(Ok(b)) => return Ok(Some(*b)),
                Some(Err(_)) => return Err(CorruptFile),
                None => return Ok(None),
            }
        }
    }
    fn eat(&mut self, b: u8) -> Result<bool> {
        if self.peek()? == Some(b) {
            self.0.next();
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn value(&mut self) -> Result<(Value, usize)> {
        self.peek()?;
        let mut buf = Vec::new();
        let (mut depth, mut quoted, mut escape) = (0usize, false, false);
        while let Some(Ok(&b)) = self.0.peek().map(|r| r.as_ref()) {
            if !quoted
                && depth == 0
                && (b.is_ascii_whitespace() || matches!(b, b',' | b'}' | b']' | b':'))
            {
                break;
            }
            self.0.next();
            buf.push(b);
            if buf.len() > MAX {
                return Err(CorruptFile);
            }
            if escape {
                escape = false;
                continue;
            }
            if quoted && b == b'\\' {
                escape = true;
                continue;
            }
            if b == b'"' {
                quoted = !quoted
            }
            if !quoted {
                match b {
                    b'[' | b'{' => depth += 1,
                    b']' | b'}' => depth = depth.checked_sub(1).ok_or(CorruptFile)?,
                    _ => {}
                }
                if depth == 0 && matches!(b, b'"' | b']' | b'}') {
                    break;
                }
            }
        }
        Ok((serde_json::from_slice(&buf)?, buf.len()))
    }
    fn array(&mut self, db: &Connection) -> Result<()> {
        if !self.eat(b'[')? {
            return Err(CorruptFile);
        }
        loop {
            insert(db, self.value()?.0)?;
            if self.eat(b']')? {
                return Ok(());
            }
            if !self.eat(b',')? {
                return Err(CorruptFile);
            }
        }
    }
    fn load(&mut self, db: &Connection) -> Result<(&'static str, Option<String>)> {
        let result = if self.peek()? == Some(b'[') {
            self.array(db)?;
            ("json", None)
        } else {
            if !self.eat(b'{')? {
                return Err(CorruptFile);
            }
            let mut fields = serde_json::Map::new();
            let mut wrapper = false;
            let mut bytes = 0;
            loop {
                let (key, n) = self.value()?;
                let key = key.as_str().ok_or(CorruptFile)?;
                if !self.eat(b':')? {
                    return Err(CorruptFile);
                }
                if key == "galleries" && !wrapper {
                    self.array(db)?;
                    wrapper = true;
                } else {
                    let (value, m) = self.value()?;
                    bytes += n + m;
                    if bytes > MAX
                        || key == "galleries"
                        || fields.insert(key.to_string(), value).is_some()
                    {
                        return Err(CorruptFile);
                    }
                }
                if self.eat(b'}')? {
                    break;
                }
                if !self.eat(b',')? {
                    return Err(CorruptFile);
                }
            }
            if wrapper {
                ("json", fields.get("version").and_then(string))
            } else {
                insert(db, Value::Object(fields))?;
                while self.peek()?.is_some() {
                    insert(db, self.value()?.0)?
                }
                ("ndjson", None)
            }
        };
        if self.peek()?.is_some() {
            return Err(CorruptFile);
        }
        Ok(result)
    }
}

fn snapshot(db: &Connection, source: &Path) -> Result<Option<String>> {
    let src = readonly(source)?;
    let mut version = None;
    for table in ["pack_meta", "meta"] {
        let columns = columns(&src, table)?;
        let expr = if columns.contains(&"version".to_string()) {
            "version"
        } else if columns.contains(&"key".to_string()) && columns.contains(&"value".to_string()) {
            "value"
        } else {
            continue;
        };
        let filter = if expr == "value" {
            "WHERE key='version'"
        } else {
            ""
        };
        version = src
            .query_row(
                &format!("SELECT CAST({expr} AS TEXT) FROM {table} {filter} LIMIT 1"),
                [],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        if version.is_some() {
            break;
        }
    }
    let cols = columns(&src, "galleries")?;
    let names = [
        "gid",
        "id",
        "external_id",
        "token",
        "title",
        "title_jpn",
        "category",
        "filecount",
        "page_count",
        "language",
        "posted",
        "posted_at",
        "tags",
        "tags_json",
    ];
    let keys: Vec<_> = names
        .into_iter()
        .filter(|k| cols.iter().any(|c| c.eq_ignore_ascii_case(k)))
        .collect();
    let select = keys
        .iter()
        .map(|k| format!("CAST({k} AS TEXT)"))
        .collect::<Vec<_>>()
        .join(",");
    let mut stmt = src.prepare(&format!("SELECT {select} FROM galleries"))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let mut obj = json!({});
        let mut size = 0;
        for (i, &key) in keys.iter().enumerate() {
            if let Some(s) = row.get::<_, Option<String>>(i)? {
                size += s.len();
                if size > MAX {
                    return Err(CorruptFile);
                }
                obj[if key == "tags_json" { "tags" } else { key }] = Value::String(s);
            }
        }
        insert(db, obj)?;
    }
    Ok(version)
}
fn columns(db: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = db.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols = stmt
        .query_map([], |r| r.get(1))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(cols)
}

fn build(tmp: &Path, id: &str, source: &Path) -> Result<Status> {
    let mut db = Connection::open(tmp)?;
    db.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA temp_store=MEMORY;")?;
    let tx = db.transaction()?;
    tx.execute_batch("CREATE TABLE pack_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL) STRICT;
    CREATE TABLE galleries(external_id TEXT PRIMARY KEY, token TEXT,title TEXT NOT NULL,title_jpn TEXT,title_norm TEXT NOT NULL,title_jpn_norm TEXT,category TEXT,page_count INTEGER,language TEXT,posted_at INTEGER,tags_json TEXT NOT NULL) STRICT;")?;
    let ext = source
        .extension()
        .and_then(|s| s.to_str())
        .ok_or(InvalidArgument)?
        .to_ascii_lowercase();
    let (format, version) = match ext.as_str() {
        "db" | "sqlite" | "sqlite3" => ("sqlite", snapshot(&tx, source)?),
        "json" | "jsonl" | "ndjson" | "gz" => {
            let file = File::open(source)?;
            let input: Box<dyn Read> = if ext == "gz" {
                Box::new(flate2::read::MultiGzDecoder::new(file))
            } else {
                Box::new(file)
            };
            Stream(BufReader::new(input).bytes().peekable()).load(&tx)?
        }
        _ => return Err(InvalidArgument),
    };
    let count = tx.query_row("SELECT count(*) FROM galleries", [], |r| r.get::<_, u64>(0))?;
    if count == 0 {
        return Err(CorruptFile);
    }
    let now = chrono::Utc::now().timestamp_millis().to_string();
    let version = version
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| now.clone());
    if version.len() > 256 || version.chars().any(char::is_control) {
        return Err(CorruptFile);
    }
    for (key, value) in [
        ("format_version", "1"),
        ("pack_id", id),
        ("version", &version),
        ("source_format", format),
        ("item_count", &count.to_string()),
        ("imported_at", &now),
    ] {
        tx.execute("INSERT INTO pack_meta VALUES(?,?)", [key, value])?;
    }
    tx.execute_batch("CREATE INDEX galleries_title_norm ON galleries(title_norm);
    CREATE INDEX galleries_title_jpn_norm ON galleries(title_jpn_norm) WHERE title_jpn_norm IS NOT NULL;")?;
    tx.commit()?;
    if db.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? != "ok" {
        return Err(CorruptFile);
    }
    db.close().map_err(|(_, e)| e)?;
    inspect(tmp, id)
}

fn remove(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}
fn companions(file: &Path) -> io::Result<()> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = file.as_os_str().to_owned();
        name.push(suffix);
        remove(Path::new(&name))?;
    }
    Ok(())
}

/// 校验完整临时库后同目录原子替换。先将旧库改名备份再换入新库，替换失败自动回退旧库。
pub fn import(data: &Path, id: &str, source: &Path) -> Result<Status> {
    let target = path(data, id)?;
    let dir = target.parent().ok_or(InvalidArgument)?;
    fs::create_dir_all(dir)?;
    let nonce = getrandom::u64().map_err(|_| InvalidArgument)?;
    let tmp = dir.join(format!("{id}.db.tmp-{nonce:016x}"));
    let backup = dir.join(format!("{id}.db.bak-{nonce:016x}"));
    File::create_new(&tmp)?;
    let result = (|| {
        let status = build(&tmp, id, source)?;
        companions(&target)?;
        let old = target.try_exists()?;
        if old {
            fs::rename(&target, &backup)?;
        }
        if let Err(err) = fs::rename(&tmp, &target) {
            if old {
                let _ = fs::rename(&backup, &target);
            }
            return Err(err.into());
        }
        if old {
            let _ = remove(&backup);
        }
        Ok(status)
    })();
    if result.is_err() {
        let _ = remove(&tmp);
        let _ = companions(&tmp);
        if !target.try_exists().unwrap_or(true) {
            let _ = fs::remove_dir(dir);
        }
    }
    result
}

/// 仅删除该包及其构建、备份、日志文件。
pub fn uninstall(data: &Path, id: &str) -> Result<()> {
    let target = path(data, id)?;
    let dir = target.parent().ok_or(InvalidArgument)?;
    if !dir.try_exists()? {
        return Ok(());
    }
    companions(&target)?;
    remove(&target)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if (name.starts_with(&format!("{id}.db.tmp-"))
            || name.starts_with(&format!("{id}.db.bak-")))
            && entry.file_type()?.is_file()
        {
            remove(&entry.path())?;
        }
    }
    let _ = fs::remove_dir(dir);
    Ok(())
}

fn open(data: &Path, id: &str) -> std::result::Result<Connection, PluginError> {
    let file = path(data, id).map_err(|_| PluginError::InvalidInput)?;
    if !file.is_file() {
        return Err(PluginError::NotFound);
    }
    readonly(&file).map_err(|_| PluginError::ParseFailed)
}
fn candidate(r: &Row<'_>) -> rusqlite::Result<PluginCandidate> {
    let id: String = r.get("external_id")?;
    let mut extra = json!({"origin_provider":"eh","origin_gid":id});
    if let Some(token) = r.get::<_, Option<String>>("token")? {
        extra["token"] = Value::String(token)
    }
    let tags = r.get::<_, String>("tags_json")?;
    Ok(PluginCandidate {
        provider: OFFLINE_EH_ID.into(),
        external_id: id,
        extra_json: Some(extra.to_string()),
        title: r.get("title")?,
        title_jpn: r.get("title_jpn")?,
        category: r.get("category")?,
        page_count: r.get("page_count")?,
        language: r.get("language")?,
        posted_at: r.get("posted_at")?,
        tags_preview: serde_json::from_str(&tags).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(10, rusqlite::types::Type::Text, Box::new(e))
        })?,
    })
}

/// 分词取交集，优先精确匹配和前缀匹配。
pub fn search(
    data: &Path,
    id: &str,
    query: &str,
    limit: usize,
) -> std::result::Result<Vec<PluginCandidate>, PluginError> {
    let db = open(data, id)?;
    let folded = search_fold(query);
    let mut args: Vec<_> = folded.split_whitespace().collect();
    if args.is_empty() || args.len() > 64 {
        return Err(PluginError::InvalidInput);
    }
    let filters = (1..=args.len())
        .map(|i| format!("(instr(title_norm,?{i}) OR instr(title_jpn_norm,?{i}))"))
        .collect::<Vec<_>>()
        .join(" AND ");
    args.push(&folded);
    let n = args.len();
    let sql=format!("SELECT * FROM galleries WHERE {filters} ORDER BY CASE WHEN title_norm=?{n} OR title_jpn_norm=?{n} THEN 0 WHEN instr(title_norm,?{n})=1 OR instr(title_jpn_norm,?{n})=1 THEN 1 ELSE 2 END,external_id LIMIT {}",limit.min(20));
    let mut stmt = db.prepare(&sql).map_err(|_| PluginError::ParseFailed)?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(args), candidate)
        .map_err(|_| PluginError::ParseFailed)?;
    rows.collect::<rusqlite::Result<_>>()
        .map_err(|_| PluginError::ParseFailed)
}

/// 仅在本地解析画廊编号或指定站点链接。
pub fn lookup(
    data: &Path,
    id: &str,
    input: &str,
) -> std::result::Result<PluginMetadata, PluginError> {
    let db = open(data, id)?;
    let input = input.trim();
    let key = if let Some(rest) = input
        .strip_prefix("https://e-hentai.org/g/")
        .or_else(|| input.strip_prefix("https://exhentai.org/g/"))
    {
        let (gid, token) = rest
            .trim_end_matches('/')
            .split_once('/')
            .ok_or(PluginError::InvalidInput)?;
        if token.is_empty() || !token.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(PluginError::InvalidInput);
        }
        gid
    } else {
        input.strip_prefix("eh:").unwrap_or(input)
    };
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_digit()) {
        return Err(PluginError::InvalidInput);
    }
    let c = db
        .query_row(
            "SELECT * FROM galleries WHERE external_id=?",
            [key],
            candidate,
        )
        .optional()
        .map_err(|_| PluginError::ParseFailed)?
        .ok_or(PluginError::NotFound)?;
    Ok(PluginMetadata {
        provider: c.provider,
        external_id: c.external_id,
        extra_json: c.extra_json,
        title: c.title,
        title_jpn: c.title_jpn,
        category: c.category,
        page_count: c.page_count,
        raw_tags: c.tags_preview,
    })
}
