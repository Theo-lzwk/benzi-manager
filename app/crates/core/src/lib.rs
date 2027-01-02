//! 本子管理器核心库。

#![forbid(unsafe_code)]

pub mod ad_removal;
pub mod ads;
pub mod clock;
pub mod config;
pub mod db;
pub mod error;
pub mod fingerprint;
pub mod folders;
pub mod gloss;
pub mod index_copy;
pub mod jobs;
pub mod local_import;
pub mod local_metadata;
pub mod naming;
pub mod offline_packs;
pub mod online;
pub mod pages;
pub mod plugins;
pub mod protocol;
pub mod query;
pub mod reading_tags;
pub mod remote_access;
pub mod scan;
pub mod suggestions;
pub mod thumbs;
pub mod volumes;
pub mod watch;
