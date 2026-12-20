//! 基于读连接或写事务的类型化数据库操作。
//! 将写操作的错误传回事务调用方，由调用方回滚整个事务。

pub mod collections;
pub mod duplicates;
pub mod editions;
pub mod favorites;
pub mod folders;
pub mod history;
pub mod jobs;
pub mod recycle;
pub mod remote;
pub mod roots;
pub mod scans;
pub mod settings;
pub mod stats;
pub mod suggestions;
pub mod tag_aliases;
pub mod tags;
pub mod thumbs;
pub mod works;

use crate::error::{DbError, ErrorCode};
use rusqlite::{
    types::{FromSql, FromSqlError, FromSqlResult, ToSqlOutput, ValueRef},
    OptionalExtension, ToSql, Transaction,
};
use unicode_normalization::UnicodeNormalization;

macro_rules! ids {
    ($($name:ident),+ $(,)?) => {
        $(
            #[doc = concat!("数据库标识 ", stringify!($name), "。")]
            #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
            pub struct $name(pub i64);

            impl FromSql for $name {
                fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                    value.as_i64().map(Self)
                }
            }

            impl ToSql for $name {
                fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                    self.0.to_sql()
                }
            }
        )+
    };
}

ids!(
    VolumeId,
    RootId,
    DirId,
    WorkId,
    EditionId,
    TagId,
    SeriesId,
    FolderRuleId,
    JobId,
    ScanRunId
);

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            /// 返回数据库中的字符串表示。
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }

            pub(crate) fn parse(value: &str) -> Option<Self> {
                match value {
                    $($wire => Some(Self::$variant)),+,
                    _ => None,
                }
            }
        }

        impl rusqlite::types::FromSql for $name {
            fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
                Self::parse(value.as_str()?).ok_or(rusqlite::types::FromSqlError::InvalidType)
            }
        }

        impl rusqlite::ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
                Ok(self.as_str().into())
            }
        }
    };
}
use text_enum;

impl FromSql for ErrorCode {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Self::parse(value.as_str()?).ok_or(FromSqlError::InvalidType)
    }
}

impl ToSql for ErrorCode {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

pub(crate) fn normalize(value: &str) -> String {
    value.nfkc().collect::<String>().to_lowercase()
}

fn check_path(value: &str) -> Result<(), DbError> {
    if !value.is_empty()
        && (value.contains(['\\', ':', '\0'])
            || value.split('/').any(|part| matches!(part, "" | "." | "..")))
    {
        return Err(DbError::InvalidArgument("路径须为使用 / 分隔的相对路径"));
    }
    Ok(())
}

fn check_batch<T>(items: &[T]) -> Result<(), DbError> {
    if items.len() > super::MAX_BATCH_SIZE {
        return Err(DbError::InvalidArgument("单批最多 1,000 条记录"));
    }
    Ok(())
}

fn check_dir(tx: &Transaction<'_>, root: RootId, dir: Option<DirId>) -> Result<(), DbError> {
    if let Some(dir) = dir {
        tx.query_row(
            "SELECT id FROM dirs WHERE id=?1 AND root_id=?2",
            (dir, root),
            |_| Ok(()),
        )
        .optional()?
        .ok_or(DbError::InvalidArgument("目录必须属于同一个根"))?;
    }
    Ok(())
}
