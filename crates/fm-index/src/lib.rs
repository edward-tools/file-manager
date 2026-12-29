//! 整機檔名清單：緊湊存放、增刪改名搬移、查詢、快照編碼。
//!
//! 名稱一律是「不透明的位元組」（Windows 上是 WTF-8），這裡不解讀編碼，只在比對時轉小寫。

mod codec;
mod query;
mod tree;

pub use codec::{decode, encode};
pub use query::{Hit, Search, search};
pub use tree::{Listing, Meta, NodeId, ROOT, Tree, fold};
