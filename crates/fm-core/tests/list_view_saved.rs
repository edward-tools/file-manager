//! 「清單」檢視存進設定的樣子：舊版仍讀得懂，新版讀回來還是清單。

use fm_core::api::Location;
use fm_core::pane::ViewMode;
use fm_core::workspace::Workspace;

#[test]
fn the_list_view_comes_back_and_older_versions_can_still_read_it() {
    let mut ws = Workspace::new(&[], 0, false);
    ws.pane_mut().location = Location::ThisPc;
    ws.pane_mut().view = ViewMode::List;
    let saved = ws.saved_tabs();
    assert_eq!(saved[0].panes[0].view, ViewMode::Details);
    assert!(saved[0].panes[0].list);
    let back = Workspace::new(&saved, 0, false);
    assert_eq!(back.pane().view, ViewMode::List);
}
