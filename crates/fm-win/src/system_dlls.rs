//! 程式旁邊放的同名 DLL 不可以被載入（免安裝版放在「下載」資料夾時，旁邊什麼都可能有）。

use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_LIBRARY_SEARCH_USER_DIRS, SetDefaultDllDirectories,
};

/// 每個執行檔的 `main` 第一件事：之後用名稱載入的 DLL（含延後載入的匯入）只從 System32 找，
/// 加上元件自己用 `AddDllDirectory` 指定的資料夾（程式資料夾不在內）。
/// 帶完整路徑的載入（右鍵的第三方元件、WebView2）不受影響。
pub fn system_dlls_only() {
    // SAFETY: 只改這個行程的搜尋順序；Windows 10 起一定有。
    let _ = unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)
    };
}
