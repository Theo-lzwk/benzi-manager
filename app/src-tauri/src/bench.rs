use crate::{dto, paths};
use anyhow::{bail, Context, Result};
use benzi_core::{
    db::repo::{editions, settings, tags, RootId, WorkId},
    query::{self, LibraryQuery, SortKey, StatusFilter},
};
use std::{ffi::OsString, path::PathBuf, time::Instant};

pub(crate) fn run(mut args: impl Iterator<Item = OsString>) -> Result<bool> {
    if args.next().as_deref() != Some(std::ffi::OsStr::new("query-bench")) {
        return Ok(false);
    }
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--db")) {
        bail!("用法：benzi-manager query-bench --db <library.db 路径>");
    }
    let db = args.next().map(PathBuf::from).context("缺少主库路径")?;
    if args.next().is_some() {
        bail!("只接受一个主库路径");
    }
    let db = paths::read_existing_db(&db)?;
    let opts = settings::get(&db)?;
    let root = db.query_row("SELECT min(id) FROM roots", [], |row| {
        row.get::<_, Option<RootId>>(0)
    })?;
    let sample_tags = tags::list(&db, None, None, 2)?;
    let include: Vec<_> = sample_tags.first().map(|t| t.id).into_iter().collect();
    let exclude: Vec<_> = sample_tags.get(1).map(|t| t.id).into_iter().collect();
    let mut query = LibraryQuery {
        text: None,
        root: None,
        include: &[],
        exclude: &[],
        rating_min: None,
        rating_max: None,
        unrated: false,
        formats: &[],
        series_id: None,
        status: StatusFilter::All,
        sort: SortKey::Added,
        descending: true,
        seed: 42,
    };
    for (name, sort) in [
        ("added", SortKey::Added),
        ("title", SortKey::Title),
        ("rating", SortKey::Rating),
        ("last_read", SortKey::LastRead),
        ("page_count", SortKey::PageCount),
        ("random", SortKey::Random),
    ] {
        query.sort = sort;
        measure(name, || Ok(query::library_query(&db, &query)?.len()))?;
    }
    query.root = root;
    query.include = &include;
    query.exclude = &exclude;
    query.rating_min = Some(10);
    query.text = Some("a");
    query.status = StatusFilter::Ok;
    measure("combined", || Ok(query::library_query(&db, &query)?.len()))?;

    let mut stmt =
        db.prepare("SELECT work_id FROM editions GROUP BY work_id ORDER BY work_id LIMIT 200")?;
    let ids = stmt
        .query_map([], |row| row.get::<_, WorkId>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    measure("cards", || {
        let cards = editions::cards_by_work_ids(&db, &ids)?
            .into_iter()
            .map(|card| dto::card(card, true, &opts))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(cards.len())
    })?;
    Ok(true)
}

fn measure(name: &str, mut action: impl FnMut() -> Result<usize>) -> Result<()> {
    const RUNS: usize = 20;
    let count = action()?;
    let mut milliseconds = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        std::hint::black_box(action()?);
        milliseconds.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    milliseconds.sort_by(f64::total_cmp);
    let p50 = milliseconds[(RUNS * 50).div_ceil(100) - 1];
    let p95 = milliseconds[(RUNS * 95).div_ceil(100) - 1];
    let max = milliseconds[RUNS - 1];
    println!("{name}: rows={count} runs={RUNS} p50={p50:.3} ms p95={p95:.3} ms max={max:.3} ms");
    Ok(())
}
