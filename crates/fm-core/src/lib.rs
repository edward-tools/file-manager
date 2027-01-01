//! 檔案總管的規則與狀態，不呼叫 Windows。

/// 子行程送來這個視窗認不得的事件或狀態（檔案總管更新了，舊視窗還開著）時，那一列寫的字。
pub fn stale() -> &'static str {
    crate::t!(shared::stale)
}

/// 這句是不是 [`stale`]（任一語言：可能是別的行程、或切換語言前組的）。
pub fn is_stale(message: &str) -> bool {
    crate::either!(shared::stale).contains(&message)
}

pub mod ai_job;
pub mod ai_log;
pub mod ai_plan;
pub mod ai_upload;
pub mod api;
pub mod archive;
pub mod columns;
pub mod custom;
pub mod download;
pub mod drag;
pub mod drive;
pub mod edit;
pub mod external;
pub mod fileops;
pub mod format;
pub mod group;
pub mod history;
pub mod i18n;
pub mod layout;
pub mod listing;
pub mod markdown;
pub mod mass_rename;
pub mod net;
pub mod ops;
pub mod pane;
pub mod path;
pub mod plan_disk;
pub mod plan_sheet;
pub mod preview;
pub mod recent;
pub mod remote;
pub mod rename_many;
pub mod risky;
pub mod search;
pub mod settings;
pub mod shelf;
pub mod shell;
pub mod shell_menu;
pub mod site;
pub mod space_history;
pub mod tools;
pub mod workspace;
