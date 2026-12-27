use crate::{
    dto::enum_value,
    error::database,
    library::core_namespace,
    state::{now_ms, Service},
};
use benzi_core::db::repo::{jobs, suggestions as repo, WorkId};
use benzi_ipc as wire;
use wire::IpcError;

fn item(row: repo::Item) -> Result<wire::SuggestionDto, IpcError> {
    Ok(wire::SuggestionDto {
        id: row.id,
        namespace: enum_value(row.namespace.as_str())?,
        name: row.name,
        confidence: row.confidence,
        origin: enum_value(row.origin.as_str())?,
    })
}

impl Service {
    pub(crate) fn suggestions_summary(&self) -> Result<wire::SuggestionsSummaryDto, IpcError> {
        let summary = self.db.read(repo::summary).map_err(database)?;
        Ok(wire::SuggestionsSummaryDto {
            total: summary.total,
            works: summary.works,
            by_namespace: summary
                .by_namespace
                .into_iter()
                .map(|row| {
                    Ok(wire::SuggestionsNamespaceDto {
                        namespace: enum_value(row.namespace.as_str())?,
                        count: row.count,
                        high: row.high,
                    })
                })
                .collect::<Result<_, IpcError>>()?,
        })
    }

    pub(crate) fn suggestions_list(
        &self,
        args: wire::SuggestionsListArgs,
    ) -> Result<wire::SuggestionsPage, IpcError> {
        let filter = repo::Filter {
            namespace: args.namespace.map(core_namespace),
            high_only: args.high_only,
        };
        let page = self
            .db
            .read(|conn| repo::list(conn, filter, args.cursor.map(WorkId), args.limit))
            .map_err(database)?;
        Ok(wire::SuggestionsPage {
            works: page
                .works
                .into_iter()
                .map(|row| {
                    Ok(wire::WorkSuggestionsDto {
                        work_id: wire::WorkId(row.work_id.0),
                        title: row.title,
                        cover_rev: row.cover_rev,
                        edition_id: row.edition_id.map(|id| wire::EditionId(id.0)),
                        items: row.items.into_iter().map(item).collect::<Result<_, _>>()?,
                    })
                })
                .collect::<Result<_, IpcError>>()?,
            next: page.next.map(|id| id.0),
        })
    }

    pub(crate) fn suggestions_for_work(
        &self,
        args: wire::WorkArgs,
    ) -> Result<Vec<wire::SuggestionDto>, IpcError> {
        self.db
            .read(|conn| repo::for_work(conn, WorkId(args.work_id.0)))
            .map_err(database)?
            .into_iter()
            .map(item)
            .collect()
    }

    pub(crate) fn suggestions_accept(
        &self,
        args: wire::SuggestionIdsArgs,
    ) -> Result<u32, IpcError> {
        let accepted = self
            .db
            .write(move |tx| repo::accept(tx, &args.ids, now_ms()))
            .map_err(database)?;
        Ok(self.accepted(accepted))
    }

    pub(crate) fn suggestions_accept_non_local(
        &self,
        args: wire::SuggestionIdsArgs,
    ) -> Result<u32, IpcError> {
        let accepted = self
            .db
            .write(move |tx| repo::accept_non_local(tx, &args.ids, now_ms()))
            .map_err(database)?;
        Ok(self.accepted(accepted))
    }

    pub(crate) fn suggestions_reject(
        &self,
        args: wire::SuggestionIdsArgs,
    ) -> Result<u32, IpcError> {
        let count = self
            .db
            .write(move |tx| repo::reject(tx, &args.ids, now_ms()))
            .map_err(database)?;
        if count != 0 {
            self.events.suggestions_changed(&self.db);
        }
        Ok(count as u32)
    }

    pub(crate) fn suggestions_accept_where(
        &self,
        args: wire::SuggestionsFilterArgs,
    ) -> Result<u32, IpcError> {
        let filter = repo::Filter {
            namespace: args.namespace.map(core_namespace),
            high_only: args.high_only,
        };
        let accepted = self
            .db
            .write(move |tx| repo::accept_where(tx, filter, now_ms()))
            .map_err(database)?;
        Ok(self.accepted(accepted))
    }

    pub(crate) fn suggestions_rebuild(&self) -> Result<wire::JobId, IpcError> {
        let id = self
            .db
            .write(|tx| jobs::enqueue_suggestions(tx, &[], now_ms()))
            .map_err(database)?;
        self.wake();
        Ok(wire::JobId(id.0))
    }

    fn accepted(&self, result: repo::Accepted) -> u32 {
        if result.count != 0 {
            // 接受在线建议时新增的英文别名可能已排入全库重建任务。
            self.wake();
            self.events.suggestions_changed(&self.db);
            self.events.changes(
                vec![],
                result
                    .works
                    .into_iter()
                    .map(|id| wire::WorkId(id.0))
                    .collect(),
                vec![],
            );
        }
        result.count as u32
    }
}
