use super::{ancestors, attribution, dates, leaf, rating, series, type_name};
use crate::{
    db::{
        repo::{
            folders::{self, DirKind, FolderMeaning, FolderRuleInput, RuleSource},
            normalize, roots,
            tags::{self, TagNamespace, TagSource, WorkTag},
            RootId, SeriesId, TagId, WorkId,
        },
        LibraryDb, MAX_BATCH_SIZE,
    },
    error::DbError,
    pages::natural_cmp,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::collections::{hash_map::Entry, BTreeMap, HashMap, HashSet};
use unicode_normalization::UnicodeNormalization;

struct RootRules {
    name: String,
    rules: HashMap<String, FolderRuleInput>,
    acquired: HashMap<String, i64>,
    series_headings: HashMap<String, (String, String)>,
    multivolume: HashSet<String>,
}

impl RootRules {
    fn load(conn: &Connection, root: RootId, now: i64) -> Result<Self, DbError> {
        let info = roots::get(conn, root)?.ok_or(DbError::NotFound)?;
        let mut rules = HashMap::new();
        let mut acquired = HashMap::new();
        let mut series_headings = HashMap::new();
        for row in folders::list_rules(conn, root)? {
            let rule = row.rule;
            if rule.source != RuleSource::Manual {
                continue;
            }
            if rule.meaning == FolderMeaning::Acquired {
                let scanned = folders::scan_time(conn, root, &rule.rel_path)?
                    .or(info.last_check_at)
                    .unwrap_or(now);
                let path = if rule.rel_path.is_empty() {
                    &info.display_name
                } else {
                    &rule.rel_path
                };
                if let Some(date) = dates::acquired_at(path, &info.display_name, scanned) {
                    acquired.insert(rule.rel_path.clone(), date);
                }
            }
            if rule.meaning == FolderMeaning::Series {
                let name = if rule.rel_path.is_empty() {
                    &info.display_name
                } else {
                    leaf(&rule.rel_path)
                };
                if let Some(heading) = series::heading(name) {
                    series_headings.insert(rule.rel_path.clone(), heading);
                }
            }
            rules.insert(rule.rel_path.clone(), rule);
        }
        let mut stmt =
            conn.prepare_cached("SELECT rel_path FROM dirs WHERE root_id=?1 AND kind=?2")?;
        let multivolume = stmt
            .query_map(params![root, DirKind::Multivolume], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            name: info.display_name,
            rules,
            acquired,
            series_headings,
            multivolume,
        })
    }
}

type Ranked<T> = Option<(usize, T)>;
type TagGroup = Vec<(TagNamespace, String)>;

#[derive(Default)]
struct Effects {
    rating: Ranked<i64>,
    acquired: Ranked<i64>,
    series: Ranked<SeriesEffect>,
    event: Ranked<TagGroup>,
    author: Ranked<TagGroup>,
    circle: Ranked<TagGroup>,
    publication: Ranked<TagGroup>,
    personal: Ranked<TagGroup>,
    single: Ranked<TagGroup>,
}

struct SeriesEffect {
    name: String,
    ordinal: Option<f64>,
    book_name: Option<String>,
}

fn offer<T>(slot: &mut Ranked<T>, distance: usize, value: T) {
    if slot.as_ref().is_none_or(|(current, _)| distance < *current) {
        *slot = Some((distance, value));
    }
}

fn legacy_ordinal(name: &str) -> Option<f64> {
    let normalized: String = name.nfkc().collect();
    let start = normalized.find(|ch: char| ch.is_ascii_digit())?;
    let text = normalized.get(start..)?;
    let integer = text
        .find(|ch: char| !ch.is_ascii_digit())
        .unwrap_or(text.len());
    let fraction = text.get(integer..)?.strip_prefix('.').unwrap_or_default();
    let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
    let end = if digits == 0 {
        integer
    } else {
        integer + 1 + digits
    };
    text.get(..end)?
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

fn offer_attribution(result: &mut Effects, depth: usize, meaning: FolderMeaning, name: &str) {
    for (namespace, name) in attribution(meaning, name) {
        let slot = if namespace == TagNamespace::Author {
            &mut result.author
        } else {
            &mut result.circle
        };
        offer(slot, depth, vec![(namespace, name)]);
    }
}

fn project(result: &mut Effects, rules: &RootRules, path: &str, work_name: &str) {
    use FolderMeaning::*;
    use TagNamespace as Tag;

    if ancestors(path).any(|dir| {
        rules
            .rules
            .get(dir)
            .is_some_and(|rule| rule.meaning == Ignore)
    }) {
        return;
    }
    // 确认的系列规则也覆盖成员子目录被扫描器判为多卷的情况。
    let explicit_series = ancestors(path)
        .find(|dir| {
            rules
                .rules
                .get(*dir)
                .is_some_and(|rule| rule.meaning == Series)
        })
        .is_some_and(|dir| rules.series_headings.contains_key(dir));
    let mut child = Option::None;
    for (depth, dir) in ancestors(path).enumerate() {
        let name = if dir.is_empty() {
            &rules.name
        } else {
            leaf(dir)
        };
        if let Some(rule) = rules.rules.get(dir) {
            let value = rule.value.as_deref().unwrap_or_default().trim();
            let chosen = if value.is_empty() { name } else { value };
            let tag = |namespace, name: &str| vec![(namespace, name.to_owned())];
            match rule.meaning {
                Acquired => {
                    if let Some(date) = rules.acquired.get(dir) {
                        offer(&mut result.acquired, depth, *date);
                    }
                }
                Rating => {
                    if let Some(value) = rating(rule.value.as_deref()) {
                        offer(&mut result.rating, depth, value);
                    }
                }
                Series => {
                    let effect = if let Some((credit, title)) = rules.series_headings.get(dir) {
                        offer_attribution(result, depth, Author, credit);
                        SeriesEffect {
                            name: if value.is_empty() {
                                title.clone()
                            } else {
                                value.to_owned()
                            },
                            ordinal: series::ordinal(work_name).map(f64::from),
                            book_name: Some(work_name.to_owned()),
                        }
                    } else {
                        SeriesEffect {
                            name: chosen.to_owned(),
                            ordinal: legacy_ordinal(work_name),
                            book_name: Option::None,
                        }
                    };
                    offer(&mut result.series, depth, effect);
                }
                Event => offer(&mut result.event, depth, tag(Tag::Source, name)),
                Author | Circle => offer_attribution(result, depth, rule.meaning, name),
                Type => {
                    offer(
                        &mut result.publication,
                        depth,
                        tag(Tag::Type, type_name(name).unwrap_or(name)),
                    );
                }
                PersonalTag => offer(&mut result.personal, depth, tag(Tag::Personal, chosen)),
                TopicContainer => {
                    if let Some(child) = child {
                        offer(&mut result.personal, depth, tag(Tag::Personal, child));
                    }
                }
                Single => offer(&mut result.single, depth, tag(Tag::Attribute, "单本")),
                None | Ignore | AuthorContainer => {}
            }
        }
        if !explicit_series && rules.multivolume.contains(dir) {
            offer(
                &mut result.series,
                depth,
                SeriesEffect {
                    name: name.to_owned(),
                    ordinal: child.and_then(legacy_ordinal),
                    book_name: Option::None,
                },
            );
        }
        child = Some(name);
    }
}

#[derive(Default)]
struct SeriesGroup<'a> {
    books: Vec<(WorkId, &'a mut SeriesEffect)>,
    occupied: HashSet<u64>,
}

fn integer_ordinal(ordinal: Option<f64>) -> Option<u64> {
    let ordinal = ordinal?;
    (ordinal.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&ordinal))
        .then_some(ordinal as u64)
}

fn allocate_ordinals(group: &mut SeriesGroup<'_>) {
    group
        .books
        .sort_unstable_by(|(left_id, left), (right_id, right)| {
            natural_cmp(
                left.book_name.as_deref().unwrap_or_default(),
                right.book_name.as_deref().unwrap_or_default(),
            )
            .then_with(|| left_id.cmp(right_id))
        });
    let mut pending = Vec::new();
    for (index, (_, book)) in group.books.iter().enumerate() {
        match integer_ordinal(book.ordinal) {
            Some(value) if group.occupied.insert(value) => {}
            value => pending.push((value.unwrap_or(index as u64 + 1), index)),
        }
    }
    // 先保留明确的序号，再按期望序号和自然顺序填入空位。
    pending.sort_unstable();
    let mut next = 0;
    for (desired, index) in pending {
        next = next.max(desired);
        while group.occupied.contains(&next) {
            next += 1;
        }
        group.books[index].1.ordinal = Some(next as f64);
        next += 1;
    }
}

fn assign_ordinals(
    conn: &Connection,
    works: &mut BTreeMap<WorkId, Effects>,
) -> Result<(), DbError> {
    let affected: HashSet<_> = works.keys().copied().collect();
    let mut groups = HashMap::<String, SeriesGroup<'_>>::new();
    for (work, effect) in works {
        if let Some((_, series)) = &mut effect.series {
            let group = groups
                .entry(normalize(&series.name).trim().to_owned())
                .or_default();
            if series.book_name.is_some() {
                group.books.push((*work, series));
            } else if let Some(ordinal) = integer_ordinal(series.ordinal) {
                group.occupied.insert(ordinal);
            }
        }
    }
    let mut existing = conn.prepare_cached(
        "SELECT ws.work_id,ws.ordinal,ws.source FROM series s
         JOIN work_series ws ON ws.series_id=s.id WHERE s.name_norm=?1",
    )?;
    for (name, mut group) in groups {
        if group.books.is_empty() {
            continue;
        }
        let mut fixed = HashSet::new();
        let mut rows = existing.query([name])?;
        while let Some(row) = rows.next()? {
            let work = row.get::<_, WorkId>(0)?;
            if row.get::<_, tags::SeriesSource>(2)? != tags::SeriesSource::Folder
                || !affected.contains(&work)
            {
                fixed.insert(work);
                if let Some(ordinal) = integer_ordinal(row.get(1)?) {
                    group.occupied.insert(ordinal);
                }
            }
        }
        group.books.retain(|(work, _)| !fixed.contains(work));
        allocate_ordinals(&mut group);
    }
    Ok(())
}

fn series_id(tx: &Transaction<'_>, name: &str, now: i64) -> Result<Option<SeriesId>, DbError> {
    if name.nfkc().all(char::is_whitespace) {
        return Ok(None);
    }
    tags::get_or_create_series(tx, name, tags::SeriesSource::Folder, now).map(Some)
}

fn write_batch(tx: &Transaction<'_>, works: &[(WorkId, Effects)], now: i64) -> Result<(), DbError> {
    let mut clear_tags = tx.prepare_cached(
        "DELETE FROM work_tags WHERE work_id=?1 AND source='folder' AND confirmed=0",
    )?;
    let mut clear_series =
        tx.prepare_cached("DELETE FROM work_series WHERE work_id=?1 AND source='folder'")?;
    let mut update = tx.prepare_cached(
        "UPDATE works SET acquired_at=?2,
           rating=CASE WHEN rating_source='manual' THEN rating ELSE ?3 END,
           rating_source=CASE WHEN rating_source='manual' THEN 'manual'
                              WHEN ?3 IS NOT NULL THEN 'folder' END,updated_at=?4
         WHERE id=?1 AND (acquired_at IS NOT ?2 OR
               ((rating_source IS NULL OR rating_source='folder') AND
                (rating IS NOT ?3 OR (rating_source IS NOT NULL) <> (?3 IS NOT NULL))))",
    )?;
    let mut created = tx.prepare_cached("SELECT created_at FROM works WHERE id=?1")?;
    let mut add_series = tx.prepare_cached(
        "INSERT INTO work_series(work_id,series_id,ordinal,source) VALUES (?1,?2,?3,'folder')
         ON CONFLICT(work_id,series_id) DO NOTHING",
    )?;
    let mut tag_ids: HashMap<(&str, &str), TagId> = HashMap::new();
    let mut series_ids = HashMap::new();

    for (work, effect) in works {
        let Some(created_at) = created.query_row([work], |r| r.get(0)).optional()? else {
            continue;
        };
        clear_tags.execute([work])?;
        clear_series.execute([work])?;
        update.execute(params![
            work,
            effect.acquired.map(|(_, date)| date),
            effect.rating.map(|(_, value)| value),
            now
        ])?;
        let groups = [
            &effect.event,
            &effect.author,
            &effect.circle,
            &effect.publication,
            &effect.personal,
            &effect.single,
        ];
        for (_, group) in groups.into_iter().flatten() {
            for (namespace, name) in group {
                if name.trim().is_empty() {
                    continue;
                }
                let tag_id = match tag_ids.entry((namespace.as_str(), name)) {
                    Entry::Occupied(id) => *id.get(),
                    Entry::Vacant(slot) => {
                        *slot.insert(tags::get_or_create(tx, *namespace, name, now)?)
                    }
                };
                tags::add(
                    tx,
                    WorkTag {
                        work_id: *work,
                        tag_id,
                        source: TagSource::Folder,
                        confidence: 1.0,
                        confirmed: false,
                        created_at,
                    },
                )?;
            }
        }
        if let Some((_, SeriesEffect { name, ordinal, .. })) = &effect.series {
            let id = match series_ids.entry(name) {
                Entry::Occupied(id) => *id.get(),
                Entry::Vacant(slot) => *slot.insert(series_id(tx, name, now)?),
            };
            if let Some(id) = id {
                add_series.execute(params![work, id, ordinal])?;
            }
        }
    }
    Ok(())
}

/// 重算根目录涉及的作品，每 1,000 本提交一批。取消返回 false，重试从头重算。
/// 同一作品在多个根有版本时，按距离选取规则，距离相同按版本 ID。
pub fn apply_rules(
    db: &LibraryDb,
    root: RootId,
    now: i64,
    cancelled: impl Fn() -> bool,
) -> Result<bool, DbError> {
    if cancelled() {
        return Ok(false);
    }
    let works = db.read(|conn| {
        let view = conn.unchecked_transaction()?;
        let mut stmt = view.prepare_cached(
            "WITH affected AS (SELECT DISTINCT work_id FROM editions WHERE root_id=?1)
             SELECT e.work_id,e.root_id,d.rel_path,e.name
             FROM affected a JOIN editions e ON e.work_id=a.work_id
             LEFT JOIN dirs d ON d.id=e.dir_id AND e.status<>'missing'
             ORDER BY e.id",
        )?;
        let rows = stmt.query_map([root], |r| {
            Ok((
                r.get::<_, WorkId>(0)?,
                r.get::<_, RootId>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut roots = HashMap::new();
        let mut works = BTreeMap::new();
        for row in rows {
            if cancelled() {
                return Ok(None);
            }
            let (work, root, path, name) = row?;
            let result = works.entry(work).or_insert_with(Effects::default);
            if let Some(path) = path {
                let rules = match roots.entry(root) {
                    Entry::Occupied(slot) => slot.into_mut(),
                    Entry::Vacant(slot) => slot.insert(RootRules::load(&view, root, now)?),
                };
                project(result, rules, &path, &name);
            }
        }
        assign_ordinals(&view, &mut works)?;
        Ok(Some(works))
    })?;
    let Some(works) = works else {
        return Ok(false);
    };
    let mut works = works.into_iter();
    loop {
        let batch: Vec<_> = works.by_ref().take(MAX_BATCH_SIZE).collect();
        if cancelled() {
            return Ok(false);
        }
        if batch.is_empty() {
            db.write(|tx| {
                tx.execute(
                    "DELETE FROM series
                     WHERE source='folder'
                       AND NOT EXISTS(SELECT 1 FROM work_series WHERE series_id=series.id)",
                    [],
                )?;
                Ok(())
            })?;
            return Ok(true);
        }
        db.write(move |tx| write_batch(tx, &batch, now))?;
    }
}
