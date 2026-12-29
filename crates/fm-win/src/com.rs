//! COM 初始化。

use std::marker::PhantomData;

use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

/// 持有期間目前執行緒是 STA；丟掉時配對 `CoUninitialize`。
/// 要比同一執行緒上的 COM 物件晚丟，所以一進執行緒就宣告。
pub(crate) struct Com {
    initialized: bool,
    /// 只能在建立它的執行緒丟掉。
    _thread_bound: PhantomData<*const ()>,
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: 本執行緒的 CoInitializeEx 成功過一次，這裡配對一次。
            unsafe { CoUninitialize() };
        }
    }
}

/// 把目前執行緒設成 STA。只給本 crate 自己開的執行緒用。
#[must_use]
pub(crate) fn init_sta() -> Com {
    // SAFETY: 沒有傳指標；重複呼叫或模式衝突只會回傳錯誤碼，不會造成未定義行為。
    let status = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    Com {
        initialized: status.is_ok(),
        _thread_bound: PhantomData,
    }
}

/// STA 之外再啟動 OLE；丟掉時照相反順序收掉。
pub(crate) struct Ole {
    _com: Com,
}

impl Drop for Ole {
    fn drop(&mut self) {
        // SAFETY: 本執行緒的 OleInitialize 成功過一次，這裡配對一次。
        unsafe { OleUninitialize() };
    }
}

pub(crate) fn init_ole() -> windows::core::Result<Ole> {
    let com = init_sta();
    // SAFETY: 沒有傳指標；失敗只回錯誤碼。
    unsafe { OleInitialize(None) }?;
    Ok(Ole { _com: com })
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Com::COINIT_MULTITHREADED;

    use super::*;

    #[test]
    fn ole_reports_an_incompatible_apartment() {
        std::thread::spawn(|| {
            // SAFETY: 在這條測試執行緒初始化，下面配對清理。
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }.unwrap();
            let failed = init_ole().is_err();
            // SAFETY: 配對上面成功的初始化。
            unsafe { CoUninitialize() };
            assert!(failed);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn dropping_the_guard_uninitializes() {
        std::thread::spawn(|| {
            let first = init_sta();
            // 重複初始化（S_FALSE）也要各自配對。
            let second = init_sta();
            drop(second);
            drop(first);
            // 沒有配對的話執行緒仍是 STA，改成 MTA 會失敗。
            // SAFETY: 同 init_sta。
            let status = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            assert!(status.is_ok(), "{status:?}");
            // SAFETY: 配對上一行。
            unsafe { CoUninitialize() };
        })
        .join()
        .unwrap();
    }
}
