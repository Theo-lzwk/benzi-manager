//! 先从完整快照求归属，再按根裁剪。目录、扫描和页级信息都有普通外键不能表达的约束。
use super::{
    audit, registration, Choice, Choices, Conflict, Impact, PreviewData, Projection, Side,
};
use crate::error::DbError;
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};

type Ids = BTreeSet<i64>;

#[derive(Default)]
struct Members {
    works: Ids,
    editions: Ids,
    signatures: Ids,
}

pub(super) struct Split {
    pub retained_roots: Ids,
    pub moved_roots: Ids,
    pub shared_works: Ids,
    pub source_uid: String,
    pub new_uid: String,
    retained: Members,
    moved: Members,
    // 只记录没有版本定位、且作品横跨两库的页收藏；由用户逐作品确认。
    ambiguous_favorites: BTreeMap<i64, u64>,
}

fn json(ids: &Ids) -> Result<String, DbError> {
    serde_json::to_string(ids).map_err(|_| DbError::InvalidArgument("无法编码拆分对象"))
}

fn validate_path(path: &str) -> Result<(), DbError> {
    if !crate::scan::valid_relative(path) {
        return Err(DbError::Conflict("索引中存在无效相对路径"));
    }
    Ok(())
}

fn validate_references(src: &Connection) -> Result<(), DbError> {
    for (query, reason) in [
        (
            "SELECT 1 FROM scan_runs WHERE status='running'",
            "存在未完成的扫描，请先结束或恢复任务",
        ),
        (
            "SELECT 1 FROM works w WHERE NOT EXISTS(SELECT 1 FROM editions e WHERE e.work_id=w.id)",
            "存在没有版本归属的作品",
        ),
        (
            "SELECT 1 FROM page_favorites p JOIN editions e ON e.id=p.edition_id
           WHERE p.work_id<>e.work_id",
            "页收藏的作品与版本不匹配",
        ),
        (
            "SELECT 1 FROM ad_signatures WHERE sample_page<0",
            "广告签名样本页码无效",
        ),
        ("SELECT 1 FROM scan_runs WHERE id<=0", "扫描编号无效"),
    ] {
        if src.prepare(query)?.exists([])? {
            return Err(DbError::Conflict(reason));
        }
    }

    // 旧导入数据允许 0 表示没有扫描记录。其他编号必须确实属于同根。
    for table in ["dirs", "editions"] {
        if src
            .prepare(&format!(
                "SELECT 1 FROM {table} d WHERE seen_scan_id<>0 AND NOT EXISTS
             (SELECT 1 FROM scan_runs s WHERE s.id=d.seen_scan_id AND s.root_id=d.root_id)"
            ))?
            .exists([])?
        {
            return Err(DbError::Conflict("目录或版本的扫描编号失效或跨根"));
        }
    }
    let mut stmt = src.prepare(
        "SELECT d.rel_path,p.rel_path,d.root_id IS p.root_id FROM dirs d LEFT JOIN dirs p ON p.id=d.parent_id"
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let path: String = row.get(0)?;
        validate_path(&path)?;
        let expected = (!path.is_empty()).then(|| parent(&path));
        if expected != row.get::<_, Option<String>>(1)?.as_deref()
            || (expected.is_some() && !row.get::<_, bool>(2)?)
        {
            return Err(DbError::Conflict("目录父链缺失、循环或跨根"));
        }
    }
    let mut stmt = src.prepare(
        "SELECT e.rel_path,d.rel_path,e.root_id IS d.root_id,e.format='folder'
          FROM editions e LEFT JOIN dirs d ON d.id=e.dir_id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let path: String = row.get(0)?;
        validate_path(&path)?;
        let folder: bool = row.get(3)?;
        if !folder && path.is_empty() {
            return Err(DbError::Conflict("压缩包版本缺少定位"));
        }
        // 失联版本可能已经失去目录快照，保留其原有定位，绝不借另一根的目录。
        if let Some(dir) = row.get::<_, Option<String>>(1)? {
            let expected = if folder { &path } else { parent(&path) };
            if !row.get::<_, bool>(2)? || dir != expected {
                return Err(DbError::Conflict("版本与目录归属不一致"));
            }
        }
    }
    let mut stmt = src
        .prepare("SELECT rel_path FROM scan_issues UNION ALL SELECT rel_path FROM folder_rules")?;
    for path in stmt.query_map([], |r| r.get::<_, String>(0))? {
        validate_path(&path?)?;
    }
    Ok(())
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(prefix, _)| prefix)
}

fn roots(src: &Connection) -> Result<Ids, DbError> {
    let mut all = Ids::new();
    let mut locations = BTreeSet::new();
    // 逻辑卷内先排除重复和父子目录。实际卷在线、别名和重解析点由宿主再查。
    for (root, volume, path) in super::super::repo::roots::list_locations(src)? {
        validate_path(&path)?;
        if root.0 <= 0 || !locations.insert((volume.0, path.to_lowercase())) {
            return Err(DbError::Conflict("根目录编号无效或重复登记"));
        }
        all.insert(root.0);
    }
    for (volume, path) in &locations {
        let mut cursor = path.as_str();
        while !cursor.is_empty() {
            cursor = parent(cursor);
            if locations.contains(&(*volume, cursor.to_owned())) {
                return Err(DbError::Conflict("同一卷存在嵌套根目录"));
            }
        }
    }
    Ok(all)
}

impl Split {
    pub(super) fn load(src: &Connection, selected: &[i64], new_uid: &str) -> Result<Self, DbError> {
        let all = roots(src)?;
        let moved_roots: Ids = selected.iter().copied().collect();
        if selected.is_empty()
            || selected.len() != moved_roots.len()
            || moved_roots == all
            || !moved_roots.is_subset(&all)
        {
            return Err(DbError::InvalidArgument(
                "须选择不重复的完整根目录，且两库均保留根目录",
            ));
        }
        validate_references(src)?;
        let retained_roots: Ids = all.difference(&moved_roots).copied().collect();
        let mut retained = Members::default();
        let mut moved = Members::default();
        let mut editions = src.prepare("SELECT id,work_id,root_id FROM editions")?;
        let mut rows = editions.query([])?;
        while let Some(row) = rows.next()? {
            let root: i64 = row.get(2)?;
            let members = if moved_roots.contains(&root) {
                &mut moved
            } else if retained_roots.contains(&root) {
                &mut retained
            } else {
                return Err(DbError::Conflict("版本根归属不明"));
            };
            members.editions.insert(row.get(0)?);
            members.works.insert(row.get(1)?);
        }
        let shared_works: Ids = retained.works.intersection(&moved.works).copied().collect();
        let ambiguous_favorites = src
            .prepare(
                "SELECT work_id,count(*) FROM page_favorites WHERE edition_id IS NULL
             AND work_id IN (SELECT value FROM json_each(?1)) GROUP BY work_id",
            )?
            .query_map([json(&shared_works)?], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;

        // 签名归属由样本和引用它的每一条页标记共同决定。独立导入且无人引用的留在原库。
        let mut stmt = src.prepare(
            "SELECT id,sample_edition_id FROM ad_signatures WHERE sample_edition_id IS NOT NULL
             UNION ALL SELECT signature_id,edition_id FROM page_marks WHERE signature_id IS NOT NULL"
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if moved.editions.contains(&row.get(1)?) {
                moved.signatures.insert(row.get(0)?);
            } else {
                retained.signatures.insert(row.get(0)?);
            }
        }
        for id in src
            .prepare("SELECT id FROM ad_signatures")?
            .query_map([], |r| r.get(0))?
        {
            let id = id?;
            if !moved.signatures.contains(&id) {
                retained.signatures.insert(id);
            }
        }
        Ok(Self {
            retained_roots,
            moved_roots,
            shared_works,
            retained,
            moved,
            ambiguous_favorites,
            source_uid: registration::identity(src)?,
            new_uid: new_uid.to_owned(),
        })
    }

    fn members(&self, side: Side) -> &Members {
        match side {
            Side::Retained => &self.retained,
            Side::Moved => &self.moved,
        }
    }

    pub(super) fn roots(&self, side: Side) -> &Ids {
        match side {
            Side::Retained => &self.retained_roots,
            Side::Moved => &self.moved_roots,
        }
    }

    pub(super) fn editions(&self, side: Side) -> &Ids {
        &self.members(side).editions
    }

    pub(super) fn works(&self, side: Side) -> &Ids {
        &self.members(side).works
    }

    pub(super) fn signatures(&self, side: Side) -> &Ids {
        &self.members(side).signatures
    }

    pub(super) fn projection(
        &self,
        src: &Connection,
        side: Side,
        generation: u64,
    ) -> Result<Projection, DbError> {
        let roots = json(self.roots(side))?;
        let count = |from: &str| -> Result<u64, DbError> {
            Ok(src.query_row(
                &format!("SELECT count(*) FROM {from} WHERE e.root_id IN (SELECT value FROM json_each(?))"),
                [&roots], |r| r.get(0)
            )?)
        };
        Ok(Projection {
            uid: match side {
                Side::Retained => self.source_uid.clone(),
                Side::Moved => self.new_uid.clone(),
            },
            generation,
            roots: self.roots(side).clone(),
            works: self.works(side).len() as u64,
            editions: self.editions(side).len() as u64,
            missing: count("(SELECT * FROM editions WHERE status='missing') e")?,
            unreadable: count("(SELECT * FROM editions WHERE status='unreadable') e")?,
            progress: count("progress p JOIN editions e ON e.id=p.edition_id")?,
            reading_sessions: count("reading_sessions p JOIN editions e ON e.id=p.edition_id")?,
            edition_favorites: count("page_favorites p JOIN editions e ON e.id=p.edition_id")?,
            page_marks: count("page_marks p JOIN editions e ON e.id=p.edition_id")?,
        })
    }

    pub(super) fn preview(&self, src: &Connection, out: &mut PreviewData) -> Result<(), DbError> {
        for id in &self.shared_works {
            out.conflicts.push(Conflict {
                key: format!("work:{id}:split"),
                label: format!("作品 #{id} 的版本跨两库，分别建立独立作品记录"),
                count: 1,
                allowed: vec![Choice::Both],
            });
        }
        for (work, count) in &self.ambiguous_favorites {
            out.conflicts.push(Conflict {
                key: format!("work:{work}:favorites"),
                label: format!("作品 #{work} 没有版本定位的页收藏"),
                count: *count,
                allowed: vec![Choice::Retained, Choice::Moved, Choice::Both],
            });
        }
        for id in self
            .retained
            .signatures
            .intersection(&self.moved.signatures)
        {
            out.conflicts.push(Conflict {
                key: format!("signature:{id}"),
                label: format!("广告签名 #{id} 在两库均有引用，保留各侧页标记并解除对侧样本定位"),
                count: 1,
                allowed: vec![Choice::Both],
            });
        }
        for (label, sql) in [
            (
                "两侧重新构建缩略图和页面缓存",
                "SELECT count(*) FROM editions",
            ),
            (
                "清理无根目录引用的卷信息",
                "SELECT count(*) FROM volumes v WHERE NOT EXISTS
               (SELECT 1 FROM roots r WHERE r.volume_id=v.id)",
            ),
            (
                "清理失去样本的广告页码",
                "SELECT count(*) FROM ad_signatures
               WHERE sample_edition_id IS NULL AND sample_page IS NOT NULL",
            ),
            (
                "按作品归属保留无版本页收藏",
                "SELECT count(*) FROM page_favorites WHERE edition_id IS NULL",
            ),
        ] {
            let count = src.query_row(sql, [], |r| r.get(0))?;
            if count != 0 {
                out.impacts.push(Impact {
                    label: label.into(),
                    count,
                    side: None,
                });
            }
        }
        Ok(())
    }

    fn excluded_favorites(&self, side: Side, choices: &Choices) -> Result<String, DbError> {
        let mut excluded = Ids::new();
        for work in self.ambiguous_favorites.keys() {
            let choice = choices
                .get(&format!("work:{work}:favorites"))
                .ok_or(DbError::InvalidArgument("缺少页收藏归属决定"))?;
            if !choice.includes(side) {
                excluded.insert(*work);
            }
        }
        json(&excluded)
    }

    pub(super) fn apply(
        &self,
        db: &Connection,
        side: Side,
        choices: &Choices,
    ) -> Result<(), DbError> {
        let roots = json(self.roots(side))?;
        // 外键在副本事务中暂时关闭。明确处理 SET NULL、没有外键的行和复合主键。
        let opposite =
            "SELECT id FROM editions WHERE root_id NOT IN (SELECT value FROM json_each(?1))";
        for table in [
            "page_marks",
            "progress",
            "reading_sessions",
            "page_favorites",
        ] {
            db.execute(
                &format!("DELETE FROM {table} WHERE edition_id IN ({opposite})"),
                [&roots],
            )?;
        }
        db.execute(
            "DELETE FROM page_favorites WHERE edition_id IS NULL AND
             (work_id NOT IN (SELECT value FROM json_each(?1)) OR work_id IN (SELECT value FROM json_each(?2)))",
            (json(self.works(side))?,self.excluded_favorites(side, choices)?)
        )?;
        db.execute(
            "DELETE FROM ad_signatures WHERE id NOT IN (SELECT value FROM json_each(?))",
            [json(self.signatures(side))?],
        )?;
        db.execute(
            &format!(
                "UPDATE ad_signatures SET sample_edition_id=NULL,sample_page=NULL
              WHERE sample_edition_id IS NULL OR sample_edition_id IN ({opposite})"
            ),
            [&roots],
        )?;
        db.execute(
            "DELETE FROM scan_issues WHERE scan_id IN
              (SELECT id FROM scan_runs WHERE root_id NOT IN (SELECT value FROM json_each(?1)))",
            [&roots],
        )?;
        for table in ["editions", "dirs", "scan_runs"] {
            db.execute(
                &format!(
                    "DELETE FROM {table} WHERE root_id NOT IN (SELECT value FROM json_each(?))"
                ),
                [&roots],
            )?;
        }
        db.execute(
            "DELETE FROM works WHERE NOT EXISTS(SELECT 1 FROM editions e WHERE e.work_id=works.id)",
            [],
        )?;
        db.execute(
            "DELETE FROM roots WHERE id NOT IN (SELECT value FROM json_each(?))",
            [&roots],
        )?;
        db.execute(
            "DELETE FROM volumes WHERE id NOT IN (SELECT volume_id FROM roots)",
            [],
        )?;
        Ok(())
    }

    pub(super) fn verify(
        &self,
        src: &Connection,
        db: &Connection,
        side: Side,
        choices: &Choices,
    ) -> Result<(), DbError> {
        validate_references(db)?;
        if roots(db)? != *self.roots(side) {
            return Err(DbError::Conflict("暂存根集合与选择不符"));
        }
        let roots = json(self.roots(side))?;
        let allowed = "SELECT value FROM json_each(?1)";
        let versions = format!("SELECT id FROM editions WHERE root_id IN ({allowed})");
        // 在源快照按根投影，逐表对比有序的精确值，不使用裁剪后的主键反查源。
        for (table, columns, order, predicate) in [
            (
                "volumes",
                "*",
                "id",
                format!("id IN (SELECT volume_id FROM roots WHERE id IN ({allowed}))"),
            ),
            ("roots", "*", "id", format!("id IN ({allowed})")),
            ("dirs", "*", "id", format!("root_id IN ({allowed})")),
            ("scan_runs", "*", "id", format!("root_id IN ({allowed})")),
            (
                "scan_issues",
                "*",
                "id",
                format!("scan_id IN (SELECT id FROM scan_runs WHERE root_id IN ({allowed}))"),
            ),
            (
                "works",
                "id,kind,title,title_norm,created_at,updated_at,search_key",
                "id",
                format!("id IN (SELECT work_id FROM editions WHERE root_id IN ({allowed}))"),
            ),
            ("editions", "*", "id", format!("root_id IN ({allowed})")),
            (
                "progress",
                "*",
                "edition_id",
                format!("edition_id IN ({versions})"),
            ),
            (
                "reading_sessions",
                "*",
                "id",
                format!("edition_id IN ({versions})"),
            ),
            (
                "page_marks",
                "*",
                "edition_id,page_index,kind",
                format!("edition_id IN ({versions})"),
            ),
        ] {
            let select = format!("SELECT {columns} FROM {table}");
            let expected = audit::digest(
                src,
                &format!("{select} WHERE {predicate} ORDER BY {order}"),
                [&roots],
            )?;
            let actual = audit::digest(db, &format!("{select} ORDER BY {order}"), [])?;
            if actual != expected {
                return Err(DbError::Conflict(
                    "暂存库的根、版本、阅读历史或页标记不一致",
                ));
            }
        }
        let favorites = audit::digest(src,
            &format!("SELECT * FROM page_favorites WHERE edition_id IN ({versions}) OR
               (edition_id IS NULL AND work_id IN (SELECT work_id FROM editions WHERE root_id IN ({allowed}))
                AND work_id NOT IN (SELECT value FROM json_each(?2))) ORDER BY id"),
            (&roots, self.excluded_favorites(side,choices)?)
        )?;
        let signatures = audit::digest(
            src,
            &format!(
                "SELECT id,hash,group_tag_id,
                CASE WHEN sample_edition_id IN ({versions}) THEN sample_edition_id END,
                CASE WHEN sample_edition_id IN ({versions}) THEN sample_page END,created_at
                FROM ad_signatures WHERE id IN (SELECT value FROM json_each(?2)) ORDER BY id"
            ),
            (&roots, json(self.signatures(side))?),
        )?;
        if audit::digest(db, "SELECT * FROM page_favorites ORDER BY id", [])? != favorites
            || audit::digest(db, "SELECT * FROM ad_signatures ORDER BY id", [])? != signatures
        {
            return Err(DbError::Conflict("页收藏或广告签名未按决定分配"));
        }
        for sql in [
            "SELECT * FROM sqlite_sequence ORDER BY name",
            "SELECT * FROM schema_migrations ORDER BY version",
        ] {
            if audit::digest(src, sql, [])? != audit::digest(db, sql, [])? {
                return Err(DbError::Conflict("迁移记录或编号高水位意外改变"));
            }
        }
        Ok(())
    }
}
