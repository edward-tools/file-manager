//! 檔案總管的規則與狀態，不呼叫 Windows。

/// 子行程送來這個視窗認不得的事件或狀態（檔案總管更新了，舊視窗還開著）時，那一列寫的字。
pub const STALE: &str = "請重新開啟檔案總管";

pub mod ai_job;
pub mod api;
pub mod archive;
pub mod download;
pub mod drag;
pub mod external;
pub mod fileops;
pub mod format;
pub mod group;
pub mod history;
pub mod layout;
pub mod listing;
pub mod markdown;
pub mod net;
pub mod ops;
pub mod pane;
pub mod path;
pub mod preview;
pub mod recent;
pub mod remote;
pub mod rename_many;
pub mod search;
pub mod settings;
pub mod shell;
pub mod shell_menu;
pub mod site;
pub mod tools;
pub mod workspace;
