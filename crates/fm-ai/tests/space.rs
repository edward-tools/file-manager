//! 查空間與資料夾總覽：真的掃、只在允許的範圍、只看。

mod common;

use common::Fixture;
use fm_core::remote::{Answer, Ask, Refusal};

fn text(path: std::path::PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn space_and_overview_add_up_what_is_really_there() {
    let f = Fixture::new("space");
    f.file("A/big/one.bin", &"x".repeat(3000));
    f.file("A/big/deep/two.bin", &"x".repeat(2000));
    f.file("A/small/one.bin", &"x".repeat(3000));
    f.file("A/top.txt", "hello");
    f.file("outside/secret.bin", "secret");
    f.junction("A/link", "outside");
    f.allow(&["A"]);
    let folder = text(f.path("A"));

    let Answer::Space(space) = f.ask(Ask::Space {
        folder: folder.clone(),
        limit: Some(2),
    }) else {
        panic!("應該是查空間的結果");
    };
    assert_eq!((space.files, space.size, space.links), (4, 8005, 1));
    let folders: Vec<_> = space.folders.iter().map(|d| (d.files, d.size)).collect();
    assert_eq!(folders, [(2, 5000), (1, 3000)]);
    assert!(space.folders[0].path.ends_with("big"));
    assert_eq!(space.largest.len(), 2);

    let Answer::Overview(overview) = f.ask(Ask::Overview {
        folder: folder.clone(),
    }) else {
        panic!("應該是總覽");
    };
    assert!(overview.complete && overview.job.is_none());
    assert_eq!((overview.files, overview.size), (4, 8005));
    assert_eq!(overview.types[0].extension, "bin");
    assert_eq!(overview.same_name_size_groups, 1);
    assert_eq!(overview.recent.len(), 4);
    let all = serde_json::to_string(&(&space, &overview)).unwrap();
    assert!(!all.contains("secret"), "連結指到外面的不算也不列");

    for (folder, limit, code) in [
        (text(f.path("outside")), None, Refusal::NotAllowed),
        (folder.clone(), Some(0), Refusal::BadRequest),
        (folder, Some(51), Refusal::BadRequest),
    ] {
        let answer = f.ask(Ask::Space { folder, limit });
        assert!(
            matches!(answer, Answer::Error { code: c, .. } if c == code),
            "{answer:?}"
        );
    }
}
