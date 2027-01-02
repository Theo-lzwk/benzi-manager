#![forbid(unsafe_code)]
//! 界面与 Tauri 共用的 IPC 线上契约。

mod contract;
mod dto;
mod error;
pub mod generate;

pub use contract::{
    command_scope, event_scope, protocol_scope, Command, Event, IpcScope, COMMANDS, EVENTS,
    MANUAL_COMMAND_SCOPES, PROTOCOL_SCOPES,
};
pub use dto::*;
pub use error::{ErrorCode, IpcError};
