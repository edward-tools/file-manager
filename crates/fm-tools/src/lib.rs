//! 工具的核心：找重複、比較資料夾、分割合併、文字編碼與差異、圖片、Git 狀態。
//!
//! 不碰畫面。每個函式都是同步的，呼叫端（畫面、AI）自己放到背景執行緒；
//! `tick` 回傳 `false` 就停手，回 [`ToolError::Cancelled`]。
//! 只有 [`make()`] 會寫出檔案：一律寫到暫存名稱、完成後才改成不存在的名稱，不蓋掉任何東西。

pub mod compare;
pub mod diff;
pub mod dup;
pub mod git;
pub mod image;
pub mod local;
pub mod make;
pub mod split;
pub mod survey;
pub mod text;
mod util;

pub use fm_core::tools::{ToolError, ToolProgress};
pub use local::LocalTools;
pub use make::{Made, make};
pub use util::Tick;
