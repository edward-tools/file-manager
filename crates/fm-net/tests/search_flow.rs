//! 遠端含子資料夾搜尋：記憶體假伺服器。

mod common;

use std::collections::BTreeSet;
use std::time::Duration;

use common::*;
use fm_core::net::{Command, Event, FailKind, Protocol, RemoteKind};
use fm_core::search::{FolderSize, KindFilter, SizeFilter};

#[derive(Debug, Default)]
struct Found {
    names: BTreeSet<String>,
    count: usize,
    folders: u64,
    skipped: u64,
    truncated: bool,
}

fn send(rig: &mut Rig, folder: &str, text: &str, show_hidden: bool) -> u64 {
    let id = rig.id();
    rig.send(Command::Search {
        id,
        site: "s1".into(),
        folder: path(folder),
        text: text.into(),
        kind: KindFilter::Any,
        size: SizeFilter::Any,
        after: None,
        before: None,
        show_hidden,
    });
    id
}

async fn search(
    rig: &mut Rig,
    folder: &str,
    text: &str,
    show_hidden: bool,
) -> Result<Found, FailKind> {
    let id = send(rig, folder, text, show_hidden);
    let mut found = Found::default();
    loop {
        match rig.event().await {
            Event::Hits { id: i, entries } if i == id => {
                found.count += entries.len();
                found
                    .names
                    .extend(entries.iter().map(|e| e.path.as_ref().unwrap().to_string()));
            }
            Event::Searched {
                id: i,
                folders,
                skipped,
                truncated,
            } if i == id => {
                (found.folders, found.skipped, found.truncated) = (folders, skipped, truncated);
                return Ok(found);
            }
            Event::Failed { id: i, kind, .. } if i == id => return Err(kind),
            _ => {}
        }
    }
}

fn rig(protocol: Protocol) -> Rig {
    Rig::with(Setup {
        protocol,
        ..Setup::default()
    })
}

#[tokio::test]
async fn finds_by_name_below_without_following_links() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        let mut rig = rig(protocol);
        let server = &rig.server;
        server.folder("/home/a");
        server.folder("/home/a/報告資料夾");
        server.folder("/home/.hidden");
        server.folder("/home/no");
        server.file("/home/報告.pdf", b"1");
        server.file("/home/a/報告資料夾/年度報告.txt", b"2");
        server.file("/home/a/other.txt", b"3");
        server.file("/home/.hidden/報告.txt", b"4");
        server.file("/home/no/報告.txt", b"5");
        server.put("/home/a/報告捷徑", RemoteKind::Link, b"x");
        server.state().faults.denied.insert("/home/no".into());

        let found = search(&mut rig, "/home", "報告", false).await.unwrap();
        let expected: BTreeSet<String> = [
            "/home/報告.pdf",
            "/home/a/報告資料夾",
            "/home/a/報告資料夾/年度報告.txt",
            "/home/a/報告捷徑",
        ]
        .map(str::to_owned)
        .into();
        assert_eq!(found.names, expected, "{protocol:?}");
        assert_eq!((found.skipped, found.truncated), (1, false));

        let found = search(&mut rig, "/home", "*.txt", true).await.unwrap();
        assert!(found.names.contains("/home/.hidden/報告.txt"), "{found:?}");
        assert_eq!(found.count, 3);

        // 起點讀不到才算失敗。
        assert_eq!(
            search(&mut rig, "/home/no", "x", false).await.unwrap_err(),
            FailKind::Denied
        );
    }
}

#[tokio::test]
async fn lists_at_most_ten_thousand_and_says_so_only_when_there_are_more() {
    let mut rig = rig(Protocol::Sftp);
    for i in 0..10_000 {
        rig.server.file(&format!("/home/hit{i:05}"), b"");
    }
    let found = search(&mut rig, "/home", "hit", false).await.unwrap();
    assert_eq!((found.count, found.truncated), (10_000, false));
    rig.server.folder("/home/z");
    rig.server.file("/home/z/hit-one-more", b"");
    let found = search(&mut rig, "/home", "hit", false).await.unwrap();
    assert_eq!((found.count, found.truncated), (10_000, true));
}

#[tokio::test]
async fn one_allowed_connection_is_enough_and_a_drop_is_retried() {
    for most_lines in [1, 2] {
        let mut rig = rig(Protocol::Ftp);
        rig.server.state().faults.most_lines = most_lines;
        for i in 0..30 {
            rig.server.folder(&format!("/home/d{i}"));
            rig.server.file(&format!("/home/d{i}/hit"), b"");
        }
        let found = tokio::time::timeout(
            Duration::from_secs(20),
            search(&mut rig, "/home", "hit", false),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(found.count, 30, "{most_lines}");
    }
    let mut rig = rig(Protocol::Sftp);
    rig.server.folder("/home/d");
    rig.server.file("/home/d/hit", b"");
    assert_eq!(
        search(&mut rig, "/home", "hit", false).await.unwrap().count,
        1
    );
    rig.server.disconnect();
    assert_eq!(
        search(&mut rig, "/home", "hit", false).await.unwrap().count,
        1
    );
}

#[tokio::test]
async fn cancel_ends_it_quietly() {
    let mut rig = rig(Protocol::Sftp);
    for i in 0..3000 {
        rig.server.folder(&format!("/home/d{i:04}"));
        rig.server.file(&format!("/home/d{i:04}/hit"), b"");
    }
    let id = send(&mut rig, "/home", "hit", false);
    rig.until(|e| matches!(e, Event::Hits { id: i, .. } if i == id).then_some(()))
        .await;
    rig.send(Command::Cancel { id });
    tokio::time::sleep(Duration::from_millis(500)).await;
    while rig.events.try_recv().is_ok() {}
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(rig.events.try_recv().is_err(), "停下來之後不再送");
}

async fn size(rig: &mut Rig, folder: &str) -> Result<FolderSize, FailKind> {
    let id = rig.id();
    rig.send(Command::Size {
        id,
        site: "s1".into(),
        folder: path(folder),
    });
    loop {
        match rig.event().await {
            Event::Sized {
                id: i,
                size,
                done: true,
            } if i == id => return Ok(size),
            Event::Failed { id: i, kind, .. } if i == id => return Err(kind),
            _ => {}
        }
    }
}

#[tokio::test]
async fn size_adds_up_files_without_links_and_counts_what_it_cannot_see() {
    for protocol in [Protocol::Sftp, Protocol::Ftp] {
        let mut rig = rig(protocol);
        rig.server.folder("/home/a");
        rig.server.folder("/home/a/.hidden");
        rig.server.folder("/home/a/no");
        rig.server.file("/home/a/one", &[0; 100]);
        rig.server.file("/home/a/.hidden/two", &[0; 20]);
        rig.server.file("/home/a/no/three", &[0; 3]);
        rig.server.put("/home/a/link", RemoteKind::Link, &[0; 999]);
        let all = size(&mut rig, "/home/a").await.unwrap();
        assert_eq!((all.bytes, all.unreadable), (123, 0), "{protocol:?}");
        rig.server.state().faults.denied.insert("/home/a/no".into());
        let some = size(&mut rig, "/home/a").await.unwrap();
        assert_eq!((some.bytes, some.unreadable), (120, 1), "{protocol:?}");
        assert_eq!(
            size(&mut rig, "/home/a/no").await.unwrap_err(),
            FailKind::Denied
        );
    }
}

async fn listed(rig: &mut Rig, folder: &str) {
    let id = rig.list(Some(folder));
    rig.until(|e| matches!(e, Event::Listed { id: i, .. } if i == id).then_some(()))
        .await;
}

/// 只准一條連線的 FTP，瀏覽線閒著時讓給搜尋與大小；要瀏覽時讓回去。
#[tokio::test]
async fn an_idle_browse_line_is_lent_when_only_one_connection_is_allowed() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.state().faults.most_lines = 1;
    for i in 0..30 {
        rig.server.folder(&format!("/home/d{i}"));
        rig.server.file(&format!("/home/d{i}/hit"), b"1");
    }
    tokio::time::timeout(Duration::from_secs(30), async {
        listed(&mut rig, "/home").await;
        let found = search(&mut rig, "/home", "hit", false).await.unwrap();
        assert_eq!(found.count, 30);
        listed(&mut rig, "/home/d1").await;
        assert_eq!(size(&mut rig, "/home").await.unwrap().bytes, 30);

        // 搜尋到一半就瀏覽。
        rig.server.state().faults.slow = Some(Duration::from_millis(5));
        let id = send(&mut rig, "/home", "hit", false);
        let list = rig.list(Some("/home/d2"));
        let (mut listed, mut searched) = (false, false);
        while !(listed && searched) {
            match rig.event().await {
                Event::Listed { id: i, .. } if i == list => listed = true,
                Event::Searched { id: i, .. } if i == id => searched = true,
                Event::Failed { message, .. } => panic!("{message}"),
                _ => {}
            }
        }
    })
    .await
    .expect("等不到連線");
}

/// SFTP 斷線又沒記住密碼：直接失敗，不可以一直重連。
#[tokio::test]
async fn a_dropped_link_that_needs_a_password_fails_instead_of_spinning() {
    let mut rig = Rig::with(Setup {
        password: Some("pw".into()),
        ..Setup::default()
    });
    rig.server.folder("/home/d");
    let id = rig.list(Some("/home"));
    let (ask, _) = rig.ask().await;
    rig.answer(ask, "pw", false);
    rig.until(|e| matches!(e, Event::Listed { id: i, .. } if i == id).then_some(()))
        .await;
    rig.server.disconnect();
    tokio::time::timeout(Duration::from_secs(10), async {
        assert!(search(&mut rig, "/home", "x", false).await.is_err());
        assert!(size(&mut rig, "/home").await.is_err());
    })
    .await
    .expect("一直在重連");
}

/// FTP 名稱解不出來的資料夾進不去：要算進略過與「至少」。
#[tokio::test]
async fn a_folder_with_an_unreadable_name_is_counted() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.folder("/home/a");
    rig.server.state().extra.insert(
        "/home/a".into(),
        vec![(vec![0xff, 0xfe], RemoteKind::Folder)],
    );
    let found = search(&mut rig, "/home", "zzz", false).await.unwrap();
    assert_eq!(found.skipped, 1);
    let sized = size(&mut rig, "/home").await.unwrap();
    assert_eq!(sized.unreadable, 1);
}

/// 只准一條連線、背景正在找：按預覽要等它做完手上那個資料夾，不是直接失敗。
#[tokio::test(start_paused = true)]
async fn a_preview_waits_for_the_search_on_a_one_connection_server() {
    let mut rig = rig(Protocol::Ftp);
    rig.server.state().faults.most_lines = 1;
    rig.server.file("/home/f", b"preview me");
    for i in 0..30 {
        rig.server.folder(&format!("/home/d{i}"));
        rig.server.file(&format!("/home/d{i}/hit"), b"1");
    }
    listed(&mut rig, "/home").await;
    rig.server.state().faults.slow_list = Some(Duration::from_millis(100));
    let search = send(&mut rig, "/home", "hit", false);
    rig.until(|e| matches!(e, Event::Hits { id, .. } if id == search).then_some(()))
        .await;
    let preview = rig.id();
    rig.send(Command::Preview {
        id: preview,
        site: "s1".into(),
        path: path("/home/f"),
        limit: 100,
    });
    let (mut shown, mut found) = (false, false);
    while !(shown && found) {
        match rig.event().await {
            Event::Previewed { id, .. } if id == preview => shown = true,
            Event::Searched { id, .. } if id == search => found = true,
            Event::Failed { message, .. } => panic!("{message}"),
            _ => {}
        }
    }
}
