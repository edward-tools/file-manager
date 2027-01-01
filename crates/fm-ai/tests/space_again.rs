//! 查空間第二次：跟上次比，只列新增與變大的。

mod common;

use common::Fixture;
use fm_core::remote::{Answer, Ask, SpaceInfo};

fn ask(f: &Fixture, folder: &str) -> SpaceInfo {
    let Answer::Space(space) = f.ask(Ask::Space {
        folder: folder.into(),
        limit: None,
    }) else {
        panic!("應該是查空間的結果");
    };
    space
}

#[test]
fn the_second_look_lists_what_is_new_or_bigger() {
    let f = Fixture::new("space-again");
    let config = f.path("config");
    std::fs::create_dir_all(&config).unwrap();
    f.file("A/照片/one.bin", &"x".repeat(1000));
    f.file("A/docs/deep/two.bin", &"x".repeat(1000));
    f.file("A/same/three.bin", &"x".repeat(10));
    f.allow(&["A"]);
    f.remote.follow(config.clone());
    let folder = f.path("A").to_string_lossy().into_owned();

    assert_eq!(ask(&f, &folder).since_last, None);

    // 長大、變小、新增各一個。
    f.file("A/照片/one.bin", &"x".repeat(5000));
    f.file("A/docs/deep/two.bin", "x");
    f.file("A/新的 new/four.bin", &"x".repeat(9000));
    let second = ask(&f, &folder);
    let since = second.since_last.expect("查過了要有比較");
    assert_eq!((since.files_before, since.size_before), (3, 2010));
    assert_eq!((second.files, second.size), (4, 14011));
    let grown: Vec<_> = since
        .grown
        .iter()
        .map(|g| {
            let name = g.path.rsplit('\\').next().unwrap().to_owned();
            (name, g.size, g.size_before)
        })
        .collect();
    assert_eq!(
        grown,
        [
            ("新的 new".to_owned(), 9000, None),
            ("照片".to_owned(), 5000, Some(1000))
        ]
    );
    assert_eq!(since.grown_total, 2);
    assert_eq!(fm_core::space_history::summary(&config).0, 2);
}

/// 十萬個檔案（一千個資料夾）：第一次與第二次的時間、結果跟實際相同。
#[test]
#[ignore = "量速度用"]
fn a_hundred_thousand_files_twice() {
    let f = Fixture::new("space-many");
    let config = f.path("config");
    std::fs::create_dir_all(&config).unwrap();
    for folder in 0..1000 {
        let at = f.root.join(format!("A/資料夾 folder {folder:04}"));
        std::fs::create_dir_all(&at).unwrap();
        for file in 0..100 {
            std::fs::write(at.join(format!("檔案 {file:03}.bin")), b"12345").unwrap();
        }
    }
    f.allow(&["A"]);
    f.remote.follow(config.clone());
    let folder = f.path("A").to_string_lossy().into_owned();
    let timed = |f: &Fixture| {
        let start = std::time::Instant::now();
        let space = ask(f, &folder);
        (space, start.elapsed())
    };

    let (first, took) = timed(&f);
    println!("第一次 {took:?}");
    assert_eq!((first.files, first.size), (100_000, 500_000));
    assert_eq!(first.since_last, None);

    let grew = f.root.join("A/資料夾 folder 0007/檔案 000.bin");
    std::fs::write(grew, vec![b'x'; 1005]).unwrap();
    f.file("A/新的 new/one.bin", &"x".repeat(2000));
    let (second, took) = timed(&f);
    println!("第二次 {took:?}");
    assert_eq!((second.files, second.size), (100_001, 503_000));
    let since = second.since_last.unwrap();
    let grown: Vec<_> = since
        .grown
        .iter()
        .map(|g| (g.size, g.size_before))
        .collect();
    assert_eq!(grown, [(2000, None), (1500, Some(500))]);
    println!("紀錄 {:?}", fm_core::space_history::summary(&config));
}
