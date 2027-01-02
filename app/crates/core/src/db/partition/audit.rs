//! 核验实际表结构、所有业务值和高水位。不能用条数或 updated_at 代替内容修订。
use super::super::{migrate, registration};
use crate::error::DbError;
use rusqlite::{types::ValueRef, Connection, Params};
use std::{collections::BTreeMap, path::Path, sync::OnceLock};
use twox_hash::XxHash3_128;

pub(super) struct Audit {
    pub uid: String,
    pub counts: BTreeMap<String, u64>,
    pub revision: String,
    pub edition_revision: String,
}

pub(super) fn generation_matches(conn: &Connection, generation: u64) -> Result<bool, DbError> {
    Ok(conn
        .prepare("SELECT 1 FROM meta WHERE key='data_generation' AND value=?1")?
        .exists([generation.to_string()])?)
}

type SchemaEntry = (String, String, String, Option<String>);

struct Schema {
    ddl: Vec<SchemaEntry>,
    // 按内置迁移生成的表名与主键排序。拒绝任何额外表、视图、索引或触发器。
    tables: BTreeMap<String, String>,
}

fn ddl(conn: &Connection) -> Result<Vec<SchemaEntry>, DbError> {
    let mut query =
        conn.prepare("SELECT type,name,tbl_name,sql FROM sqlite_schema ORDER BY type,name")?;
    let rows = query.query_map([], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn schema(conn: &Connection) -> Result<Schema, DbError> {
    let ddl = ddl(conn)?;
    let mut query = conn.prepare("SELECT name FROM sqlite_schema WHERE type='table'")?;
    let mut tables = BTreeMap::new();
    for table in query.query_map([], |r| r.get::<_, String>(0))? {
        let table = table?;
        let order: String = if table == "sqlite_sequence" {
            "name".into()
        } else {
            conn.query_row(
                "SELECT group_concat(name,',' ORDER BY pk) FROM pragma_table_info(?1) WHERE pk>0",
                [&table],
                |r| r.get(0),
            )?
        };
        tables.insert(table, order);
    }
    Ok(Schema { ddl, tables })
}

fn known_schema(conn: &Connection) -> Result<&'static Schema, DbError> {
    static CANONICAL: OnceLock<Schema> = OnceLock::new();
    if CANONICAL.get().is_none() {
        // 从空内存库一次性构造可信 DDL。实际库的迁移校验和不证明表结构未经篡改。
        let mut empty = Connection::open_in_memory()?;
        migrate::apply_library(&mut empty, Path::new(""), migrate::library_migrations())?;
        let _ = CANONICAL.set(schema(&empty)?);
    }
    let expected = CANONICAL.get().ok_or(DbError::MigrationHistory)?;
    if ddl(conn)? != expected.ddl {
        return Err(DbError::Conflict("数据库结构超出拆分支持范围"));
    }
    Ok(expected)
}

pub(super) fn inspect(conn: &Connection) -> Result<Audit, DbError> {
    inspect_at(conn, None)
}

// 重复解包时，仅将解包后系统补做的迁移时刻视为临时信息。
// 其余原包字段、迁移第几版、校验和和本次升级代码版本均参与核验。
pub(super) fn inspect_at(
    conn: &Connection,
    original_version: Option<i32>,
) -> Result<Audit, DbError> {
    let info = registration::inspect(conn)?;
    if info.version as usize != migrate::library_migrations().len() {
        return Err(DbError::Conflict("请先完成当前版本的资料库升级和登记"));
    }
    if original_version.is_some_and(|v| !(1..=info.version).contains(&v)) {
        return Err(DbError::Conflict("另存原包版本无效"));
    }
    let known = known_schema(conn)?;
    let integrity: String = conn.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
    if integrity != "ok" {
        return Err(DbError::MigrationHistory);
    }
    if conn
        .prepare(
            "SELECT 1 FROM sqlite_sequence WHERE name IS NULL OR name NOT IN
          ('roots','works','editions','reading_sessions','tag_suggestions','local_batches',
           'ad_signatures','smart_collections','remote_sessions','reading_blocks') OR typeof(seq)<>'integer' OR seq<0
         UNION ALL SELECT 1 FROM sqlite_sequence GROUP BY name HAVING count(*)>1",
        )?
        .exists([])?
    {
        return Err(DbError::Conflict("自增编号记录无效"));
    }
    // 只有真实存在过的编号才可能被判为已删除的历史。拒绝降低过的序号。
    for table in [
        "roots",
        "works",
        "editions",
        "reading_sessions",
        "tag_suggestions",
        "local_batches",
        "ad_signatures",
        "smart_collections",
        "remote_sessions",
        "reading_blocks",
    ] {
        let invalid: bool = conn.query_row(
            &format!(
                "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name=?1),0)
              < coalesce((SELECT max(id) FROM {table}),0)"
            ),
            [table],
            |r| r.get(0),
        )?;
        if invalid {
            return Err(DbError::Conflict("自增编号低于已有对象编号"));
        }
    }

    super::reading::validate(conn)?;
    let mut counts = info.counts;
    let mut all = XxHash3_128::new();
    let mut editions = String::new();
    for (table, order) in &known.tables {
        let (revision, total) = match (table.as_str(), original_version) {
            // 旧包没有目标身份。两次解包会独立随机签发，仍须核验所有偏好和所属标签。
            ("reading_targets", Some(1..=23)) => digest(
                conn,
                "SELECT tag_id,favorite,silenced,next_prompt FROM reading_targets ORDER BY tag_id",
                [],
            )?,
            ("schema_migrations", Some(version)) => digest(
                conn,
                "SELECT version,name,checksum,CASE WHEN version<=?1 THEN applied_at END,app_version
                 FROM schema_migrations ORDER BY version",
                [version],
            )?,
            _ => digest(conn, &format!("SELECT * FROM {table} ORDER BY {order}"), [])?,
        };
        all.write(table.as_bytes());
        all.write(revision.as_bytes());
        if table == "editions" {
            editions = revision;
        }
        counts.insert(table.clone(), total);
    }
    Ok(Audit {
        uid: info.uid.ok_or(DbError::MigrationHistory)?,
        counts,
        revision: format!("{:032x}", all.finish_128()),
        edition_revision: editions,
    })
}

/// 整库另存不裁剪成员。核实所有应原样保留的对象与删除后仍须保留的高水位。
pub(super) fn check_copy(src: &Connection, db: &Connection) -> Result<(), DbError> {
    let canonical = known_schema(src)?;
    for table in [
        "schema_migrations",
        "sqlite_sequence",
        "roots",
        "volumes",
        "dirs",
        "editions",
        "works",
        "scan_issues",
        "reading_sessions",
        "progress",
        "page_favorites",
        "page_marks",
        "ad_signatures",
        "duplicate_ignores",
        "tags",
        "work_tags",
        "tag_vetoes",
        "tag_suggestions",
        "series",
        "work_series",
        "smart_collections",
        "folder_rules",
    ] {
        let order = canonical
            .tables
            .get(table)
            .ok_or(DbError::MigrationHistory)?;
        let query = format!("SELECT * FROM {table} ORDER BY {order}");
        if digest(src, &query, [])? != digest(db, &query, [])? {
            return Err(DbError::Conflict("另存时未授权改变的对象或序号发生变化"));
        }
    }
    // 另存只丢弃版本已删除的来源证据，在线引用只允许清空附加数据。
    for (expected, actual) in [
        (
            "SELECT e.* FROM local_evidence e WHERE EXISTS
                 (SELECT 1 FROM editions d WHERE d.id=e.edition)
             ORDER BY batch,work,edition,ns,norm",
            "SELECT * FROM local_evidence ORDER BY batch,work,edition,ns,norm",
        ),
        (
            "SELECT work_id,provider,external_id,NULL,fetched_at
             FROM work_online_refs ORDER BY work_id,provider,external_id",
            "SELECT work_id,provider,external_id,extra_json,fetched_at
             FROM work_online_refs ORDER BY work_id,provider,external_id",
        ),
    ] {
        if digest(src, expected, [])? != digest(db, actual, [])? {
            return Err(DbError::Conflict("另存库的来源证据或外部引用不一致"));
        }
    }
    super::reading::verify(src, db, super::Side::Moved, None)?;
    super::history::verify_copy_targets(src, db)
}

// 对每列编码存储类型与长度。保留 NULL/空串、BLOB/文本和数值精度差别。
// 只用于本地快照一致性检测，宿主决不能信任客户端提供的摘要。
pub(super) fn digest(
    conn: &Connection,
    sql: &str,
    args: impl Params,
) -> Result<(String, u64), DbError> {
    let mut stmt = conn.prepare(sql)?;
    let columns = stmt.column_count();
    let mut rows = stmt.query(args)?;
    let mut hash = XxHash3_128::new();
    let mut count = 0;
    while let Some(row) = rows.next()? {
        count += 1;
        for i in 0..columns {
            match row.get_ref(i)? {
                ValueRef::Null => hash.write(&[0]),
                ValueRef::Integer(v) => {
                    hash.write(&[1]);
                    hash.write(&v.to_le_bytes());
                }
                ValueRef::Real(v) => {
                    hash.write(&[2]);
                    hash.write(&v.to_le_bytes());
                }
                value @ (ValueRef::Text(bytes) | ValueRef::Blob(bytes)) => {
                    hash.write(&[if matches!(value, ValueRef::Text(_)) {
                        3
                    } else {
                        4
                    }]);
                    hash.write(&(bytes.len() as u64).to_le_bytes());
                    hash.write(bytes);
                }
            }
        }
    }
    Ok((format!("{:032x}", hash.finish_128()), count))
}
