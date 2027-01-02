//! 单作品搜索和确认。网络阶段不持有数据库事务。
use super::{gallery::ipc_error, *};
use benzi_core::{
    db::repo::WorkId,
    plugins::{self, Plugin, PluginError, PluginRequest},
};
use benzi_ipc::{
    MetadataApplyArgs, MetadataApplyResult, MetadataCandidateDto, MetadataPreviewArgs,
    MetadataPreviewDto, MetadataSearchArgs, MetadataSearchResult, MetadataTagDiffDto,
    SourceErrorDto, WorkArgs, WorkOnlineRefDto,
};
use std::sync::atomic::AtomicBool;

fn invalid() -> IpcError {
    error(ErrorCode::InvalidArgument)
}

fn authorize(
    settings: &(bool, plugins::Config),
    id: &str,
    search: bool,
) -> Result<&'static dyn Plugin, IpcError> {
    let p = plugins::find(id).ok_or_else(invalid)?;
    let info = p.info();
    if (!settings.0 && !info.offline) || !settings.1.sources.iter().any(|s| s.id == id && s.enabled)
    {
        return Err(error(ErrorCode::OnlineDisabled));
    }
    if (search && !info.supports_search) || (!search && !info.supports_direct_lookup) {
        return Err(invalid());
    }
    Ok(p)
}

fn identifier(provider: &str, id: &str, extra: Option<&str>) -> Result<String, IpcError> {
    if id.trim().is_empty()
        || (matches!(provider, "eh" | "chaika" | "hitomi" | "offline_eh")
            && !id.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(invalid());
    }
    let json = extra
        .map(serde_json::from_str::<serde_json::Value>)
        .transpose()
        .map_err(|_| invalid())?;
    if provider == "eh" {
        let token = json
            .as_ref()
            .and_then(|j| j["token"].as_str())
            .ok_or_else(invalid)?;
        return Ok(format!("https://e-hentai.org/g/{id}/{token}/"));
    }
    Ok(id.to_owned())
}
impl Service {
    /// 查询本地关联，无需网络权限。
    pub(crate) fn metadata_refs_list(
        &self,
        args: WorkArgs,
    ) -> Result<Vec<WorkOnlineRefDto>, IpcError> {
        Ok(self
            .db
            .read(|conn| online::list_work_refs(conn, WorkId(args.work_id.0)))
            .map_err(database)?
            .into_iter()
            .map(|r| WorkOnlineRefDto {
                provider: r.provider,
                external_id: r.external_id,
                extra_json: r.extra_json,
                fetched_at: r.fetched_at,
            })
            .collect())
    }
    /// 仅查询本次显式选择的来源。
    pub(crate) fn metadata_search(
        &self,
        args: MetadataSearchArgs,
    ) -> Result<MetadataSearchResult, IpcError> {
        self.search_with(args, |p, r| {
            self.execute_plugin_bytes(p, r, &AtomicBool::new(false))
        })
    }
    fn search_with(
        &self,
        args: MetadataSearchArgs,
        send: impl Fn(&dyn Plugin, PluginRequest) -> Result<Vec<u8>, PluginError> + Sync,
    ) -> Result<MetadataSearchResult, IpcError> {
        if args.providers.is_empty() || args.query.trim().is_empty() {
            return Err(invalid());
        }
        let settings = self.plugin_settings()?;
        for id in &args.providers {
            authorize(&settings, id, true)?;
        }
        let (title, pages): (String, Option<u32>) = self
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT title,(SELECT page_count FROM editions
                  WHERE work_id=works.id ORDER BY id LIMIT 1)
                 FROM works WHERE id=?1",
                    [args.work_id.0],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .map_err(database)?;
        let mut all = vec![];
        let mut errors = vec![];
        let priority: Vec<_> = settings.1.sources.iter().map(|s| s.id.clone()).collect();
        for id in priority.iter().filter(|id| args.providers.contains(id)) {
            let p = authorize(&settings, id, true)?;
            let result = if p.info().offline {
                offline_packs::installed(&self.data_dir, id).and_then(|()| {
                    benzi_core::offline_packs::search(&self.data_dir, id, &args.query, 20)
                        .map_err(ipc_error)
                })
            } else {
                p.search_candidates(&args.query, &|r| send(p, r))
                    .map_err(ipc_error)
            };
            match result {
                Ok(items) => all.extend(items),
                Err(e) => errors.push(SourceErrorDto {
                    provider: id.clone(),
                    code: e.code,
                    message: e.message,
                }),
            }
        }
        let candidates = plugins::rank_candidates(all, &title, pages.filter(|n| *n > 0), &priority)
            .into_iter()
            .map(|ranked| {
                let c = ranked.candidate;
                Ok(MetadataCandidateDto {
                    provider: c.provider,
                    external_id: c.external_id,
                    extra_json: c.extra_json,
                    title: c.title,
                    title_jpn: c.title_jpn,
                    category: c.category,
                    page_count: c.page_count,
                    language: c.language,
                    posted_at: c.posted_at,
                    tags_preview: c.tags_preview,
                    page_match: dto::enum_value(ranked.page_match)?,
                    related_providers: ranked.related_providers,
                })
            })
            .collect::<Result<_, IpcError>>()?;
        Ok(MetadataSearchResult { candidates, errors })
    }
    /// 拉取详情并生成只读差异。
    pub(crate) fn metadata_preview(
        &self,
        args: MetadataPreviewArgs,
    ) -> Result<MetadataPreviewDto, IpcError> {
        self.preview_with(args, |p, r| {
            self.execute_plugin(p, r, &AtomicBool::new(false))
        })
    }
    fn preview_with(
        &self,
        args: MetadataPreviewArgs,
        send: impl FnOnce(&dyn Plugin, PluginRequest) -> Result<String, PluginError>,
    ) -> Result<MetadataPreviewDto, IpcError> {
        let p = authorize(&self.plugin_settings()?, &args.provider, false)?;
        let input = match (args.direct_input, args.external_id) {
            (Some(input), None) if args.extra_json.is_none() => input,
            (None, Some(id)) => identifier(&args.provider, &id, args.extra_json.as_deref())?,
            _ => return Err(invalid()),
        };
        let work = WorkId(args.work_id.0);
        let exists = self
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM works WHERE id=?1)",
                    [work],
                    |r| r.get::<_, bool>(0),
                )?)
            })
            .map_err(database)?;
        if !exists {
            return Err(error(ErrorCode::NotFound));
        }
        let m = if p.info().offline {
            offline_packs::installed(&self.data_dir, &args.provider)?;
            benzi_core::offline_packs::lookup(&self.data_dir, &args.provider, &input)
                .map_err(ipc_error)?
        } else {
            let request = p.lookup(&input).map_err(ipc_error)?;
            let body = send(p, request).map_err(ipc_error)?;
            p.metadata(&input, &body).map_err(ipc_error)?
        };
        let (dict, _) = self.local_dictionary()?;
        let rows = self
            .db
            .read(|conn| online::preview(conn, work, &m.provider, &m.raw_tags, &dict))
            .map_err(database)?;
        let tags = rows
            .into_iter()
            .map(|t| {
                Ok(MetadataTagDiffDto {
                    raw_tag: t.raw_tag,
                    namespace: t
                        .namespace
                        .map(|n| dto::enum_value(n.as_str()))
                        .transpose()?,
                    name: t.name,
                    status: dto::enum_value(t.status)?,
                    reason: t.reason.into(),
                    provider: t.provider,
                    default_selected: t.default_selected,
                    online_alias: t.online_alias,
                })
            })
            .collect::<Result<_, IpcError>>()?;
        Ok(MetadataPreviewDto {
            provider: m.provider,
            external_id: m.external_id,
            extra_json: m.extra_json,
            title: m.title,
            title_jpn: m.title_jpn,
            category: m.category,
            page_count: m.page_count,
            tags,
        })
    }
    /// 只使用勾选的原始标签，在事务内重新归类，不信任界面返回的分类。
    pub(crate) fn metadata_apply(
        &self,
        args: MetadataApplyArgs,
    ) -> Result<MetadataApplyResult, IpcError> {
        let plugin = authorize(&self.plugin_settings()?, &args.provider, false)?;
        let input = identifier(
            &args.provider,
            &args.external_id,
            args.extra_json.as_deref(),
        )?;
        if !plugin.info().offline {
            plugin.lookup(&input).map_err(ipc_error)?;
        }
        let (dict, _) = self.local_dictionary()?;
        let reference = online::WorkOnlineRef {
            provider: args.provider,
            external_id: args.external_id,
            extra_json: args.extra_json,
            fetched_at: now_ms(),
        };
        let tags: Vec<_> = args.tags.into_iter().map(|t| t.raw_tag).collect();
        let count = tags.len() as u32;
        let work = WorkId(args.work_id.0);
        let (added, accepted) = self
            .db
            .write(move |tx| online::apply(tx, work, &reference, &tags, &dict, false))
            .map_err(database)?;
        self.events.suggestions_changed(&self.db);
        if accepted.count > 0 {
            self.events.changes(vec![], vec![args.work_id], vec![]);
            self.wake()
        }
        Ok(MetadataApplyResult {
            added_suggestions: (added - accepted.count) as u32,
            auto_accepted: accepted.count as u32,
            skipped: count - added as u32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::net::{HostTransport, Limits, NetGuard};
    use super::*;
    use benzi_ipc::{MetadataApplyTag, WorkId as Id};
    use plugins::Config;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    struct Fake {
        eh: Result<u16, PluginError>,
        calls: AtomicUsize,
    }
    impl HostTransport for Fake {
        fn send_bytes(
            &self,
            req: &PluginRequest,
            config: &Config,
        ) -> Result<(u16, Vec<u8>), PluginError> {
            if req.url.contains("/galleriesindex/") {
                self.calls.fetch_add(1, Relaxed);
                if req.url.ends_with("/version") {
                    return Ok((200, b"123".to_vec()));
                }
                if req.url.ends_with(".index") {
                    let mut root = vec![0; 464];
                    root[..16].copy_from_slice(&[
                        0, 0, 0, 1, 0, 0, 0, 4, 0xa5, 0x65, 0x14, 0x42, 0, 0, 0, 1,
                    ]);
                    root[27] = 8;
                    return Ok((206, root));
                }
                return Ok((206, vec![0, 0, 0, 1, 0, 0, 0, 3]));
            }
            self.send(req, config)
                .map(|(status, text)| (status, text.into_bytes()))
        }
        fn send(&self, req: &PluginRequest, _: &Config) -> Result<(u16, String), PluginError> {
            self.calls.fetch_add(1, Relaxed);
            let row = r#"{"id":2,"title":"合成","tags":["artist:chaika author"]}"#;
            if req.url.contains("chaika.moe/jsearch/") {
                return Ok((200, format!(r#"{{"galleries":[{row}]}}"#)));
            }
            if req.url.contains("chaika.moe/api/") {
                return Ok((200, row.into()));
            }
            if req.url.contains("gold-usergeneratedcontent.net/") {
                return Ok((200,r#"var galleryinfo = {"id":3,"title":"合成第三项","artists":[{"artist":"hitomi author"}]};"#.into()));
            }
            if req.body.is_some() {
                return Ok((200,r#"{"gmetadata":[{"gid":1,"title":"合成","title_jpn":"","category":"Manga","filecount":10,"tags":["artist:synthetic"]}]}"#.into()));
            }
            Ok((self.eh?, String::new()))
        }
    }
    fn mock_send(fake: &Fake, p: &dyn Plugin, r: PluginRequest) -> Result<Vec<u8>, PluginError> {
        let mut config = Config::default();
        for s in &mut config.sources {
            s.enabled = true;
        }
        NetGuard {
            binding: ("synthetic", 1),
            http: fake,
            settings: &|| Ok((true, config.clone())),
            limits: &Limits::new(),
        }
        .execute_bytes(p, r, &AtomicBool::new(false))
    }
    #[test]
    fn isolated_search_and_three_provider_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let state = crate::state::AppState::open(
            benzi_core::config::AppInfo {
                install_mode: benzi_core::config::InstallMode::Portable,
                version: "test",
                data_dir: dir.path().into(),
                library: None,
                library_readable: false,
            },
            |_| {},
        )
        .unwrap();
        let svc = state.service().unwrap();
        let args = MetadataSearchArgs {
            work_id: Id(1),
            query: "合成".into(),
            providers: vec!["eh".into(), "chaika".into(), "hitomi".into()],
        };
        let fake = Fake {
            eh: Ok(451),
            calls: AtomicUsize::new(0),
        };
        assert_eq!(
            svc.search_with(args.clone(), |p, r| mock_send(&fake, p, r))
                .unwrap_err()
                .code,
            benzi_ipc::ErrorCode::OnlineDisabled
        );
        assert_eq!(fake.calls.load(Relaxed), 0);
        svc.db
            .write(|tx| {
                tx.execute_batch(
                    "INSERT INTO works(id,title,title_norm,created_at,updated_at)
                 VALUES(1,'合成','合成',0,0)",
                )?;
                let mut opts = online::settings(tx)?;
                opts.enabled = true;
                online::save_settings(tx, &opts, 1)?;
                let mut config = Config::default();
                for s in &mut config.sources {
                    s.enabled = true;
                }
                plugins::save_config(tx, &config, 1)
            })
            .unwrap();
        for (eh, expected) in [
            (Ok(451), "region_blocked"),
            (Ok(429), "rate_limited"),
            (Err(PluginError::Timeout), "timeout"),
        ] {
            let transport = Fake {
                eh,
                calls: AtomicUsize::new(0),
            };
            let result = svc
                .search_with(args.clone(), |p, r| mock_send(&transport, p, r))
                .unwrap();
            assert!(result.candidates.iter().any(|c| c.provider == "chaika"));
            assert_eq!(result.errors.len(), 1);
            assert_eq!(result.errors[0].provider, "eh");
            assert_eq!(serde_json::json!(result.errors[0].code), expected);
            assert_eq!(transport.calls.load(Relaxed), 6);
            let hit = result
                .candidates
                .iter()
                .find(|c| c.provider == "hitomi")
                .unwrap();
            assert_eq!(hit.tags_preview, ["artist:hitomi author"]);
        }
        for providers in [vec![], vec!["unknown".into()]] {
            assert!(svc
                .search_with(
                    MetadataSearchArgs {
                        providers,
                        ..args.clone()
                    },
                    |p, r| mock_send(&fake, p, r)
                )
                .is_err());
        }
        assert_eq!(fake.calls.load(Relaxed), 0);
        let result = svc
            .search_with(
                MetadataSearchArgs {
                    providers: vec!["chaika".into()],
                    ..args
                },
                |p, r| mock_send(&fake, p, r),
            )
            .unwrap();
        assert!(result.errors.is_empty());
        assert_eq!(fake.calls.load(Relaxed), 1);
        let missing = svc.preview_with(
            MetadataPreviewArgs {
                work_id: Id(2),
                provider: "chaika".into(),
                external_id: Some("2".into()),
                extra_json: None,
                direct_input: None,
            },
            |p, r| {
                mock_send(&fake, p, r)
                    .and_then(|b| String::from_utf8(b).map_err(|_| PluginError::ParseFailed))
            },
        );
        assert_eq!(missing.unwrap_err().code, benzi_ipc::ErrorCode::NotFound);
        assert_eq!(fake.calls.load(Relaxed), 1);
        for (provider, id) in [("eh", "1"), ("chaika", "2"), ("hitomi", "3")] {
            let preview = svc
                .preview_with(
                    MetadataPreviewArgs {
                        work_id: Id(1),
                        provider: provider.into(),
                        external_id: (provider != "hitomi").then(|| id.into()),
                        extra_json: (provider == "eh").then(|| r#"{"token":"abcdef1234"}"#.into()),
                        direct_input: (provider == "hitomi").then(|| "3".into()),
                    },
                    |p, r| {
                        mock_send(&fake, p, r).and_then(|b| {
                            String::from_utf8(b).map_err(|_| PluginError::ParseFailed)
                        })
                    },
                )
                .unwrap();
            assert_eq!(preview.external_id, id);
            assert!(preview.tags[0].raw_tag.starts_with("artist:"));
            assert!(preview.tags[0].default_selected);
            let result = svc
                .metadata_apply(MetadataApplyArgs {
                    work_id: Id(1),
                    provider: preview.provider,
                    external_id: preview.external_id,
                    extra_json: preview.extra_json,
                    tags: vec![MetadataApplyTag {
                        raw_tag: preview.tags[0].raw_tag.clone(),
                    }],
                })
                .unwrap();
            assert_eq!(result.skipped, 0);
            assert_eq!(result.added_suggestions + result.auto_accepted, 1);
            let refs = svc.metadata_refs_list(WorkArgs { work_id: Id(1) }).unwrap();
            assert!(refs
                .iter()
                .any(|r| r.provider == provider && r.external_id == id));
        }
        assert_eq!(
            svc.metadata_refs_list(WorkArgs { work_id: Id(1) })
                .unwrap()
                .len(),
            3
        );
    }
}
