use super::{issue, listing::*, ScanError, ScanMode, Session};
use crate::{
    db::repo::{folders::Dir, scans::ScanIssue},
    error::ErrorCode,
    pages::mtime,
};
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

#[derive(Default)]
pub(super) struct Changes {
    pub listed: BTreeMap<String, Listing>,
    pub removed: BTreeSet<String>,
    pub protected: BTreeSet<String>,
    pub issues: Vec<ScanIssue>,
}
impl Changes {
    fn fail(&mut self, path: &str, code: ErrorCode) {
        if self.protected.insert(path.to_owned()) {
            self.issues.push(issue(path, code));
        }
    }
}

pub(super) fn covered(set: &BTreeSet<String>, mut path: &str) -> bool {
    loop {
        if set.contains(path) {
            return true;
        }
        if path.is_empty() {
            return false;
        }
        path = parent(path);
    }
}

/// 只有可读祖先的完整列举能证明缺失。同一父目录的证明在本轮复用。
fn confirmed_absent(
    s: &Session<'_>,
    path: &str,
    cache: &mut BTreeMap<String, Result<BTreeSet<String>, ErrorCode>>,
) -> Result<bool, ErrorCode> {
    let mut current = path;
    while !current.is_empty() {
        let ancestor = parent(current);
        let names = cache.entry(ancestor.to_owned()).or_insert_with(|| {
            let mut names = BTreeSet::new();
            for entry in fs::read_dir(s.req.root_path.join(ancestor))
                .map_err(ScanError::from)
                .map_err(|e| e.code())?
            {
                let entry = entry.map_err(ScanError::from).map_err(|e| e.code())?;
                let kind = entry
                    .file_type()
                    .map_err(ScanError::from)
                    .map_err(|e| e.code())?;
                if !kind.is_dir() {
                    continue;
                }
                if let Ok(name) = entry.file_name().into_string() {
                    names.insert(name);
                }
            }
            Ok(names)
        });
        match names {
            Ok(names) => return Ok(!names.contains(leaf(current))),
            Err(ErrorCode::NotFound) => current = ancestor,
            Err(code) => return Err(*code),
        }
    }
    Err(ErrorCode::LibraryOffline)
}

pub(super) fn discover(
    s: &mut Session<'_>,
    known: &BTreeMap<String, Dir>,
    ignore: &BTreeSet<String>,
) -> Result<Changes, ScanError> {
    let scope = s.req.subtree.as_deref().unwrap_or("");
    let cancel = s.cancel;
    let root = &s.req.root_path;
    let mut changes = Changes::default();
    let mut wave = BTreeSet::new();
    let mut missing = Vec::new();
    for p in ignore {
        if within(p, scope) {
            changes.removed.insert(p.clone());
        }
    }
    if covered(ignore, scope) {
        changes.removed.insert(scope.into());
        return Ok(changes);
    }
    if s.req.mode == ScanMode::Full || !known.contains_key(scope) {
        wave.insert(scope.to_owned());
    } else {
        let paths: Vec<_> = known
            .iter()
            .filter(|(p, _)| within(p, scope) && !covered(ignore, p))
            .collect();
        let total = paths.len();
        for chunk in paths.chunks(1024) {
            s.report("checking", Some(total));
            if s.cancelled() {
                return Ok(changes);
            }
            let checked: Vec<_> = s.pool.install(|| {
                chunk
                    .par_iter()
                    .filter_map(|(p, old)| {
                        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            return None;
                        }
                        let actual = fs::symlink_metadata(root.join(p))
                            .map_err(ScanError::from)
                            .and_then(|m| {
                                if linked(&m) || !m.is_dir() {
                                    Err(std::io::Error::from(std::io::ErrorKind::NotADirectory)
                                        .into())
                                } else {
                                    mtime(&m)
                                }
                            });
                        match actual {
                            Ok(t)
                                if t == old.snapshot.mtime_ns
                                    && !(s.req.subtree.is_some() && p.as_str() == scope) =>
                            {
                                None
                            }
                            other => Some(((*p).clone(), other)),
                        }
                    })
                    .collect()
            });
            s.summary.stats.dirs_checked += chunk.len() as i64;
            for (p, r) in checked {
                match r {
                    Ok(_) => {
                        wave.insert(p);
                    }
                    Err(e) if e.code() == ErrorCode::NotFound => missing.push(p),
                    Err(e) => changes.fail(&p, e.code()),
                }
            }
        }
    }
    let mut visited = BTreeSet::new();
    while !wave.is_empty() && !s.cancelled() {
        let current = std::mem::take(&mut wave).into_iter().collect::<Vec<_>>();
        for chunk in current.chunks(512) {
            s.report("listing", None);
            if s.cancelled() {
                return Ok(changes);
            }
            let results: Vec<_> = s.pool.install(|| {
                chunk
                    .par_iter()
                    .filter_map(|p| {
                        (!cancel.load(std::sync::atomic::Ordering::Relaxed)).then(|| {
                            let result = (|| {
                                if (s.req.mode != ScanMode::Full || !scope.is_empty())
                                    && !fs::canonicalize(root.join(p))?.starts_with(root)
                                {
                                    return Err(ScanError::OutsideRoot);
                                }
                                list(root, p, s.defer_fingerprints)
                            })();
                            (p.clone(), result)
                        })
                    })
                    .collect()
            });
            for (p, result) in results {
                visited.insert(p.clone());
                let mut listing = match result {
                    Ok(l) => l,
                    Err(_) if p.is_empty() => return Err(ScanError::Offline),
                    Err(e) if e.code() == ErrorCode::NotFound => {
                        missing.push(p);
                        continue;
                    }
                    Err(e) => {
                        changes.fail(&p, e.code());
                        continue;
                    }
                };
                for name in &listing.children {
                    let next = child(&p, name);
                    if !covered(ignore, &next)
                        && (s.req.mode == ScanMode::Full || !known.contains_key(&next))
                        && !visited.contains(&next)
                    {
                        wave.insert(next);
                    }
                }
                changes.issues.append(&mut listing.issues);
                s.summary.files_listed += listing.files;
                s.summary.unsupported_archives += listing.unsupported;
                s.found += listing.editions.len();
                if s.req.mode == ScanMode::Full || !known.contains_key(&p) {
                    s.summary.stats.dirs_checked += 1;
                }
                s.summary.stats.dirs_changed += 1;
                changes.listed.insert(p, listing);
            }
        }
        wave.retain(|p| !visited.contains(p));
    }
    for p in known.keys().filter(|p| !p.is_empty() && within(p, scope)) {
        if changes
            .listed
            .get(parent(p))
            .is_some_and(|l| !l.children.contains(leaf(p)))
        {
            changes.removed.insert(p.clone());
        }
    }
    // Windows 可能仍可用旧大小写列出同一目录。以父目录枚举出的原始名字为准。
    changes.listed.retain(|p, _| !covered(&changes.removed, p));
    let mut proofs = BTreeMap::new();
    for path in missing {
        if s.cancelled() {
            return Ok(changes);
        }
        if covered(&changes.removed, &path) {
            continue;
        }
        match confirmed_absent(s, &path, &mut proofs) {
            Ok(true) => {
                changes.removed.insert(path);
            }
            Ok(false) => changes.fail(&path, ErrorCode::Io),
            Err(code) => changes.fail(&path, code),
        }
    }
    Ok(changes)
}
