use super::*;
use benzi_core::plugins::{self, Plugin, PluginError as E};
use benzi_core::{db::repo::WorkId, online::Gallery};
use benzi_ipc::{GalleryCandidate, GalleryFetchArgs, GallerySearchArgs};
use std::sync::atomic::AtomicBool;
fn code(e: E) -> ErrorCode {
    match e {
        E::Disabled | E::SourceDisabled => ErrorCode::OnlineDisabled,
        E::RegionBlocked => ErrorCode::RegionBlocked,
        E::RateLimited => ErrorCode::RateLimited,
        E::Timeout => ErrorCode::Timeout,
        E::Cancelled => ErrorCode::Cancelled,
        E::Network => ErrorCode::Network,
        E::ParseFailed => ErrorCode::ParseFailed,
        E::NotFound => ErrorCode::NotFound,
        E::InvalidInput | E::HostNotAllowed => ErrorCode::InvalidArgument,
    }
}
pub(super) fn ipc_error(e: E) -> IpcError {
    error(code(e))
}
fn eh() -> Result<&'static dyn Plugin, IpcError> {
    plugins::find("eh").ok_or_else(|| error(ErrorCode::Internal))
}
fn parse_search(body: &str) -> Result<Vec<GalleryCandidate>, ErrorCode> {
    plugins::find("eh")
        .ok_or(ErrorCode::Internal)?
        .candidates(body)
        .map_err(code)?
        .into_iter()
        .map(|c| {
            let extra: serde_json::Value =
                serde_json::from_str(c.extra_json.as_deref().ok_or(ErrorCode::ParseFailed)?)
                    .map_err(|_| ErrorCode::ParseFailed)?;
            Ok(GalleryCandidate {
                gid: c.external_id.parse().map_err(|_| ErrorCode::ParseFailed)?,
                token: extra["token"]
                    .as_str()
                    .ok_or(ErrorCode::ParseFailed)?
                    .into(),
                title: c.title,
                pages: c.page_count.ok_or(ErrorCode::ParseFailed)?,
                language: c.language.unwrap_or_default(),
                uploaded: extra["uploaded"].as_str().unwrap_or_default().into(),
            })
        })
        .collect()
}
impl Service {
    pub(crate) fn gallery_search(
        &self,
        args: GallerySearchArgs,
    ) -> Result<Vec<GalleryCandidate>, IpcError> {
        let q = args.query.trim();
        if q.is_empty() {
            return Err(error(ErrorCode::InvalidArgument));
        }
        let request = eh()?.search(q).map_err(ipc_error)?;
        let body = self
            .execute_plugin(eh()?, request, &AtomicBool::new(false))
            .map_err(ipc_error)?;
        parse_search(&body).map_err(error)
    }
    pub(crate) fn gallery_fetch(&self, args: GalleryFetchArgs) -> Result<bool, IpcError> {
        self.check_online()?;
        let work = WorkId(args.work_id.0);
        let gallery = match args.link {
            Some(link) => Gallery::parse(&link).ok_or_else(|| error(ErrorCode::InvalidArgument))?,
            None => match self
                .db
                .read(|c| online::remembered(c, work))
                .map_err(database)?
            {
                Some(g) => g,
                None => return Ok(false),
            },
        };
        let input = format!("https://e-hentai.org/g/{}/{}/", gallery.gid, gallery.token);
        let request = eh()?.lookup(&input).map_err(ipc_error)?;
        let body = self
            .execute_plugin(eh()?, request, &AtomicBool::new(false))
            .map_err(ipc_error)?;
        let tags = eh()?.metadata(&input, &body).map_err(ipc_error)?.raw_tags;
        let (dict, _) = self.vocabulary()?;
        let accepted = self
            .db
            .write(move |tx| online::import(tx, work, &gallery, &tags, &dict, now_ms()))
            .map_err(database)?;
        self.events.suggestions_changed(&self.db);
        if accepted.count > 0 {
            self.events.changes(vec![], vec![args.work_id], vec![]);
            self.wake()
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::net::{HostTransport, Limits, NetGuard};
    use super::*;
    use benzi_core::plugins::{Config, PluginRequest};
    use std::cell::Cell;
    enum Request<'a> {
        Search(&'a str),
        Data(&'a Gallery),
    }
    fn request(
        http: &dyn HostTransport,
        req: Request<'_>,
        enabled: impl Fn() -> Result<(), IpcError>,
        limits: &Limits,
    ) -> Result<String, IpcError> {
        let plugin = eh()?;
        let request = match req {
            Request::Search(q) => plugin.search(q),
            Request::Data(g) => {
                plugin.lookup(&format!("https://e-hentai.org/g/{}/{}/", g.gid, g.token))
            }
        }
        .map_err(ipc_error)?;
        NetGuard {
            binding: ("synthetic", 1),
            http,
            settings: &|| Ok((enabled().is_ok(), Config::default())),
            limits,
        }
        .execute(plugin, request, &AtomicBool::new(false))
        .map_err(ipc_error)
    }
    fn data(body: &str, gid: u32) -> Result<Vec<String>, ErrorCode> {
        plugins::find("eh")
            .unwrap()
            .metadata(&format!("https://e-hentai.org/g/{gid}/abcde00001/"), body)
            .map(|m| m.raw_tags)
            .map_err(code)
    }
    const HTML: &str = include_str!("../../../crates/core/tests/gallery.html");
    const JSON: &str = include_str!("../../../crates/core/tests/gallery.json");
    struct Fake<'a>(u16, &'a str, Cell<usize>);
    impl HostTransport for Fake<'_> {
        fn send(&self, _: &PluginRequest, _: &Config) -> Result<(u16, String), E> {
            self.2.set(self.2.get() + 1);
            if self.0 == 0 {
                return Err(E::Network);
            }
            Ok((self.0, self.1.to_owned()))
        }
    }
    #[test]
    fn search_and_metadata() {
        let limiter = Limits::new();
        let fake = Fake(200, HTML, Cell::new(0));
        let html = request(&fake, Request::Search("合成"), || Ok(()), &limiter).unwrap();
        let rows = parse_search(&html.repeat(12)).unwrap();
        assert_eq!(rows.len(), 10);
        let r = &rows[0];
        assert_eq!(
            (
                r.gid,
                r.token.as_str(),
                r.pages,
                r.title.as_str(),
                r.language.as_str(),
                r.uploaded.as_str()
            ),
            (
                4000000001,
                "abcde00001",
                24,
                "Synthetic & 甲",
                "japanese",
                "2031-03-04 12:34"
            )
        );
        assert!(parse_search("No hits found").unwrap().is_empty());
        assert_eq!(
            parse_search("<main>changed</main>").unwrap_err(),
            ErrorCode::ParseFailed
        );
        let g = Gallery {
            gid: r.gid,
            token: r.token.clone(),
        };
        let json = request(
            &Fake(200, JSON, Cell::new(0)),
            Request::Data(&g),
            || Ok(()),
            &limiter,
        )
        .unwrap();
        assert_eq!(
            data(&json, g.gid).unwrap(),
            ["artist:synthetic blue", "other:synthetic"]
        );
        assert_eq!(data(&json, 4000000002), Err(ErrorCode::NotFound));
        assert_eq!(data("{}", g.gid), Err(ErrorCode::ParseFailed));
    }
    #[test]
    fn thumbnail_cards_keep_their_own_fields() {
        let cards = r#"<div class="gl1t">
            <a href="https://e-hentai.org/g/4000000001/abcde00001/"><div class="glink">合成甲</div></a>
            <div>1 page</div></div>
            <div class="gl1t extra">
            <a href="https://e-hentai.org/g/4000000002/abcde00002/"><div class="glink">合成乙</div></a>
            <div>12 pages</div></div>"#;
        let rows = parse_search(cards).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].title.as_str(), rows[0].pages), ("合成甲", 1));
        assert_eq!((rows[1].gid, rows[1].pages), (4000000002, 12));
    }
    #[test]
    fn titles_are_not_status_messages_or_metadata() {
        let limiter = Limits::new();
        let html = HTML.replace(
            "Synthetic &amp; &#x7532;",
            "No hits found: Too Many Requests",
        );
        let fake = Fake(200, &html, Cell::new(0));
        let body = request(&fake, Request::Search("合成"), || Ok(()), &limiter).unwrap();
        assert_eq!(parse_search(&body).unwrap().len(), 1);
        let json = JSON.replace("Synthetic", "Temporarily Banned");
        let gallery = Gallery {
            gid: 4000000001,
            token: "abcde00001".into(),
        };
        let fake = Fake(200, &json, Cell::new(0));
        let body = request(&fake, Request::Data(&gallery), || Ok(()), &limiter).unwrap();
        assert_eq!(data(&body, gallery.gid).unwrap().len(), 2);
        let html = HTML.replace("Synthetic &amp; &#x7532;", "2035-01-02") + "<div>999 pages</div>";
        let rows = parse_search(&html).unwrap();
        assert_eq!(rows[0].uploaded, "2031-03-04 12:34");
        assert_eq!(rows[0].pages, 24);
    }
    #[test]
    fn disabled_and_failures_never_retry() {
        for (status, body, code) in [
            (451, "Too Many Requests", ErrorCode::RegionBlocked),
            (429, "", ErrorCode::RateLimited),
            (503, "", ErrorCode::RateLimited),
            (200, "Too Many Requests", ErrorCode::RateLimited),
            (404, "", ErrorCode::Network),
            (404, "Too Many Requests", ErrorCode::RateLimited),
            (0, "", ErrorCode::Network),
        ] {
            let fake = Fake(status, body, Cell::new(0));
            let limiter = Limits::new();
            assert!(request(
                &fake,
                Request::Search("x"),
                || Err(error(ErrorCode::OnlineDisabled)),
                &limiter
            )
            .is_err());
            assert_eq!(fake.2.get(), 0);
            assert_eq!(
                request(&fake, Request::Search("x"), || Ok(()), &limiter)
                    .unwrap_err()
                    .code,
                crate::error::wire_code(code)
            );
            assert_eq!(fake.2.get(), 1);
        }
    }
}
