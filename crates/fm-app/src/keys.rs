//! 快速鍵。
//!
//! `FileList` 是清單欄的鍵盤環境：單鍵快速鍵只綁在這裡，輸入框有焦點時自然不作用。
//! `Fm` 是整個視窗。

use gpui_kit::*;

pub const APP: &str = "Fm";
pub const LIST: &str = "FileList";
/// 清單欄裡正在打改名框：清單的快速鍵全部不作用。
pub const EDITING: &str = "FileListEditing";
/// 選單與對話框。
pub const OVERLAY: &str = "Overlay";
/// Tab 走得到的按鈕：焦點在上面時，Enter、空白鍵是按它，不是開清單裡的檔案。
pub const BUTTON: &str = "Button";
/// 左側欄有鍵盤焦點時。
pub const SIDE: &str = "SideBar";
/// 「看內容」視窗的清單。
pub const ARCHIVE_LIST: &str = "ArchiveList";
/// 右鍵選單（另外也帶 `OVERLAY`）。
pub const MENU: &str = "Menu";

actions!(
    fm,
    [
        NewTab,
        CloseTab,
        ReopenTab,
        QuickGo,
        CommandPalette,
        NextTab,
        PreviousTab,
        ToggleDual,
        ToggleSync,
        OpenManual,
        EditAddress,
        FocusFilter,
        FocusSearch,
        ToggleHidden,
        OpenNewWindow,
        ShowProperties,
        OpenContextMenu,
        Refresh,
        GoBack,
        GoForward,
        GoUp,
        CopyPath,
        OpenItem,
        OpenInNewTab,
        TogglePreview,
        CancelList,
        SelectAll,
        InvertSelection,
        SelectSameType,
        CursorUp,
        CursorDown,
        CursorLeft,
        CursorRight,
        CursorHome,
        CursorEnd,
        PageUp,
        PageDown,
        ExtendUp,
        ExtendDown,
        ExtendLeft,
        ExtendRight,
        ExtendHome,
        ExtendEnd,
        ExtendPageUp,
        ExtendPageDown,
        FileCopy,
        FileCut,
        FilePaste,
        FileUndo,
        FileRename,
        FileDelete,
        FileDeleteForever,
        FileNewFolder,
        DismissOverlay,
        LeaveButton,
        FocusSidebar,
        LeaveSidebar,
        MenuUp,
        MenuDown,
        MenuLeft,
        MenuRight,
        MenuEnter,
    ]
);

/// Ctrl+1～9。
#[derive(Clone, PartialEq, Action)]
#[action(namespace = fm, no_json)]
pub struct GoToTab(pub usize);

pub fn bind(cx: &mut App) {
    let app = Some(APP);
    let list = Some(LIST);
    cx.bind_keys([
        KeyBinding::new("enter", NoAction, Some(BUTTON)),
        KeyBinding::new("space", NoAction, Some(BUTTON)),
        // 焦點在按鈕上：Esc 回清單；Backspace 不當成「上一層」。
        KeyBinding::new("escape", LeaveButton, Some(BUTTON)),
        KeyBinding::new("backspace", NoAction, Some(BUTTON)),
        KeyBinding::new("ctrl-l", EditAddress, app),
        KeyBinding::new("ctrl-f", FocusFilter, app),
        KeyBinding::new("ctrl-e", FocusFilter, app),
        KeyBinding::new("f3", FocusFilter, app),
        KeyBinding::new("alt-d", EditAddress, app),
        KeyBinding::new("f4", EditAddress, app),
        KeyBinding::new("ctrl-n", OpenNewWindow, app),
        KeyBinding::new("ctrl-shift-f", FocusSearch, app),
        KeyBinding::new("f9", ToggleDual, app),
        KeyBinding::new("f1", OpenManual, app),
        KeyBinding::new("ctrl-h", ToggleHidden, app),
        KeyBinding::new("ctrl-t", NewTab, list),
        KeyBinding::new("ctrl-w", CloseTab, list),
        KeyBinding::new("ctrl-shift-t", ReopenTab, list),
        KeyBinding::new("ctrl-p", QuickGo, Some(APP)),
        KeyBinding::new("ctrl-shift-p", CommandPalette, app),
        KeyBinding::new("ctrl-tab", NextTab, list),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, list),
        KeyBinding::new("alt-enter", ShowProperties, list),
        KeyBinding::new("menu", OpenContextMenu, list),
        KeyBinding::new("shift-f10", OpenContextMenu, list),
        KeyBinding::new("f5", Refresh, list),
        KeyBinding::new("alt-left", GoBack, list),
        KeyBinding::new("alt-right", GoForward, list),
        KeyBinding::new("alt-up", GoUp, list),
        KeyBinding::new("backspace", GoUp, list),
        KeyBinding::new("ctrl-shift-c", CopyPath, list),
        KeyBinding::new("enter", OpenItem, list),
        KeyBinding::new("ctrl-enter", OpenInNewTab, list),
        KeyBinding::new("space", TogglePreview, list),
        KeyBinding::new("escape", CancelList, list),
        KeyBinding::new("ctrl-a", SelectAll, list),
        KeyBinding::new("up", CursorUp, list),
        KeyBinding::new("down", CursorDown, list),
        KeyBinding::new("left", CursorLeft, list),
        KeyBinding::new("right", CursorRight, list),
        KeyBinding::new("home", CursorHome, list),
        KeyBinding::new("end", CursorEnd, list),
        KeyBinding::new("pageup", PageUp, list),
        KeyBinding::new("pagedown", PageDown, list),
        KeyBinding::new("shift-up", ExtendUp, list),
        KeyBinding::new("shift-down", ExtendDown, list),
        KeyBinding::new("shift-left", ExtendLeft, list),
        KeyBinding::new("shift-right", ExtendRight, list),
        KeyBinding::new("shift-home", ExtendHome, list),
        KeyBinding::new("shift-end", ExtendEnd, list),
        KeyBinding::new("shift-pageup", ExtendPageUp, list),
        KeyBinding::new("shift-pagedown", ExtendPageDown, list),
        KeyBinding::new("ctrl-c", FileCopy, list),
        KeyBinding::new("ctrl-x", FileCut, list),
        KeyBinding::new("ctrl-v", FilePaste, list),
        KeyBinding::new("ctrl-z", FileUndo, list),
        KeyBinding::new("f2", FileRename, list),
        KeyBinding::new("delete", FileDelete, list),
        KeyBinding::new("shift-delete", FileDeleteForever, list),
        KeyBinding::new("ctrl-shift-n", FileNewFolder, list),
        KeyBinding::new("escape", DismissOverlay, Some(OVERLAY)),
        KeyBinding::new("up", MenuUp, Some(MENU)),
        KeyBinding::new("down", MenuDown, Some(MENU)),
        KeyBinding::new("left", MenuLeft, Some(MENU)),
        KeyBinding::new("right", MenuRight, Some(MENU)),
        KeyBinding::new("enter", MenuEnter, Some(MENU)),
    ]);
    const NUMBERS: [&str; 9] = [
        "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8", "ctrl-9",
    ];
    cx.bind_keys(
        (1..)
            .zip(NUMBERS)
            .map(|(n, key)| KeyBinding::new(key, GoToTab(n), list)),
    );
    // Windows 的檔案總管：Shift+Tab 或 F6 到側欄。
    cx.bind_keys([
        KeyBinding::new("shift-tab", FocusSidebar, list),
        KeyBinding::new("f6", FocusSidebar, list),
    ]);
    let side = Some(SIDE);
    cx.bind_keys([
        KeyBinding::new("up", CursorUp, side),
        KeyBinding::new("down", CursorDown, side),
        KeyBinding::new("left", CursorLeft, side),
        KeyBinding::new("right", CursorRight, side),
        KeyBinding::new("home", CursorHome, side),
        KeyBinding::new("end", CursorEnd, side),
        KeyBinding::new("enter", OpenItem, side),
        KeyBinding::new("ctrl-enter", OpenInNewTab, side),
        KeyBinding::new("menu", OpenContextMenu, side),
        KeyBinding::new("shift-f10", OpenContextMenu, side),
        KeyBinding::new("escape", CancelList, side),
        KeyBinding::new("tab", LeaveSidebar, side),
        KeyBinding::new("shift-tab", LeaveSidebar, side),
        KeyBinding::new("f6", CancelList, side),
        KeyBinding::new("f5", Refresh, side),
        KeyBinding::new("alt-left", GoBack, side),
        KeyBinding::new("alt-right", GoForward, side),
        KeyBinding::new("alt-up", GoUp, side),
        KeyBinding::new("ctrl-t", NewTab, side),
        KeyBinding::new("ctrl-w", CloseTab, side),
        KeyBinding::new("ctrl-shift-t", ReopenTab, side),
        KeyBinding::new("ctrl-tab", NextTab, side),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, side),
    ]);
    let archive = Some(ARCHIVE_LIST);
    cx.bind_keys([
        KeyBinding::new("up", CursorUp, archive),
        KeyBinding::new("down", CursorDown, archive),
        KeyBinding::new("shift-up", ExtendUp, archive),
        KeyBinding::new("shift-down", ExtendDown, archive),
        KeyBinding::new("pageup", PageUp, archive),
        KeyBinding::new("pagedown", PageDown, archive),
        KeyBinding::new("home", CursorHome, archive),
        KeyBinding::new("end", CursorEnd, archive),
        KeyBinding::new("space", TogglePreview, archive),
        KeyBinding::new("ctrl-a", SelectAll, archive),
        KeyBinding::new("enter", OpenItem, archive),
        KeyBinding::new("backspace", GoUp, archive),
    ]);
}

/// 注音組字中要吞掉的鍵：Enter、Esc、方向與編輯鍵、F 鍵、所有組合快速鍵。
///
/// 本機的輸入法自己會吃掉這些鍵；遠端桌面可能把原始按鍵送進來，
/// 而輸入框元件收到 Enter／Esc 時不檢查組字狀態。
pub fn blocked_while_composing(keystroke: &Keystroke) -> bool {
    let key = keystroke.key.as_str();
    keystroke.modifiers.control
        || keystroke.modifiers.alt
        || keystroke.modifiers.platform
        || matches!(
            key,
            "enter"
                | "escape"
                | "up"
                | "down"
                | "left"
                | "right"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "tab"
                | "backspace"
                | "delete"
        )
        || key
            .strip_prefix('f')
            .is_some_and(|n| n.parse::<u8>().is_ok())
}
