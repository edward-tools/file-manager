//! 白名單的繞法逐一測，經過真的管道與真的檔案系統。

mod common;

use std::fs;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::atomic::Ordering;

use common::*;
use fm_core::remote::{Answer, Ask, Refusal};
use fm_core::search::Scope;
use windows::Win32::Storage::FileSystem::GetShortPathNameW;
use windows::core::PCWSTR;

/// 允許 `A`；旁邊有相似名稱 `AB`、範圍外的 `outside secret folder`，`A` 裡有指到外面的掛接點。
fn fixture(name: &str) -> Fixture {
    let fixture = Fixture::new(name);
    fixture.file("A/inside.txt", "in");
    fixture.file("A/sub/deep.txt", "deep");
    fixture.file("AB/similar.txt", "ab");
    fixture.file("outside secret folder/secret.txt", "secret");
    fixture.junction("A/way-out", "outside secret folder");
    fixture.junction("way-in", "A/sub");
    fixture.allow(&["A"]);
    fixture
}

fn short(path: &str) -> Option<String> {
    let wide: Vec<u16> = Path::new(path)
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut buffer = vec![0u16; 1024];
    // SAFETY: wide 以 0 結尾；buffer 長度由切片帶入。
    let length = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer)) } as usize;
    let short = std::ffi::OsString::from_wide(&buffer[..length])
        .to_string_lossy()
        .into_owned();
    (length > 0 && short.contains('~')).then_some(short)
}

/// 三個吃路徑的指令都要擋，而且回的跟「不存在」一模一樣。
fn denied(fixture: &Fixture, path: &str) {
    let missing = fixture.list(&fixture.text("A/no-such-thing"));
    assert_eq!(refusal(&missing), Refusal::NotAllowed);
    for answer in [
        fixture.list(path),
        fixture.open(path),
        fixture.search(Some(path)),
    ] {
        assert_eq!(answer, missing, "{path}");
    }
}

fn allowed(fixture: &Fixture, path: &str) -> Vec<String> {
    names(&items(fixture.list(path)))
}

#[test]
fn dot_dot_and_similar_names_stay_out() {
    let f = fixture("dots");
    let a = f.text("A");
    for path in [
        format!(r"{a}\..\outside secret folder"),
        format!(r"{a}\sub\..\..\outside secret folder"),
        format!(r"{a}\..\outside secret folder\secret.txt"),
        format!(r"{a}\.."),
        format!(r"{a}B"),
        format!(r"{a}B\similar.txt"),
        f.root.to_str().unwrap().to_string(),
        f.text("outside secret folder"),
    ] {
        denied(&f, &path);
    }
    assert_eq!(allowed(&f, &format!(r"{a}\sub\..")).len(), 3);
    assert!(f.app.opened.lock().unwrap().is_empty());
}

#[test]
fn links_are_followed_to_where_they_really_are() {
    let f = fixture("links");
    for path in ["A/way-out", "A/way-out/secret.txt"] {
        denied(&f, &f.text(path));
    }
    // 外面指進來的：真正位置在範圍內。
    assert_eq!(allowed(&f, &f.text("way-in")), ["deep.txt"]);
    // 清單裡的連結只有名字。
    let listed = items(f.list(&f.text("A")));
    assert_eq!(names(&listed), ["sub", "way-out", "inside.txt"]);
    let link = &listed.items[1];
    assert!(link.link);
    assert_eq!((link.size, link.modified), (None, None));
    let text = serde_json::to_string(&Answer::Items(listed.clone())).unwrap();
    assert!(!text.contains("secret"), "{text}");
    assert!(listed.items[2].size == Some(2) && listed.items[2].modified.is_some());
}

#[test]
fn short_names_and_letter_case_are_resolved() {
    let f = fixture("short");
    let outside = f.text("outside secret folder");
    match short(&outside) {
        Some(short_outside) => {
            denied(&f, &short_outside);
            denied(&f, &format!(r"{short_outside}\secret.txt"));
        }
        None => {
            let _ = std::io::Write::write_all(
                &mut std::io::stdout(),
                "\n::notice title=略過短檔名那一項::short_names_and_letter_case_are_resolved：這顆磁碟沒有短檔名\n".as_bytes(),
            );
        }
    }
    f.folder("A/a long folder name");
    f.file("A/a long folder name/x", "x");
    if let Some(short_inside) = short(&f.text("A/a long folder name")) {
        let listed = items(f.list(&short_inside));
        assert_eq!(listed.items[0].path, f.text("A/a long folder name/x"));
    }
    for path in [outside.to_uppercase(), f.text("ab"), f.text("Ab")] {
        denied(&f, &path);
    }
    // 大小寫不同但真的在裡面：回的是磁碟上的寫法。
    let listed = items(f.list(&f.text("A/sub").to_uppercase()));
    assert_eq!(listed.items[0].path, f.text("A/sub/deep.txt"));
}

#[test]
fn other_spellings_of_a_path() {
    let f = fixture("spellings");
    let a = f.text("A");
    let inside = f.text("A/inside.txt");
    let outside = f.text("outside secret folder");
    let drive = &outside[..2];
    let admin = |path: &str| {
        let share = path.replacen(':', "$", 1);
        [
            format!(r"\\localhost\{share}"),
            format!(r"\\127.0.0.1\{share}"),
            format!(r"\\?\UNC\localhost\{share}"),
        ]
    };
    let mut bad = vec![
        format!(r"\\?\{outside}"),
        outside.replace('\\', "/"),
        format!(r"{a}/../outside secret folder"),
        format!("{drive}outside secret folder"),
        drive.to_string(),
        "outside secret folder".to_string(),
        outside[2..].to_string(),
        format!(r"\\.\{outside}"),
        format!(r"\\.\{a}"),
        r"\\.\PhysicalDrive0".to_string(),
        r"\\?\GLOBALROOT\Device\Null".to_string(),
        format!("{inside}:stream"),
        format!("{inside}::$DATA"),
        format!("{a}::$INDEX_ALLOCATION"),
        format!("{a}."),
        format!("{a} \\sub"),
        format!(r"{outside} \secret.txt"),
        format!(r"{a}\*"),
    ];
    bad.extend(admin(&outside));
    // 連允許的資料夾，改走網路寫法也不行。
    bad.extend(admin(&a));
    for path in &bad {
        denied(&f, path);
    }
    for path in [format!(r"\\?\{a}"), a.replace('\\', "/"), format!(r"{a}\")] {
        assert_eq!(allowed(&f, &path).len(), 3, "{path}");
    }
}

#[test]
fn an_empty_or_missing_allow_list_gives_nothing() {
    let f = fixture("empty");
    f.search.hits.lock().unwrap().push(f.path("A/inside.txt"));
    for folders in [&[][..], &["no-such-folder"], &["A/inside.txt"]] {
        f.allow(folders);
        denied(&f, &f.text("A"));
        assert_eq!(refusal(&f.search(None)), Refusal::NotAllowed);
    }
    // 索引連問都沒被問：絕不會變成找全部。
    assert!(f.search.queries.lock().unwrap().is_empty());
}

#[test]
fn search_only_returns_and_counts_what_is_inside() {
    let f = fixture("search");
    let hits = [
        "A/inside.txt",
        "A/sub/deep.txt",
        "A/way-out",
        // 索引過時或出錯：下面這些不可以出現。
        "A/way-out/secret.txt",
        "AB/similar.txt",
        "outside secret folder/secret.txt",
        "A/gone/ghost.txt",
    ];
    *f.search.hits.lock().unwrap() = hits.iter().map(|h| f.path(h)).collect();
    let found = items(f.search(None));
    assert_eq!(names(&found), ["inside.txt", "deep.txt", "way-out"]);
    assert_eq!(found.total, 3);
    let under = items(f.search(Some(&f.text("way-in"))));
    assert_eq!(names(&under), ["deep.txt"]);
    let queries = f.search.queries.lock().unwrap();
    assert_eq!(queries[0].scope, Scope::Under(vec![f.path("A")]));
    assert_eq!(queries[1].scope, Scope::Under(vec![f.path("A/sub")]));
    assert_eq!(queries[0].limit, 500);
}

#[test]
fn an_unfinished_search_list_says_so() {
    let f = fixture("indexing");
    let done = items(f.search(None));
    assert_eq!((done.total, done.partial, done.note), (0, false, None));
    f.search.indexing.store(true, Ordering::SeqCst);
    let early = items(f.search(None));
    assert_eq!((early.total, early.partial), (0, true));
    assert!(early.note.unwrap().contains("還在建立"));
}

#[test]
fn state_shows_nothing_from_outside() {
    let f = fixture("state");
    let outside = f.text("outside secret folder");
    *f.app.state.lock().unwrap() = pane(
        Some(f.text("A")),
        vec![
            f.text("A/inside.txt"),
            f.text("A/way-out"),
            f.text("outside secret folder/secret.txt"),
            format!("{}B", f.text("A")),
        ],
    );
    let answer = f.ask(Ask::State);
    let Answer::State(state) = &answer else {
        panic!("{answer:?}");
    };
    let shown = &state.tabs[0].panes[0];
    assert_eq!(shown.folder, Some(f.text("A")));
    assert_eq!(
        shown.selected,
        [f.text("A/inside.txt"), f.text("A/way-out")]
    );
    assert_eq!(shown.selected_outside, 2);
    assert_eq!(state.allowed, [f.text("A")]);
    assert!(!serde_json::to_string(&answer).unwrap().contains("secret"));

    for folder in [outside, f.text("A/way-out"), "本機".to_string()] {
        *f.app.state.lock().unwrap() = pane(Some(folder), Vec::new());
        let Answer::State(state) = f.ask(Ask::State) else {
            panic!();
        };
        assert_eq!(state.tabs[0].panes[0].folder, None);
    }
}

#[test]
fn state_lists_at_most_500_selected_items() {
    let f = fixture("state-many");
    let selected = vec![f.text("A/inside.txt"); 600];
    *f.app.state.lock().unwrap() = pane(Some(f.text("A")), selected);
    let Answer::State(state) = f.ask(Ask::State) else {
        panic!();
    };
    assert_eq!(state.tabs[0].panes[0].selected.len(), 500);
}

#[test]
fn open_only_switches_folders() {
    let f = fixture("open");
    let opened = f.open(&f.text("A/sub"));
    assert_eq!(
        opened,
        Answer::Opened {
            folder: f.text("A/sub")
        }
    );
    f.open(&f.text("A/inside.txt"));
    assert_eq!(
        *f.app.opened.lock().unwrap(),
        [
            (f.path("A/sub"), None),
            (f.path("A"), Some(f.path("A/inside.txt"))),
        ]
    );
    *f.app.refuse.lock().unwrap() = Some("使用者正在輸入".into());
    let refused = f.open(&f.text("A"));
    assert_eq!(refusal(&refused), Refusal::Failed);
    // 什麼都沒有被改。
    assert_eq!(fs::read_to_string(f.path("A/inside.txt")).unwrap(), "in");
}

#[test]
fn a_large_folder_is_cut_at_500_with_the_real_total() {
    let f = Fixture::new("large");
    for n in 0..520 {
        f.file(&format!("A/{n}.txt"), "");
    }
    f.allow(&["A"]);
    let listed = items(f.list(&f.text("A")));
    assert_eq!(
        (listed.items.len(), listed.total, listed.partial),
        (500, 520, true)
    );
    // 照畫面的順序：數字照大小。
    assert_eq!(names(&listed)[..3], ["0.txt", "1.txt", "2.txt"]);
}
