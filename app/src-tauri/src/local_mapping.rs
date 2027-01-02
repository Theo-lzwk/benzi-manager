//! 映射与屏蔽仅操作当前库，本地规则编辑不触发下载或在线检索。
use crate::{error::error, state::Service};
use benzi_core::{error::ErrorCode, local_metadata::mapping};
use benzi_ipc::{
    IpcError, LocalMapping, LocalMappingList, LocalMappingSave, LocalVocabulary, TagsChange,
    TagsChangeArgs,
};

fn convert<T: serde::de::DeserializeOwned>(value: impl serde::Serialize) -> Result<T, IpcError> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|_| error(ErrorCode::Internal))
}

fn failure(cause: benzi_core::error::DbError) -> IpcError {
    if let benzi_core::error::DbError::Conflict(message) = cause {
        return IpcError::new(benzi_ipc::ErrorCode::Conflict, message).with_detail(message);
    }
    if matches!(cause, benzi_core::error::DbError::TagCollections(_)) {
        return crate::error::database(cause);
    }
    error(cause.code())
}

impl Service {
    pub(crate) fn local_vocabulary(
        &self,
        args: LocalMappingList,
    ) -> Result<LocalVocabulary, IpcError> {
        let (dict, _) = self.local_dictionary()?;
        convert(mapping::vocabulary(&self.db, &args.library_uid, &dict).map_err(failure)?)
    }

    pub(crate) fn tags_change(&self, args: TagsChangeArgs) -> Result<TagsChange, IpcError> {
        let (dict, _) = self.local_dictionary()?;
        let commit = args.token.is_some();
        let (plan, ids) = mapping::change(&self.db, convert(args)?, dict).map_err(failure)?;
        if commit {
            self.tag_changed(ids);
        }
        convert(plan)
    }

    pub(crate) fn local_mapping_list(
        &self,
        args: LocalMappingList,
    ) -> Result<Vec<LocalMapping>, IpcError> {
        convert(mapping::list(&self.db, &args.library_uid).map_err(failure)?)
    }

    pub(crate) fn local_mapping_save(
        &self,
        args: LocalMappingSave,
    ) -> Result<Vec<LocalMapping>, IpcError> {
        let saved = mapping::save_confirmed(
            &self.db,
            &args.library_uid,
            convert(args.changes)?,
            benzi_core::local_import::Confirmation {
                revision: args.revision,
                cancel_batch_ids: args.cancel_batch_ids.unwrap_or_default(),
            },
        )
        .map_err(failure)?;
        self.events.suggestions_changed(&self.db);
        convert(saved)
    }
}
