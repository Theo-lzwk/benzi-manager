//! 本子管理器独立跨端 HTTP 服务库（不依赖 Tauri）。
//! 供 Windows 桌面端内嵌启停与未来 NAS 无头服务复用（完整实现见 T-P3-001）。

#![forbid(unsafe_code)]

include!(concat!(env!("OUT_DIR"), "/mobile_assets.rs"));
