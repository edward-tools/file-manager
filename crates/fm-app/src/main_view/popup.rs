//! 浮在畫面上的清單：網址列的自動完成、麵包屑箭頭的資料夾、搜尋篩選的下拉。
//! 三個用同一套鍵盤操作（上下、Enter、Esc）與滑鼠。
//!
//! 列目錄一律向後端要、在背景收，離線的網路位置只會顯示「等待回應」。

use fm_core::api::{Entry, EntryKind, ListEvent, Location, Receiver};
use fm_core::format::error_text;
use fm_core::path;
use fm_core::search::{KindFilter, SizeFilter};
use gpui_kit::*;

use super::Main;
use super::search::{DateChoice, SearchScope};

/// 清單最多同時看得到幾列，多的用捲的。
pub(crate) const VISIBLE: usize = 12;
fn remote_note() -> &'static str {
    fm_core::t!(app_menu::popup::no_remote_complete)
}

/// 目前開著哪一種清單。
#[derive(Clone, Debug, PartialEq)]
pub enum PopupKind {
    /// 網址列打字時，下方的符合資料夾。
    Address,
    /// 麵包屑某一層後面的箭頭。
    Crumb(usize),
    Kind,
    Date,
    Size,
    /// 工具列窄的時候的搜尋範圍。
    Scope,
}

#[derive(Clone, Debug)]
pub enum Pick {
    /// 走到那裡。
    Go(Location),
    Kind(KindFilter),
    Date(DateChoice),
    Size(SizeFilter),
    Scope(SearchScope),
}

#[derive(Clone, Debug)]
pub struct PopupItem {
    pub label: SharedString,
    pub pick: Pick,
    /// 目前就是這一個（麵包屑走過的那層、選中的篩選）。
    pub current: bool,
}

pub struct Popup {
    pub kind: PopupKind,
    /// 左上角（視窗座標）與寬度。
    pub at: Point<Pixels>,
    pub width: Pixels,
    pub items: Vec<PopupItem>,
    pub highlight: Option<usize>,
    /// 清單下面那一句：讀取中、讀不到、不支援。
    pub note: Option<SharedString>,
    pub scroll: UniformListScrollHandle,
    /// 目前收到哪個資料夾的內容，與收到的子資料夾。
    source: Option<Location>,
    folders: Vec<Entry>,
    /// 打在最後一段的字（小寫）。
    prefix: String,
    /// 網址列打的字（含最後一段），拿來組出要顯示的完整路徑。
    head: String,
    /// 麵包屑走過的下一層。
    on_path: Option<Location>,
    task: Option<Task<()>>,
}

impl Popup {
    fn new(kind: PopupKind, at: Point<Pixels>, width: Pixels) -> Self {
        Self {
            kind,
            at,
            width,
            items: Vec::new(),
            highlight: None,
            note: None,
            scroll: UniformListScrollHandle::new(),
            source: None,
            folders: Vec::new(),
            prefix: String::new(),
            head: String::new(),
            on_path: None,
            task: None,
        }
    }

    /// 照打的字篩選收到的資料夾。
    fn rebuild(&mut self) {
        let location = match &self.source {
            Some(location) => location.clone(),
            None => return,
        };
        let chosen = self.highlight.and_then(|i| self.items.get(i));
        let chosen = chosen.map(|item| item.label.clone());
        let mut matching: Vec<&Entry> = self
            .folders
            .iter()
            .filter(|e| {
                self.prefix.is_empty()
                    || e.display.to_lowercase().starts_with(&self.prefix)
                    || e.name
                        .to_string_lossy()
                        .to_lowercase()
                        .starts_with(&self.prefix)
            })
            .collect();
        matching.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));
        self.items = matching
            .into_iter()
            .map(|entry| {
                let target = Location::Folder(entry.location.clone());
                let label: SharedString = match self.kind {
                    // 網址列列完整路徑（打字的樣子＋名稱），磁碟列「磁碟標籤」。
                    PopupKind::Address if matches!(location, Location::ThisPc) => {
                        entry.location.to_string_lossy().into_owned().into()
                    }
                    PopupKind::Address => {
                        format!("{}{}", self.head, entry.name.to_string_lossy()).into()
                    }
                    _ => SharedString::from(entry.display.to_string()),
                };
                let current = self.on_path.as_ref() == Some(&target);
                PopupItem {
                    label,
                    pick: Pick::Go(target),
                    current,
                }
            })
            .collect();
        self.highlight = chosen.and_then(|label| self.items.iter().position(|i| i.label == label));
    }
}

/// 網址列打到一半的字拆成（要列哪個位置、要顯示的前段、最後一段）。
/// 打的不是路徑（名稱、不完整的 `\\伺服器`）就不列。
pub(crate) fn split_typed(text: &str) -> Option<(Location, String, String)> {
    let text = text.trim_start_matches('"');
    if text.trim().is_empty() {
        return None;
    }
    let Some(cut) = text.rfind(['\\', '/']) else {
        // 還沒打反斜線：列磁碟。
        return Some((Location::ThisPc, String::new(), text.to_owned()));
    };
    let (head, last) = text.split_at(cut + 1);
    let location = path::parse(head, |name| std::env::var(name).ok()).ok()?;
    if matches!(location, Location::ThisPc | Location::Site { .. }) {
        return None;
    }
    // `\\` 之後直接打伺服器名：沒有伺服器清單可列。
    if head.chars().all(|c| c == '\\' || c == '/') {
        return None;
    }
    let mut head = head.replace('/', "\\");
    if !head.ends_with('\\') {
        head.push('\\');
    }
    Some((location, head, last.to_owned()))
}

/// 只列資料夾類的東西（資料夾、磁碟、共用）。
fn is_folder(entry: &Entry) -> bool {
    matches!(
        entry.kind,
        EntryKind::Folder | EntryKind::Drive | EntryKind::Share
    )
}

impl Main {
    pub(crate) fn close_popup(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.popup.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// 網址列打的字變了。
    pub(crate) fn address_changed(&mut self, text: &str, cx: &mut Context<Self>) {
        if !self.address_editing {
            return;
        }
        // 一開始框裡是目前位置，沒打字不跳清單。
        if text == path::text_of(&self.ws.pane().location) {
            self.close_popup(cx);
            return;
        }
        let bounds = self.address_box.get();
        let at = point(bounds.left(), bounds.bottom() + px(2.));
        // 列的是完整路徑，網址列窄的時候清單比它寬一點。
        let width = bounds.size.width.max(px(420.));
        let mut popup = match self.popup.take() {
            Some(popup) if popup.kind == PopupKind::Address => popup,
            _ => Popup::new(PopupKind::Address, at, width),
        };
        popup.at = at;
        popup.width = width;
        popup.highlight = None;
        let remote =
            self.active_remote().is_some() && text.starts_with('/') && !text.starts_with("//")
                || ["sftp://", "ftps://", "ftp://"]
                    .iter()
                    .any(|scheme| text.starts_with(scheme));
        if remote {
            popup.items.clear();
            popup.source = None;
            popup.folders.clear();
            popup.task = None;
            popup.note = Some(remote_note().into());
            self.popup = Some(popup);
            cx.notify();
            return;
        }
        let Some((location, head, last)) = split_typed(text) else {
            cx.notify();
            return;
        };
        popup.head = head;
        popup.prefix = last.to_lowercase();
        if popup.source.as_ref() == Some(&location) {
            popup.rebuild();
            self.popup = Some(popup);
        } else {
            popup.source = Some(location.clone());
            popup.folders.clear();
            popup.items.clear();
            self.popup = Some(popup);
            self.list_into_popup(location, cx);
        }
        cx.notify();
    }

    /// 麵包屑箭頭：列出那一層裡的資料夾（等於可以換成同層的另一個）。
    pub fn open_crumb_list(&mut self, index: usize, x: Pixels, cx: &mut Context<Self>) {
        if self.files.dialog.is_some() {
            return;
        }
        let crumbs = self.crumbs_of(&self.ws.pane().location);
        let Some((_, location)) = crumbs.get(index) else {
            return;
        };
        if matches!(
            location,
            Location::Site { .. } | Location::Recent | Location::RecycleBin
        ) {
            return;
        }
        if self.close_crumb_list(index, cx) {
            return;
        }
        let location = location.clone();
        let bounds = self.address_box.get();
        let at = point(x, bounds.bottom() + px(2.));
        let mut popup = Popup::new(PopupKind::Crumb(index), at, px(260.));
        popup.source = Some(location.clone());
        popup.on_path = crumbs.get(index + 1).map(|(_, next)| next.clone());
        self.popup = Some(popup);
        self.files.menu = None;
        self.list_into_popup(location, cx);
        cx.notify();
    }

    /// 同一個箭頭再按一次就收起來。
    fn close_crumb_list(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        matches!(&self.popup, Some(p) if p.kind == PopupKind::Crumb(index)) && self.close_popup(cx)
    }

    /// 搜尋篩選的下拉。
    pub fn open_filter_list(&mut self, kind: PopupKind, at: Point<Pixels>, cx: &mut Context<Self>) {
        if matches!(&self.popup, Some(p) if p.kind == kind) {
            self.close_popup(cx);
            return;
        }
        let filters = self.finder.filters(self.active_id());
        let item = |label: &str, pick: Pick, current: bool| PopupItem {
            label: SharedString::from(label.to_owned()),
            pick,
            current,
        };
        let items: Vec<PopupItem> = match kind {
            PopupKind::Kind => KindFilter::ALL
                .iter()
                .map(|&k| item(k.label(), Pick::Kind(k), k == filters.kind))
                .collect(),
            PopupKind::Date => DateChoice::ALL
                .iter()
                .map(|&d| item(d.label(), Pick::Date(d), d == filters.date))
                .collect(),
            PopupKind::Size => SizeFilter::ALL
                .iter()
                .map(|&s| item(s.label(), Pick::Size(s), s == filters.size))
                .collect(),
            PopupKind::Scope => {
                let now = self.search_scope(self.active_id());
                [
                    (
                        SearchScope::Folder,
                        fm_core::t!(app_menu::popup::scope_folder),
                    ),
                    (
                        SearchScope::Under,
                        match self.active_remote() {
                            Some(_) => fm_core::t!(app_list::chrome::search_under_remote),
                            None => fm_core::t!(app_menu::popup::scope_under),
                        },
                    ),
                    (
                        SearchScope::Content,
                        fm_core::t!(app_menu::popup::scope_content),
                    ),
                    (
                        SearchScope::Computer,
                        fm_core::t!(app_menu::popup::scope_computer),
                    ),
                ]
                .into_iter()
                .filter(|&(scope, _)| scope != SearchScope::Computer || self.can_search())
                .map(|(scope, label)| item(label, Pick::Scope(scope), scope == now))
                .collect()
            }
            _ => return,
        };
        let mut popup = Popup::new(kind, at, px(200.));
        popup.highlight = items.iter().position(|i| i.current);
        popup.items = items;
        self.popup = Some(popup);
        cx.notify();
    }

    fn list_into_popup(&mut self, location: Location, cx: &mut Context<Self>) {
        let receiver = self.backend.list(&location);
        let show_hidden = self.ws.show_hidden();
        let task = cx.spawn(async move |this, cx| {
            receive_folders(this, cx, receiver, location, show_hidden).await;
        });
        if let Some(popup) = &mut self.popup {
            popup.note = Some(fm_core::t!(app_menu::popup::reading).into());
            popup.task = Some(task);
        }
    }

    fn popup_events(
        &mut self,
        location: &Location,
        events: Vec<ListEvent>,
        show_hidden: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(popup) = self.popup.as_mut() else {
            return;
        };
        if popup.source.as_ref() != Some(location) {
            return;
        }
        for event in events {
            match event {
                ListEvent::Batch(batch) => {
                    popup
                        .folders
                        .extend(batch.into_iter().filter(is_folder).filter(|e| {
                            show_hidden
                                || e.kind == EntryKind::Drive
                                || !(e.flags.hidden || e.flags.system)
                        }))
                }
                ListEvent::Slow => popup.note = Some(fm_core::t!(app_menu::popup::waiting).into()),
                ListEvent::Done => popup.note = None,
                ListEvent::Failed(error) => {
                    popup.note =
                        Some(fm_core::t!(app_menu::popup::unreadable(&error_text(&error))).into());
                }
            }
        }
        popup.rebuild();
        if let Some(at) = popup.items.iter().position(|i| i.current)
            && popup.highlight.is_none()
            && matches!(popup.kind, PopupKind::Crumb(_))
        {
            popup.highlight = Some(at);
            popup.scroll.scroll_to_item(at, ScrollStrategy::Center);
        }
        cx.notify();
    }

    /// 上下鍵移動，到底了回頭。回傳有沒有清單可動。
    pub(crate) fn popup_move(
        &mut self,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popup) = self.popup.as_mut() else {
            return false;
        };
        let count = popup.items.len();
        if count == 0 {
            return true;
        }
        let next = match popup.highlight {
            None if down => 0,
            None => count - 1,
            Some(at) if down => (at + 1) % count,
            Some(at) => (at + count - 1) % count,
        };
        popup.highlight = Some(next);
        popup.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        // 跟 Windows 一樣，選到哪一個網址列就換成它。
        if popup.kind == PopupKind::Address {
            let text = popup.items[next].label.clone();
            let end = text.len();
            self.address.update(cx, |input, cx| {
                input.set_value(text, window, cx);
                input.set_selected_range(end..end, cx);
            });
        }
        cx.notify();
        true
    }

    /// Enter。網址列沒有選清單裡的任何一個就交給原本的「打路徑按 Enter」。
    pub(crate) fn popup_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.popup.as_ref().and_then(|p| p.highlight) {
            Some(at) => {
                self.popup_pick(at, window, cx);
                true
            }
            None => {
                let kind = self.popup.as_ref().map(|p| p.kind.clone());
                self.close_popup(cx);
                !matches!(kind, Some(PopupKind::Address))
            }
        }
    }

    pub fn popup_pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.popup.take() else {
            return;
        };
        let Some(item) = popup.items.get(index) else {
            return;
        };
        match item.pick.clone() {
            Pick::Go(location) => {
                if popup.kind == PopupKind::Address {
                    self.submit_address(&path::text_of(&location), window, cx);
                } else {
                    self.go(location, window, cx);
                    self.focus_pane(window, cx);
                }
            }
            Pick::Kind(kind) => self.set_filter(|f| f.kind = kind, cx),
            Pick::Date(date) => self.set_filter(|f| f.date = date, cx),
            Pick::Size(size) => self.set_filter(|f| f.size = size, cx),
            // 選不了的範圍（遠端、「本機」）照按鈕的做法說明原因。
            Pick::Scope(scope) => {
                self.set_scope(scope, window, cx);
                self.focus_filter_box(window, cx);
            }
        }
        cx.notify();
    }

    /// 鍵盤：清單開著時先給清單。回傳是否吃掉。
    ///
    /// 下拉（麵包屑、篩選、範圍）的焦點還在檔案清單上，所以開著時其他按鍵一律吃掉，
    /// Delete 之類的不可以落到底下的檔案。自動完成的焦點在網址列，只拿上下、Enter、Esc。
    pub(crate) fn popup_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(self.files.dialog, Some(super::Dialog::Quick(_))) {
            return self.quick_key(keystroke, window, cx);
        }
        let Some(popup) = &self.popup else {
            return false;
        };
        let list = popup.kind != PopupKind::Address;
        // 沒有項目也沒有說明的清單畫面上看不到，不算開著：按鍵照常。
        if popup.items.is_empty() && popup.note.is_none() {
            if list {
                self.popup = None;
            }
            return false;
        }
        // 組字中的鍵是輸入法的。
        let composing = [&self.address, &self.filter].iter().any(|input| {
            let input = input.read(cx);
            input.is_composing() && input.focus_handle(cx).is_focused(window)
        });
        if composing {
            return false;
        }
        let keys = keystroke.modifiers;
        if keys.modified() {
            // Alt+F4 是關視窗，照舊。
            return list && !(keys.alt && keystroke.key == "f4");
        }
        match keystroke.key.as_str() {
            "down" => self.popup_move(true, window, cx),
            "up" => self.popup_move(false, window, cx),
            "enter" => self.popup_enter(window, cx),
            "escape" => self.close_popup(cx),
            _ => list,
        }
    }
}

async fn receive_folders(
    this: WeakEntity<Main>,
    cx: &mut AsyncApp,
    receiver: Receiver<ListEvent>,
    location: Location,
    show_hidden: bool,
) {
    while let Ok(first) = receiver.recv().await {
        let mut events = vec![first];
        while let Ok(event) = receiver.try_recv() {
            events.push(event);
        }
        let over = events
            .iter()
            .any(|e| matches!(e, ListEvent::Done | ListEvent::Failed(_)));
        let alive = this
            .update(cx, |main, cx| {
                main.popup_events(&location, events, show_hidden, cx);
            })
            .is_ok();
        if over || !alive {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::split_typed;
    use fm_core::api::Location;

    fn folder(path: &str) -> Location {
        Location::Folder(path.into())
    }

    #[test]
    fn typed_text_splits_into_folder_and_prefix() {
        let split = |text: &str| split_typed(text);
        assert_eq!(
            split("D:\\Pro"),
            Some((folder("D:\\"), "D:\\".into(), "Pro".into()))
        );
        assert_eq!(
            split("D:\\a\\"),
            Some((folder("D:\\a"), "D:\\a\\".into(), "".into()))
        );
        assert_eq!(
            split("D:/a/b"),
            Some((folder("D:\\a"), "D:\\a\\".into(), "b".into()))
        );
        assert_eq!(
            split("\\\\nas\\"),
            Some((
                Location::Server("nas".into()),
                "\\\\nas\\".into(),
                "".into()
            ))
        );
        assert_eq!(
            split("\\\\nas\\share\\x"),
            Some((
                folder("\\\\nas\\share"),
                "\\\\nas\\share\\".into(),
                "x".into()
            ))
        );
        assert_eq!(
            split("D"),
            Some((Location::ThisPc, String::new(), "D".into()))
        );
        assert_eq!(split(""), None);
        assert_eq!(split("\\\\na"), None);
        assert_eq!(split("\\\\"), None);
    }
}
