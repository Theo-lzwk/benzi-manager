use benzi_core::{
    db::repo::{RootId, VolumeId},
    watch::{WatchBatch, WatchScope},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const RETRY: Duration = Duration::from_secs(30);

pub(crate) trait Factory {
    type Watch;
    fn readable(&self, path: &Path) -> bool;
    fn start(&self, root: RootId, path: &Path, generation: u64) -> Option<Self::Watch>;
}

struct Entry<W> {
    volume: VolumeId,
    path: PathBuf,
    watch: Option<W>,
    generation: u64,
    retry_at: Option<Instant>,
    scan_on_attach: bool,
}

pub(crate) struct Watchers<F: Factory> {
    factory: F,
    entries: BTreeMap<RootId, Entry<F::Watch>>,
    generation: u64,
}

// 一个范围对应一个扫描任务。空范围表示整个根目录。
pub(crate) struct Check {
    pub(crate) root: RootId,
    pub(crate) volume: VolumeId,
    pub(crate) subtree: Option<String>,
    pub(crate) reason: &'static str,
}

impl<F: Factory> Watchers<F> {
    pub(crate) fn new(factory: F) -> Self {
        Self {
            factory,
            entries: BTreeMap::new(),
            generation: 0,
        }
    }

    pub(crate) fn online(
        &mut self,
        root: RootId,
        volume: VolumeId,
        path: PathBuf,
        now: Instant,
        scan: bool,
    ) -> Option<Check> {
        if self.is_attached(root, &path) {
            return None;
        }
        self.remove(root);
        self.entries.insert(
            root,
            Entry {
                volume,
                path,
                watch: None,
                generation: 0,
                retry_at: None,
                scan_on_attach: scan,
            },
        );
        self.attach(root, now, "根目录上线")
    }

    pub(crate) fn is_attached(&self, root: RootId, path: &Path) -> bool {
        self.entries
            .get(&root)
            .is_some_and(|entry| entry.path == path && entry.watch.is_some())
    }

    pub(crate) fn remove(&mut self, root: RootId) {
        self.entries.remove(&root);
    }

    pub(crate) fn unavailable(&mut self, root: RootId, path: PathBuf, now: Instant) {
        if let Some(entry) = self.entries.get_mut(&root) {
            entry.path = path;
            entry.watch = None;
            entry.scan_on_attach = true;
            entry.retry_at.get_or_insert(now + RETRY);
        }
    }

    pub(crate) fn offline(&mut self, volume: VolumeId) {
        self.entries.retain(|_, entry| entry.volume != volume);
    }

    pub(crate) fn stop(&mut self) {
        self.entries.clear();
    }

    pub(crate) fn refresh(&mut self, now: Instant) -> Vec<Check> {
        let active: Vec<_> = self
            .entries
            .iter_mut()
            .filter_map(|(&root, entry)| {
                entry.watch.take()?;
                entry.scan_on_attach = true;
                Some(root)
            })
            .collect();
        active
            .into_iter()
            .filter_map(|root| self.attach(root, now, "设置变更"))
            .collect()
    }

    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.entries
            .values()
            .filter_map(|entry| entry.retry_at)
            .min()
    }

    pub(crate) fn retry_due(&mut self, now: Instant) -> Vec<Check> {
        let due: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.retry_at.is_some_and(|at| at <= now))
            .map(|(&root, _)| root)
            .collect();
        due.into_iter()
            .filter_map(|root| self.attach(root, now, "重试订阅"))
            .collect()
    }

    pub(crate) fn batch(&mut self, batch: WatchBatch, generation: u64, now: Instant) -> Vec<Check> {
        let root = batch.root_id;
        let Some(entry) = self
            .entries
            .get_mut(&root)
            .filter(|entry| entry.generation == generation && entry.watch.is_some())
        else {
            return vec![];
        };
        let volume = entry.volume;
        match batch.scope {
            WatchScope::Directories(paths) => paths
                .into_iter()
                .map(|path| Check {
                    root,
                    volume,
                    subtree: Some(path),
                    reason: "目录有变动",
                })
                .collect(),
            WatchScope::Overflow => vec![Check {
                root,
                volume,
                subtree: None,
                reason: "通知缺失或定期重挂",
            }],
            WatchScope::Terminated => {
                entry.watch = None;
                entry.scan_on_attach = true;
                self.attach(root, now, "订阅中断").into_iter().collect()
            }
        }
    }

    fn attach(&mut self, root: RootId, now: Instant, reason: &'static str) -> Option<Check> {
        let entry = self.entries.get_mut(&root)?;
        self.generation += 1;
        let generation = self.generation;
        entry.watch = if self.factory.readable(&entry.path) {
            self.factory.start(root, &entry.path, generation)
        } else {
            None
        };
        entry.generation = generation;
        if entry.watch.is_none() {
            entry.retry_at = Some(now + RETRY);
            return None;
        }
        entry.retry_at = None;
        log::info!("监控挂载 root={} 原因={reason}", root.0);
        std::mem::take(&mut entry.scan_on_attach).then_some(Check {
            root,
            volume: entry.volume,
            subtree: None,
            reason,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Stub {
        live: std::rc::Rc<Cell<usize>>,
        failures: Cell<usize>,
    }
    struct Subscription(std::rc::Rc<Cell<usize>>);
    impl Drop for Subscription {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }
    impl Factory for Stub {
        type Watch = Subscription;
        fn readable(&self, _: &Path) -> bool {
            let remaining = self.failures.get();
            self.failures.set(remaining.saturating_sub(1));
            remaining == 0
        }
        fn start(&self, _: RootId, _: &Path, _: u64) -> Option<Self::Watch> {
            self.live.set(self.live.get() + 1);
            Some(Subscription(self.live.clone()))
        }
    }

    fn recovery(failures: usize) {
        let live = std::rc::Rc::new(Cell::new(0));
        let mut watchers = Watchers::new(Stub {
            live: live.clone(),
            failures: Cell::new(0),
        });
        let start = Instant::now();
        let root = RootId(1);
        let volume = VolumeId(2);
        let path = PathBuf::from("synthetic");
        assert!(watchers
            .online(root, volume, path.clone(), start, false)
            .is_none());
        assert_eq!(live.get(), 1);
        watchers.factory.failures.set(failures);
        let terminated = WatchBatch {
            root_id: root,
            scope: WatchScope::Terminated,
        };
        let mut checks = watchers.batch(terminated.clone(), 1, start);
        for step in 1..=failures {
            assert_eq!(live.get(), 0);
            assert!(watchers
                .retry_due(start + RETRY * step as u32 - Duration::from_secs(1))
                .is_empty());
            checks.extend(watchers.retry_due(start + RETRY * step as u32));
        }
        assert_eq!(live.get(), 1);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].root, root);
        assert!(checks[0].subtree.is_none());
        assert!(watchers.batch(terminated, 1, start).is_empty());
        assert!(watchers.online(root, volume, path, start, true).is_none());
        assert_eq!(live.get(), 1);
        watchers.remove(root);
        assert!(watchers.deadline().is_none());
        assert_eq!(live.get(), 0);
    }

    #[test]
    fn reattaches_immediately_and_checks_the_whole_root_once() {
        recovery(0);
    }

    #[test]
    fn reattaches_after_two_unavailable_checks_and_checks_the_whole_root_once() {
        recovery(2);
    }
}
