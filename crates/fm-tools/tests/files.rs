//! E1（找重複）、E4（分割合併）、E5（比較資料夾）。

mod common;

use common::*;
use fm_core::tools::{CompareKind, Make, ToolError};
use fm_tools::{Made, compare, dup, make, split};

fn names(files: &[fm_core::tools::DupFile]) -> Vec<String> {
    let mut all: Vec<String> = files
        .iter()
        .map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

#[test]
fn duplicates_are_only_files_with_identical_content() {
    let t = Temp::new("dup");
    let big = noise(200_000, 1);
    let mut middle = big.clone();
    middle[100_000] ^= 1;
    let mut tail = big.clone();
    *tail.last_mut().unwrap() ^= 1;
    t.file("大檔.bin", &big);
    t.file("子 & 夾\\複本 'a';.bin", &big);
    t.file("中間差一個.bin", &middle);
    t.file("尾端差一個.bin", &tail);
    let small = noise(100, 2);
    t.file("小.txt", &small);
    t.file(&format!("{}\\長路徑的小.txt", t.deep()), &small);
    t.file("同大小不同.txt", &noise(100, 3));
    t.file("沒有伴.txt", b"alone");
    let locked = t.file("鎖住.bin", &noise(5000, 4));
    t.file("鎖住的伴.bin", &noise(5000, 4));
    let denied = t.file("沒權限.bin", &noise(6000, 5));
    t.file("沒權限的伴.bin", &noise(6000, 5));
    // 硬連結：同一個檔案的兩個名字，不算重複。
    let original = t.file("連結本尊.dat", &noise(7000, 6));
    std::fs::hard_link(&original, t.path("連結分身.dat")).unwrap();

    let _lock = lock(&locked);
    let _denied = Denied::new(&denied);
    // 同時選資料夾與裡面的檔案，不會自己跟自己重複。
    let report = dup::find(&[t.0.clone(), t.path("小.txt")], &mut go()).unwrap();

    assert_eq!(report.groups.len(), 2, "{report:#?}");
    assert_eq!(
        names(&report.groups[0].files),
        ["大檔.bin", "複本 'a';.bin"]
    );
    assert_eq!(names(&report.groups[1].files), ["小.txt", "長路徑的小.txt"]);
    assert_eq!(report.hard_links, 1);
    assert_eq!(report.wasted(), 200_100);
    let skipped: Vec<_> = report
        .skipped
        .iter()
        .map(|s| {
            (
                s.path.file_name().unwrap().to_string_lossy().into_owned(),
                s.why.clone(),
            )
        })
        .collect();
    assert!(
        skipped.contains(&("鎖住.bin".into(), "正在被其他程式使用".into())),
        "{skipped:?}"
    );
    assert!(
        skipped.contains(&("沒權限.bin".into(), "沒有權限".into())),
        "{skipped:?}"
    );
}

#[test]
fn duplicates_keep_the_oldest_first_and_notice_later_changes() {
    let t = Temp::new("old");
    let new = t.file("a-新.txt", b"same content");
    let old = t.file("b-舊.txt", b"same content");
    set_time(&old, 1_000_000_000);
    let report = dup::find(std::slice::from_ref(&t.0), &mut go()).unwrap();
    assert_eq!(report.groups[0].files[0].path, old);
    let files = report.groups[0].files.clone();
    assert!(dup::changed(&files).is_empty());
    std::fs::write(&new, b"different now!!").unwrap();
    assert_eq!(dup::changed(&files), [new]);
}

#[test]
fn every_scan_can_be_cancelled() {
    let t = Temp::new("cancel");
    t.file("a", b"1");
    let roots = std::slice::from_ref(&t.0);
    assert_eq!(dup::find(roots, &mut stop()), Err(ToolError::Cancelled));
    assert_eq!(
        compare::folders(&t.0, &t.0, true, &mut stop()),
        Err(ToolError::Cancelled)
    );
}

#[test]
fn comparing_folders_finds_each_kind() {
    let t = Temp::new("cmp");
    let (l, r) = (t.dir("左"), t.dir("右"));
    let put = |name: &str, bytes: &[u8]| {
        let path = t.file(name, bytes);
        set_time(&path, 1_600_000_000);
        path
    };
    put("左\\一樣.txt", b"abc");
    put("右\\一樣.txt", b"abc");
    put("左\\內容不同但大小時間相同.txt", b"abc");
    put("右\\內容不同但大小時間相同.txt", b"abd");
    put("左\\大小不同.txt", b"abc");
    put("右\\大小不同.txt", b"abcd");
    put("左\\只有左 & 'x';.txt", b"l");
    put("右\\只有右.txt", b"r");
    put("左\\子\\深.txt", b"same");
    put("右\\子\\深.txt", b"same");
    put("左\\只有左的夾\\裡面.txt", b"x");
    let newer = put("右\\時間不同.txt", b"zz");
    put("左\\時間不同.txt", b"zz");
    set_time(&newer, 1_700_000_000);
    let deep = t.deep();
    put(&format!("左\\{deep}\\長.txt"), b"long");
    put(&format!("右\\{deep}\\長.txt"), b"long!");

    let kinds = |by_content| {
        let report = compare::folders(&l, &r, by_content, &mut go()).unwrap();
        assert!(report.skipped.is_empty(), "{:?}", report.skipped);
        report
            .rows
            .iter()
            .map(|row| {
                (
                    row.path.file_name().unwrap().to_string_lossy().into_owned(),
                    row.kind,
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    use CompareKind::*;
    let quick = kinds(false);
    assert_eq!(quick["一樣.txt"], Same);
    assert_eq!(quick["內容不同但大小時間相同.txt"], Same);
    assert_eq!(quick["大小不同.txt"], Different);
    assert_eq!(quick["時間不同.txt"], Different);
    assert_eq!(quick["只有左 & 'x';.txt"], LeftOnly);
    assert_eq!(quick["只有右.txt"], RightOnly);
    assert_eq!(quick["只有左的夾"], LeftOnly);
    assert!(!quick.contains_key("裡面.txt"), "只在一邊的資料夾不展開");
    assert_eq!(quick["深.txt"], Same);
    assert_eq!(quick["長.txt"], Different);
    let deep = kinds(true);
    assert_eq!(deep["內容不同但大小時間相同.txt"], Different);
    assert_eq!(deep["時間不同.txt"], Same);
}

#[test]
fn locked_and_denied_files_are_listed_not_called_same() {
    let t = Temp::new("cmplock");
    let (l, r) = (t.dir("左"), t.dir("右"));
    let locked = t.file("左\\鎖.txt", b"abc");
    t.file("右\\鎖.txt", b"abc");
    let denied = t.file("左\\權.txt", b"abc");
    t.file("右\\權.txt", b"abc");
    let _lock = lock(&locked);
    let _denied = Denied::new(&denied);
    let report = compare::folders(&l, &r, true, &mut go()).unwrap();
    assert_eq!(report.rows, []);
    assert_eq!(report.skipped.len(), 2, "{:?}", report.skipped);
}

fn run(what: Make) -> (Made, Result<(), ToolError>) {
    let mut made = Made::default();
    let result = make(&what, &mut made, &mut go());
    (made, result)
}

#[test]
fn splitting_and_joining_gives_identical_bytes() {
    let t = Temp::new("split");
    let data = noise(3 * 1024 * 1024 + 123, 7);
    let item = t.file(&format!("{}\\影片 & 'a';.bin", t.deep()), &data);
    let (made, result) = run(Make::Split {
        item: item.clone(),
        part_size: 1024 * 1024,
    });
    result.unwrap();
    assert_eq!(made.created.len(), 5, "四片加 sha256");
    assert_eq!(read(&item), data, "原檔不變");
    let dir = item.parent().unwrap();
    let first = dir.join("影片 & 'a';.bin.001");
    let plan = split::plan(&dir.join("影片 & 'a';.bin.003")).unwrap();
    assert_eq!(
        (plan.parts, plan.bytes, plan.missing.len()),
        (4, data.len() as u64, 0)
    );
    assert_eq!(plan.first, first);

    // 原檔還在：另取名字，不蓋掉。
    let (made, result) = run(Make::Join {
        first: first.clone(),
    });
    result.unwrap();
    assert_eq!(made.created, [dir.join("影片 & 'a'; (2).bin")]);
    assert_eq!(read(&made.created[0]), data);
    assert_eq!(made.notes, ["SHA-256 核對相符。"]);

    // 缺中間與尾端的片。
    std::fs::remove_file(fm_archive::long_path(&dir.join("影片 & 'a';.bin.002"))).unwrap();
    std::fs::remove_file(fm_archive::long_path(&dir.join("影片 & 'a';.bin.004"))).unwrap();
    let plan = split::plan(&first).unwrap();
    assert_eq!(plan.missing, ["影片 & 'a';.bin.002", "影片 & 'a';.bin.004"]);
    let (made, result) = run(Make::Join { first });
    assert!(matches!(result, Err(ToolError::Failed(why)) if why.contains("缺少分割片")));
    assert!(made.created.is_empty());
}

#[test]
fn a_damaged_part_leaves_no_output() {
    let t = Temp::new("damaged");
    let item = t.file("資料.bin", &noise(5000, 8));
    run(Make::Split {
        item: item.clone(),
        part_size: 2000,
    })
    .1
    .unwrap();
    std::fs::remove_file(&item).unwrap();
    let mut second = read(&t.path("資料.bin.002"));
    second[0] ^= 1;
    t.file("資料.bin.002", &second);
    let (made, result) = run(Make::Join {
        first: t.path("資料.bin.001"),
    });
    assert!(matches!(result, Err(ToolError::Failed(why)) if why.contains("不符")));
    assert!(made.created.is_empty());
    assert!(!t.path("資料.bin").exists());
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 4, "沒有留暫存檔");
}

#[test]
fn a_cancelled_or_blocked_split_cleans_up() {
    let t = Temp::new("splitcancel");
    let item = t.file("x.bin", &noise(3000, 9));
    let what = Make::Split {
        item: item.clone(),
        part_size: 1000,
    };
    let mut made = Made::default();
    assert_eq!(
        make(&what, &mut made, &mut stop()),
        Err(ToolError::Cancelled)
    );
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 1);

    let _lock = lock(&item);
    let (made, result) = run(what);
    assert!(matches!(result, Err(ToolError::Failed(why)) if why.contains("正在被其他程式使用")));
    assert!(made.created.is_empty());
}

/// 沒有另外的片數上限：`.sha256` 寫多少就照實回報缺幾片，缺的名字只列前面一些。
#[test]
fn a_huge_part_count_is_reported_without_listing_every_name() {
    let t = Temp::new("many");
    let first = t.file("a.bin.001", b"x");
    t.file(
        "a.bin.sha256",
        format!(
            "# parts=4000000000 bytes=4000000000\n{} *a.bin\n",
            "0".repeat(64)
        )
        .as_bytes(),
    );
    let plan = split::plan(&first).unwrap();
    assert_eq!(
        (plan.parts, plan.missing_total),
        (4_000_000_000, 3_999_999_999)
    );
    assert_eq!(plan.missing.len(), 100);
    assert_eq!(plan.missing[0], "a.bin.002");
}

/// `.sha256` 是連結時不跟過去讀（建連結要系統管理員或開發人員模式，沒有權限就略過）。
#[test]
fn a_linked_sum_file_is_not_followed() {
    let dir = Temp::new("sum-link");
    let first = dir.file("a.bin.001", b"abc");
    let outside = dir.file("elsewhere/other.txt", b"# parts=9 bytes=99\n");
    let link = dir.path("a.bin.sha256");
    if let Err(error) = std::os::windows::fs::symlink_file(&outside, &link) {
        // 1314：沒有建連結的權限。
        assert_eq!(error.raw_os_error(), Some(1314), "{error}");
        let _ = std::io::Write::write_all(
            &mut std::io::stdout(),
            "\n::notice title=略過::a_linked_sum_file_is_not_followed：這台不能建檔案連結\n"
                .as_bytes(),
        );
        return;
    }
    std::fs::write(
        &outside,
        format!("# parts=9 bytes=99\n{} *a.bin\n", "0".repeat(64)),
    )
    .unwrap();
    let plan = split::plan(&first).unwrap();
    assert_eq!((plan.parts, plan.sha256), (1, None));
}

/// 分割中、斷線清不掉時，資料夾裡不可以出現像正式分割片的檔案；剩下的暫存檔要講明。
#[test]
fn parts_keep_temporary_names_until_everything_is_written() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Temp::new("leftover");
    let item = t.file("x.bin", &noise(3000, 11));
    let mut held = Vec::new();
    let mut made = Made::default();
    let result = make(
        &Make::Split {
            item,
            part_size: 1000,
        },
        &mut made,
        &mut |progress| {
            // 睡超過回報的間隔，每一次檢查都會叫到這裡。
            std::thread::sleep(std::time::Duration::from_millis(110));
            if progress.done < 2 {
                return true;
            }
            assert_eq!(official(&t), Vec::<String>::new(), "還沒全部寫完");
            // 開著不給刪，清理時就刪不掉（像斷線）。
            for name in listing(&t) {
                if name.starts_with(".fm-") {
                    let file = std::fs::OpenOptions::new()
                        .read(true)
                        .share_mode(1)
                        .open(t.path(&name));
                    held.extend(file.ok());
                }
            }
            false
        },
    );
    assert_eq!(result, Err(ToolError::Cancelled));
    assert!(made.created.is_empty());
    assert_eq!(official(&t), Vec::<String>::new());
    let left: Vec<String> = listing(&t)
        .into_iter()
        .filter(|n| n.starts_with(".fm-"))
        .collect();
    assert!(!left.is_empty());
    let said = made.notes.join(" ");
    assert!(left.iter().all(|n| said.contains(n)), "{said} {left:?}");
    drop(held);
}

/// 改名到一半撞到使用者的同名檔：不蓋掉它，已經改好名的收回去。
#[test]
fn a_failed_rename_leaves_no_set_and_keeps_the_users_file() {
    let t = Temp::new("rename");
    let item = t.file("x.bin", &noise(3000, 13));
    let mut made = Made::default();
    let result = make(
        &Make::Split {
            item,
            part_size: 1000,
        },
        &mut made,
        &mut |progress| {
            std::thread::sleep(std::time::Duration::from_millis(110));
            if publishing_first(progress) && !t.path("x.bin.001").exists() {
                t.file("x.bin.001", b"mine");
            }
            true
        },
    );
    assert!(matches!(result, Err(ToolError::Failed(_))), "{result:?}");
    assert!(made.created.is_empty());
    assert_eq!(read(&t.path("x.bin.001")), b"mine");
    assert_eq!(listing(&t), ["x.bin", "x.bin.001"]);
}

/// 改名到一半中斷、改好名的又刪不掉：剩下的要看得出不完整，合併不可以產出少一截的檔。
#[test]
fn a_half_published_set_is_never_joined_short() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Temp::new("half");
    let item = t.file("x.bin", &noise(3000, 14));
    let mut held = Vec::new();
    let mut made = Made::default();
    let result = make(
        &Make::Split {
            item: item.clone(),
            part_size: 1000,
        },
        &mut made,
        &mut |progress| {
            std::thread::sleep(std::time::Duration::from_millis(110));
            if !publishing_first(progress) {
                return true;
            }
            let file = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(t.path("x.bin.002"))
                .unwrap();
            held.push(file);
            false
        },
    );
    assert_eq!(result, Err(ToolError::Cancelled));
    drop(held);
    assert_eq!(official(&t), ["x.bin.002", "x.bin.sha256"]);
    assert!(made.notes.join(" ").contains("x.bin.002"), "{made:?}");
    std::fs::remove_file(&item).unwrap();
    let (made, result) = run(Make::Join {
        first: t.path("x.bin.002"),
    });
    assert!(
        matches!(&result, Err(ToolError::Failed(why)) if why.contains("缺少分割片")),
        "{result:?}"
    );
    assert!(made.created.is_empty());
    assert!(!t.path("x.bin").exists());
}

/// `.sha256` 在那裡但讀不到（被鎖、沒權限、斷線）：報錯，不當成沒有。
#[test]
fn an_unreadable_sum_file_stops_the_join() {
    let t = Temp::new("sumread");
    let first = t.file("a.bin.001", b"abc");
    let sum = t.file(
        "a.bin.sha256",
        format!("# parts=2 bytes=6\n{} *a.bin\n", "0".repeat(64)).as_bytes(),
    );
    for why in ["正在被其他程式使用", "沒有權限"] {
        let _lock;
        let _denied;
        if why == "沒有權限" {
            _denied = Denied::new(&sum);
        } else {
            _lock = lock(&sum);
        }
        let error = split::plan(&first).unwrap_err().message();
        assert!(
            error.contains("a.bin.sha256") && error.contains(why),
            "{error}"
        );
        let (made, result) = run(Make::Join {
            first: first.clone(),
        });
        assert!(result.is_err() && made.created.is_empty(), "{result:?}");
    }
}

fn listing(t: &Temp) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&t.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// 看起來像正式分割片或校驗檔的。
fn official(t: &Temp) -> Vec<String> {
    listing(t)
        .into_iter()
        .filter(|n| n.ends_with(".sha256") || split::parse_part(n).is_some())
        .collect()
}

/// 正要把第一片改成正式名稱（它排最後）。
fn publishing_first(progress: &fm_core::tools::ToolProgress) -> bool {
    progress.done == 3 && progress.current.ends_with("x.bin.001")
}

/// 完成後的 `.sha256` 跟以前一樣（`sha256sum` 讀得懂、舊版的分割檔照樣合併），沒有多留東西。
#[test]
fn a_finished_split_keeps_the_usual_sum_file() {
    use sha2::{Digest, Sha256};
    let t = Temp::new("sumfile");
    let data = noise(2500, 12);
    let item = t.file("y.bin", &data);
    let (made, result) = run(Make::Split {
        item,
        part_size: 1000,
    });
    result.unwrap();
    assert_eq!(made.created.last(), Some(&t.path("y.bin.sha256")));
    let hex: String = Sha256::digest(&data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        String::from_utf8(read(&t.path("y.bin.sha256"))).unwrap(),
        format!("# parts=3 bytes=2500\n{hex} *y.bin\n")
    );
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 5);
}

#[test]
fn the_largest_files_come_first_and_only_that_many() {
    let t = Temp::new("largest");
    for size in 1..=9usize {
        t.file(&format!("子\\深\\{size}.bin"), &noise(size * 10, 1));
    }
    let report = dup::largest(std::slice::from_ref(&t.0), 3, &mut go()).unwrap();
    let sizes: Vec<u64> = report.files.iter().map(|f| f.size).collect();
    assert_eq!(sizes, [90, 80, 70]);
    assert_eq!(report.scanned, 9);
}
