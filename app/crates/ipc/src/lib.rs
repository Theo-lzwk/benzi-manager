#![forbid(unsafe_code)]
//! 界面与 Tauri 共用的 IPC 线上契约。

mod contract;
mod dto;
mod error;
pub mod generate;

pub use contract::{Command, Event, COMMANDS, EVENTS};
pub use dto::*;
pub use error::{ErrorCode, IpcError};
