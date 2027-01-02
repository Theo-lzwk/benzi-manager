use crate::{
    dto,
    error::database,
    state::{now_ms, Service},
};
use benzi_core::{db::repo::collections, error::DbError};
use benzi_ipc::{self as wire, IpcError};

fn encode(query: wire::LibraryQuery) -> Result<serde_json::Value, IpcError> {
    let min = dto::rating(query.rating_min)?;
    let max = dto::rating(query.rating_max)?;
    if (query.unrated && (min.is_some() || max.is_some()))
        || min.zip(max).is_some_and(|(low, high)| low > high)
    {
        return Err(database(DbError::InvalidArgument("合集评分条件无效")));
    }
    serde_json::to_value(query).map_err(|_| database(DbError::InvalidArgument("合集查询无效")))
}

impl Service {
    pub(crate) fn collections_list(&self) -> Result<Vec<wire::SmartCollection>, IpcError> {
        let rows = self
            .db
            .read(collections::list)
            .map_err(database)?
            .into_iter()
            .map(|mut row| {
                let query: wire::LibraryQuery = serde_json::from_value(row.query.take())
                    .map_err(|_| database(DbError::InvalidArgument("合集查询无效")))?;
                Ok((row, query))
            })
            .collect::<Result<Vec<_>, IpcError>>()?;
        self.with_search(|view| {
            rows.into_iter()
                .map(|(row, query)| {
                    let (count, covers) =
                        Self::read_library(&query, |q, expand| view.collection(q, expand))?;
                    let preview_covers = covers
                        .into_iter()
                        .map(crate::library::preview_dto)
                        .collect();
                    Ok(wire::SmartCollection {
                        preview_covers: Some(preview_covers),
                        id: row.id,
                        name: row.name,
                        query,
                        count,
                        tags: row
                            .tags
                            .into_iter()
                            .map(dto::tag)
                            .collect::<Result<_, _>>()?,
                        missing_tags: row.missing_tags,
                        series_name: row.series_name,
                    })
                })
                .collect()
        })
    }

    pub(crate) fn collections_create(
        &self,
        args: wire::CollectionCreateArgs,
    ) -> Result<wire::CollectionArgs, IpcError> {
        let query = encode(args.query)?;
        self.db
            .write(move |tx| collections::create(tx, &args.name, query, now_ms()))
            .map(|id| wire::CollectionArgs { id })
            .map_err(database)
    }

    pub(crate) fn collections_update(
        &self,
        args: wire::CollectionUpdateArgs,
    ) -> Result<(), IpcError> {
        let query = args.query.map(encode).transpose()?;
        self.db
            .write(move |tx| {
                collections::update(tx, args.id, args.name.as_deref(), query, now_ms())
            })
            .map_err(database)
    }

    pub(crate) fn collections_delete(&self, args: wire::CollectionArgs) -> Result<(), IpcError> {
        self.db
            .write(move |tx| collections::delete(tx, args.id))
            .map_err(database)
    }

    pub(crate) fn collections_move(&self, args: wire::CollectionMoveArgs) -> Result<(), IpcError> {
        self.db
            .write(move |tx| collections::move_to(tx, args.id, args.position, now_ms()))
            .map_err(database)
    }
}
