//! 視窗內拖放的規則：放下去是搬移、複製，還是不能放，以及游標旁邊那句話。
//! 只看路徑字串與清單給的磁碟序號，不碰硬碟。
//!
//! 本機到遠端是上傳、遠端到本機是下載（都是複製）；同一台主機內是搬移，
//! 按 Ctrl 是複製；兩台主機之間不能放。遠端的東西只會走這三條，不會變成本機的檔案操作。

use std::path::{Component, Path, PathBuf, Prefix};

use crate::api::Location;
use crate::fileops::is_under;
use crate::net::{RemotePath, RemoteTarget};
use crate::ops::{Request, Target};
use crate::path;

/// 拖的東西，按下那一刻就固定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dragged {
    Local {
        items: Vec<Target>,
        /// 從搜尋結果拖的：只能複製。
        copy_only: bool,
    },
    Remote {
        site: String,
        items: Vec<RemoteTarget>,
    },
    /// 「最近」裡的遠端項目：看得到在拖，但哪裡都不能放，也不交給別的程式。
    Blocked { count: usize },
    /// 別的程式拖來的。
    External {
        count: usize,
        /// 還不是檔案的東西沒有路徑。
        paths: Vec<PathBuf>,
        copy_only: bool,
    },
}

/// 放的地方。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropPlace {
    Folder {
        path: PathBuf,
        /// 目的地的磁碟序號；清單沒給（側欄、分頁）就是 `None`，改看磁碟代號。
        volume: Option<u64>,
        /// 捷徑資料夾：實際在哪顆磁碟不知道。
        link: bool,
    },
    Remote {
        site: String,
        /// 還不知道是哪個資料夾（連線還沒列出起始位置）就是 `None`。
        path: Option<RemotePath>,
        /// 寫在游標旁那句話裡的名稱。
        name: String,
        live: bool,
    },
    /// 分頁標籤：停一下切過去，本身不能放。
    Tab(usize),
    /// 側欄的「資源回收筒」：放上去跟按 `Delete` 一樣。
    RecycleBin,
    /// 暫存籃：只記位置，檔案不動。
    Shelf,
}

/// 已經在某個資源回收筒裡的。
fn binned(file: &Path) -> bool {
    file.components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Move,
    Copy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub ctrl: bool,
    pub shift: bool,
}

impl Dragged {
    pub fn count(&self) -> usize {
        match self {
            Dragged::Local { items, .. } => items.len(),
            Dragged::Remote { items, .. } => items.len(),
            Dragged::External { count, .. } | Dragged::Blocked { count } => *count,
        }
    }
}

/// 磁碟代號（大寫）；`\\伺服器\…` 這類沒有。
fn drive_letter(file: &Path) -> Option<u8> {
    match file.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                Some(letter.to_ascii_uppercase())
            }
            _ => None,
        },
        _ => None,
    }
}

/// NAS：`\\` 開頭，或對應到網路的磁碟代號（`mapped` 是側欄「網路位置」的路徑）。
pub fn is_network(file: &Path, mapped: &[PathBuf]) -> bool {
    match file.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
            _ => {
                let letter = drive_letter(file);
                letter.is_some() && mapped.iter().any(|m| drive_letter(m) == letter)
            }
        },
        _ => false,
    }
}

/// 同一顆磁碟才回 `true`；任何一邊不確定就當成不同顆（複製比較安全）。
fn same_disk(item: &Target, into: &Path, volume: Option<u64>, link: bool) -> bool {
    let Some(id) = item.id else {
        return false;
    };
    let letter = drive_letter(into);
    !link
        && letter.is_some()
        && drive_letter(&item.path) == letter
        && volume.is_none_or(|volume| volume == id.volume)
}

/// 放下去會做什麼；`None` 是不能放。
///
/// 原本就在那個資料夾、放到自己或自己底下：不能放。
/// NAS 與搜尋結果只能複製；其他照 Ctrl（複製）、Shift（搬移），
/// 沒按就是同一顆磁碟搬移、不同顆複製。兩個都按當成複製。
pub fn decide(
    dragged: &Dragged,
    place: &DropPlace,
    keys: Keys,
    mapped: &[PathBuf],
) -> Option<Action> {
    if dragged.count() == 0 {
        return None;
    }
    let (items, copy_only, into, volume, link) = match (dragged, place) {
        (_, DropPlace::Tab(_)) | (Dragged::Blocked { .. }, _) => return None,
        // 別的程式拖來的要每一個都是真的檔案。
        (Dragged::External { count, paths, .. }, DropPlace::Shelf) => {
            return (paths.len() == *count).then_some(Action::Copy);
        }
        (_, DropPlace::Shelf) => return Some(Action::Copy),
        // 只收本機的檔案：搜尋結果跟按 `Delete` 一樣不收；別的程式拖來的
        // 每一個都要是真的檔案，而且來源准許拿走。
        (
            Dragged::Local {
                items,
                copy_only: false,
            },
            DropPlace::RecycleBin,
        ) => {
            return (!items.iter().any(|i| binned(&i.path))).then_some(Action::Move);
        }
        (
            Dragged::External {
                count,
                paths,
                copy_only: false,
            },
            DropPlace::RecycleBin,
        ) => {
            let real = paths.len() == *count && !paths.iter().any(|p| binned(p));
            return real.then_some(Action::Move);
        }
        (_, DropPlace::RecycleBin) => return None,
        // 照 Windows 的說法：一般是複製，按 Shift 是搬移。
        (
            Dragged::External {
                paths, copy_only, ..
            },
            DropPlace::Folder { path: into, .. },
        ) => {
            let there = !paths.is_empty()
                && paths.iter().all(|p| {
                    p.parent()
                        .is_some_and(|parent| is_under(parent, into) && is_under(into, parent))
                });
            let inside = paths.iter().any(|p| is_under(into, p));
            let action = match keys.shift && !keys.ctrl && !copy_only {
                true => Action::Move,
                false => Action::Copy,
            };
            return (!there && !inside).then_some(action);
        }
        (Dragged::External { .. }, DropPlace::Remote { path, live, .. }) => {
            return (*live && path.is_some()).then_some(Action::Copy);
        }
        (Dragged::Local { .. }, DropPlace::Remote { path, live, .. }) => {
            return (*live && path.is_some()).then_some(Action::Copy);
        }
        (Dragged::Remote { .. }, DropPlace::Folder { .. }) => return Some(Action::Copy),
        (
            Dragged::Remote { site, items },
            DropPlace::Remote {
                site: to,
                path: Some(into),
                live: true,
                ..
            },
        ) if site == to => {
            if keys.ctrl {
                // 複製可以放回原資料夾（自動取新名字）。
                let inside = items.iter().any(|i| into.is_under(&i.path));
                return (!inside).then_some(Action::Copy);
            }
            let there = items.iter().all(|i| i.path.parent().as_ref() == Some(into));
            let inside = items.iter().any(|i| into.is_under(&i.path));
            return (!there && !inside).then_some(Action::Move);
        }
        (Dragged::Remote { .. }, DropPlace::Remote { .. }) => return None,
        (Dragged::Local { items, copy_only }, DropPlace::Folder { path, volume, link }) => {
            (items, copy_only, path, volume, link)
        }
    };
    let already_there = |item: &Target| {
        item.path
            .parent()
            .is_some_and(|parent| is_under(parent, into) && is_under(into, parent))
    };
    if items.iter().all(already_there) || items.iter().any(|item| is_under(into, &item.path)) {
        return None;
    }
    let network =
        is_network(into, mapped) || items.iter().any(|item| is_network(&item.path, mapped));
    Some(if *copy_only || network || keys.ctrl {
        Action::Copy
    } else if keys.shift
        || items
            .iter()
            .all(|item| same_disk(item, into, *volume, *link))
    {
        Action::Move
    } else {
        Action::Copy
    })
}

/// 本機項目放到本機資料夾時要做的事。遠端的項目沒有這種要求。
pub fn request(dragged: Dragged, into: PathBuf, action: Action) -> Option<Request> {
    let items = match dragged {
        Dragged::Local { items, .. } => items,
        Dragged::External { paths, .. } => paths
            .into_iter()
            .map(|path| Target { path, id: None })
            .collect(),
        Dragged::Remote { .. } | Dragged::Blocked { .. } => return None,
    };
    Some(match action {
        Action::Move => Request::Move { items, into },
        Action::Copy => Request::Copy { items, into },
    })
}

/// 跟著游標的那句話。`place` 是游標底下的地方。
pub fn label(dragged: &Dragged, place: Option<&DropPlace>, action: Option<Action>) -> String {
    let count = dragged.count();
    if matches!(dragged, Dragged::Blocked { .. }) {
        return crate::t!(core::drag::blocked).to_owned();
    }
    let Some(place) = place else {
        return crate::t!(core::drag::items(count));
    };
    let name = match place {
        DropPlace::Folder { path: into, .. } => path::title(&Location::Folder(into.clone())),
        DropPlace::Remote { name, .. } => name.clone(),
        DropPlace::Tab(_) => return crate::t!(core::drag::items(count)),
        DropPlace::Shelf => {
            return match action {
                Some(_) => crate::t!(app_main::shelf::drop(count)),
                None => crate::t!(core::drag::not_here).to_owned(),
            };
        }
        DropPlace::RecycleBin => {
            return match (action, dragged) {
                (Some(_), _) => crate::t!(core::drag::recycle(count)),
                (None, Dragged::Remote { .. }) => crate::t!(core::drag::remote_no_bin).to_owned(),
                (None, _) => crate::t!(core::drag::not_here).to_owned(),
            };
        }
    };
    let Some(action) = action else {
        return match (dragged, place) {
            (_, DropPlace::Remote { live: false, .. }) => crate::t!(core::drag::not_connected),
            (Dragged::Remote { site, .. }, DropPlace::Remote { site: to, .. }) if site != to => {
                crate::t!(core::drag::between_hosts)
            }
            (_, DropPlace::Remote { path: None, .. }) => crate::t!(core::drag::open_first),
            _ => crate::t!(core::drag::not_here),
        }
        .to_owned();
    };
    let verb = match (dragged, place, action) {
        (Dragged::Local { .. }, DropPlace::Remote { .. }, _) => crate::t!(core::drag::upload),
        (Dragged::Remote { .. }, DropPlace::Folder { .. }, _) => crate::t!(core::drag::download),
        (_, _, Action::Move) => crate::t!(core::drag::move_verb),
        (_, _, Action::Copy) => crate::t!(core::drag::copy_verb),
    };
    crate::t!(core::drag::to(verb, count, &name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::FileId;

    fn item(path: &str, volume: Option<u64>) -> Target {
        Target {
            path: path.into(),
            id: volume.map(|volume| FileId {
                volume,
                file: [0; 16],
            }),
        }
    }

    #[test]
    fn the_recycle_bin_takes_only_local_files() {
        let bin = DropPlace::RecycleBin;
        let go = |d: &Dragged| decide(d, &bin, Keys::default(), &[]);
        let files = [item(r"C:\a.txt", Some(1))];
        assert_eq!(go(&local(&files)), Some(Action::Move));
        let found = Dragged::Local {
            items: files.to_vec(),
            copy_only: true,
        };
        assert_eq!(go(&found), None, "搜尋結果跟按 Delete 一樣不收");
        assert_eq!(go(&local(&[item(r"C:\$recycle.bin\S-1\$R1", None)])), None);
        let remote = Dragged::Remote {
            site: "a".into(),
            items: Vec::new(),
        };
        assert_eq!(go(&remote), None);
        assert_eq!(go(&Dragged::Blocked { count: 1 }), None);
        let outside = |paths: &[&str], count| Dragged::External {
            count,
            paths: paths.iter().map(PathBuf::from).collect(),
            copy_only: false,
        };
        assert_eq!(go(&outside(&[r"C:\a"], 1)), Some(Action::Move));
        assert_eq!(go(&outside(&[r"C:\a"], 2)), None, "有的不是檔案");
        assert_eq!(go(&outside(&[], 0)), None);
    }

    fn local(items: &[Target]) -> Dragged {
        Dragged::Local {
            items: items.to_vec(),
            copy_only: false,
        }
    }

    fn folder(path: &str) -> DropPlace {
        DropPlace::Folder {
            path: path.into(),
            volume: None,
            link: false,
        }
    }

    const NONE: Keys = Keys {
        ctrl: false,
        shift: false,
    };
    const CTRL: Keys = Keys {
        ctrl: true,
        shift: false,
    };
    const SHIFT: Keys = Keys {
        ctrl: false,
        shift: true,
    };

    fn act(dragged: &Dragged, place: &DropPlace, keys: Keys) -> Option<Action> {
        decide(dragged, place, keys, &[PathBuf::from(r"Z:\")])
    }

    #[test]
    fn same_disk_moves_other_disk_copies_and_keys_override() {
        let one = local(&[item(r"D:\a\x", Some(1))]);
        assert_eq!(act(&one, &folder(r"D:\b"), NONE), Some(Action::Move));
        assert_eq!(act(&one, &folder(r"d:\b"), NONE), Some(Action::Move));
        assert_eq!(act(&one, &folder(r"E:\b"), NONE), Some(Action::Copy));
        assert_eq!(act(&one, &folder(r"D:\b"), CTRL), Some(Action::Copy));
        assert_eq!(act(&one, &folder(r"E:\b"), SHIFT), Some(Action::Move));
        let both = Keys {
            ctrl: true,
            shift: true,
        };
        assert_eq!(act(&one, &folder(r"D:\b"), both), Some(Action::Copy));
    }

    #[test]
    fn anything_unknown_counts_as_another_disk() {
        let unknown = local(&[item(r"D:\a\x", None)]);
        assert_eq!(act(&unknown, &folder(r"D:\b"), NONE), Some(Action::Copy));
        let one = local(&[item(r"D:\a\x", Some(1))]);
        let place = |volume, link| DropPlace::Folder {
            path: r"D:\b".into(),
            volume,
            link,
        };
        assert_eq!(act(&one, &place(Some(1), false), NONE), Some(Action::Move));
        // 掛接在同一個代號底下的另一顆磁碟。
        assert_eq!(act(&one, &place(Some(2), false), NONE), Some(Action::Copy));
        assert_eq!(act(&one, &place(Some(1), true), NONE), Some(Action::Copy));
        // 混著兩顆磁碟的來源（搜尋結果以外不會有）。
        let mixed = local(&[item(r"D:\a\x", Some(1)), item(r"E:\a\y", Some(1))]);
        assert_eq!(act(&mixed, &folder(r"D:\b"), NONE), Some(Action::Copy));
    }

    #[test]
    fn a_nas_and_search_results_only_copy() {
        let local_item = local(&[item(r"D:\a\x", Some(1))]);
        for into in [r"\\nas\share\b", r"\\?\UNC\nas\share", r"Z:\b"] {
            assert_eq!(
                act(&local_item, &folder(into), SHIFT),
                Some(Action::Copy),
                "{into}"
            );
        }
        for from in [r"\\nas\share\x", r"Z:\a\x"] {
            let remote = local(&[item(from, Some(1))]);
            assert_eq!(act(&remote, &folder(r"Z:\b"), NONE), Some(Action::Copy));
            assert_eq!(act(&remote, &folder(r"D:\b"), SHIFT), Some(Action::Copy));
        }
        let found = Dragged::Local {
            items: vec![item(r"D:\a\x", Some(1))],
            copy_only: true,
        };
        assert_eq!(act(&found, &folder(r"D:\b"), SHIFT), Some(Action::Copy));
    }

    #[test]
    fn back_where_it_was_or_into_itself_is_not_allowed() {
        let items = local(&[item(r"D:\a\x", Some(1)), item(r"D:\a\y", Some(1))]);
        for into in [r"D:\a", r"d:\A", r"D:\a\x", r"D:\a\y\deep\er"] {
            for keys in [NONE, CTRL, SHIFT] {
                assert_eq!(act(&items, &folder(into), keys), None, "{into}");
            }
        }
        assert_eq!(act(&items, &folder(r"D:\"), NONE), Some(Action::Move));
        // 名稱開頭一樣不算在底下。
        assert_eq!(act(&items, &folder(r"D:\a\xx"), NONE), Some(Action::Move));
        assert_eq!(act(&local(&[]), &folder(r"D:\b"), NONE), None);
        assert_eq!(act(&items, &DropPlace::Tab(1), NONE), None);
    }

    #[test]
    fn remote_items_upload_download_or_move_but_never_cross_hosts() {
        let remote = |path: &str| RemotePath::parse(path).unwrap();
        let target = |path: &str| RemoteTarget {
            path: remote(path),
            kind: crate::net::RemoteKind::File,
            size: None,
            modified: None,
        };
        let dragged = Dragged::Remote {
            site: "a".into(),
            items: vec![target("/x/y")],
        };
        let place = |site: &str, path: &str, live| DropPlace::Remote {
            site: site.into(),
            path: RemotePath::parse(path),
            name: "備份".into(),
            live,
        };
        let text = |d: &Dragged, p: &DropPlace| label(d, Some(p), act(d, p, NONE));
        let other = place("a", "/z", true);
        assert_eq!(act(&dragged, &other, CTRL), Some(Action::Copy));
        assert_eq!(
            act(&dragged, &place("a", "/x", true), CTRL),
            Some(Action::Copy)
        );
        assert_eq!(act(&dragged, &place("a", "/x/y/z", true), CTRL), None);
        assert_eq!(act(&dragged, &place("b", "/z", true), CTRL), None);
        assert_eq!(text(&dragged, &other), "搬移 1 個項目到 備份");
        assert_eq!(act(&dragged, &place("a", "/x", true), NONE), None);
        assert_eq!(act(&dragged, &place("a", "/x/y/z", true), NONE), None);
        assert_eq!(
            text(&dragged, &place("b", "/z", true)),
            "兩台主機之間不能直接傳"
        );
        assert_eq!(text(&dragged, &place("a", "/z", false)), "還沒連線，不能放");
        assert_eq!(text(&dragged, &folder(r"D:\備份")), "下載 1 個項目到 備份");
        let one = local(&[item(r"D:\a\x", Some(1))]);
        assert_eq!(act(&one, &other, SHIFT), Some(Action::Copy));
        assert_eq!(text(&one, &other), "上傳 1 個項目到 備份");
        assert_eq!(act(&one, &place("a", "", true), NONE), None);
        assert_eq!(request(dragged, r"D:\b".into(), Action::Move), None);
    }

    #[test]
    fn what_the_label_says() {
        let one = item(r"D:\a\x", Some(1));
        let items = local(&[one.clone(), one.clone(), one]);
        let place = folder(r"D:\備份");
        let text = |action| label(&items, Some(&place), action);
        assert_eq!(text(Some(Action::Move)), "搬移 3 個項目到 備份");
        assert_eq!(text(Some(Action::Copy)), "複製 3 個項目到 備份");
        assert_eq!(text(None), "不能放到這裡");
        assert_eq!(label(&items, None, None), "3 個項目");
        assert_eq!(label(&items, Some(&DropPlace::Tab(0)), None), "3 個項目");
    }
}
