//! 右鍵選單放哪些東西、子選單怎麼開、鍵盤怎麼走。畫法在 `ui::overlay`。
//!
//! 打開選單時只用清單裡已經有的資料（種類、副檔名），不讀檔、不碰磁碟。

use std::path::{Path, PathBuf};
use std::time::Duration;

use fm_core::api::{EntryKind, Location};
use fm_core::columns::Column;
use fm_core::group::GroupBy;
use fm_core::listing::SortColumn;
use fm_core::net::{Protocol, RemoteKind, RemotePath};
use fm_core::shell::SendTarget;
use gpui_kit::*;

use super::files::RemoteMenu;
use super::others::{Art, Level, Others};
use super::toolbox::ToolItem;
use super::{Main, Menu, MenuCommand, Side};

/// 壓縮、解壓、ISO 的項目要不要顯示。
pub const ARCHIVE_MENU: bool = true;

/// 第一層最多幾列。
pub const MAX_ROWS: usize = 15;

/// 滑鼠停多久展開子選單。
pub const HOVER_OPEN: Duration = Duration::from_millis(250);
/// 移到別的列之後子選單多留多久（斜著移過去不會立刻收掉）。
const HOVER_CLOSE: Duration = Duration::from_millis(350);

/// 壓縮、解壓、ISO 的選單項目。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveItem {
    /// 智慧解壓。
    ExtractSmart,
    /// 多個壓縮檔各自解。
    ExtractEach,
    ExtractHere,
    /// 到「檔名」資料夾。
    ExtractNamed,
    ExtractOther,
    ExtractChoose,
    Browse,
    /// 壓縮成「名稱.zip」，不再問。
    CompressNamed,
    /// 「壓縮…」：格式、名稱、位置、程度、密碼。
    CompressAsk,
    Mount,
    /// 不掛載，解開到「檔名」資料夾。
    UnpackIso,
    OpenDisc,
    /// 退出光碟（ISO 檔或光碟機）。
    Eject,
}

/// 交給壓縮引擎的要求。內容在打開選單時就固定了。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveRequest {
    pub item: ArchiveItem,
    /// 按下時所在的欄。
    pub pane: u64,
    /// 壓縮檔、ISO、要壓的項目，或要退出的光碟機。
    pub sources: Vec<PathBuf>,
    /// 目前資料夾。
    pub folder: Option<PathBuf>,
    /// 雙欄時另一欄的資料夾。
    pub other: Option<PathBuf>,
    /// 預設名稱（不含 `.zip`、也不含原本的副檔名）。
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubMenu {
    Extract,
    Compress,
    Tools,
    /// 使用者的自訂指令。
    Custom,
    SendTo,
    CopyPath,
    /// 「排序方式」。
    Sort,
    /// 「分組方式」。
    Group,
    /// 「選取」。
    Select,
    /// 「新增」。
    New,
    /// 「顯示其他選項」。
    Others,
    /// 其他程式的某一項自己的子選單（清單裡的第幾個）。
    Nested(usize),
}

impl SubMenu {
    fn label(self) -> &'static str {
        match self {
            Self::Extract => fm_core::t!(app_menu::menu::extract_to),
            Self::Compress => fm_core::t!(app_menu::menu::compress_menu),
            Self::Tools => fm_core::t!(app_menu::menu::tools),
            Self::Custom => fm_core::t!(app_menu::menu::custom),
            Self::SendTo => fm_core::t!(app_menu::menu::send_to),
            Self::CopyPath => fm_core::t!(app_menu::menu::copy_path_menu),
            Self::Sort => fm_core::t!(app_menu::menu::sort_by),
            Self::Group => fm_core::t!(app_menu::menu::group_by),
            Self::Select => fm_core::t!(app_view::select::menu),
            Self::New => fm_core::t!(app_menu::menu::new),
            Self::Others => fm_core::t!(app_menu::menu::more_options),
            Self::Nested(_) => "",
        }
    }
}

/// 選單上的一列。
#[derive(Clone, Debug)]
pub struct MenuRow {
    pub id: SharedString,
    pub label: SharedString,
    pub keys: &'static str,
    /// `None`：子選單的入口，或只是一句說明。
    pub command: Option<MenuCommand>,
    pub sub: Option<SubMenu>,
    pub enabled: bool,
    /// 其他程式的項目才有：圖示、勾選。
    pub art: Option<Art>,
}

impl MenuRow {
    /// 鍵盤走得到、按得下去。
    pub fn actionable(&self) -> bool {
        self.enabled && (self.command.is_some() || self.sub.is_some())
    }
}

pub type Groups = Vec<Vec<MenuRow>>;

#[derive(Clone, Debug)]
pub enum SendList {
    Loading,
    Ready(Vec<SendTarget>),
    Failed(SharedString),
}

/// 打開中的選單目前停在哪裡。
#[derive(Default)]
pub struct MenuNav {
    /// 第一層反白的那一列。
    pub cursor: Option<SharedString>,
    pub sub: Option<SubMenu>,
    pub sub_cursor: Option<SharedString>,
    /// 子選單是用鍵盤打開的：清單還沒來也算停在裡面。
    pub(crate) sub_keys: bool,
    pub(crate) hover: Option<Task<()>>,
    pub send_to: Option<SendList>,
    pub(crate) send_task: Option<Task<()>>,
    pub others: Option<Others>,
    pub(crate) others_task: Option<Task<()>>,
    /// 第三層以下打開著的子選單。
    pub deeper: Vec<Level>,
    pub scroll: ScrollHandle,
    pub sub_scroll: ScrollHandle,
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// 看副檔名就知道要當壓縮檔的。
pub fn is_archive(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "zip"
            | "7z"
            | "rar"
            | "tar"
            | "gz"
            | "tgz"
            | "bz2"
            | "tbz2"
            | "xz"
            | "txz"
            | "zst"
            | "tzst"
    )
}

pub fn is_iso(path: &Path) -> bool {
    extension(path) == "iso"
}

/// 能「以系統管理員身分執行」的。
pub fn is_program(path: &Path) -> bool {
    matches!(extension(path).as_str(), "exe" | "bat" | "cmd" | "com")
}

/// 能設成桌布的。
pub fn is_picture(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "jpg" | "jpeg" | "png" | "bmp" | "gif" | "tif" | "tiff"
    )
}

impl Menu {
    /// 只選了一個（含磁碟機、共用資料夾）。
    pub(crate) fn single(&self) -> Option<(&Path, EntryKind)> {
        match &self.items[..] {
            [(path, kind)] => Some((path, *kind)),
            _ => None,
        }
    }

    fn single_file(&self) -> Option<&Path> {
        self.single()
            .filter(|(_, kind)| *kind == EntryKind::File)
            .map(|(path, _)| path)
    }

    /// 單一的資料夾、磁碟機或共用資料夾。
    pub(crate) fn single_folder(&self) -> Option<&Path> {
        self.single()
            .filter(|(_, kind)| *kind != EntryKind::File)
            .map(|(path, _)| path)
    }

    /// 在終端機開啟、開新視窗的對象：選的那個資料夾；按在空白處是目前資料夾。
    pub(crate) fn place(&self) -> Option<&Path> {
        if self.items.is_empty() {
            self.folder.as_deref()
        } else {
            self.single_folder()
        }
    }

    /// 內容視窗的對象。
    pub(crate) fn described(&self) -> Vec<PathBuf> {
        if self.items.is_empty() {
            self.folder.iter().cloned().collect()
        } else {
            self.items.iter().map(|(path, _)| path.clone()).collect()
        }
    }

    /// 複製路徑、檔名用的對象。
    pub(crate) fn copied(&self) -> Vec<(PathBuf, EntryKind)> {
        if self.items.is_empty() {
            let folder = self.folder.iter();
            folder.map(|f| (f.clone(), EntryKind::Folder)).collect()
        } else {
            self.items.clone()
        }
    }

    fn all_files(&self, test: fn(&Path) -> bool) -> bool {
        !self.items.is_empty()
            && self
                .items
                .iter()
                .all(|(path, kind)| *kind == EntryKind::File && test(path))
    }

    /// 壓縮、解壓的預設名稱：一個項目用它的名字，多個用所在資料夾的名字。
    pub(crate) fn archive_name(&self) -> String {
        let named = match self.single() {
            Some((path, EntryKind::File)) => path.file_stem(),
            Some((path, _)) => path.file_name(),
            None => self.folder.as_deref().and_then(Path::file_name),
        };
        match named {
            Some(name) => name.to_string_lossy().into_owned(),
            // 磁碟機根目錄。
            None => {
                let text = self.folder.as_deref().map(Path::to_string_lossy);
                text.and_then(|t| t.chars().next()).map_or_else(
                    || fm_core::t!(app_menu::menu::archive_name).to_owned(),
                    String::from,
                )
            }
        }
    }
}

/// 檔名與主檔名；沒有名字的（磁碟機）是 `None`。
pub(crate) fn name_of(path: &Path, kind: EntryKind, stem: bool) -> Option<String> {
    let name = if stem && kind == EntryKind::File {
        path.file_stem()
    } else {
        path.file_name()
    };
    name.map(|n| n.to_string_lossy().into_owned())
}

fn drop_empty(groups: Groups) -> Groups {
    groups.into_iter().filter(|g| !g.is_empty()).collect()
}

fn count(groups: &Groups) -> usize {
    groups.iter().map(Vec::len).sum()
}

/// 從第一層拿走這些指令的列。
fn take(groups: &mut Groups, wanted: impl Fn(MenuCommand) -> bool) -> Vec<MenuRow> {
    let mut taken = Vec::new();
    for group in groups.iter_mut() {
        group.retain(|row| {
            let out = row.command.is_some_and(&wanted);
            if out {
                taken.push(row.clone());
            }
            !out
        });
    }
    taken
}

/// 第一層太長時收進子選單的東西。
#[derive(Default)]
struct Folded {
    compress: Vec<MenuRow>,
    tools: Vec<MenuRow>,
}

impl Main {
    pub(super) fn row(
        &self,
        menu: &Menu,
        command: MenuCommand,
        label: &str,
        keys: &'static str,
    ) -> MenuRow {
        MenuRow {
            id: SharedString::from(label.to_owned()),
            label: SharedString::from(label.to_owned()),
            keys,
            command: Some(command),
            sub: None,
            enabled: self.menu_enabled(menu, command),
            art: None,
        }
    }

    /// 只留現在能用的。
    fn usable(&self, menu: &Menu, rows: &[(MenuCommand, &str, &'static str)]) -> Vec<MenuRow> {
        rows.iter()
            .map(|&(command, label, keys)| self.row(menu, command, label, keys))
            .filter(|row| row.enabled)
            .collect()
    }

    fn opener(sub: SubMenu) -> MenuRow {
        MenuRow {
            id: format!("sub-{}", sub.label()).into(),
            label: sub.label().into(),
            keys: "",
            command: None,
            sub: Some(sub),
            enabled: true,
            art: None,
        }
    }

    /// 第一層。搜尋結果與遠端維持原本的樣子（不能用的變淡）；本機的只列能用的。
    pub fn menu_groups(&self, menu: &Menu) -> Groups {
        if let Some(side) = &menu.side {
            return self.side_groups(menu, side);
        }
        if self.in_bin(menu.pane) {
            let mut groups = self.bin_groups(menu);
            if menu.clicked.is_some() {
                groups.push(vec![Self::opener(SubMenu::Select)]);
            }
            return groups;
        }
        if menu.results || menu.remote.is_some() {
            let mut groups = self.plain_groups(menu);
            let blank = match &menu.remote {
                Some(remote) => remote.items.is_empty(),
                None => menu.clicked.is_none(),
            };
            if blank {
                groups.insert(0, self.arrange_rows(menu));
            } else {
                groups.push(vec![Self::opener(SubMenu::Select)]);
            }
            return groups;
        }
        self.local_menu(menu).0
    }

    /// 左側欄項目的選單。
    fn side_groups(&self, menu: &Menu, side: &Side) -> Groups {
        use MenuCommand::*;
        if matches!(side, Side::Help) {
            return vec![self.usable(
                menu,
                &[
                    (Manual, fm_core::t!(app_menu::menu::manual), "F1"),
                    (WhatsNew, fm_core::t!(app_menu::menu::whats_new), ""),
                    (About, fm_core::t!(app_menu::menu::about), ""),
                    (Settings, fm_core::t!(app_settings::menu_item), ""),
                ],
            )];
        }
        if matches!(side, Side::Tab(_)) {
            return drop_empty(vec![
                self.usable(
                    menu,
                    &[
                        (DuplicateTab, fm_core::t!(app_menu::menu::duplicate_tab), ""),
                        (
                            ReopenTab,
                            fm_core::t!(app_main::tabs::reopen),
                            "Ctrl+Shift+T",
                        ),
                    ],
                ),
                self.usable(
                    menu,
                    &[
                        (CloseTab, fm_core::t!(app_menu::menu::close_tab), "Ctrl+W"),
                        (
                            CloseOtherTabs,
                            fm_core::t!(app_menu::menu::close_other_tabs),
                            "",
                        ),
                        (
                            CloseTabsRight,
                            fm_core::t!(app_menu::menu::close_tabs_right),
                            "",
                        ),
                    ],
                ),
            ]);
        }
        let expand = self.usable(
            menu,
            &[(
                ExpandToCurrent,
                fm_core::t!(app_menu::menu::expand_to_current),
                "",
            )],
        );
        if matches!(side, Side::Sidebar) {
            return vec![expand];
        }
        if matches!(side, Side::Columns) {
            return vec![self.column_rows(menu)];
        }
        let mut groups = vec![self.usable(
            menu,
            &[
                (Open, fm_core::t!(app_menu::menu::open), ""),
                (NewTab, fm_core::t!(app_menu::menu::open_new_tab), ""),
            ],
        )];
        if matches!(side, Side::Place(Location::RecycleBin)) {
            groups.push(self.usable(
                menu,
                &[(EmptyBin, fm_core::t!(app_menu::menu::empty_bin), "")],
            ));
        }
        if matches!(side, Side::Place(Location::Folder(_))) {
            groups.push(self.usable(
                menu,
                &[
                    (Disconnect, fm_core::t!(app_menu::menu::disconnect), ""),
                    (
                        Archive(ArchiveItem::Eject),
                        fm_core::t!(app_menu::menu::eject),
                        "",
                    ),
                ],
            ));
        }
        // 只有前面會有箭頭的項目放得上這一項。
        if self.in_tree(side) {
            groups.push(expand);
        }
        drop_empty(groups)
    }

    /// 空白處選單的排序與分組；資料夾再多一項「套到所有資料夾」。
    fn arrange_rows(&self, menu: &Menu) -> Vec<MenuRow> {
        let mut rows = vec![Self::opener(SubMenu::Sort), Self::opener(SubMenu::Group)];
        let folder = self.ws.pane_by_id(menu.pane).is_some_and(|p| p.is_folder());
        if folder && !menu.results {
            let command = MenuCommand::ViewEverywhere;
            rows.push(self.row(
                menu,
                command,
                fm_core::t!(app_menu::menu::view_everywhere),
                "",
            ));
        }
        rows
    }

    /// 資源回收筒：點項目上給還原與永久刪除（不能用的變淡），空白處給排序與清空。
    fn bin_groups(&self, menu: &Menu) -> Groups {
        use MenuCommand::*;
        let rows = |rows: &[(MenuCommand, &str, &'static str)]| -> Vec<MenuRow> {
            rows.iter()
                .map(|&(command, label, keys)| self.row(menu, command, label, keys))
                .collect()
        };
        let empty = rows(&[(EmptyBin, fm_core::t!(app_menu::menu::empty_bin), "")]);
        if menu.clicked.is_none() {
            return vec![self.arrange_rows(menu), empty];
        }
        // 最上面那一排圖示的順序跟一般選單一樣：剪下、複製、改名、刪除。
        vec![
            rows(&[
                (Restore, fm_core::t!(app_menu::menu::restore), ""),
                (Open, fm_core::t!(app_menu::menu::open), "Enter"),
            ]),
            rows(&[
                (Cut, fm_core::t!(app_menu::menu::cut), "Ctrl+X"),
                (Copy, fm_core::t!(app_menu::menu::copy), "Ctrl+C"),
                (Rename, fm_core::t!(app_menu::menu::rename), "F2"),
                (
                    Recycle,
                    fm_core::t!(app_menu::menu::delete_forever),
                    "Delete",
                ),
            ]),
            empty,
        ]
    }

    fn plain_groups(&self, menu: &Menu) -> Groups {
        use MenuCommand::*;
        let build = |groups: &[&[(MenuCommand, &str, &'static str)]]| -> Groups {
            groups
                .iter()
                .map(|g| {
                    g.iter()
                        .map(|&(command, label, keys)| self.row(menu, command, label, keys))
                        .collect()
                })
                .collect()
        };
        // 遠端搜尋結果：另有一份（下載、改名、刪除、開啟所在資料夾）。
        if let Some(remote) = menu.remote.as_ref().filter(|_| menu.results) {
            let mut groups = build(&[
                &[
                    (Open, fm_core::t!(app_menu::menu::open), "Enter"),
                    (
                        OpenContaining,
                        fm_core::t!(app_menu::menu::open_location),
                        "",
                    ),
                ],
                &[
                    (Copy, fm_core::t!(app_menu::menu::copy), "Ctrl+C"),
                    (
                        CopyPath,
                        fm_core::t!(app_menu::menu::copy_path),
                        "Ctrl+Shift+C",
                    ),
                ],
            ]);
            if !remote.items.is_empty() {
                groups.extend(build(&[
                    &[
                        (
                            Download,
                            fm_core::t!(app_menu::menu::download_downloads),
                            "",
                        ),
                        (AddToShelf, fm_core::t!(app_main::shelf::add), ""),
                    ],
                    &[
                        (Rename, fm_core::t!(app_menu::menu::rename), "F2"),
                        (
                            Recycle,
                            fm_core::t!(app_menu::menu::delete_forever),
                            "Delete",
                        ),
                    ],
                ]));
            }
            return groups;
        }
        let Some(remote) = menu.remote.as_ref().filter(|_| !menu.results) else {
            // 搜尋結果只能開啟與複製。
            return build(&[
                &[
                    (Open, fm_core::t!(app_menu::menu::open), "Enter"),
                    (
                        OpenContaining,
                        fm_core::t!(app_menu::menu::open_location),
                        "",
                    ),
                ],
                &[
                    (Copy, fm_core::t!(app_menu::menu::copy), "Ctrl+C"),
                    (
                        CopyPath,
                        fm_core::t!(app_menu::menu::copy_path),
                        "Ctrl+Shift+C",
                    ),
                ],
                &[(AddToShelf, fm_core::t!(app_main::shelf::add), "")],
            ]);
        };
        // 單一個檔案、而且不是程式類的才有「編輯」。
        let editable = matches!(
            &remote.items[..],
            [item] if item.kind == fm_core::net::RemoteKind::File
                && item.path.name().and_then(fm_core::edit::open_with).is_some()
        ) && self.edits.store.is_some();
        let mut first = vec![(Open, fm_core::t!(app_menu::menu::open), "Enter")];
        if editable {
            first.push((EditRemote, fm_core::t!(app_menu::menu::edit), ""));
        }
        // 只有 SFTP 有終端機可連；位置跟本機選單一樣。
        let terminal = self.ssh_place(menu.pane, remote).is_some();
        let terminal_row = (Terminal, fm_core::t!(app_menu::menu::terminal), "");
        if terminal && !remote.items.is_empty() {
            first.push(terminal_row);
        }
        let mut groups = build(&[
            &first[..],
            &[
                (Cut, fm_core::t!(app_menu::menu::cut), "Ctrl+X"),
                (Copy, fm_core::t!(app_menu::menu::copy), "Ctrl+C"),
                (Paste, fm_core::t!(app_menu::menu::paste), "Ctrl+V"),
            ],
        ]);
        if menu.dual {
            groups.extend(build(&[&[(
                CopyToOther,
                if remote.copy_other {
                    fm_core::t!(app_menu::menu::copy_other)
                } else {
                    fm_core::t!(app_menu::menu::download_other)
                },
                "",
            )]]));
        }
        if !remote.items.is_empty() {
            groups.extend(build(&[&[
                (
                    Download,
                    fm_core::t!(app_menu::menu::download_downloads),
                    "",
                ),
                (AddToShelf, fm_core::t!(app_main::shelf::add), ""),
            ]]));
        }
        let mut change = vec![
            (Rename, fm_core::t!(app_menu::menu::rename), "F2"),
            (
                Recycle,
                fm_core::t!(app_menu::menu::delete_forever),
                "Delete",
            ),
            (
                NewFolder,
                fm_core::t!(app_menu::menu::new_folder),
                "Ctrl+Shift+N",
            ),
        ];
        if terminal && remote.items.is_empty() {
            change.push(terminal_row);
        }
        let mut sizes = Vec::new();
        if remote.items.iter().any(|i| i.kind == RemoteKind::Folder) {
            sizes.push((CalcSize, fm_core::t!(app_menu::menu::calc_size), ""));
        }
        if self.sizes.running() {
            sizes.push((StopSizes, fm_core::t!(app_menu::menu::stop_sizes), ""));
        }
        if !sizes.is_empty() {
            groups.extend(build(&[&sizes[..]]));
        }
        groups.extend(build(&[
            &change[..],
            &[(
                CopyPath,
                fm_core::t!(app_menu::menu::copy_path),
                "Ctrl+Shift+C",
            )],
        ]));
        groups
    }

    /// 遠端分頁「在終端機開啟」的對象：SFTP 的單一資料夾，或空白處的目前資料夾。
    pub(crate) fn ssh_place(&self, pane: u64, remote: &RemoteMenu) -> Option<(String, RemotePath)> {
        let (site, folder) = self.remote_folder(pane)?;
        if self.site(&site)?.protocol != Protocol::Sftp {
            return None;
        }
        match &remote.items[..] {
            [] => Some((site, folder)),
            [item] if item.kind == RemoteKind::Folder => Some((site, item.path.clone())),
            _ => None,
        }
    }

    fn local_menu(&self, menu: &Menu) -> (Groups, Folded) {
        use MenuCommand::*;
        let archive = |item| MenuCommand::Archive(item);
        let mut folded = Folded::default();
        let paste = (Paste, fm_core::t!(app_menu::menu::paste), "Ctrl+V");
        let new_folder = (
            NewFolder,
            fm_core::t!(app_menu::menu::new_folder),
            "Ctrl+Shift+N",
        );

        if menu.items.is_empty() {
            let mut make = Vec::new();
            if self.menu_enabled(menu, NewFolder) {
                make.push(Self::opener(SubMenu::New));
            }
            make.extend(self.usable(
                menu,
                &[(Terminal, fm_core::t!(app_menu::menu::terminal), "")],
            ));
            let mut groups = vec![self.arrange_rows(menu), self.usable(menu, &[paste]), make];
            let mut last = Vec::new();
            if !self.tool_rows(menu, &folded).is_empty() {
                last.push(Self::opener(SubMenu::Tools));
            }
            if !self.custom_rows(menu).is_empty() {
                last.push(Self::opener(SubMenu::Custom));
            }
            if self.can_ask_others(menu) {
                last.push(Self::opener(SubMenu::Others));
            }
            last.push(Self::opener(SubMenu::CopyPath));
            last.extend(self.usable(
                menu,
                &[(Properties, fm_core::t!(app_menu::menu::properties), "")],
            ));
            groups.push(last);
            return (drop_empty(groups), folded);
        }

        // 壓縮檔、ISO 的項目放最上面。
        let mut top = Vec::new();
        if menu.all_files(is_archive) {
            if menu.items.len() == 1 {
                top = self.usable(
                    menu,
                    &[(
                        archive(ArchiveItem::ExtractSmart),
                        fm_core::t!(app_menu::menu::extract),
                        "",
                    )],
                );
                if !self.extract_rows(menu).is_empty() {
                    top.push(Self::opener(SubMenu::Extract));
                }
            } else {
                top = self.usable(
                    menu,
                    &[(
                        archive(ArchiveItem::ExtractEach),
                        fm_core::t!(app_menu::menu::extract_each),
                        "",
                    )],
                );
            }
        } else if menu.single_file().is_some_and(is_iso) {
            let unpack = fm_core::t!(app_menu::menu::unpack_iso(&crate::ui::fit_middle(
                &menu.archive_name(),
                90.
            )));
            top = if menu.mounted {
                self.usable(
                    menu,
                    &[
                        (
                            archive(ArchiveItem::OpenDisc),
                            fm_core::t!(app_menu::menu::open_disc),
                            "",
                        ),
                        (
                            archive(ArchiveItem::Eject),
                            fm_core::t!(app_menu::menu::eject),
                            "",
                        ),
                    ],
                )
            } else {
                self.usable(
                    menu,
                    &[
                        (
                            archive(ArchiveItem::Mount),
                            fm_core::t!(app_menu::menu::mount),
                            "",
                        ),
                        (archive(ArchiveItem::UnpackIso), &unpack, ""),
                    ],
                )
            };
        } else if menu.optical {
            top = self.usable(
                menu,
                &[(
                    archive(ArchiveItem::Eject),
                    fm_core::t!(app_menu::menu::eject),
                    "",
                )],
            );
        } else if matches!(menu.single(), Some((_, EntryKind::Drive))) {
            // 「本機」頁的網路磁碟機。
            top = self.usable(
                menu,
                &[(Disconnect, fm_core::t!(app_menu::menu::disconnect), "")],
            );
        }

        let pinned = menu
            .single_folder()
            .is_some_and(|f| self.settings.is_pinned(&Location::Folder(f.into())));
        let pin = if pinned {
            fm_core::t!(app_menu::menu::unpin_sidebar)
        } else {
            fm_core::t!(app_menu::menu::pin_sidebar)
        };
        let open = self.usable(
            menu,
            &[
                (Open, fm_core::t!(app_menu::menu::open), "Enter"),
                (OpenWith, fm_core::t!(app_menu::menu::open_with), ""),
                (RunAsAdmin, fm_core::t!(app_menu::menu::run_as_admin), ""),
                (
                    NewTab,
                    fm_core::t!(app_menu::menu::open_new_tab),
                    "Ctrl+Enter",
                ),
                (NewWindow, fm_core::t!(app_menu::menu::new_window), ""),
                (Terminal, fm_core::t!(app_menu::menu::terminal), ""),
                (Pin, pin, ""),
            ],
        );
        let mut clipboard = self.usable(
            menu,
            &[
                (Cut, fm_core::t!(app_menu::menu::cut), "Ctrl+X"),
                (Copy, fm_core::t!(app_menu::menu::copy), "Ctrl+C"),
                paste,
            ],
        );
        clipboard.extend(self.usable(menu, &[(AddToShelf, fm_core::t!(app_main::shelf::add), "")]));
        let other = if menu.other_remote {
            self.usable(
                menu,
                &[(CopyToOther, fm_core::t!(app_menu::menu::upload_other), "")],
            )
        } else if menu.dual {
            self.usable(
                menu,
                &[
                    (CopyToOther, fm_core::t!(app_menu::menu::copy_other), ""),
                    (MoveToOther, fm_core::t!(app_menu::menu::move_other), ""),
                ],
            )
        } else {
            Vec::new()
        };
        let change = self.usable(
            menu,
            &[
                (Rename, fm_core::t!(app_menu::menu::rename), "F2"),
                (Recycle, fm_core::t!(app_menu::menu::recycle), "Delete"),
                new_folder,
            ],
        );
        let zip = fm_core::t!(app_menu::menu::compress_named(&crate::ui::fit_middle(
            &menu.archive_name(),
            90.
        )));
        let compress = self.usable(
            menu,
            &[
                (archive(ArchiveItem::CompressNamed), &zip, ""),
                (
                    archive(ArchiveItem::CompressAsk),
                    fm_core::t!(app_menu::menu::compress_ask),
                    "",
                ),
            ],
        );

        let mut last = Vec::new();
        if !self.tool_rows(menu, &folded).is_empty() {
            last.push(Self::opener(SubMenu::Tools));
        }
        if !self.custom_rows(menu).is_empty() {
            last.push(Self::opener(SubMenu::Custom));
        }
        if self.can_send(menu) {
            last.push(Self::opener(SubMenu::SendTo));
        }
        if self.can_ask_others(menu) {
            last.push(Self::opener(SubMenu::Others));
        }
        last.push(Self::opener(SubMenu::CopyPath));
        last.extend(self.usable(
            menu,
            &[(Properties, fm_core::t!(app_menu::menu::properties), "")],
        ));

        let mut groups = vec![top, open, clipboard, other, change, compress, last];
        // 「加到暫存籃」一律留在第一層。超過上限時只收這次新加的；原本就有的（新增資料夾、另一欄……）留在第一層。
        if count(&groups) > MAX_ROWS {
            folded.compress = take(&mut groups, |c| {
                matches!(
                    c,
                    Archive(ArchiveItem::CompressNamed | ArchiveItem::CompressAsk)
                )
            });
            if !folded.compress.is_empty() {
                groups[5] = vec![Self::opener(SubMenu::Compress)];
            }
        }
        for new in [
            NewWindow, Pin, Terminal, NewTab, RunAsAdmin, OpenWith, Properties,
        ] {
            if count(&groups) <= MAX_ROWS {
                break;
            }
            let taken = take(&mut groups, |c| c == new);
            if taken.is_empty() {
                continue;
            }
            folded.tools.extend(taken);
            let has_tools = groups
                .iter()
                .flatten()
                .any(|r| r.sub == Some(SubMenu::Tools));
            if !has_tools {
                groups[6].insert(0, Self::opener(SubMenu::Tools));
            }
        }
        // 雙欄、剪貼簿有檔案、又是壓縮檔時連「壓縮 ▸」也放不下。
        if count(&groups) > MAX_ROWS && !folded.compress.is_empty() {
            groups[5].clear();
            folded.tools.append(&mut folded.compress);
        }
        (drop_empty(groups), folded)
    }

    fn select_rows(&self, menu: &Menu) -> Vec<MenuRow> {
        self.usable(
            menu,
            &[
                (
                    MenuCommand::InvertSelection,
                    fm_core::t!(app_view::select::invert),
                    "",
                ),
                (
                    MenuCommand::SelectSameType,
                    fm_core::t!(app_view::select::same_type),
                    "",
                ),
            ],
        )
    }

    fn can_send(&self, menu: &Menu) -> bool {
        menu.shell && self.can_change_files() && !menu.targets.is_empty()
    }

    /// 欄位與方向，目前的那個打點。
    /// 標題列右鍵：勾哪些欄位。
    fn column_rows(&self, menu: &Menu) -> Vec<MenuRow> {
        let shown = self
            .ws
            .pane_by_id(menu.pane)
            .and_then(|p| p.columns)
            .unwrap_or_default();
        Column::ALL
            .into_iter()
            .map(|column| {
                let label = self.column_label(menu.pane, column);
                let mut row = self.row(menu, MenuCommand::ShowColumn(column), label, "");
                row.art = Some(Art {
                    icon: None,
                    checked: shown.is_shown(column),
                    radio: false,
                    drawn: None,
                });
                row
            })
            .collect()
    }

    pub(crate) fn column_label(&self, pane: u64, column: Column) -> &'static str {
        match column {
            Column::Modified => self.modified_label(pane),
            Column::Kind => self.kind_label(pane, false),
            Column::Size => fm_core::t!(app_menu::menu::size),
            Column::Created => fm_core::t!(app_view::columns::created),
            Column::Taken => fm_core::t!(app_view::columns::taken),
            Column::Dimensions => fm_core::t!(app_view::columns::dimensions),
            Column::Duration => fm_core::t!(app_view::columns::duration),
        }
    }

    fn sort_rows(&self, menu: &Menu) -> Groups {
        use MenuCommand::*;
        let Some(pane) = self.ws.pane_by_id(menu.pane) else {
            return Vec::new();
        };
        let now = pane.listing.sort();
        let row = |command, label: &str, checked| {
            let mut row = self.row(menu, command, label, "");
            row.art = Some(Art {
                icon: None,
                checked,
                radio: true,
                drawn: None,
            });
            row
        };
        let columns = [
            (SortColumn::Name, fm_core::t!(app_menu::menu::name)),
            (SortColumn::Modified, self.modified_label(menu.pane)),
            (SortColumn::Kind, self.kind_label(menu.pane, menu.results)),
            (SortColumn::Size, fm_core::t!(app_menu::menu::size)),
        ];
        let mut columns: Vec<_> = columns.into();
        // 加出來的欄位（和正在照它排的）也列出來。
        let added = pane.columns.unwrap_or_default();
        for column in Column::ALL.into_iter().filter(|c| !c.is_basic()) {
            let sort = SortColumn::of(column);
            if added.is_shown(column) && !menu.results || now.column == sort {
                columns.push((sort, self.column_label(menu.pane, column)));
            }
        }
        vec![
            columns
                .into_iter()
                .map(|(column, label)| row(SortBy(column), label, now.column == column))
                .collect(),
            vec![
                row(
                    SortDirection(false),
                    fm_core::t!(app_menu::menu::ascending),
                    !now.descending,
                ),
                row(
                    SortDirection(true),
                    fm_core::t!(app_menu::menu::descending),
                    now.descending,
                ),
            ],
        ]
    }

    /// 日期欄放的是什麼：「最近」是開啟時間，資源回收筒是刪除日期。
    pub(crate) fn modified_label(&self, pane: u64) -> &'static str {
        if self.in_bin(pane) {
            fm_core::t!(app_menu::menu::deleted_date)
        } else if self.in_recent(pane) && !self.finder.results.contains_key(&pane) {
            fm_core::t!(app_menu::menu::opened_time)
        } else {
            fm_core::t!(app_menu::menu::modified_date)
        }
    }

    /// 類型欄：搜尋結果與「最近」放位置，資源回收筒放原位置。
    pub(crate) fn kind_label(&self, pane: u64, results: bool) -> &'static str {
        if self.in_bin(pane) {
            fm_core::t!(app_menu::menu::original_location)
        } else if results {
            fm_core::t!(app_menu::menu::location)
        } else {
            fm_core::t!(app_menu::menu::kind)
        }
    }

    /// 分組的欄位（目前的打點），分組中再加收合與展開。
    fn group_rows(&self, menu: &Menu) -> Groups {
        use MenuCommand::*;
        let Some(pane) = self.ws.pane_by_id(menu.pane) else {
            return Vec::new();
        };
        let listing = &pane.listing;
        let now = listing.group_by();
        let choices = [
            (None, fm_core::t!(app_menu::menu::no_group)),
            (Some(GroupBy::Name), fm_core::t!(app_menu::menu::name)),
            (Some(GroupBy::Modified), self.modified_label(menu.pane)),
            (
                Some(GroupBy::Kind),
                self.kind_label(menu.pane, menu.results),
            ),
            (Some(GroupBy::Size), fm_core::t!(app_menu::menu::size)),
        ];
        let rows = choices.map(|(group, label)| {
            let mut row = self.row(menu, Group(group), label, "");
            row.id = format!("group-by-{label}").into();
            row.art = Some(Art {
                icon: None,
                checked: now == group,
                radio: true,
                drawn: None,
            });
            row
        });
        let mut out: Groups = vec![rows.into()];
        let groups = listing.groups();
        if groups.is_empty() {
            return out;
        }
        let mut fold = Vec::new();
        let cursor = listing.cursor_row();
        let here = cursor.and_then(|row| {
            groups
                .iter()
                .position(|g| (g.start..g.start + g.len).contains(&row))
        });
        if let Some(index) = here {
            fold.push(self.row(
                menu,
                CollapseGroup(index),
                fm_core::t!(app_menu::menu::collapse_here),
                "",
            ));
        }
        fold.push(self.row(
            menu,
            CollapseAll,
            fm_core::t!(app_menu::menu::collapse_all),
            "",
        ));
        fold.push(self.row(menu, ExpandAll, fm_core::t!(app_menu::menu::expand_all), ""));
        // 鍵盤走不到組標題：收合起來的組在這裡一組一組打開。
        for (index, group) in groups.iter().enumerate().filter(|(_, g)| g.is_collapsed()) {
            let label = fm_core::t!(app_menu::menu::expand(&crate::ui::fit_middle(
                &group.title,
                160.
            )));
            fold.push(self.row(menu, ExpandGroup(index), &label, ""));
        }
        out.push(fold);
        out
    }

    fn extract_rows(&self, menu: &Menu) -> Vec<MenuRow> {
        use ArchiveItem::*;
        let named = fm_core::t!(app_menu::menu::to_named(&crate::ui::fit_middle(
            &menu.archive_name(),
            110.
        )));
        let archive = MenuCommand::Archive;
        self.usable(
            menu,
            &[
                (
                    archive(ExtractHere),
                    fm_core::t!(app_menu::menu::extract_here),
                    "",
                ),
                (archive(ExtractNamed), &named, ""),
                (
                    archive(ExtractOther),
                    fm_core::t!(app_menu::menu::extract_other),
                    "",
                ),
                (
                    archive(ExtractChoose),
                    fm_core::t!(app_menu::menu::choose_location),
                    "",
                ),
                (archive(Browse), fm_core::t!(app_menu::menu::browse), ""),
            ],
        )
    }

    fn tool_rows(&self, menu: &Menu, folded: &Folded) -> Groups {
        use MenuCommand::*;
        let sizes: &[_] = if self.can_measure() {
            &[
                (CalcSize, fm_core::t!(app_menu::menu::calc_size), ""),
                (
                    CalcAllSizes,
                    fm_core::t!(app_menu::menu::calc_all_sizes),
                    "",
                ),
                (StopSizes, fm_core::t!(app_menu::menu::stop_sizes), ""),
            ]
        } else {
            &[]
        };
        let mut groups = drop_empty(vec![
            folded.tools.clone(),
            self.usable(
                menu,
                &[
                    (Hash, "SHA-256", ""),
                    (
                        Tool(ToolItem::CompareFiles),
                        fm_core::t!(app_menu::menu::compare_files),
                        "",
                    ),
                    (
                        Tool(ToolItem::CompareFolders),
                        fm_core::t!(app_menu::menu::compare_folders),
                        "",
                    ),
                    (
                        Tool(ToolItem::Duplicates),
                        fm_core::t!(app_menu::menu::duplicates),
                        "",
                    ),
                    (
                        Tool(ToolItem::Largest),
                        fm_core::t!(app_main::largest::menu),
                        "",
                    ),
                    (Holders, fm_core::t!(app_menu::menu::holders), ""),
                ],
            ),
            self.usable(
                menu,
                &[
                    (
                        Tool(ToolItem::Images),
                        fm_core::t!(app_menu::menu::images),
                        "",
                    ),
                    (Wallpaper, fm_core::t!(app_menu::menu::wallpaper), ""),
                ],
            ),
            self.usable(
                menu,
                &[
                    (
                        Tool(ToolItem::Encoding),
                        fm_core::t!(app_menu::menu::encoding),
                        "",
                    ),
                    (
                        Tool(ToolItem::Split),
                        fm_core::t!(app_menu::menu::split),
                        "",
                    ),
                    (Tool(ToolItem::Join), fm_core::t!(app_menu::menu::join), ""),
                ],
            ),
            self.usable(
                menu,
                &[(CreateShortcut, fm_core::t!(app_menu::menu::shortcut), "")],
            ),
            self.usable(menu, sizes),
        ]);
        // 反向選取、選取同類型對選取的項目才有意義；放在「工具」最後，第一層不用多一列。
        if !groups.is_empty() && !menu.items.is_empty() {
            groups.push(self.select_rows(menu));
        }
        groups
    }

    /// 某個子選單的內容。
    pub fn submenu_groups(&self, menu: &Menu, sub: SubMenu) -> Groups {
        use MenuCommand::*;
        if sub == SubMenu::Sort {
            return self.sort_rows(menu);
        }
        if sub == SubMenu::Group {
            return self.group_rows(menu);
        }
        if sub == SubMenu::Select {
            return drop_empty(vec![self.select_rows(menu)]);
        }
        if menu.results || menu.remote.is_some() {
            return Vec::new();
        }
        let (_, folded) = self.local_menu(menu);
        match sub {
            SubMenu::Sort | SubMenu::Group | SubMenu::Select => Vec::new(),
            SubMenu::New => {
                let mut rows = self.usable(
                    menu,
                    &[
                        (
                            NewFolder,
                            fm_core::t!(app_menu::menu::new_folder_item),
                            "Ctrl+Shift+N",
                        ),
                        (
                            NewFile(0),
                            fm_core::t!(app_menu::menu::new_text_document),
                            "",
                        ),
                    ],
                );
                for (at, kind) in self.new_types.iter().enumerate() {
                    let mut row = self.row(menu, NewFile(at + 1), &kind.label, "");
                    row.id = format!("new-{at}").into();
                    row.label = crate::ui::fit_middle(&kind.label, 240.).into();
                    rows.push(row);
                }
                drop_empty(vec![rows])
            }
            SubMenu::Others => self.others_groups(menu, None),
            SubMenu::Nested(node) => self.others_groups(menu, Some(node)),
            SubMenu::Extract => drop_empty(vec![self.extract_rows(menu)]),
            SubMenu::Compress => drop_empty(vec![folded.compress]),
            SubMenu::Tools => self.tool_rows(menu, &folded),
            SubMenu::Custom => drop_empty(vec![self.custom_rows(menu)]),
            SubMenu::CopyPath => drop_empty(vec![self.usable(
                menu,
                &[
                    (
                        CopyPath,
                        fm_core::t!(app_menu::menu::full_path),
                        "Ctrl+Shift+C",
                    ),
                    (CopyName, fm_core::t!(app_menu::menu::file_name), ""),
                    (CopyStem, fm_core::t!(app_menu::menu::file_stem), ""),
                ],
            )]),
            SubMenu::SendTo => {
                let note = |text: SharedString| MenuRow {
                    id: "send-to-note".into(),
                    label: text,
                    keys: "",
                    command: None,
                    sub: None,
                    enabled: false,
                    art: None,
                };
                let targets = match &menu.nav.send_to {
                    None | Some(SendList::Loading) => {
                        vec![note(fm_core::t!(app_menu::menu::loading).into())]
                    }
                    Some(SendList::Failed(why)) => vec![note(why.clone())],
                    Some(SendList::Ready(list)) if list.is_empty() => {
                        vec![note(fm_core::t!(app_menu::menu::send_to_empty).into())]
                    }
                    Some(SendList::Ready(list)) => list
                        .iter()
                        .enumerate()
                        .map(|(index, target)| {
                            let mut row = self.row(menu, SendTo(index), &target.name, "");
                            // 名稱可能跟別的列一樣。
                            row.id = format!("send-{index}").into();
                            row.label = crate::ui::fit_middle(&target.name, 190.).into();
                            row
                        })
                        .collect(),
                };
                drop_empty(vec![targets])
            }
        }
    }

    // ---- 子選單的開關與鍵盤 ----

    /// 展開子選單。`keyboard` 時反白停在它的第一列。
    pub fn open_submenu(&mut self, sub: SubMenu, keyboard: bool, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.files.menu else {
            return;
        };
        menu.nav.hover = None;
        menu.nav.cursor = Some(Self::opener(sub).id);
        if keyboard {
            menu.nav.sub_keys = true;
        }
        if menu.nav.sub != Some(sub) {
            menu.nav.deeper.clear();
            menu.nav.sub_keys = keyboard;
            menu.nav.sub = Some(sub);
            menu.nav.sub_cursor = None;
            menu.nav.sub_scroll = ScrollHandle::new();
        }
        match sub {
            SubMenu::SendTo => self.load_send_to(cx),
            SubMenu::New => self.load_new_types(cx),
            SubMenu::Others => self.load_others(cx),
            _ => {}
        }
        if keyboard {
            self.focus_first_in_submenu();
        }
        cx.notify();
    }

    /// 反白停在子選單第一個能用的列。
    pub(crate) fn focus_first_in_submenu(&mut self) {
        let Some(menu) = &self.files.menu else {
            return;
        };
        let Some(sub) = menu.nav.sub else {
            return;
        };
        let first = self
            .submenu_groups(menu, sub)
            .into_iter()
            .flatten()
            .find(MenuRow::actionable)
            .map(|r| r.id);
        if let Some(menu) = &mut self.files.menu {
            menu.nav.sub_cursor = first;
        }
    }

    fn close_submenu(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.files.menu {
            menu.nav.hover = None;
            menu.nav.sub = None;
            menu.nav.sub_cursor = None;
            menu.nav.sub_keys = false;
            menu.nav.deeper.clear();
            cx.notify();
        }
    }

    /// 某一層的列：0 是第一層。
    fn rows_at(&self, menu: &Menu, depth: usize) -> Groups {
        match depth {
            0 => self.menu_groups(menu),
            1 => menu
                .nav
                .sub
                .map(|sub| self.submenu_groups(menu, sub))
                .unwrap_or_default(),
            _ => menu
                .nav
                .deeper
                .get(depth - 2)
                .map(|level| self.submenu_groups(menu, SubMenu::Nested(level.node)))
                .unwrap_or_default(),
        }
    }

    /// 打開其他程式項目的子選單。`parent` 是開它的那一列在第幾層。
    pub(crate) fn open_nested(
        &mut self,
        parent: usize,
        node: usize,
        keyboard: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.files.menu else {
            return;
        };
        menu.nav.hover = None;
        let keep = parent.saturating_sub(1);
        let open = menu.nav.deeper.get(keep).map(|l| l.node) == Some(node);
        if !open {
            menu.nav.deeper.truncate(keep);
            menu.nav.deeper.push(Level {
                node,
                keys: keyboard,
                ..Level::default()
            });
        }
        if keyboard {
            let first = self.files.menu.as_ref().and_then(|menu| {
                let rows = self.rows_at(menu, keep + 2);
                rows.into_iter()
                    .flatten()
                    .find(MenuRow::actionable)
                    .map(|r| r.id)
            });
            if let Some(level) = self
                .files
                .menu
                .as_mut()
                .and_then(|m| m.nav.deeper.get_mut(keep))
            {
                level.keys = true;
                level.cursor = first;
            }
        }
        cx.notify();
    }

    /// 滑鼠移到某一列上。
    pub(crate) fn menu_hover(
        &mut self,
        depth: usize,
        row: &MenuRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if depth > 0 {
            return self.submenu_hover(depth, row, window, cx);
        }
        let Some(menu) = &mut self.files.menu else {
            return;
        };
        // 反白已經在這一列（鍵盤移過來、Esc 收起後）：子選單沒開就還是要排定。
        if menu.nav.cursor.as_ref() == Some(&row.id)
            && (row.sub == menu.nav.sub || menu.nav.hover.is_some())
        {
            return;
        }
        menu.nav.cursor = Some(row.id.clone());
        menu.nav.sub_cursor = None;
        menu.nav.sub_keys = false;
        let sub = row.sub;
        let open = menu.nav.sub;
        menu.nav.hover = (sub != open).then(|| {
            let delay = if sub.is_some() && open.is_none() {
                HOVER_OPEN
            } else {
                HOVER_CLOSE
            };
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |main, cx| match sub {
                    Some(sub) => main.open_submenu(sub, false, cx),
                    None => main.close_submenu(cx),
                });
            })
        });
        cx.notify();
    }

    /// 滑鼠在子選單（第 `depth` 層）的某一列上。
    fn submenu_hover(
        &mut self,
        depth: usize,
        row: &MenuRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.files.menu else {
            return;
        };
        // 進了子選單就不收了。
        menu.nav.cursor = menu.nav.sub.map(|s| Self::opener(s).id);
        // 上面各層的反白停在打開下一層的那一列。
        for level in 1..depth {
            let Some(child) = menu.nav.deeper.get(level - 1).map(|l| l.node) else {
                break;
            };
            let id = SharedString::from(format!("other-{child}"));
            match level {
                1 => menu.nav.sub_cursor = Some(id),
                _ => {
                    if let Some(above) = menu.nav.deeper.get_mut(level - 2) {
                        above.cursor = Some(id);
                    }
                }
            }
        }
        let cursor = match depth {
            1 => Some(&mut menu.nav.sub_cursor),
            _ => menu.nav.deeper.get_mut(depth - 2).map(|l| &mut l.cursor),
        };
        let Some(cursor) = cursor else {
            return;
        };
        let moved = cursor.as_ref() != Some(&row.id);
        *cursor = Some(row.id.clone());
        let wanted = match row.sub {
            Some(SubMenu::Nested(node)) if row.enabled => Some(node),
            _ => None,
        };
        let open = menu.nav.deeper.get(depth - 1).map(|l| l.node);
        if wanted == open {
            menu.nav.hover = None;
            menu.nav.deeper.truncate(depth);
        } else if moved || menu.nav.hover.is_none() {
            let delay = if wanted.is_some() && open.is_none() {
                HOVER_OPEN
            } else {
                HOVER_CLOSE
            };
            menu.nav.hover = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |main, cx| match wanted {
                    Some(node) => main.open_nested(depth, node, false, cx),
                    None => {
                        if let Some(menu) = &mut main.files.menu {
                            menu.nav.hover = None;
                            menu.nav.deeper.truncate(depth - 1);
                            cx.notify();
                        }
                    }
                });
            }));
        }
        cx.notify();
    }

    fn load_send_to(&mut self, cx: &mut Context<Self>) {
        let Some(shell) = self.shell.clone() else {
            return;
        };
        let Some(menu) = &mut self.files.menu else {
            return;
        };
        if menu.nav.send_to.is_some() {
            return;
        }
        menu.nav.send_to = Some(SendList::Loading);
        let receiver = shell.send_to_targets();
        menu.nav.send_task = Some(cx.spawn(async move |this, cx| {
            let Ok(result) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| {
                if let Some(menu) = &mut main.files.menu {
                    menu.nav.send_to = Some(match result {
                        Ok(list) => SendList::Ready(list),
                        Err(error) => SendList::Failed(
                            fm_core::t!(app_menu::menu::unreadable(&fm_core::format::error_text(
                                &error
                            )))
                            .into(),
                        ),
                    });
                    let waiting = menu.nav.sub == Some(SubMenu::SendTo)
                        && menu.nav.sub_keys
                        && menu.nav.sub_cursor.is_none();
                    if waiting {
                        main.focus_first_in_submenu();
                    }
                    cx.notify();
                }
            });
        }));
    }

    /// 目前鍵盤在哪一層（0 是第一層）、那一層能按的列。
    fn level(&self) -> Option<(usize, Vec<MenuRow>)> {
        let menu = self.files.menu.as_ref()?;
        let deep = menu
            .nav
            .deeper
            .iter()
            .rposition(|l| l.keys || l.cursor.is_some());
        let in_sub = menu.nav.sub.is_some() && (menu.nav.sub_cursor.is_some() || menu.nav.sub_keys);
        let depth = match deep {
            Some(at) => at + 2,
            None => usize::from(in_sub),
        };
        let groups = self.rows_at(menu, depth);
        let rows = groups.into_iter().flatten().filter(MenuRow::actionable);
        Some((depth, rows.collect()))
    }

    fn cursor_at(menu: &Menu, depth: usize) -> Option<&SharedString> {
        match depth {
            0 => menu.nav.cursor.as_ref(),
            1 => menu.nav.sub_cursor.as_ref(),
            _ => menu.nav.deeper.get(depth - 2)?.cursor.as_ref(),
        }
    }

    fn current_row(&self) -> Option<(usize, MenuRow)> {
        let (depth, rows) = self.level()?;
        let menu = self.files.menu.as_ref()?;
        let cursor = Self::cursor_at(menu, depth)?;
        let row = rows.into_iter().find(|r| &r.id == cursor)?;
        Some((depth, row))
    }

    /// 上下鍵：到頭了繞回去。
    pub fn menu_move(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some((depth, rows)) = self.level() else {
            return;
        };
        if rows.is_empty() {
            return;
        }
        let Some(menu) = &mut self.files.menu else {
            return;
        };
        let at = Self::cursor_at(menu, depth).and_then(|c| rows.iter().position(|r| &r.id == c));
        let length = rows.len() as isize;
        let next = match at {
            Some(at) => (at as isize + step).rem_euclid(length),
            None if step > 0 => 0,
            None => length - 1,
        } as usize;
        menu.nav.hover = None;
        let id = rows[next].id.clone();
        // 移到別列，更深的子選單收掉。
        menu.nav.deeper.truncate(depth.saturating_sub(1));
        match depth {
            0 => {
                menu.nav.cursor = Some(id);
                menu.nav.sub = None;
            }
            1 => menu.nav.sub_cursor = Some(id),
            _ => {
                if let Some(level) = menu.nav.deeper.get_mut(depth - 2) {
                    level.cursor = Some(id);
                }
            }
        }
        self.scroll_to_cursor();
        cx.notify();
    }

    /// 選單比視窗高時，讓反白那一列看得到。
    fn scroll_to_cursor(&mut self) {
        let Some(menu) = &self.files.menu else {
            return;
        };
        if let Some(at) = menu.nav.deeper.iter().rposition(|l| l.cursor.is_some()) {
            let level = &menu.nav.deeper[at];
            if let Some(cursor) = &level.cursor {
                Self::scroll_to(&self.rows_at(menu, at + 2), cursor, &level.scroll);
            }
            return;
        }
        let (groups, cursor, scroll) = match (menu.nav.sub, &menu.nav.sub_cursor) {
            (Some(sub), Some(cursor)) => {
                (self.submenu_groups(menu, sub), cursor, &menu.nav.sub_scroll)
            }
            _ => {
                let Some(cursor) = &menu.nav.cursor else {
                    return;
                };
                (self.menu_groups(menu), cursor, &menu.nav.scroll)
            }
        };
        Self::scroll_to(&groups, cursor, scroll);
    }

    fn scroll_to(groups: &Groups, cursor: &SharedString, scroll: &ScrollHandle) {
        // 子元素是列與組之間的分隔線。
        let mut index = 0;
        for (number, group) in groups.iter().enumerate() {
            index += usize::from(number > 0);
            for row in group {
                if &row.id == cursor {
                    scroll.scroll_to_item(index);
                    return;
                }
                index += 1;
            }
        }
    }

    /// 右鍵：打開反白那一列的子選單。
    pub fn menu_right(&mut self, cx: &mut Context<Self>) {
        if let Some((depth, row)) = self.current_row() {
            match row.sub {
                Some(SubMenu::Nested(node)) => self.open_nested(depth, node, true, cx),
                Some(sub) if depth == 0 => self.open_submenu(sub, true, cx),
                _ => {}
            }
        }
    }

    /// 左鍵：收掉子選單。
    pub fn menu_left(&mut self, cx: &mut Context<Self>) {
        match &mut self.files.menu {
            Some(menu) if !menu.nav.deeper.is_empty() => {
                menu.nav.hover = None;
                menu.nav.deeper.pop();
                cx.notify();
            }
            _ => self.close_submenu(cx),
        }
    }

    pub fn menu_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((depth, row)) = self.current_row() else {
            return;
        };
        match (row.sub, row.command) {
            (Some(SubMenu::Nested(node)), _) => self.open_nested(depth, node, true, cx),
            (Some(sub), _) => self.open_submenu(sub, true, cx),
            (None, Some(command)) => self.run_menu(command, window, cx),
            (None, None) => {}
        }
    }

    /// Esc：一層一層關。
    pub fn menu_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .files
            .menu
            .as_ref()
            .is_some_and(|m| m.nav.sub.is_some())
        {
            self.menu_left(cx);
        } else {
            self.close_menu(window, cx);
        }
    }
}
