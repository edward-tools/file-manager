//! 假的「其他程式的項目」：不載入任何外掛，只記下被要求做什麼。給 `--demo` 與測試用。

use super::words::d;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use fm_core::shell_menu::{
    MenuFailure, MenuImage, MenuQuery, MenuReply, ShellEntries, ShellItem, ShellMenu,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuCall {
    Query(MenuQuery),
    Invoke(u64, u32),
    Release,
}

pub type EntriesSender = async_channel::Sender<Result<ShellEntries, MenuFailure>>;

#[derive(Default)]
pub struct DemoShellMenu {
    pub calls: Mutex<Vec<MenuCall>>,
    /// 清單先不給，由測試從 `waiting` 送。
    pub hold: AtomicBool,
    pub waiting: Mutex<Vec<EntriesSender>>,
    /// 下一次查詢或執行要回的錯誤。
    pub fail: Mutex<Option<MenuFailure>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ready<T>(result: Result<T, MenuFailure>) -> MenuReply<T> {
    let (sender, receiver) = async_channel::unbounded();
    let _ = sender.try_send(result);
    receiver
}

/// 示範圖示：一個有顏色的方塊。
fn square(blue: u8, green: u8, red: u8) -> Option<MenuImage> {
    let mut bgra = vec![0u8; 16 * 16 * 4];
    for (index, pixel) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (index % 16, index / 16);
        if (2..14).contains(&x) && (2..14).contains(&y) {
            pixel.copy_from_slice(&[blue, green, red, 255]);
        }
    }
    Some(MenuImage {
        width: 16,
        height: 16,
        bgra,
    })
}

fn item(id: u32, text: &str) -> ShellItem {
    ShellItem {
        id,
        text: text.into(),
        enabled: true,
        ..Default::default()
    }
}

fn line() -> ShellItem {
    ShellItem {
        separator: true,
        ..Default::default()
    }
}

/// 示範的項目。
pub fn demo_entries() -> Vec<ShellItem> {
    let pack = vec![
        item(11, d("加入壓縮檔…", "Add to archive…")),
        item(12, d("加入到「示範.rar」", "Add to \"Demo.rar\"")),
        line(),
        ShellItem {
            children: Some(vec![
                item(21, d("快速", "Fast")),
                item(22, d("最好", "Best")),
            ]),
            ..item(u32::MAX, d("壓縮並寄出", "Compress and email"))
        },
    ];
    vec![
        ShellItem {
            icon: square(200, 120, 0),
            ..item(1, d("用示範編輯器開啟", "Open with Demo Editor"))
        },
        ShellItem {
            icon: square(40, 140, 40),
            children: Some(pack),
            ..item(u32::MAX, d("示範壓縮工具", "Demo archiver"))
        },
        line(),
        ShellItem {
            checked: true,
            ..item(2, d("一律保留在此裝置上", "Always keep on this device"))
        },
        ShellItem {
            checked: true,
            radio: true,
            ..item(3, d("只在線上時可用", "Free up space"))
        },
        ShellItem {
            enabled: false,
            ..item(4, d("還原舊版(V)", "Restore previous versions"))
        },
        line(),
        item(5, d("掃描這個檔案", "Scan this file")),
    ]
}

impl DemoShellMenu {
    pub fn calls(&self) -> Vec<MenuCall> {
        lock(&self.calls).clone()
    }
}

impl ShellMenu for DemoShellMenu {
    fn query(&self, query: MenuQuery) -> MenuReply<ShellEntries> {
        lock(&self.calls).push(MenuCall::Query(query));
        if self.hold.load(Ordering::SeqCst) {
            let (sender, receiver) = async_channel::unbounded();
            lock(&self.waiting).push(sender);
            return receiver;
        }
        ready(match lock(&self.fail).take() {
            Some(failure) => Err(failure),
            None => Ok(ShellEntries {
                token: 7,
                items: demo_entries(),
                unreadable: 0,
            }),
        })
    }

    fn invoke(&self, token: u64, id: u32) -> MenuReply<()> {
        lock(&self.calls).push(MenuCall::Invoke(token, id));
        ready(match lock(&self.fail).take() {
            Some(failure) => Err(failure),
            None => Ok(()),
        })
    }

    fn release(&self) {
        lock(&self.calls).push(MenuCall::Release);
    }
}
