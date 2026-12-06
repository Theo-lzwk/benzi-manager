use crate::{
    error::database,
    jobs,
    state::{now_ms, Service},
};
use benzi_core::{
    db::repo::{
        folders::{self, DirKind, FolderChild, FolderMeaning, FolderRuleInput, RuleSource},
        jobs as repo, roots, settings, RootId,
    },
    error::DbError,
    folders as rules,
};
use benzi_ipc as wire;

macro_rules! convert_enum {
    ($to:path, $from:path, $value:expr, $($variant:ident),+ $(,)?) => {{
        use $to as To;
        use $from as From;
        match $value { $(From::$variant => To::$variant),+ }
    }};
}

fn rule_dto(
    meaning: FolderMeaning,
    value: Option<String>,
    source: RuleSource,
) -> wire::FolderRuleDto {
    wire::FolderRuleDto {
        meaning: convert_enum!(
            wire::FolderMeaning,
            FolderMeaning,
            meaning,
            None,
            Acquired,
            Event,
            Rating,
            Author,
            Circle,
            Type,
            PersonalTag,
            Series,
            Single,
            AuthorContainer,
            TopicContainer,
            Ignore
        ),
        value,
        source: convert_enum!(
            wire::FolderRuleSource,
            RuleSource,
            source,
            Manual,
            Suggested
        ),
    }
}

impl Service {
    pub(crate) fn folders_list(
        &self,
        args: wire::FoldersArgs,
    ) -> Result<Vec<wire::FolderNodeDto>, wire::IpcError> {
        let root = RootId(args.root_id.0);
        let parent = args.parent.as_deref().unwrap_or("");
        self.db
            .read(|conn| {
                let view = conn.unchecked_transaction()?;
                let info = roots::get(&view, root)?.ok_or(DbError::NotFound)?;
                let ratings = settings::get(&view)?.heart_ratings;
                let parent_meaning = folders::get_rule(&view, root, parent)?
                    .filter(|(_, _, source)| *source == RuleSource::Manual)
                    .map(|(meaning, _, _)| meaning);
                let in_single = rules::inside_single(&view, root, parent, &info.display_name)?;
                let mut nodes = Vec::new();
                for FolderChild {
                    dir,
                    has_children,
                    book_count,
                    direct_books,
                    scan_time,
                } in folders::list_children(&view, root, parent)?
                {
                    let snapshot = dir.snapshot;
                    let rule = folders::get_rule(&view, root, &snapshot.rel_path)?
                        .map(|(meaning, value, source)| rule_dto(meaning, value, source));
                    let suggestion = rules::suggest(
                        snapshot.kind,
                        &snapshot.rel_path,
                        &info.display_name,
                        parent_meaning,
                        scan_time,
                        ratings,
                        rules::SuggestionContents {
                            direct_books,
                            in_single,
                        },
                    );
                    if !matches!(snapshot.kind, DirKind::Category | DirKind::Multivolume)
                        && rule.is_none()
                        && suggestion.is_none()
                    {
                        continue;
                    }
                    let (suggested, suggested_tags) = match suggestion {
                        Some(suggestion) => {
                            let tags = (!suggestion.tags.is_empty()).then(|| {
                                suggestion
                                    .tags
                                    .into_iter()
                                    .map(|(namespace, name)| {
                                        format!("{}:{name}", namespace.as_str())
                                    })
                                    .collect()
                            });
                            (
                                Some(rule_dto(
                                    suggestion.meaning,
                                    suggestion.value,
                                    suggestion.source,
                                )),
                                tags,
                            )
                        }
                        None => (None, None),
                    };
                    let name = snapshot
                        .rel_path
                        .rsplit('/')
                        .next()
                        .unwrap_or_default()
                        .to_owned();
                    nodes.push(wire::FolderNodeDto {
                        root_id: args.root_id,
                        rel_path: snapshot.rel_path,
                        name,
                        kind: convert_enum!(
                            wire::DirKind,
                            DirKind,
                            snapshot.kind,
                            Book,
                            Category,
                            Multivolume,
                            Other
                        ),
                        has_children,
                        book_count,
                        rule,
                        suggested,
                        suggested_tags,
                    });
                }
                Ok(nodes)
            })
            .map_err(database)
    }

    pub(crate) fn folder_rule_set(
        &self,
        args: wire::FolderRuleArgs,
    ) -> Result<wire::JobId, wire::IpcError> {
        let root = RootId(args.root_id.0);
        let meaning = convert_enum!(
            FolderMeaning,
            wire::FolderMeaning,
            args.meaning,
            None,
            Acquired,
            Event,
            Rating,
            Author,
            Circle,
            Type,
            PersonalTag,
            Series,
            Single,
            AuthorContainer,
            TopicContainer,
            Ignore
        );
        let value = rules::validate_value(meaning, args.value.as_deref()).map_err(database)?;
        let removing = self.removing_roots.clone();
        let id = self
            .db
            .write(move |tx| {
                let info = roots::get(tx, root)?.ok_or(DbError::NotFound)?;
                if !jobs::root_is_active(&removing, root) {
                    return Err(DbError::NotFound);
                }
                let existing = folders::get_rule(tx, root, &args.rel_path)?;
                let kind = folders::dir_kind(tx, root, &args.rel_path)?.ok_or(DbError::NotFound)?;
                if !matches!(kind, DirKind::Category | DirKind::Multivolume)
                    && existing.is_none()
                    && !(rules::has_series_heading(&args.rel_path)
                        && folders::has_archive_pair(tx, root, &args.rel_path)?)
                {
                    return Err(DbError::InvalidArgument("规则仅适用于分类或多卷目录"));
                }
                let now = now_ms();
                let was_ignored = existing.is_some_and(|(old, _, _)| old == FolderMeaning::Ignore);
                folders::upsert_rule(
                    tx,
                    &FolderRuleInput {
                        root_id: root,
                        rel_path: args.rel_path,
                        meaning,
                        value,
                        source: RuleSource::Manual,
                        updated_at: now,
                    },
                )?;
                if was_ignored != (meaning == FolderMeaning::Ignore) {
                    // 每次切换忽略状态都重新扫描，避免合并到已读取旧规则的扫描。
                    let mut scan = jobs::scan_job(root, info.volume_id, wire::ScanMode::Full, None);
                    scan.dedupe_key = None;
                    repo::enqueue(tx, &scan, now)?;
                }
                repo::enqueue_folder_rules(tx, root, now)
            })
            .map_err(database)?;
        self.wake();
        Ok(wire::JobId(id.0))
    }
}
