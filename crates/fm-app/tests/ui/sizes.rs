//! 資料夾大小的畫面。

use fm_app::demo::DemoBackend;
use fm_core::search::{FolderSize, SizeEvent, Sizes};

use super::*;

/// 進度由測試自己送。
#[derive(Default)]
struct Held {
    asked: Mutex<Vec<(PathBuf, async_channel::Sender<SizeEvent>)>>,
}

impl Sizes for Held {
    fn folder_size(&self, folder: &Path) -> Receiver<SizeEvent> {
        let (sender, receiver) = async_channel::unbounded();
        self.asked.lock().unwrap().push((folder.to_owned(), sender));
        receiver
    }
}

impl Held {
    fn send(&self, name: &str, event: SizeEvent) -> bool {
        let asked = self.asked.lock().unwrap();
        let (_, sender) = asked.iter().find(|(p, _)| p.ends_with(name)).unwrap();
        sender.try_send(event).is_ok()
    }
}

fn bytes(bytes: u64, unreadable: u64) -> FolderSize {
    FolderSize {
        bytes,
        files: 1,
        folders: 0,
        unreadable,
    }
}

fn open_held(cx: &mut TestAppContext) -> (App, Arc<Held>) {
    let held = Arc::new(Held::default());
    let backend = held.clone();
    let app = open_extra(cx, ACTIONS, None, move |_, options| {
        options.sizes = Some(backend);
    });
    (app, held)
}

const ACTIONS: &str = r"D:\動作測試";

impl App {
    fn size_of(&mut self, name: &str) -> Option<(String, bool)> {
        let name = name.to_owned();
        self.read(|m| {
            let folder = Path::new(ACTIONS).join(name);
            m.sizes
                .measured
                .get(&folder)
                .map(|measured| (measured.text(), measured.stale))
        })
    }

    fn measure(&mut self, name: &str, item: &str) {
        self.right_click_item(name);
        self.click("sub-工具");
        self.click(item);
    }
}

#[gpui_kit::test]
fn selected_folders_show_progress_then_size(cx: &mut TestAppContext) {
    let (mut app, held) = open_held(cx);
    app.measure("子資料夾", "計算大小");
    assert_eq!(held.asked.lock().unwrap().len(), 1);
    assert_eq!(app.size_of("子資料夾"), Some(("計算中…".into(), false)));
    held.send("子資料夾", SizeEvent::Progress(bytes(1_048_576, 0)));
    app.settle();
    assert_eq!(app.size_of("子資料夾").unwrap().0, "1.0 MB…");
    held.send("子資料夾", SizeEvent::Done(bytes(2_097_152, 1)));
    app.settle();
    assert_eq!(app.size_of("子資料夾").unwrap().0, "至少 2.0 MB");
}

#[gpui_kit::test]
fn all_folders_can_be_measured_and_sorted(cx: &mut TestAppContext) {
    let (mut app, held) = open_held(cx);
    app.measure("子資料夾", "計算這裡所有資料夾的大小");
    assert_eq!(held.asked.lock().unwrap().len(), 2);
    held.send("子資料夾", SizeEvent::Done(bytes(10, 0)));
    held.send("目的地", SizeEvent::Done(bytes(20, 0)));
    app.settle();
    let pane = app.read(|m| m.ws.tab().active);
    app.cx
        .update(|window, cx| window.click(("sort", pane * 10 + 3), cx));
    app.settle();
    let folders: Vec<String> = app.names().into_iter().take(2).collect();
    assert_eq!(folders, ["子資料夾", "目的地"]);
}

#[gpui_kit::test]
fn stopping_drops_the_work(cx: &mut TestAppContext) {
    let (mut app, held) = open_held(cx);
    app.measure("子資料夾", "計算大小");
    app.measure("子資料夾", "停止計算大小");
    assert_eq!(app.size_of("子資料夾"), None);
    assert!(
        !held.send("子資料夾", SizeEvent::Done(bytes(1, 0))),
        "丟掉接收端，後端才會停"
    );
}

#[gpui_kit::test]
fn a_changed_folder_turns_stale_without_recounting(cx: &mut TestAppContext) {
    let (mut app, held) = open_held(cx);
    app.measure("子資料夾", "計算大小");
    held.send("子資料夾", SizeEvent::Done(bytes(10, 0)));
    app.settle();
    app.submit(&format!(r"{ACTIONS}\子資料夾"));
    app.keys("ctrl-shift-n");
    app.keys("escape");
    app.keys("alt-up");
    assert!(app.size_of("子資料夾").unwrap().1, "內容變了要變淡");
    assert_eq!(held.asked.lock().unwrap().len(), 1, "不自己重算");
}

#[gpui_kit::test]
fn demo_counts_and_without_sizes_there_is_no_menu(cx: &mut TestAppContext) {
    let mut app = open_extra(cx, ACTIONS, None, |demo: &DemoBackend, options| {
        options.sizes = Some(Arc::new(demo.sizes()));
    });
    app.measure("子資料夾", "計算大小");
    assert!(app.size_of("子資料夾").unwrap().0.ends_with('B'));

    let mut plain = open(cx, ACTIONS);
    plain.right_click_item("子資料夾");
    assert!(!plain.has("sub-工具"), "沒有可用的項目就不顯示子選單");
}

#[gpui_kit::test]
fn bars_appear_once_folder_sizes_are_known(cx: &mut TestAppContext) {
    let (mut app, held) = open_held(cx);
    let bars = |app: &mut App| -> Vec<(String, f32)> {
        let names = app.names();
        app.cx.update(|window, _| {
            names
                .into_iter()
                .enumerate()
                .filter_map(|(row, name)| {
                    let bar = window.try_find(("size-bar", row as u64))?;
                    Some((name, f32::from(bar.bounds().size.width)))
                })
                .collect()
        })
    };
    assert!(bars(&mut app).is_empty(), "還沒算資料夾大小就不畫");
    app.measure("子資料夾", "計算大小");
    held.send("子資料夾", SizeEvent::Done(bytes(1 << 40, 0)));
    app.settle();
    let found = bars(&mut app);
    let width = |wanted: &str| found.iter().find(|(n, _)| n == wanted).map(|b| b.1);
    // 算過的資料夾占滿格，檔案的條短很多；沒算過的資料夾沒有條。
    let folder = width("子資料夾").expect("算過的要有");
    let file = width("使用中.docx").expect("檔案也有");
    assert!(folder > file * 5., "{folder} {file}");
    assert_eq!(width("目的地"), None);
}
