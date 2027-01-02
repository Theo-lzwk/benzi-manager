use crate::{registry::Record, selection::Context};
use benzi_core::db::{repo::suggestions, LibraryDb};
use benzi_ipc::*;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        mpsc::{self, RecvTimeoutError, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, serde::Serialize)]
#[serde(untagged)]
pub(crate) enum Event {
    Progress(ScanProgress),
    Finished(ScanSummary),
    Gloss(GlossUpdated),
    Favorites,
    Library(LibraryChanged),
    Suggestions(SuggestionsChanged),
    Thumbs(ThumbReady),
    Jobs(JobsSummary),
    Volume(VolumeDto),
    Services(ServicesStatus),
}

pub(crate) struct Delivery {
    pub(crate) context: Context,
    pub(crate) event: Event,
}

type Sink = Box<dyn Fn(Delivery) + Send>;

/// 目前只有主窗口接收业务事件。投递线程不持有服务、窗口或登记锁。
#[derive(Default)]
pub(crate) struct Router {
    selected: Mutex<Option<Context>>,
    sink: Mutex<Option<Sink>>,
}

impl Router {
    pub(crate) fn install(&self, sink: impl Fn(Delivery) + Send + 'static) {
        *self.sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(sink));
    }

    pub(crate) fn select(&self, context: Option<&Context>) {
        *self.selected.lock().unwrap_or_else(|e| e.into_inner()) = context.cloned();
    }

    pub(crate) fn close(&self) {
        self.select(None);
        self.sink.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    fn current(&self, context: &Context) -> bool {
        self.selected
            .lock()
            .is_ok_and(|v| v.as_ref() == Some(context))
    }

    fn deliver(&self, context: &Context, event: Event) {
        if let Ok(sink) = self.sink.lock() {
            if let Some(sink) = sink.as_ref().filter(|_| self.current(context)) {
                // 窗口提交与 WebView 接收仍可能交错，接收端必须再比对原代次。
                sink(Delivery {
                    context: context.clone(),
                    event,
                });
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct Events {
    sender: Sender<Option<Delivery>>,
    ordered: Arc<Mutex<()>>,
    router: Arc<Router>,
    uid: Arc<str>,
    generation: u64,
}

impl Events {
    #[cfg(test)]
    pub(crate) fn start(sink: impl Fn(Event) + Send + 'static) -> std::io::Result<Self> {
        let router = Arc::new(Router::default());
        router.install(move |delivery| sink(delivery.event));
        router.select(Some(&Context {
            library_uid: "0".repeat(32),
            data_generation: 1,
            selection_epoch: 1,
        }));
        Self::scoped(&Record::legacy("0".repeat(32), 1), router)
    }

    pub(crate) fn scoped(record: &Record, router: Arc<Router>) -> std::io::Result<Self> {
        let (sender, receive) = mpsc::channel::<Option<Delivery>>();
        let events = Self {
            sender,
            ordered: Arc::default(),
            router: router.clone(),
            uid: record.library_uid.as_str().into(),
            generation: record.data_generation,
        };
        thread::Builder::new()
            .name("benzi-events".into())
            .spawn(move || {
                let mut pending = Pending::default();
                let mut epoch: Option<Context> = None;
                loop {
                    let now = Instant::now();
                    if let Some(context) = epoch.as_ref() {
                        for event in pending.flush(now) {
                            router.deliver(context, event);
                        }
                    }
                    let input = if let Some(deadline) = pending.deadline() {
                        receive.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    } else {
                        receive.recv().map_err(|_| RecvTimeoutError::Disconnected)
                    };
                    match input {
                        Ok(Some(Delivery { context, event })) => {
                            if !router.current(&context) {
                                continue;
                            }
                            if epoch.as_ref() != Some(&context) {
                                // 合并、节流和去重记录都不得跨越一次选择。
                                pending = Pending::default();
                                epoch = Some(context.clone());
                            }
                            if let Some(event) = pending.push(event, Instant::now()) {
                                router.deliver(&context, event);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(None) | Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })?;
        Ok(events)
    }

    pub(crate) fn send(&self, event: Event) {
        self.send_for(None, event);
    }

    /// 阅读写线程仅核验路由器的选择快照，不等待库锁或窗口锁。
    pub(crate) fn selected(&self, context: &Context) -> bool {
        context.library_uid == *self.uid
            && context.data_generation == self.generation
            && self.router.current(context)
    }

    fn send_for(&self, expected: Option<&Context>, event: Event) {
        // 只取得轻量选择快照，不回调窗口或登记。后台作业可能正持有根或数据库锁。
        if let Ok(selected) = self.router.selected.lock() {
            if let Some(context) = selected
                .as_ref()
                .filter(|c| c.library_uid == *self.uid && c.data_generation == self.generation)
                .filter(|c| expected.is_none_or(|ctx| ctx == *c))
            {
                let _ = self.sender.send(Some(Delivery {
                    context: context.clone(),
                    event,
                }));
            }
        }
    }

    pub(crate) fn stop(&self) {
        let _ = self.sender.send(None);
    }

    pub(crate) fn apply_log_level(&self, level: Option<benzi_core::db::repo::settings::LogLevel>) {
        if let Ok(selected) = self.router.selected.lock() {
            if selected
                .as_ref()
                .is_some_and(|c| c.library_uid == *self.uid && c.data_generation == self.generation)
            {
                crate::logging::apply_level(level);
            }
        }
    }

    pub(crate) fn changes(&self, added: Vec<WorkId>, updated: Vec<WorkId>, removed: Vec<WorkId>) {
        self.send(Event::Library(LibraryChanged {
            added,
            updated,
            removed,
            reset: false,
        }));
    }

    pub(crate) fn updated(&self, id: WorkId) {
        self.changes(vec![], vec![id], vec![]);
    }

    pub(crate) fn suggestions_changed(&self, db: &LibraryDb) {
        self.suggestions_for(db, None);
    }

    /// 文档重载可在不切换库的情况下换代，通知不能跟随新页面。
    pub(crate) fn reading_changed(&self, db: &LibraryDb, context: &Context, work: Option<WorkId>) {
        if let Some(id) = work {
            self.send_for(
                Some(context),
                Event::Library(LibraryChanged {
                    added: vec![],
                    updated: vec![id],
                    removed: vec![],
                    reset: false,
                }),
            );
        }
        self.suggestions_for(db, Some(context));
    }

    // 仅新批量关联与单标签删除。计数等候期间也可能换文档，逐条按原选择投递。
    pub(crate) fn existing_tags_changed(
        &self,
        db: &LibraryDb,
        context: &Context,
        updated: Vec<WorkId>,
    ) {
        self.suggestions_for(db, Some(context));
        self.send_for(
            Some(context),
            Event::Library(LibraryChanged {
                added: vec![],
                updated,
                removed: vec![],
                reset: false,
            }),
        );
    }

    pub(crate) fn tag_deleted(&self, context: &Context) {
        self.send_for(
            Some(context),
            Event::Library(LibraryChanged {
                added: vec![],
                updated: vec![],
                removed: vec![],
                reset: true,
            }),
        );
    }

    fn suggestions_for(&self, db: &LibraryDb, expected: Option<&Context>) {
        // 按读取快照的顺序入队，避免旧计数覆盖并发提交后的新计数。
        if let Ok(_ordered) = self.ordered.lock() {
            if let Ok(total) = db.read(suggestions::total) {
                self.send_for(expected, Event::Suggestions(SuggestionsChanged { total }));
            }
        }
    }

    pub(crate) fn reset(&self) {
        self.send(Event::Library(LibraryChanged {
            added: vec![],
            updated: vec![],
            removed: vec![],
            reset: true,
        }));
    }
}

#[derive(Clone, Copy)]
enum Change {
    Added,
    Updated,
    Removed,
}

#[derive(Default)]
struct Pending {
    progress: HashMap<JobId, Instant>,
    library_at: Option<Instant>,
    library: BTreeMap<i64, Change>,
    reset: bool,
    thumbs_at: Option<Instant>,
    thumbs: BTreeMap<i64, ThumbReadyItem>,
    jobs: Option<JobsSummary>,
    last_jobs: Option<(Instant, JobsSummary)>,
    suggestions: Option<SuggestionsChanged>,
    last_suggestions: Option<Instant>,
}

impl Pending {
    fn push(&mut self, event: Event, now: Instant) -> Option<Event> {
        match event {
            Event::Progress(progress) => {
                if self
                    .progress
                    .get(&progress.job_id)
                    .is_some_and(|&last| now.duration_since(last) < Duration::from_millis(250))
                {
                    return None;
                }
                self.progress.insert(progress.job_id, now);
                Some(Event::Progress(progress))
            }
            Event::Finished(finished) => {
                self.progress.remove(&finished.job_id);
                Some(Event::Finished(finished))
            }
            Event::Library(changed) => {
                self.library_at
                    .get_or_insert(now + Duration::from_millis(250));
                self.reset |= changed.reset;
                for (ids, change) in [
                    (changed.added, Change::Added),
                    (changed.updated, Change::Updated),
                    (changed.removed, Change::Removed),
                ] {
                    for id in ids {
                        if self.reset {
                            break;
                        }
                        use Change::*;
                        match (self.library.get(&id.0), change) {
                            (Some(Added), Removed) => {
                                self.library.remove(&id.0);
                            }
                            (Some(Added | Removed), Updated) => {}
                            (Some(Removed), Added) => {
                                self.library.insert(id.0, Updated);
                            }
                            _ => {
                                self.library.insert(id.0, change);
                            }
                        }
                        self.reset = self.library.len() > 1_000;
                    }
                }
                if self.reset {
                    self.library.clear();
                }
                None
            }
            Event::Thumbs(ready) => {
                self.thumbs_at
                    .get_or_insert(now + Duration::from_millis(100));
                self.thumbs.extend(
                    ready
                        .items
                        .into_iter()
                        .map(|item| (item.edition_id.0, item)),
                );
                None
            }
            Event::Jobs(summary) => {
                if self
                    .last_jobs
                    .as_ref()
                    .is_some_and(|(_, last)| *last == summary)
                {
                    self.jobs = None;
                    return None;
                }
                if self
                    .last_jobs
                    .as_ref()
                    .is_some_and(|(last, _)| now.duration_since(*last) < Duration::from_secs(1))
                {
                    self.jobs = Some(summary);
                    return None;
                }
                self.jobs = None;
                self.last_jobs = Some((now, summary.clone()));
                Some(Event::Jobs(summary))
            }
            Event::Suggestions(changed) => {
                if self
                    .last_suggestions
                    .is_some_and(|last| now.duration_since(last) < Duration::from_secs(1))
                {
                    self.suggestions = Some(changed);
                    return None;
                }
                self.suggestions = None;
                self.last_suggestions = Some(now);
                Some(Event::Suggestions(changed))
            }
            Event::Gloss(_) | Event::Favorites | Event::Volume(_) | Event::Services(_) => {
                Some(event)
            }
        }
    }

    fn jobs_deadline(&self) -> Option<Instant> {
        self.jobs.as_ref()?;
        self.last_jobs
            .as_ref()
            .map(|(last, _)| *last + Duration::from_secs(1))
    }

    fn deadline(&self) -> Option<Instant> {
        [
            self.library_at,
            self.thumbs_at,
            self.jobs_deadline(),
            self.suggestions_deadline(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn suggestions_deadline(&self) -> Option<Instant> {
        self.suggestions.as_ref()?;
        self.last_suggestions
            .map(|last| last + Duration::from_secs(1))
    }

    fn flush(&mut self, now: Instant) -> Vec<Event> {
        let mut result = Vec::new();
        if self.library_at.is_some_and(|at| at <= now) {
            self.library_at = None;
            let mut changed = LibraryChanged {
                added: vec![],
                updated: vec![],
                removed: vec![],
                reset: std::mem::take(&mut self.reset),
            };
            for (id, change) in std::mem::take(&mut self.library) {
                match change {
                    Change::Added => &mut changed.added,
                    Change::Updated => &mut changed.updated,
                    Change::Removed => &mut changed.removed,
                }
                .push(WorkId(id));
            }
            if changed.reset
                || !changed.added.is_empty()
                || !changed.updated.is_empty()
                || !changed.removed.is_empty()
            {
                result.push(Event::Library(changed));
            }
        }
        if self.thumbs_at.is_some_and(|at| at <= now) {
            self.thumbs_at = None;
            result.push(Event::Thumbs(ThumbReady {
                items: std::mem::take(&mut self.thumbs).into_values().collect(),
            }));
        }
        if self.jobs_deadline().is_some_and(|at| at <= now) {
            if let Some(summary) = self.jobs.take() {
                self.last_jobs = Some((now, summary.clone()));
                result.push(Event::Jobs(summary));
            }
        }
        if self.suggestions_deadline().is_some_and(|at| at <= now) {
            if let Some(changed) = self.suggestions.take() {
                self.last_suggestions = Some(now);
                result.push(Event::Suggestions(changed));
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_events_keep_the_latest_total_at_one_second_spacing() {
        let mut pending = Pending::default();
        let now = Instant::now();
        let event = |total| Event::Suggestions(SuggestionsChanged { total });
        assert!(matches!(
            pending.push(event(7), now),
            Some(Event::Suggestions(SuggestionsChanged { total: 7 }))
        ));
        assert!(pending
            .push(event(8), now + Duration::from_millis(200))
            .is_none());
        assert!(pending
            .push(event(6), now + Duration::from_millis(400))
            .is_none());
        assert!(pending.flush(now + Duration::from_millis(999)).is_empty());
        assert!(matches!(
            pending.flush(now + Duration::from_secs(1)).as_slice(),
            [Event::Suggestions(SuggestionsChanged { total: 6 })]
        ));
    }

    #[test]
    fn merges_library_and_covers_with_separate_deadlines() {
        let now = Instant::now();
        let mut pending = Pending::default();
        for n in [1, 2] {
            pending.push(
                Event::Library(LibraryChanged {
                    added: vec![WorkId(n)],
                    updated: vec![WorkId(n)],
                    removed: vec![],
                    reset: false,
                }),
                now,
            );
            pending.push(
                Event::Thumbs(ThumbReady {
                    items: vec![ThumbReadyItem {
                        edition_id: EditionId(1),
                        rev: n.to_string(),
                    }],
                }),
                now,
            );
        }
        assert!(pending.flush(now + Duration::from_millis(99)).is_empty());
        assert!(
            matches!(&pending.flush(now + Duration::from_millis(100))[..],
            [Event::Thumbs(t)] if t.items.len() == 1 && t.items[0].rev == "2")
        );
        assert!(
            matches!(&pending.flush(now + Duration::from_millis(250))[..],
            [Event::Library(changed)] if changed.added == [WorkId(1), WorkId(2)] && changed.updated.is_empty())
        );
    }

    #[test]
    fn emits_reset_after_1000_unique_works() {
        let now = Instant::now();
        let mut pending = Pending::default();
        pending.push(
            Event::Library(LibraryChanged {
                added: (1..=1001).map(WorkId).collect(),
                updated: vec![],
                removed: vec![],
                reset: false,
            }),
            now,
        );
        assert!(
            matches!(&pending.flush(now + Duration::from_millis(250))[..],
            [Event::Library(changed)] if changed.reset && changed.added.is_empty())
        );
    }

    #[test]
    fn throttles_each_scan_and_changed_job_summaries() {
        let now = Instant::now();
        let mut pending = Pending::default();
        let progress = |id| {
            Event::Progress(ScanProgress {
                job_id: JobId(id),
                root_id: RootId(1),
                mode: ScanMode::Full,
                phase: ScanPhase::Checking,
                dirs_done: 0,
                dirs_total: None,
                editions_found: 0,
            })
        };
        assert!(pending.push(progress(1), now).is_some());
        assert!(pending
            .push(progress(1), now + Duration::from_millis(249))
            .is_none());
        assert!(pending.push(progress(2), now).is_some());
        assert!(pending
            .push(progress(1), now + Duration::from_millis(250))
            .is_some());
        let jobs = |running| {
            Event::Jobs(JobsSummary {
                queued: (0, 0, 0, 0),
                running,
                failed: 0,
                paused: false,
                applying_folder_rules: false,
                phases: vec![],
            })
        };
        assert!(pending.push(jobs(1), now).is_some());
        assert!(pending
            .push(jobs(1), now + Duration::from_millis(10))
            .is_none());
        assert!(pending
            .push(jobs(2), now + Duration::from_millis(20))
            .is_none());
        assert!(pending
            .push(jobs(3), now + Duration::from_millis(30))
            .is_none());
        assert!(
            matches!(&pending.flush(now + Duration::from_secs(1))[..], [Event::Jobs(s)] if s.running == 3)
        );
    }

    #[test]
    fn jobs_event_deduplication_includes_phase_counts() {
        let now = Instant::now();
        let mut pending = Pending::default();
        let jobs = |done| {
            Event::Jobs(JobsSummary {
                queued: (0, 0, 1, 0),
                running: 0,
                failed: 0,
                paused: false,
                applying_folder_rules: false,
                phases: vec![PhaseProgress {
                    phase: JobPhase::Cover,
                    queued: 1,
                    running: 0,
                    done,
                    failed: 0,
                }],
            })
        };

        assert!(pending.push(jobs(0), now).is_some());
        assert!(pending
            .push(jobs(1), now + Duration::from_millis(10))
            .is_none());
        assert!(matches!(
            &pending.flush(now + Duration::from_secs(1))[..],
            [Event::Jobs(summary)] if summary.phases[0].done == 1
        ));
    }

    #[test]
    fn emits_one_job_summary_for_each_folder_activity_change_with_equal_counts() {
        let now = Instant::now();
        let mut pending = Pending::default();
        let jobs = |applying_folder_rules| {
            Event::Jobs(JobsSummary {
                queued: (0, 0, 1, 0),
                running: 0,
                failed: 0,
                paused: true,
                applying_folder_rules,
                phases: vec![],
            })
        };
        assert!(pending.push(jobs(false), now).is_some());
        for (second, active) in [(1, true), (2, false)] {
            let at = now + Duration::from_secs(second);
            assert!(pending
                .push(jobs(active), at - Duration::from_millis(1))
                .is_none());
            assert!(matches!(
                &pending.flush(at)[..],
                [Event::Jobs(summary)] if summary.applying_folder_rules == active
            ));
            assert!(pending.push(jobs(active), at).is_none());
            assert!(pending.flush(at + Duration::from_secs(1)).is_empty());
        }
    }
}
