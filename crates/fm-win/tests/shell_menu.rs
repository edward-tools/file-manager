//! 「顯示其他選項」：工作行程的清單、沿用、執行、逾時、當掉、過期、不留孤兒。
//!
//! 按下去的部分只用 `tests/fake-menu` 自己做的假選單；
//! 唯一碰真的 Windows 選單的執行，是對自己建的暫存檔做「建立捷徑」。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fm_core::shell_menu::{MenuFailure, MenuQuery, ShellEntries, ShellItem, ShellMenu};
use fm_win::WindowsShellMenu;
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

const HARMLESS: u32 = 1;
const HANG: u32 = 6;
const CRASH: u32 = 7;
const CHILD: u32 = 8;
const FAIL: u32 = 9;

/// `cargo test` 會一起建好的範例程式。
fn example(name: &str) -> PathBuf {
    let test = std::env::current_exe().unwrap();
    test.ancestors()
        .skip(1)
        .map(|folder| folder.join("examples").join(name))
        .find(|file| file.is_file())
        .unwrap_or_else(|| panic!("沒有 {name}：{}", test.display()))
}

/// 自己的暫存資料夾與裡面的檔案。
struct Sample {
    folder: PathBuf,
}

impl Sample {
    fn new(name: &str) -> Sample {
        let folder =
            std::env::temp_dir().join(format!("fm-menu-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Sample { folder }
    }

    fn file(&self, name: &str) -> PathBuf {
        let path = self.folder.join(name);
        std::fs::write(&path, b"test").unwrap();
        path
    }

    fn query(&self, file: &Path) -> MenuQuery {
        MenuQuery {
            folder: Some(self.folder.clone()),
            items: vec![file.to_path_buf()],
            extended: false,
        }
    }

    /// 等工作行程寫下某個記號。
    fn wait(&self, name: &str) -> String {
        let path = self.folder.join(name);
        let started = Instant::now();
        loop {
            if let Ok(text) = std::fs::read_to_string(&path)
                && !text.is_empty()
            {
                return text;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "沒有 {name}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn fake(limit: Duration) -> WindowsShellMenu {
    WindowsShellMenu::with(Some(example("menu-worker.exe")), limit, false)
}

fn ask(menu: &WindowsShellMenu, query: MenuQuery) -> Result<ShellEntries, MenuFailure> {
    menu.query(query).recv_blocking().unwrap()
}

fn invoke(menu: &WindowsShellMenu, token: u64, id: u32) -> Result<(), MenuFailure> {
    menu.invoke(token, id).recv_blocking().unwrap()
}

fn find<'a>(items: &'a [ShellItem], text: &str) -> &'a ShellItem {
    items
        .iter()
        .find(|i| i.text == text)
        .unwrap_or_else(|| panic!("沒有「{text}」：{items:?}"))
}

/// 行程在 `wait` 內結束了（或本來就不在）。
fn ends_within(pid: u32, wait: Duration) -> bool {
    // SAFETY: 只拿來等待；開不到代表已經不在。
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return true;
        };
        let ended = WaitForSingleObject(process, wait.as_millis() as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(process);
        ended
    }
}

#[test]
fn everything_the_handler_shows_is_read() {
    let sample = Sample::new("read");
    let file = sample.file("a.txt");
    let menu = fake(Duration::from_secs(20));
    let entries = ask(&menu, sample.query(&file)).unwrap();
    let items = &entries.items;
    // 我們已經有的（系統動詞 open）不再列。
    assert!(items.iter().all(|i| i.text != "假開啟(O)"), "{items:?}");
    let harmless = find(items, "無害的動作(A)");
    assert_eq!(harmless.id, HARMLESS);
    let icon = harmless.icon.as_ref().expect("圖示");
    assert_eq!((icon.width, icon.height), (16, 16));
    assert_eq!(&icon.bgra[..4], [0, 0, 255, 255]);
    let radio = find(items, "單選");
    assert!(radio.checked && radio.radio && radio.enabled);
    assert!(!find(items, "停用的").enabled);
    // 自己畫的項目沒有字：拿到它畫出來的樣子。
    let drawn = items.iter().find(|i| i.drawn.is_some()).expect("自畫項目");
    let picture = drawn.drawn.as_ref().unwrap();
    assert_eq!(&picture.bgra[..4], [255, 0, 0, 255]);
    // 子選單是打開時才填的。
    let inside = find(items, "子選單").children.as_ref().unwrap();
    assert_eq!(inside.len(), 1);
    assert_eq!(inside[0].text, "裡面一");
    // 分隔線不重複、不在頭尾。
    assert!(!items[0].separator && !items[items.len() - 1].separator);
    assert!(
        items
            .windows(2)
            .all(|p| !(p[0].separator && p[1].separator))
    );
}

#[test]
fn the_same_selection_is_reused_until_the_file_changes() {
    let sample = Sample::new("cache");
    let file = sample.file("a.txt");
    let other = sample.file("b.txt");
    let menu = fake(Duration::from_secs(20));
    let first = ask(&menu, sample.query(&file)).unwrap();
    assert_eq!(ask(&menu, sample.query(&file)).unwrap().token, first.token);
    std::fs::write(&file, b"longer content").unwrap();
    let changed = ask(&menu, sample.query(&file)).unwrap();
    assert_ne!(changed.token, first.token);
    // 換了選取：舊的那一份不能再按。
    let next = ask(&menu, sample.query(&other)).unwrap();
    assert_ne!(next.token, changed.token);
    assert_eq!(
        invoke(&menu, changed.token, HARMLESS),
        Err(MenuFailure::Changed)
    );
    assert!(!sample.folder.join("invoked.txt").exists());
}

#[test]
fn a_command_runs_with_its_folder_and_a_window() {
    let sample = Sample::new("invoke");
    let file = sample.file("a.txt");
    let menu = fake(Duration::from_secs(20));
    let entries = ask(&menu, sample.query(&file)).unwrap();
    invoke(&menu, entries.token, HARMLESS).unwrap();
    let said = sample.wait("invoked.txt");
    assert_eq!(said, format!("1|{}|true", sample.folder.display()));
    // 執行過的行程不再拿來用。
    assert_eq!(
        invoke(&menu, entries.token, HARMLESS),
        Err(MenuFailure::Changed)
    );
    let again = ask(&menu, sample.query(&file)).unwrap();
    assert_ne!(again.token, entries.token);
    assert!(matches!(
        invoke(&menu, again.token, FAIL),
        Err(MenuFailure::Failed(_))
    ));
}

#[test]
fn a_replaced_file_is_never_acted_on() {
    let sample = Sample::new("replaced");
    let file = sample.file("a.txt");
    let menu = fake(Duration::from_secs(20));
    let entries = ask(&menu, sample.query(&file)).unwrap();
    // 原本那個搬走，同名放一個新的。
    std::fs::rename(&file, sample.folder.join("moved.txt")).unwrap();
    sample.file("a.txt");
    assert_eq!(
        invoke(&menu, entries.token, HARMLESS),
        Err(MenuFailure::Changed)
    );
    assert!(!sample.folder.join("invoked.txt").exists());
}

#[test]
fn a_hang_or_crash_while_listing_is_survived() {
    let sample = Sample::new("trouble");
    let good = sample.file("a.txt");
    let hang = sample.file("hang-1.txt");
    let crash = sample.file("crash-1.txt");
    let menu = fake(Duration::from_secs(3));
    ask(&menu, sample.query(&good)).unwrap();

    let started = Instant::now();
    let answer = menu.query(sample.query(&hang));
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "呼叫端不能等"
    );
    assert_eq!(answer.recv_blocking().unwrap(), Err(MenuFailure::Timeout));
    assert!(started.elapsed() < Duration::from_secs(8));
    ask(&menu, sample.query(&good)).unwrap();

    // 當掉的行程要等 Windows 錯誤回報收完才算結束：時限放寬一點看分類。
    let patient = fake(Duration::from_secs(30));
    ask(&patient, sample.query(&good)).unwrap();
    assert_eq!(
        ask(&patient, sample.query(&crash)),
        Err(MenuFailure::Crashed)
    );
    ask(&patient, sample.query(&good)).unwrap();

    // 卡住的還沒逾時就換別的選取：不用等它。
    let stuck = menu.query(sample.query(&hang));
    std::thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    ask(&menu, sample.query(&good)).unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
    drop(stuck);
}

#[test]
fn a_command_that_hangs_or_crashes_leaves_the_rest_working() {
    let sample = Sample::new("running");
    let file = sample.file("a.txt");
    let menu = fake(Duration::from_secs(20));
    let entries = ask(&menu, sample.query(&file)).unwrap();
    assert_eq!(
        invoke(&menu, entries.token, CRASH),
        Err(MenuFailure::Crashed)
    );
    let entries = ask(&menu, sample.query(&file)).unwrap();
    let running = menu.invoke(entries.token, HANG);
    let pid: u32 = sample.wait("hanging.txt").parse().unwrap();
    // 外掛卡在執行中：下一個選單照常。
    let started = Instant::now();
    ask(&menu, sample.query(&file)).unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(running.try_recv().is_err());
    // 收掉自己啟動的那一個（測試程式結束時 Job 也會收）。
    // SAFETY: 上面那個工作行程自己回報的編號。
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, false, pid).unwrap();
        TerminateProcess(process, 1).unwrap();
        let _ = CloseHandle(process);
    }
    assert_eq!(running.recv_blocking().unwrap(), Err(MenuFailure::Crashed));
}

#[test]
fn closing_the_file_manager_leaves_no_worker_behind() {
    let sample = Sample::new("orphan");
    let file = sample.file("a.txt");
    let status = std::process::Command::new(example("menu-worker.exe"))
        .arg("--host")
        .arg(&sample.folder)
        .arg(&file)
        .status()
        .unwrap();
    assert!(status.success());
    let pid: u32 = sample.wait("hanging.txt").parse().unwrap();
    assert!(
        ends_within(pid, Duration::from_secs(5)),
        "工作行程還在：{pid}"
    );
}

#[test]
fn programs_started_by_a_command_outlive_the_worker() {
    let sample = Sample::new("child");
    let file = sample.file("a.txt");
    let child = {
        let menu = fake(Duration::from_secs(20));
        let entries = ask(&menu, sample.query(&file)).unwrap();
        invoke(&menu, entries.token, CHILD).unwrap();
        let said = sample.wait("child.txt");
        let mut ids = said.split(' ').map(|n| n.parse::<u32>().unwrap());
        let (worker, child) = (ids.next().unwrap(), ids.next().unwrap());
        // 把工作行程收掉，它開的程式要還在。
        // SAFETY: 工作行程自己回報的編號。
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE, false, worker).unwrap();
            TerminateProcess(process, 0).unwrap();
            let _ = CloseHandle(process);
        }
        assert!(ends_within(worker, Duration::from_secs(5)));
        child
    };
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !ends_within(child, Duration::ZERO),
        "開出來的程式被一起收掉了"
    );
    // SAFETY: 剛才確認過是自己測試開的那一個。
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, false, child).unwrap();
        TerminateProcess(process, 0).unwrap();
        let _ = CloseHandle(process);
    }
}

/// 真的 Windows 選單：只讀清單（檔案、資料夾、空白處、多選、磁碟）。
#[test]
fn windows_gives_a_list_for_every_kind_of_selection() {
    let sample = Sample::new("windows");
    let file = sample.file("中文 檔 & a;b'.txt");
    let other = sample.file("b.zip");
    let inner = sample.folder.join("資料夾");
    std::fs::create_dir(&inner).unwrap();
    let menu = WindowsShellMenu::with(
        Some(example("menu-probe.exe")),
        Duration::from_secs(60),
        false,
    );
    let folder = Some(sample.folder.clone());
    for items in [
        vec![file.clone()],
        vec![file.clone(), other.clone()],
        vec![inner.clone()],
        vec![],
        vec![PathBuf::from(r"C:\")],
    ] {
        let entries = ask(
            &menu,
            MenuQuery {
                folder: folder.clone(),
                items: items.clone(),
                extended: false,
            },
        )
        .unwrap_or_else(|e| panic!("{items:?}: {e:?}"));
        for item in &entries.items {
            let ours = [
                "open",
                "cut",
                "copy",
                "paste",
                "delete",
                "rename",
                "properties",
                "link",
            ];
            assert!(
                !ours.contains(&item.verb.to_ascii_lowercase().as_str()),
                "{items:?}: {item:?}"
            );
            assert_ne!(item.text, "傳送到(N)", "{items:?} {item:?}");
        }
    }
}

/// 真的 Windows 選單：對自己建的暫存檔執行「建立捷徑」。
#[test]
fn a_real_windows_command_runs_on_our_own_file() {
    let sample = Sample::new("link");
    let file = sample.file("捷徑測試.txt");
    let menu = WindowsShellMenu::with(
        Some(example("menu-probe.exe")),
        Duration::from_secs(60),
        true,
    );
    let entries = ask(&menu, sample.query(&file)).unwrap();
    let link = entries
        .items
        .iter()
        .find(|i| i.verb.eq_ignore_ascii_case("link"))
        .expect("Windows 的選單裡沒有「建立捷徑」");
    invoke(&menu, entries.token, link.id).unwrap();
    let started = Instant::now();
    loop {
        let made = std::fs::read_dir(&sample.folder)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.path().extension().is_some_and(|x| x == "lnk"));
        if made {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "沒有建立捷徑");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// 還在問的時候就不要了：回覆照給，之後馬上放掉外掛（那份選單不能再按）。
#[test]
fn a_release_while_listing_takes_effect_when_the_list_arrives() {
    let sample = Sample::new("release");
    let file = sample.file("a.txt");
    let menu = fake(Duration::from_secs(20));
    let answer = menu.query(sample.query(&file));
    menu.release();
    let entries = answer.recv_blocking().unwrap().unwrap();
    assert_eq!(
        invoke(&menu, entries.token, HARMLESS),
        Err(MenuFailure::Changed)
    );
    assert!(!sample.folder.join("invoked.txt").exists());

    // 放掉之後、清單到之前又問一次同樣的：那份要能按。
    let other = sample.file("b.txt");
    let _first = menu.query(sample.query(&other));
    menu.release();
    let entries = ask(&menu, sample.query(&other)).unwrap();
    invoke(&menu, entries.token, HARMLESS).unwrap();
}
