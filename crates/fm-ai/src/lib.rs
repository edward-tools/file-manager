//! `fm-ai`：經具名管道問檔案總管。
//!
//! 有哪些工具見 `tools`。改檔案的事（解壓、壓縮、掛載）是檔案總管自己做，
//! 白名單全部在檔案總管那一側檢查；這支程式沒有任何權限可言。
//! `wire` 是管道兩端共用的部分，檔案總管（`fm-win`）也用它。
#![cfg(windows)]

/// 跟檔案總管同一份地區設定程式（`fm-win` 相依這個 crate，反過來不行）。
#[allow(dead_code)]
#[path = "../../fm-win/src/locale.rs"]
mod locale;

pub mod client;
pub mod docs;
pub mod explorer;
pub mod fields;
pub mod language;
pub mod mcp;
pub mod tools;
pub mod wire;
