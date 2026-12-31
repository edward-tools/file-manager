//! 跟別的程式互相拖檔案（Windows 的標準拖放）。這裡只有接口，實作在 `fm-win`。

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::api::FmError;
use crate::drag::Keys;
use crate::ops::Progress;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Copy,
    Move,
    /// 只有來源准許搬走才收（丟進資源回收筒）；不准就是不能放，不退成複製。
    /// 直接動原來的檔案，不另存。
    Take,
}

/// 別的程式拖過來的是什麼。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offer {
    /// 檔案清單；還不是檔案的東西（郵件附件）沒有路徑。
    pub paths: Vec<PathBuf>,
    pub count: usize,
    /// 只能複製：內容還不是檔案（郵件附件）。
    pub copy_only: bool,
}

/// 放下（或貼上）拿到的內容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incoming {
    pub paths: Vec<PathBuf>,
    /// 內容先寫進了這個暫存資料夾（`paths` 在裡面）；用完交給 `FileOps::discard_staging`。
    pub staging: Option<PathBuf>,
    /// 來自剪貼簿時，當時的剪貼簿序號；拖放是 0。
    pub sequence: u32,
}

/// 放下時拿到的東西。
#[derive(Debug)]
pub enum Arrival {
    Ready(Incoming),
    /// 內容在背景讀，讀完才有。
    Coming(Receiving),
}

/// 背景接收中。不要了就設 `cancel`（整個丟掉也一樣），寫到一半的會清掉。
#[derive(Debug)]
pub struct Receiving {
    pub steps: async_channel::Receiver<Step>,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Debug)]
pub enum Step {
    Progress(Progress),
    /// 最後一個。
    Done(Result<Incoming, FmError>),
}

/// 別的程式拖到視窗上時問畫面。座標是視窗內容區的實體像素。
pub trait DropSink {
    /// 游標在這裡放下會怎樣。
    fn over(&self, offer: &Offer, x: i32, y: i32, keys: Keys) -> Effect;
    fn leave(&self);
    /// 放下了。回傳實際接受的做法。
    fn dropped(
        &self,
        offer: &Offer,
        x: i32,
        y: i32,
        keys: Keys,
        content: Result<Arrival, FmError>,
    ) -> Effect;
    /// 拖過來的是網頁上的連結（不是檔案）：放下會不會收。
    fn link_over(&self, x: i32, y: i32) -> bool {
        let _ = (x, y);
        false
    }
    /// 連結放下了。
    fn link_dropped(&self, url: &str, x: i32, y: i32) {
        let _ = (url, x, y);
    }
}

pub trait Exchange: Send + Sync + 'static {
    /// 這個視窗從此接得住別的程式拖來的東西。在畫面那條執行緒呼叫。
    fn register(&self, window: isize, sink: Rc<dyn DropSink>);

    /// 把這些項目拖出視窗。放開滑鼠或取消才回來（期間訊息照常處理），
    /// 在畫面那條執行緒、沒有借著任何畫面狀態時呼叫。
    /// 回傳對方說做了什麼；不管是什麼，原檔都不由我們刪。
    fn drag_out(&self, window: isize, paths: &[PathBuf], copy_only: bool) -> Effect;

    /// 這些路徑裡已經不存在的（搜尋結果、「最近」的清單可能過期）。可能很慢
    /// （網路路徑），在背景呼叫。
    fn missing(&self, paths: &[PathBuf]) -> Vec<PathBuf> {
        paths
            .iter()
            .filter(|p| {
                std::fs::symlink_metadata(p)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod missing_tests {
    use super::*;

    struct Nothing;

    impl Exchange for Nothing {
        fn register(&self, _: isize, _: std::rc::Rc<dyn DropSink>) {}

        fn drag_out(&self, _: isize, _: &[PathBuf], _: bool) -> Effect {
            Effect::None
        }
    }

    #[test]
    fn only_things_that_are_gone_are_reported() {
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let gone = here.with_file_name("沒有這個檔案.txt");
        assert_eq!(Nothing.missing(&[here, gone.clone()]), [gone]);
    }
}
