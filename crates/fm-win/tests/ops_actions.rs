//! 各動作：內容完全相同；中文、表情符號、唯讀、長路徑、多層資料夾。準備之後換掉的不動。

mod ops_support;

use std::fs;
use std::path::{Path, PathBuf};

use fm_core::api::ErrorKind;
use fm_core::ops::{Choice, FileOps, ItemResult, NewTemplate, Request, Target};
use ops_support::*;

/// 名稱與型態都麻煩的一棵樹。
fn awkward_tree(root: &Path) {
    write(&root.join("中文 檔名 😀.txt"), "你好");
    write(
        &root.join("層一").join("層二").join("層三").join("deep.bin"),
        "deep",
    );
    fs::create_dir_all(verbatim(&root.join("空資料夾"))).unwrap();
    let readonly = write(&root.join("唯讀.txt"), "read only");
    let mut permissions = fs::metadata(&readonly).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&readonly, permissions).unwrap();
}

/// 超過 260 字的路徑，回傳（最上層資料夾，裡面的相對路徑）。
fn long_path(root: &Path) -> PathBuf {
    let mut relative = PathBuf::new();
    for i in 0..6 {
        relative.push(format!("{i}{}", "長".repeat(50)));
    }
    write(&root.join(&relative).join("end.txt"), "long");
    relative.join("end.txt")
}

#[test]
fn create_folder_and_rename() {
    let sandbox = Sandbox::new("create");
    let made = sandbox.run(
        Request::CreateFolder {
            parent: sandbox.dir.clone(),
            name: "新的 😀".into(),
        },
        Vec::new(),
    );
    all_done(&made);
    assert!(sandbox.dir.join("新的 😀").is_dir());

    let exists = sandbox
        .ops
        .prepare(Request::CreateFolder {
            parent: sandbox.dir.clone(),
            name: "新的 😀".into(),
        })
        .recv_blocking()
        .unwrap();
    assert_eq!(exists.unwrap_err().kind, ErrorKind::Exists);

    let file = sandbox.file("abc.txt", "content");
    sandbox.file("other.txt", "other");
    for (name, kind) in [
        ("other.txt", ErrorKind::Exists),
        ("OTHER.TXT", ErrorKind::Exists),
        ("a:b", ErrorKind::InvalidName),
        ("con", ErrorKind::InvalidName),
    ] {
        let refused = sandbox
            .ops
            .prepare(Request::Rename {
                item: target(&file),
                name: name.into(),
            })
            .recv_blocking()
            .unwrap();
        assert_eq!(refused.unwrap_err().kind, kind, "{name}");
    }
    // 只改大小寫要成功。
    for (from, to) in [("abc.txt", "ABC.txt"), ("ABC.txt", "改名 😀.md")] {
        let renamed = sandbox.run(
            Request::Rename {
                item: target(&sandbox.dir.join(from)),
                name: to.into(),
            },
            Vec::new(),
        );
        all_done(&renamed);
        let names: Vec<_> = snapshot(&sandbox.dir).into_keys().collect();
        assert!(names.contains(&PathBuf::from(to)), "{names:?}");
    }
    assert_eq!(read(&sandbox.dir.join("改名 😀.md")), "content");
    assert_eq!(read(&sandbox.dir.join("other.txt")), "other");
}

fn copy_and_move(source_root: &Path, sandbox: &Sandbox, destination: &Path) {
    let tree = source_root.join("tree");
    awkward_tree(&tree);
    let single = write(&source_root.join("single 😀.txt"), "single");
    let before = snapshot(&tree);
    let copies = destination.join("copies");
    let moved = destination.join("moved");
    fs::create_dir_all(&copies).unwrap();
    fs::create_dir_all(&moved).unwrap();

    all_done(&sandbox.copy(&[&tree, &single], &copies));
    assert_eq!(snapshot(&copies.join("tree")), before);
    assert_eq!(snapshot(&tree), before, "來源不可以變");
    assert_eq!(read(&copies.join("single 😀.txt")), "single");

    all_done(&sandbox.move_to(&[&tree, &single], &moved));
    assert_eq!(snapshot(&moved.join("tree")), before);
    assert_eq!(read(&moved.join("single 😀.txt")), "single");
    assert!(!exists(&tree) && !exists(&single));
}

#[test]
fn copy_and_move_on_the_same_volume() {
    let sandbox = Sandbox::new("same");
    let source = sandbox.folder("from");
    let destination = sandbox.folder("to");
    copy_and_move(&source, &sandbox, &destination);
}

#[test]
fn copy_and_move_across_volumes() {
    let sandbox = Sandbox::new("cross");
    let source = sandbox.folder("from");
    assert_ne!(
        source.components().next(),
        sandbox.other.components().next(),
        "要在兩顆磁碟上才測得到"
    );
    copy_and_move(&source, &sandbox, &sandbox.other);
    // 反方向：C: 到 D:。
    let back = sandbox.folder("back");
    let tree = sandbox.other.join("moved").join("tree");
    let before = snapshot(&tree);
    all_done(&sandbox.move_to(&[&tree], &back));
    assert_eq!(snapshot(&back.join("tree")), before);
    assert!(!exists(&tree));
}

/// 複製引擎做不了超過 260 字的路徑：一開始就擋、什麼都不動；同磁碟搬移、改名照做。
#[test]
fn long_paths_move_on_one_volume_but_are_not_copied() {
    let sandbox = Sandbox::new("long");
    let tree = sandbox.folder("tree");
    let end = long_path(&tree);
    assert!(tree.join(&end).as_os_str().len() > 300);
    let before = snapshot(&tree);
    let to = sandbox.folder("to");
    for request in [
        Request::Copy {
            items: targets(&[&tree]),
            into: to.clone(),
        },
        Request::Move {
            items: targets(&[&tree]),
            into: sandbox.other.clone(),
        },
        Request::Recycle {
            items: targets(&[&tree]),
        },
    ] {
        let plan = sandbox.prepare(request);
        assert_eq!(
            (plan.ready, plan.blocked.len()),
            (0, 1),
            "{:?}",
            plan.blocked
        );
    }
    assert_eq!(snapshot(&tree), before);
    assert!(snapshot(&to).is_empty() && snapshot(&sandbox.other).is_empty());

    let moved = sandbox.move_to(&[&tree], &to);
    all_done(&moved);
    assert_eq!(snapshot(&to.join("tree")), before);
    all_done(&sandbox.undo(&moved).1);
    assert_eq!(snapshot(&tree), before);

    // 深處的單一檔案：改名、搬移都行。
    let deep = tree.join(&end);
    let folder = deep.parent().unwrap().to_path_buf();
    let renamed = sandbox.run(
        Request::Rename {
            item: target(&deep),
            name: "renamed.txt".into(),
        },
        Vec::new(),
    );
    all_done(&renamed);
    let deep = folder.join("renamed.txt");
    all_done(&sandbox.move_to(&[&deep], &to));
    assert_eq!(read(&to.join("renamed.txt")), "long");
}

/// 路徑長但沒超過的，複製內容相同。
#[test]
fn nearly_long_paths_are_copied() {
    let sandbox = Sandbox::new("near");
    let tree = sandbox.folder("tree");
    let room = 250 - tree.join("to").as_os_str().len();
    let name: String = "長".repeat(room.min(200) - 10);
    write(&tree.join(&name).join("end.txt"), "near");
    let before = snapshot(&tree);
    let to = sandbox.folder("to");
    all_done(&sandbox.copy(&[&tree], &to));
    assert_eq!(snapshot(&to.join("tree")), before);
}

#[test]
fn recycle_keeps_every_byte() {
    let sandbox = Sandbox::new("recycle");
    let tree = sandbox.folder("tree");
    awkward_tree(&tree);
    let file = sandbox.file("中文 😀.txt", "bin me");
    let before = snapshot(&tree);
    let outcome = sandbox.recycle(&[&tree, &file]);
    all_done(&outcome);
    assert!(!exists(&tree) && !exists(&file));
    let binned = in_bin(&[&sandbox.dir]);
    assert_eq!(binned.len(), 2, "{binned:?}");
    for (_, data, original) in binned {
        if original.ends_with("tree") {
            assert_eq!(snapshot(&data), before);
        } else {
            assert_eq!(read(&data), "bin me");
        }
    }
}

#[test]
fn copy_into_own_folder_is_named_as_a_copy() {
    let sandbox = Sandbox::new("own");
    let file = sandbox.file("a.txt", "a");
    let folder = sandbox.folder("f.x");
    for expected in ["a - 複製.txt", "a - 複製 (2).txt"] {
        let plan = sandbox.prepare(Request::Copy {
            items: targets(&[&file, &folder]),
            into: sandbox.dir.clone(),
        });
        assert!(plan.conflicts.is_empty());
        all_done(&finish(sandbox.ops.start(plan, Vec::new())));
        assert_eq!(read(&sandbox.dir.join(expected)), "a");
    }
    assert!(sandbox.dir.join("f.x - 複製").is_dir());

    let plan = sandbox.prepare(Request::Move {
        items: targets(&[&file]),
        into: sandbox.dir.clone(),
    });
    assert_eq!((plan.ready, plan.blocked.len()), (0, 1));
    let inside = sandbox.folder("f.x/inner");
    for into in [folder.clone(), inside] {
        for request in [
            Request::Copy {
                items: targets(&[&folder]),
                into: into.clone(),
            },
            Request::Move {
                items: targets(&[&folder]),
                into: into.clone(),
            },
        ] {
            let plan = sandbox.prepare(request);
            assert_eq!(plan.ready, 0, "{:?}", plan.blocked);
        }
    }
}

#[test]
fn too_big_for_the_disk_is_refused() {
    let sandbox = Sandbox::new("space");
    let huge = sandbox.dir.join("huge.bin");
    sparse(&huge, 4 << 40);
    let refused = sandbox
        .ops
        .prepare(Request::Copy {
            items: targets(&[&huge]),
            into: sandbox.other.clone(),
        })
        .recv_blocking()
        .unwrap();
    assert_eq!(refused.unwrap_err().kind, ErrorKind::NoSpace);
    fs::remove_file(&huge).unwrap();
}

/// 把 `path` 換成同名的另一個。
fn swap_file(path: &Path, content: &str) {
    fs::rename(path, path.with_extension("moved-away")).unwrap();
    write(path, content);
}

#[test]
fn swapped_items_are_left_alone() {
    let sandbox = Sandbox::new("swap");
    let file = sandbox.file("a.txt", "original");
    let into = sandbox.folder("into");
    let stale = target(&file);
    let items = vec![stale.clone()];
    // 準備之前就換掉了。
    swap_file(&file, "another");
    for request in [
        Request::Recycle {
            items: items.clone(),
        },
        Request::Copy {
            items: items.clone(),
            into: into.clone(),
        },
        Request::Move {
            items: items.clone(),
            into: into.clone(),
        },
    ] {
        let plan = sandbox.prepare(request);
        assert_eq!(plan.ready, 0);
        assert_eq!(plan.blocked[0].error.kind, ErrorKind::Changed);
    }
    let rename = sandbox
        .ops
        .prepare(Request::Rename {
            item: stale,
            name: "b.txt".into(),
        })
        .recv_blocking()
        .unwrap();
    assert_eq!(rename.unwrap_err().kind, ErrorKind::Changed);

    // 準備之後、動手之前換掉。id 是 None 的（剪貼簿來的）也一樣要擋。
    fs::remove_file(sandbox.dir.join("a.moved-away")).unwrap();
    let unknown = Target {
        path: file.clone(),
        id: None,
    };
    let requests: [fn(Target, PathBuf) -> Request; 4] = [
        |item, _| Request::Recycle { items: vec![item] },
        |item, into| Request::Copy {
            items: vec![item],
            into,
        },
        |item, into| Request::Move {
            items: vec![item],
            into,
        },
        |item, _| Request::Rename {
            item,
            name: "b.txt".into(),
        },
    ];
    for request in requests {
        for item in [target(&file), unknown.clone()] {
            let plan = sandbox.prepare(request(item, into.clone()));
            swap_file(&file, "swapped");
            let outcome = finish(sandbox.ops.start(plan, Vec::new()));
            assert_eq!(failure(&outcome.items[0].result).kind, ErrorKind::Changed);
            assert_eq!(read(&file), "swapped");
            assert!(snapshot(&into).is_empty());
            fs::remove_file(sandbox.dir.join("a.moved-away")).unwrap();
        }
    }
}

#[test]
fn swapped_destination_folder_is_not_written() {
    let sandbox = Sandbox::new("swapdir");
    let file = sandbox.file("a.txt", "a");
    let into = sandbox.folder("into");
    for moving in [false, true] {
        let items = targets(&[&file]);
        let request = if moving {
            Request::Move {
                items,
                into: into.clone(),
            }
        } else {
            Request::Copy {
                items,
                into: into.clone(),
            }
        };
        let plan = sandbox.prepare(request);
        fs::rename(&into, sandbox.dir.join(format!("old-{moving}"))).unwrap();
        fs::create_dir(&into).unwrap();
        let outcome = finish(sandbox.ops.start(plan, vec![Choice::Replace]));
        assert_eq!(failure(&outcome.items[0].result).kind, ErrorKind::Changed);
        assert!(snapshot(&into).is_empty());
        assert_eq!(read(&file), "a");
    }
}

#[test]
fn a_plan_works_only_once_and_nothing_happens_before_start() {
    let sandbox = Sandbox::new("once");
    let file = sandbox.file("a.txt", "a");
    let before = snapshot(&sandbox.dir);
    let plan = sandbox.prepare(Request::Recycle {
        items: targets(&[&file]),
    });
    assert_eq!(snapshot(&sandbox.dir), before, "prepare 不可以動檔案");
    let again = fm_core::ops::Plan {
        id: plan.id,
        request: plan.request.clone(),
        ready: 1,
        bytes: 0,
        conflicts: Vec::new(),
        blocked: Vec::new(),
        warnings: Vec::new(),
        need: None,
        ai_grant: Vec::new(),
        exact: None,
        by_ai: false,
    };
    all_done(&finish(sandbox.ops.start(plan, Vec::new())));
    write(&file, "new");
    let second = finish(sandbox.ops.start(again, Vec::new()));
    assert!(matches!(second.items[0].result, ItemResult::Failed(_)));
    assert_eq!(read(&file), "new");
}

#[test]
fn a_new_file_is_made_from_its_template_and_never_over_another() {
    let sandbox = Sandbox::new("new-file");
    let model = sandbox.file("template.docx", "範本內容");
    let ask = |name: &str, template: NewTemplate| Request::CreateFile {
        parent: sandbox.dir.clone(),
        name: name.into(),
        template,
    };
    for (name, template, content) in [
        ("新增 文字文件.txt", NewTemplate::Empty, ""),
        ("新增 壓縮檔.zip", NewTemplate::Bytes(b"PK".to_vec()), "PK"),
        ("新增 文件.docx", NewTemplate::File(model), "範本內容"),
    ] {
        all_done(&sandbox.run(ask(name, template), Vec::new()));
        assert_eq!(read(&sandbox.dir.join(name)), content);
    }
    let exists = sandbox
        .ops
        .prepare(ask("新增 文件.docx", NewTemplate::Empty))
        .recv_blocking()
        .unwrap();
    assert_eq!(exists.unwrap_err().kind, ErrorKind::Exists);
    assert_eq!(read(&sandbox.dir.join("新增 文件.docx")), "範本內容");
}

#[test]
fn a_template_that_grew_too_large_is_not_read_in() {
    let sandbox = Sandbox::new("large-template");
    let model = sandbox.file("template.bin", "");
    fs::File::options()
        .write(true)
        .open(&model)
        .unwrap()
        .set_len((64 << 20) + 1)
        .unwrap();
    let request = Request::CreateFile {
        parent: sandbox.dir.clone(),
        name: "新增.bin".into(),
        template: NewTemplate::File(model),
    };
    let done = sandbox.run(request, Vec::new());
    let ItemResult::Failed(why) = &done.items[0].result else {
        panic!("{:?}", done.items[0].result);
    };
    assert_eq!(why.message, "範本太大");
    assert!(!sandbox.dir.join("新增.bin").exists());
}
