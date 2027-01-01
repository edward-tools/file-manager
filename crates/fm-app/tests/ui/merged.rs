//! 搜尋結果與「最近」上的框選、分組、拖放、紀錄。

use std::sync::atomic::Ordering;

use fm_core::api::{Entry, EntryFlags, EntryKind};
use fm_core::external::{Effect, Incoming, Offer};
use fm_core::group::GroupBy;
use fm_core::listing::{Sort, SortColumn};

use fm_core::pane::ViewMode;
use fm_core::search::UnderEvent;
use fm_core::settings::SavedLocation;
use gpui_kit::{Modifiers, point, px};

use super::*;

/// 比搜尋的打字停頓久一點。
const PAUSE: u64 = 500;

/// 不同資料夾裡的同名檔案。
fn found(folder: &str, name: &str) -> Entry {
    Entry {
        display: name.into(),
        name: name.into(),
        sort_key: name.as_bytes().into(),
        location: PathBuf::from(folder).join(name),
        kind: EntryKind::File,
        size: Some(1),
        modified: None,
        type_name: folder.into(),
        flags: EntryFlags::default(),
        id: None,
        remote: None,
        created: None,
        media: None,
        drive: None,
    }
}

impl App {
    fn find_below(&mut self, text: &str) {
        self.click("scope-under");
        self.type_text(text);
        self.advance(PAUSE);
    }

    fn how(&mut self) -> (ViewMode, Option<GroupBy>, Sort) {
        self.read(|m| {
            let pane = m.ws.pane();
            (pane.view, pane.listing.group_by(), pane.listing.sort())
        })
    }

    fn arrange(&mut self, view: ViewMode, group: GroupBy) {
        self.main.update(&mut self.cx, |m, cx| {
            m.set_view(view, cx);
            m.set_group(Some(group), cx);
            m.sort_by(SortColumn::Size, cx);
        });
        self.settle();
    }

    fn chosen(&mut self) -> Vec<PathBuf> {
        let mut paths = self.read(|m| m.ws.pane().listing.selected_paths());
        paths.sort();
        paths
    }

    fn groups(&mut self) -> usize {
        self.read(|m| m.ws.pane().listing.groups().len())
    }

    fn remembered(&mut self, folder: &str) -> Option<(ViewMode, Option<GroupBy>)> {
        let folder = SavedLocation::Folder(folder.into());
        self.read(|m| {
            m.settings
                .folders
                .iter()
                .find(|f| f.location == folder)
                .map(|f| (f.prefs.view, f.prefs.group))
        })
    }

    fn history(&mut self) -> Vec<String> {
        self.read(|m| {
            m.recent
                .list
                .items
                .iter()
                .map(|i| format!("{} {:?}", i.file, i.at))
                .collect()
        })
    }

    /// 開「最近」之前先有東西可列。
    fn right_click_blank(&mut self) {
        let at = self.blank(0);
        self.cx
            .simulate_mouse_down(at, gpui_kit::MouseButton::Right, Modifiers::default());
        self.cx
            .simulate_mouse_up(at, gpui_kit::MouseButton::Right, Modifiers::default());
        self.settle();
    }

    /// 開「最近」之前先有東西可列。
    fn visit_some(&mut self) {
        self.submit(r"D:\專案\網站\spec");
        self.pick("M1-唯讀版規格.md");
        self.keys("enter");
        self.submit(r"D:\相片");
        self.submit(PROJECT);
    }

    fn hover_outside(&mut self, offer: &Offer, at: Point<Pixels>) -> Effect {
        let main = self.main.clone();
        let mut answer = Effect::None;
        for _ in 0..2 {
            answer = self.cx.update(|window, cx| {
                main.update(cx, |m, cx| {
                    m.external_over(offer, at, Default::default(), window, cx)
                })
            });
            self.settle();
        }
        answer
    }

    fn drop_outside(&mut self, offer: &Offer, at: Point<Pixels>) -> Effect {
        let main = self.main.clone();
        let content = Ok(fm_core::external::Arrival::Ready(Incoming {
            paths: offer.paths.clone(),
            staging: None,
            sequence: 0,
        }));
        let answer = self.cx.update(|window, cx| {
            main.update(cx, |m, cx| {
                m.external_drop(offer, at, Default::default(), content, window, cx)
            })
        });
        self.settle();
        answer
    }
}

fn from_elsewhere() -> Offer {
    Offer {
        paths: vec![PathBuf::from(r"E:\別處\甲.txt")],
        count: 1,
        copy_only: false,
    }
}

#[gpui_kit::test]
fn arranging_search_results_leaves_the_folder_as_it_was(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    let (how, names) = (app.how(), app.names());
    let saved = app.remembered(PROJECT);
    app.find_below("m");
    // 右鍵選單裡有分組。
    app.right_click_blank();
    assert!(app.read(|m| {
        let menu = m.files.menu.as_ref().unwrap();
        m.menu_groups(menu)
            .concat()
            .iter()
            .all(|row| row.label != "所有資料夾都用這個顯示方式")
    }));
    app.click("sub-分組方式");
    app.click("group-by-位置");
    assert!(app.groups() > 0);
    app.arrange(ViewMode::Thumbnails, GroupBy::Name);
    assert!(app.groups() > 0);
    app.keys("ctrl-a");
    assert!(app.selected() > 1);
    app.keys("escape");
    assert_eq!(app.how(), how);
    assert_eq!(app.groups(), 0);
    assert_eq!(app.names(), names);
    assert_eq!(app.remembered(PROJECT), saved);
}

#[gpui_kit::test]
fn arranging_recent_leaves_the_folder_as_it_was(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.visit_some();
    let how = app.how();
    let saved = app.remembered(PROJECT);
    app.click("recent");
    app.arrange(ViewMode::Thumbnails, GroupBy::Kind);
    assert!(app.groups() > 1, "照位置分");
    app.submit(PROJECT);
    assert_eq!(app.how(), how);
    assert_eq!(app.remembered(PROJECT), saved);
}

#[gpui_kit::test]
fn results_arriving_keep_the_selection_while_grouped(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.fake.hold_under.store(true, Ordering::SeqCst);
    app.find_below("a");
    let send = |app: &mut App, entries: Vec<Entry>| {
        app.fake.held_under.lock().unwrap()[0]
            .1
            .try_send(UnderEvent::Found(entries))
            .unwrap();
        app.advance(PAUSE);
    };
    send(
        &mut app,
        vec![found(r"D:\一", "a.txt"), found(r"D:\二", "a.txt")],
    );
    app.arrange(ViewMode::Details, GroupBy::Name);
    // 只選其中一個同名的。
    app.main.update(&mut app.cx, |m, cx| {
        m.ws.pane_mut().listing.click(1);
        cx.notify();
    });
    app.settle();
    let chosen = app.chosen();
    assert_eq!(chosen.len(), 1);
    send(&mut app, vec![found(r"D:\三", "0.txt")]);
    assert_eq!(app.chosen(), chosen, "新結果插在前面的組，選取不跳");
    assert_eq!(app.names()[0], "0.txt");

    // Ctrl 框選加選：原本選的那一個認位置，不會把同名的一起選起來。
    let from = app.blank(0);
    let to = app.bounds_of("item-0-0").center();
    app.hold_drag(from, to, Modifiers::control());
    send(&mut app, vec![found(r"D:\四", "b.txt")]);
    app.move_to(to, Modifiers::control());
    app.up(to, Modifiers::control());
    assert_eq!(app.selected(), app.chosen().len());
    assert!(app.chosen().contains(&chosen[0]));
}

#[gpui_kit::test]
fn nothing_can_be_dropped_onto_results_or_recent(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.visit_some();
    let offer = from_elsewhere();
    app.find_below("m");
    let at = app.blank(0);
    assert_eq!(app.hover_outside(&offer, at), Effect::None);
    // 結果裡的資料夾列也不是目的地。
    let row = app.bounds_of("item-0-0").center();
    assert_eq!(app.hover_outside(&offer, row), Effect::None);
    assert_eq!(app.drop_outside(&offer, row), Effect::None);
    app.keys("escape");
    app.click("recent");
    let at = app.blank(0);
    assert_eq!(app.hover_outside(&offer, at), Effect::None);
    let row = app.bounds_of("item-0-0").center();
    assert_eq!(app.hover_outside(&offer, row), Effect::None);
    assert_eq!(app.drop_outside(&offer, row), Effect::None);
    assert!(app.requests().is_empty());
}

#[gpui_kit::test]
fn receiving_files_is_not_opening_them(cx: &mut TestAppContext) {
    let mut app = open(cx, PROJECT);
    app.visit_some();
    let before = app.history();
    let at = app.blank(0);
    let offer = from_elsewhere();
    app.hover_outside(&offer, at);
    assert_eq!(app.drop_outside(&offer, at), Effect::Copy);
    assert_eq!(app.history(), before);
    // 關掉記錄：放進來、再開檔都不記。
    app.main.update(&mut app.cx, |m, cx| m.toggle_recording(cx));
    app.keys("escape");
    app.submit(r"D:\專案\網站");
    app.pick("README.md");
    app.keys("enter");
    assert_eq!(app.history(), before);
}

#[gpui_kit::test]
fn results_and_recent_drag_out_as_copies(cx: &mut TestAppContext) {
    let (mut app, sent) = external::with_outgoing(cx, Effect::Copy);
    app.find_below("m");
    let from = app.bounds_of("item-0-0").center();
    let first = app.read(|m| m.ws.pane().listing.entry(0).unwrap().location.clone());
    app.hold_drag(from, point(px(-40.), px(200.)), Modifiers::default());
    let last = sent.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last, (vec![first], true));
}

#[gpui_kit::test]
fn dragging_out_something_that_is_gone_says_so(cx: &mut TestAppContext) {
    let (mut app, sent, gone) = external::with_vanishing(cx, Effect::Copy);
    app.find_below("m");
    let first = app.read(|m| m.ws.pane().listing.entry(0).unwrap().location.clone());
    gone.lock().unwrap().push(first);
    let from = app.bounds_of("item-0-0").center();
    app.hold_drag(from, point(px(-40.), px(200.)), Modifiers::default());
    assert!(sent.lock().unwrap().is_empty());
    assert!(!app.read(|m| m.dragging()));
    let notice = app.read(|m| m.notice.clone()).unwrap().to_string();
    assert!(notice.ends_with("已經不在了，沒有拖出去。"), "{notice}");
}

#[gpui_kit::test]
fn remote_items_in_recent_cannot_be_dragged_anywhere(cx: &mut TestAppContext) {
    let (mut app, sent) = external::with_outgoing(cx, Effect::Copy);
    app.visit_some();
    let remote = SavedLocation::Remote {
        site: "a".into(),
        path: fm_core::net::RemotePath::parse("/home/demo"),
    };
    app.main.update(&mut app.cx, |m, _| {
        m.settings.sites.push(servers::site(
            "a",
            "open.example",
            fm_core::net::Login::Agent,
        ));
        m.recent.list.items.insert(
            0,
            fm_core::recent::RecentItem {
                at: remote,
                file: false,
                opened: 1,
            },
        );
    });
    app.click("recent");
    let from = app.bounds_of("item-0-0").center();
    let beside = app.bounds_of("item-0-1").center();
    app.hold_drag(from, beside, Modifiers::default());
    assert_eq!(app.drag_text().as_deref(), Some("遠端項目不能從這裡拖放"));
    app.move_to(point(px(-40.), px(200.)), Modifiers::default());
    app.up(point(px(-40.), px(200.)), Modifiers::default());
    // 全選（含本機項目）也整批不能拖。
    app.keys("ctrl-a");
    app.hold_drag(from, point(px(-40.), px(200.)), Modifiers::default());
    app.up(point(px(-40.), px(200.)), Modifiers::default());
    assert!(sent.lock().unwrap().is_empty());
    assert!(app.requests().is_empty());
}
