//! 使用小额度而非实际分配大内存。超限必须显式失败，既不留半份倒排表，也不重复开包。
use super::*;

mod fanout;
mod prior;
mod protection;

fn limited(f: &Fixture, bytes: usize) {
    *f.index.cache.lock().unwrap() = Cache {
        budget: Budget::limited(bytes),
        ..Default::default()
    };
}

fn too_many(f: &Fixture, word: &str) {
    let err = f.try_count(word).unwrap_err();
    assert!(budget::is_exceeded(&err));
    assert!(err.to_string().contains("启用本地元数据"));
}

fn changed(f: &Fixture) {
    f.index.changed(&WatchBatch {
        root_id: RootId(1),
        scope: WatchScope::Directories(vec!["1".into()]),
    });
}

#[test]
fn oversized_unique_terms_fail_once_then_events_authority_or_reopen_can_rebuild() {
    let f = Fixture::sized(6);
    f.index
        .db
        .write(|tx| {
            tx.execute("UPDATE works SET notes='本库随笔' WHERE id=1", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(f.count("初始"), 6);
    let base = f.index.cache.lock().unwrap().budget.used();
    limited(&f, base + 4096);
    let path = f.root.path().join("root/1/版本.zip");
    let many = (0..128)
        .map(|i| format!("样本{i:03}"))
        .collect::<Vec<_>>()
        .join(",other:");
    fs::write(&path, pack(&many)).unwrap();
    let gate = Barrier::new(8);
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                gate.wait();
                too_many(&f, "书 -样本");
            });
        }
    });
    too_many(&f, "本库随笔");
    assert_eq!(f.stats(), (1, 1));
    {
        let cache = f.index.cache.lock().unwrap();
        assert!(cache.over_limit.is_some() && cache.fields.is_none());
        assert!(
            cache.words.capacity() == 0 && cache.files.capacity() == 0 && cache.budget.used() == 0
        );
    }
    assert_eq!(f.count("title:书"), 6);
    assert_eq!(f.count(""), 6);
    assert_eq!(f.stats(), (1, 1));
    fs::write(&path, pack("恢复")).unwrap();
    // 未监视时重开即可重试；原服务同计划尚不能获知无通知的改动。
    too_many(&f, "恢复");
    let fresh = DesktopIndex::new(f.index.db.clone());
    let opens = Cell::new(0);
    fresh
        .read(
            ["恢复"],
            || f.volumes(),
            |p| {
                opens.set(opens.get() + 1);
                f.serial(p)
            },
            || false,
            |_| Ok(()),
        )
        .unwrap();
    assert_eq!(opens.get(), 6);
    changed(&f);
    assert_eq!(f.count("恢复"), 1);
    fs::write(&path, pack(&many)).unwrap();
    changed(&f);
    too_many(&f, "样本");
    let before = f.stats();
    f.enable(false);
    assert_eq!(f.count("本库随笔"), 1);
    assert_eq!(f.count("书 -样本"), 6);
    assert_eq!(f.stats(), before);
    fs::write(&path, pack("再授权")).unwrap();
    f.enable(true);
    assert_eq!(f.count("再授权"), 1);
    assert_eq!(f.stats().0, before.0 + 6);
}

#[test]
fn postings_folded_terms_and_mapping_workspace_count_toward_the_limit() {
    let f = Fixture::sized(4);
    assert_eq!(f.count("初始"), 4);
    let files = f.index.cache.lock().unwrap().budget.used();
    // 文件证据恰好能放下。建立作品关联、折叠字段等还需额外空间。
    limited(&f, files);
    too_many(&f, "书");
    assert_eq!(f.stats().0, 4);
    too_many(&f, "初始");
    assert_eq!(f.stats().0, 4);
    // 去掉一个版本改变计划后，即使没有监视事件也能重新尝试。
    f.index
        .db
        .write(|tx| {
            tx.execute("UPDATE editions SET status='missing' WHERE id=4", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(f.count("初始"), 3);
    assert_eq!(f.stats().0, 7);
    // 仅正式标签表扩大，文件均未改动。预估已有解析器工作表须在构建前拒绝。
    f.index.db.write(|tx|{
        for i in 1..=10 {
            tx.execute("INSERT INTO tags(namespace,name,name_norm,created_at) VALUES('content',?1,?1,1)", [format!("正式{i}")])?;
        }
        Ok(())
    }).unwrap();
    too_many(&f, "初始");
    assert_eq!(f.stats().0, 7);
    limited(&f, files + 8192);
    assert_eq!(f.count("初始"), 3);
}

#[test]
fn rotating_edits_release_retired_words_and_rebuilt_fields() {
    let f = Fixture::sized(3);
    assert_eq!(f.count("初始"), 3);
    let base = f.index.cache.lock().unwrap().budget.used();
    limited(&f, base + 2048);
    let path = f.root.path().join("root/1/版本.zip");
    for i in 0..50 {
        let word = if i % 2 == 0 {
            format!("变更{i:03}")
        } else {
            format!("改{i:03}")
        };
        fs::write(&path, pack(&word)).unwrap();
        changed(&f);
        assert_eq!(f.count(&word), 1);
        let cache = f.index.cache.lock().unwrap();
        assert_eq!(cache.words.len(), 2);
        assert_eq!(
            cache.budget.used(),
            base + word_bytes(&format!("other:{word}"))
        );
        assert!(cache.retired.is_empty());
    }
}

#[test]
fn one_byte_short_or_an_inflight_copy_cannot_leave_partial_or_permanent_results() {
    let f = Fixture::sized(4);
    assert_eq!(f.count("初始"), 4);
    let mut low = f.index.cache.lock().unwrap().budget.used();
    let mut high = low + 4096;
    // 在同一临时库上找出包含原词、关联、解析与折叠的实际估算边界。
    while high - low > 1 {
        let limit = (high + low) / 2;
        limited(&f, limit);
        match f.try_count("初始") {
            Ok(4) => high = limit,
            Err(e) if budget::is_exceeded(&e) => low = limit,
            _ => panic!("必须返回全部命中或明确超限"),
        }
    }
    limited(&f, low);
    too_many(&f, "初始");
    limited(&f, high);
    assert_eq!(f.count("初始"), 4);
    f.index
        .read(
            ["初始"],
            || f.volumes(),
            |p| f.serial(p),
            || false,
            |_| {
                thread::scope(|scope| {
                    scope
                        .spawn(|| {
                            // 历史查询保留一份结果。新快照的估算必须包含它，但旧读者释放后可立即重试。
                            f.index
                                .db
                                .write(|tx| {
                                    tx.execute("UPDATE works SET notes='随笔' WHERE id=1", [])?;
                                    Ok(())
                                })
                                .unwrap();
                            let err = f.try_count("随笔").unwrap_err();
                            assert!(
                                matches!(err, DbError::Conflict(_)) && !budget::is_exceeded(&err)
                            );
                            let cache = f.index.cache.lock().unwrap();
                            assert!(cache.over_limit.is_none());
                            assert_eq!(cache.retired.len(), 1);
                        })
                        .join()
                        .unwrap();
                });
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(f.count("随笔"), 1);
    assert_eq!(f.count("初始"), 4);
    assert_eq!(f.stats().0, 4);
    assert!(f.index.cache.lock().unwrap().retired.is_empty());
}

#[test]
fn oversized_plan_releases_paths_and_does_not_repeat_the_query_until_a_new_snapshot() {
    let f = Fixture::sized(4);
    assert_eq!(f.count("初始"), 4);
    let base = f.index.cache.lock().unwrap().budget.used();
    limited(&f, base + 2048);
    assert_eq!(f.count("初始"), 4);
    let (previous, word) = {
        let cache = f.index.cache.lock().unwrap();
        (
            Arc::downgrade(cache.active.as_ref().unwrap()),
            Arc::downgrade(cache.words.iter().next().unwrap()),
        )
    };
    f.index.db.write(|tx|{
        tx.execute_batch("WITH RECURSIVE ids(i) AS (VALUES(5) UNION ALL SELECT i+1 FROM ids WHERE i<30)
            INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
            SELECT i,1,1,printf('%d.zip',i),'测试','zip',0,1,1,1,1,1 FROM ids")?;
        Ok(())
    }).unwrap();
    too_many(&f, "初始");
    assert!(previous.upgrade().is_none() && word.upgrade().is_none());
    let loads = {
        let cache = f.index.cache.lock().unwrap();
        let marked = cache.plan.as_ref().unwrap();
        assert!(
            marked.value.storage.is_none()
                && marked.value.files.capacity() == 0
                && marked.value.roots.is_empty()
        );
        assert_eq!(marked.readers.len(), 4);
        assert!(
            cache.active.is_none() && cache.words.capacity() == 0 && cache.files.capacity() == 0
        );
        cache.plan_loads
    };
    for _ in 0..8 {
        too_many(&f, "书");
    }
    assert_eq!(f.index.cache.lock().unwrap().plan_loads, loads);
    assert_eq!(f.stats(), (4, 4));
    assert_eq!(f.count("title:书"), 4);
    let second = Fixture::sized(4);
    assert_eq!(second.count("初始"), 4);
    f.index
        .db
        .write(|tx| {
            tx.execute("UPDATE editions SET status='missing' WHERE id>4", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(f.count("初始"), 4);
    assert_eq!(f.stats(), (8, 8));
}
