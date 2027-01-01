//! 設定檔。整個程式只有這個模組會寫檔，而且只寫自己的設定資料夾。

use std::fs;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::columns::ColumnSet;

use crate::api::Location;
use crate::custom::CustomCommand;
use crate::group::GroupBy;
use crate::i18n::Language;
use crate::listing::Sort;
use crate::net::{RemotePath, Site};
use crate::pane::{ThumbSize, ViewMode};
use crate::recent::{self, Recent, Seal};
use crate::remote::{AiSwitch, AiSwitches, RemoteSettings};
use crate::rename_many::DatePlace;
use crate::shelf::{self, ShelfItem};

/// 存檔時代表「最近」分頁。
const RECENT_SAVED: &str = "::recent";
/// 存檔時代表「資源回收筒」分頁。
const RECYCLE_SAVED: &str = "::recycle";
const FILE_NAME: &str = "settings.json";
/// 畫面語言自己一個檔：還開著的舊版視窗存 `settings.json` 時會丟掉不認得的欄位。
const LANGUAGE_NAME: &str = "language.json";
const SITES_NAME: &str = "sites.json";
const SITES_LOCK: &str = "sites.lock";
const SETTINGS_LOCK: &str = "settings.lock";
/// 最多記幾個資料夾的檢視方式；超過丟最久沒去的。
pub const FOLDERS_MAX: usize = 500;
const LOCK_WAIT: Duration = Duration::from_secs(1);
const LOCK_RETRY: Duration = Duration::from_millis(25);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SavedLocation {
    ThisPc,
    Server(String),
    Folder(String),
    /// 「遠端連線」的資料夾。
    Remote {
        site: String,
        path: Option<RemotePath>,
    },
}

impl From<&Location> for SavedLocation {
    fn from(location: &Location) -> Self {
        match location {
            Location::ThisPc => Self::ThisPc,
            // 用資料夾的寫法存：舊版讀得到整份設定，只是那個分頁開不了。
            Location::Recent => Self::Folder(RECENT_SAVED.into()),
            Location::RecycleBin => Self::Folder(RECYCLE_SAVED.into()),
            Location::Server(server) => Self::Server(server.clone()),
            Location::Folder(path) => Self::Folder(path.to_string_lossy().into_owned()),
            Location::Site { id, path } => Self::Remote {
                site: id.clone(),
                path: path.clone(),
            },
        }
    }
}

impl From<&SavedLocation> for Location {
    fn from(saved: &SavedLocation) -> Self {
        match saved {
            SavedLocation::ThisPc => Self::ThisPc,
            SavedLocation::Server(server) => Self::Server(server.clone()),
            SavedLocation::Folder(path) if path == RECENT_SAVED => Self::Recent,
            SavedLocation::Folder(path) if path == RECYCLE_SAVED => Self::RecycleBin,
            SavedLocation::Folder(path) => Self::Folder(path.into()),
            SavedLocation::Remote { site, path } => Self::Site {
                id: site.clone(),
                path: path.clone(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedPane {
    pub location: SavedLocation,
    pub sort: Sort,
    pub view: ViewMode,
    pub thumb: ThumbSize,
    /// 「清單」檢視另外記：舊版認不得新的 `view` 值，整份設定會讀不進去。
    #[serde(default)]
    pub list: bool,
    #[serde(default)]
    pub group: Option<GroupBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<ColumnSet>,
}

impl SavedPane {
    pub fn prefs(&self) -> ViewPrefs {
        ViewPrefs {
            sort: self.sort,
            view: if self.list { ViewMode::List } else { self.view },
            thumb: self.thumb,
            group: self.group,
            columns: self.columns,
        }
    }
}

/// 一欄怎麼顯示。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewPrefs {
    pub sort: Sort,
    pub view: ViewMode,
    pub thumb: ThumbSize,
    #[serde(default)]
    pub group: Option<GroupBy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<ColumnSet>,
}

impl ViewPrefs {
    /// 給資料夾用：「本機」頁才有的排序欄換回名稱。
    pub fn for_folders(mut self) -> Self {
        if self.sort.column.is_drive() {
            self.sort = Sort::default();
        }
        self
    }
}

/// 某個資料夾上次的顯示方式。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FolderView {
    pub location: SavedLocation,
    pub prefs: ViewPrefs,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedTab {
    pub panes: [SavedPane; 2],
    pub dual: bool,
    pub active: usize,
}

/// 詳細檢視三個固定欄的寬度；名稱欄吃掉剩下的空間。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Columns {
    pub modified: f32,
    pub kind: f32,
    pub size: f32,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            modified: 132.0,
            kind: 112.0,
            size: 84.0,
        }
    }
}

impl Columns {
    pub const MIN: f32 = 56.0;
    pub const MAX: f32 = 480.0;

    pub fn clamp(width: f32) -> f32 {
        width.clamp(Self::MIN, Self::MAX)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    /// 放在哪裡；舊版的設定檔沒有。
    #[serde(default)]
    pub at: Option<WindowAt>,
}

/// 視窗左上角（跟大小一樣是照那個螢幕的縮放比例算的），與它在哪個螢幕。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowAt {
    pub x: f32,
    pub y: f32,
    pub screen: u64,
    /// 記的時候那個螢幕可用範圍（左、上、寬、高）：縮放或解析度改了照它換算。
    #[serde(default)]
    pub area: Option<[f32; 4]>,
}

/// 現在接著的一個螢幕可以放視窗的範圍（不含工作列）。
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl WindowSize {
    /// 照現在的螢幕決定放回哪裡：第幾個螢幕、調整過的大小與位置（位置一定在裡面）。
    /// 原本那個螢幕還在就用它；不在了才看哪個螢幕蓋到那裡。
    /// 沒記位置，或都沒有，回 `None`（放主螢幕中間，見 `centered`）。
    pub fn placed(&self, screens: &[Screen]) -> Option<(usize, WindowSize)> {
        let at = self.at?;
        let same = screens.iter().position(|s| s.id == at.screen);
        let index = same.or_else(|| {
            let center = (at.x + self.width / 2., at.y + self.height / 2.);
            screens.iter().position(|s| {
                (s.x..s.x + s.width).contains(&center.0)
                    && (s.y..s.y + s.height).contains(&center.1)
            })
        })?;
        let s = screens[index];
        let (mut x, mut y) = (at.x, at.y);
        if same.is_some()
            && let Some([left, top, width, height]) = at.area
            && width > 0.
            && height > 0.
        {
            x = s.x + (x - left) * (s.width / width);
            y = s.y + (y - top) * (s.height / height);
        }
        let width = self.width.min(s.width);
        let height = self.height.min(s.height);
        // 中心留在螢幕裡、上緣不超出去，標題列才抓得到；半邊在外面是使用者自己擺的，照舊。
        let x = x
            .max(s.x - width / 2. + 1.)
            .min(s.x + s.width - width / 2. - 1.);
        let y = y.max(s.y).min(s.y + s.height - height / 2. - 1.);
        let placed = WindowSize {
            width,
            height,
            maximized: self.maximized,
            at: Some(WindowAt {
                x,
                y,
                screen: s.id,
                area: Some([s.x, s.y, s.width, s.height]),
            }),
        };
        Some((index, placed))
    }

    /// 放到這個螢幕中間：太大先縮到放得下，標題列一定在畫面裡。
    pub fn centered(&self, s: &Screen) -> WindowSize {
        let width = self.width.min(s.width);
        let height = self.height.min(s.height);
        WindowSize {
            width,
            height,
            maximized: self.maximized,
            at: Some(WindowAt {
                x: s.x + (s.width - width) / 2.,
                y: s.y + (s.height - height) / 2.,
                screen: s.id,
                area: Some([s.x, s.y, s.width, s.height]),
            }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub pins: Vec<SavedLocation>,
    pub columns: Columns,
    /// 使用者拖過的左側欄、預覽窗格寬度；`None` 就是預設（跟著視窗走）。
    pub sidebar_width: Option<f32>,
    pub preview_width: Option<f32>,
    pub window: Option<WindowSize>,
    pub tabs: Vec<SavedTab>,
    pub active_tab: usize,
    pub show_hidden: bool,
    /// AI 連線：開關與允許的資料夾。
    pub remote: RemoteSettings,
    /// 「遠端連線」的清單（記憶體裡的一份）。存在 `sites.json`，不寫進 `settings.json`；
    /// 讀得到是為了把開發版寫在這裡的搬過去。不含任何密碼（存在 Windows 認證管理員）。
    #[serde(skip_serializing)]
    pub sites: Vec<Site>,
    /// 各資料夾的檢視、排序、分組；最近用的在後面。
    pub folders: Vec<FolderView>,
    /// 沒有個別紀錄的資料夾怎麼顯示。`None`：還沒定（見 [`Settings::fill_default_view`]）。
    pub default_view: Option<ViewPrefs>,
    /// 不記錄最近開過的檔案與去過的資料夾。
    pub recent_off: bool,
    /// 批次改名存起來的常用組合。
    pub rename_presets: Vec<RenamePreset>,
    /// 右鍵的自訂指令。AI 介面不讀也不寫這一欄。
    pub custom_commands: Vec<CustomCommand>,
    /// 功能搜尋框最近用過的，新的在前。
    pub recent_commands: Vec<String>,
    /// 下載：限速、同時幾個、依類型分資料夾、剪貼簿提示。
    pub downloads: crate::download::DownloadPrefs,
    /// 畫面語言；`None` 是沒選過（跟安裝時選的或 Windows）。
    /// 存在 `language.json`，不寫進 `settings.json`。
    #[serde(skip)]
    pub language: Option<Language>,
}

impl Settings {
    pub fn is_pinned(&self, location: &Location) -> bool {
        self.pins.contains(&location.into())
    }

    pub fn toggle_pin(&mut self, location: &Location) {
        let saved = SavedLocation::from(location);
        match self.pins.iter().position(|p| *p == saved) {
            Some(index) => {
                self.pins.remove(index);
            }
            None => self.pins.push(saved),
        }
    }

    /// 釘選往上（-1）或往下（+1）移一格。
    pub fn move_pin(&mut self, index: usize, step: isize) {
        let Some(target) = index.checked_add_signed(step) else {
            return;
        };
        if index < self.pins.len() && target < self.pins.len() {
            self.pins.swap(index, target);
        }
    }
}

/// 清單的三方合併：以磁碟上的（`theirs`）為底，只套用自 `base` 以來自己的增減與換位置。
fn merged_list<T: Clone + PartialEq>(base: &[T], mine: &[T], theirs: &[T]) -> Vec<T> {
    if mine == base {
        return theirs.to_vec();
    }
    let removed = |item: &T| base.contains(item) && !mine.contains(item);
    let mut out: Vec<T> = theirs.iter().filter(|i| !removed(i)).cloned().collect();
    for item in mine {
        if !base.contains(item) && !out.contains(item) {
            out.push(item.clone());
        }
    }
    // 自己換過順序的話，共同的項目照自己的順序排，位置不變。
    let kept: Vec<&T> = base.iter().filter(|i| mine.contains(i)).collect();
    let now: Vec<&T> = mine.iter().filter(|i| base.contains(i)).collect();
    if kept != now {
        let mut order = now.into_iter().filter(|i| out.contains(i)).cloned();
        let slots: Vec<usize> = (0..out.len())
            .filter(|&at| base.contains(&out[at]) && mine.contains(&out[at]))
            .collect();
        let ordered: Vec<T> = order.by_ref().collect();
        for (at, item) in slots.into_iter().zip(ordered) {
            out[at] = item;
        }
    }
    out
}

/// 自己新記或改過的資料夾蓋到磁碟上那份的後面。
fn merged_folders(base: &Settings, mine: &Settings, theirs: &Settings) -> Vec<FolderView> {
    if theirs.folders == base.folders {
        return mine.folders.clone();
    }
    let mut out = theirs.clone();
    out.default_view = merged_default(base, mine, theirs);
    for folder in &mine.folders {
        if base.folder_view(&folder.location) != Some(folder.prefs) {
            out.remember_folder(folder.clone());
        }
    }
    for folder in &base.folders {
        if mine.folder_view(&folder.location).is_none() {
            out.folders.retain(|f| f.location != folder.location);
        }
    }
    out.folders
}

fn merged_default(base: &Settings, mine: &Settings, theirs: &Settings) -> Option<ViewPrefs> {
    pick(&base.default_view, &mine.default_view, &theirs.default_view).or(mine.default_view)
}

/// 四個開關各自合併：只有自己按過的那一個蓋過去。
fn merged_switches(base: &Settings, mine: &Settings, theirs: &Settings) -> AiSwitches {
    let mut out = theirs.remote.allow;
    for which in AiSwitch::ALL {
        let now = mine.remote.allow.get(which);
        if now != base.remote.allow.get(which) {
            out.set(which, now);
        }
    }
    out
}

fn pick<T: Clone + PartialEq>(base: &T, mine: &T, theirs: &T) -> T {
    if mine == base { theirs } else { mine }.clone()
}

/// 常用組合最多幾個。
pub const PRESETS_MAX: usize = 20;

/// 存起來的一組批次改名規則。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenamePreset {
    pub name: String,
    pub stem_only: bool,
    pub rule: SavedRule,
}

/// 可以重複用的規則（「整批當文字編輯」的內容只屬於那一批，不存）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SavedRule {
    Replace {
        find: String,
        with: String,
        ignore_case: bool,
        regex: bool,
    },
    Affix {
        before: String,
        after: String,
    },
    Number {
        name: String,
        start: String,
        digits: String,
    },
    Date {
        taken: bool,
        place: DatePlace,
        format: String,
        separator: String,
    },
}

/// 兩個視窗各存各的：同名的留後存的，超過上限丟最舊的。
fn merged_presets(base: &Settings, mine: &Settings, theirs: &Settings) -> Vec<RenamePreset> {
    let mut out = merged_list(
        &base.rename_presets,
        &mine.rename_presets,
        &theirs.rename_presets,
    );
    let mut seen = std::collections::HashSet::new();
    out.reverse();
    out.retain(|p| seen.insert(p.name.clone()));
    out.truncate(PRESETS_MAX);
    out.reverse();
    out
}

/// 照編號，順序照磁碟上那份：自己改的換在原位、自己刪的拿掉、自己新增的接在後面。
/// 同一個指令兩邊都改過，留後存的那一個。
fn merged_commands(base: &Settings, mine: &Settings, theirs: &Settings) -> Vec<CustomCommand> {
    let find = |list: &[CustomCommand], id| list.iter().position(|c| c.id == id);
    let (base, mine) = (&base.custom_commands, &mine.custom_commands);
    let mut out = theirs.custom_commands.clone();
    out.retain(|c| find(base, c.id).is_none() || find(mine, c.id).is_some());
    for command in mine {
        if find(base, command.id).is_some_and(|i| base[i] == *command) {
            continue;
        }
        match find(&out, command.id) {
            Some(at) => out[at] = command.clone(),
            None => out.push(command.clone()),
        }
    }
    out
}

impl Settings {
    /// 同名的蓋掉（位置不變）。已經有 [`PRESETS_MAX`] 個、又是新名稱時不存，回 `false`。
    pub fn save_preset(&mut self, preset: RenamePreset) -> bool {
        let same = self
            .rename_presets
            .iter()
            .position(|p| p.name == preset.name);
        match same {
            Some(at) => self.rename_presets[at] = preset,
            None if self.rename_presets.len() >= PRESETS_MAX => return false,
            None => self.rename_presets.push(preset),
        }
        true
    }

    /// 兩個以上的行程共用設定檔：`base` 是這個行程上次讀或存時的值，`mine` 是現在的，
    /// `theirs` 是磁碟上的。只有自己真的改過的欄位蓋過去。
    pub fn merged(base: &Self, mine: &Self, theirs: &Self) -> Self {
        Self {
            pins: merged_list(&base.pins, &mine.pins, &theirs.pins),
            columns: Columns {
                modified: pick(
                    &base.columns.modified,
                    &mine.columns.modified,
                    &theirs.columns.modified,
                ),
                kind: pick(&base.columns.kind, &mine.columns.kind, &theirs.columns.kind),
                size: pick(&base.columns.size, &mine.columns.size, &theirs.columns.size),
            },
            sidebar_width: pick(
                &base.sidebar_width,
                &mine.sidebar_width,
                &theirs.sidebar_width,
            ),
            preview_width: pick(
                &base.preview_width,
                &mine.preview_width,
                &theirs.preview_width,
            ),
            window: pick(&base.window, &mine.window, &theirs.window),
            tabs: pick(&base.tabs, &mine.tabs, &theirs.tabs),
            active_tab: pick(&base.active_tab, &mine.active_tab, &theirs.active_tab),
            show_hidden: pick(&base.show_hidden, &mine.show_hidden, &theirs.show_hidden),
            remote: RemoteSettings {
                enabled: pick(
                    &base.remote.enabled,
                    &mine.remote.enabled,
                    &theirs.remote.enabled,
                ),
                folders: merged_list(
                    &base.remote.folders,
                    &mine.remote.folders,
                    &theirs.remote.folders,
                ),
                allow: merged_switches(base, mine, theirs),
            },
            sites: mine.sites.clone(),
            folders: merged_folders(base, mine, theirs),
            default_view: merged_default(base, mine, theirs),
            recent_off: pick(&base.recent_off, &mine.recent_off, &theirs.recent_off),
            rename_presets: merged_presets(base, mine, theirs),
            custom_commands: merged_commands(base, mine, theirs),
            downloads: pick(&base.downloads, &mine.downloads, &theirs.downloads),
            language: pick(&base.language, &mine.language, &theirs.language),
            recent_commands: pick(
                &base.recent_commands,
                &mine.recent_commands,
                &theirs.recent_commands,
            ),
        }
    }

    /// 還沒定預設顯示方式就定下來：舊版（1.4.0）升上來沿用最後用的那一欄，
    /// 全新安裝是詳細、依名稱。
    pub fn fill_default_view(&mut self) {
        if self.default_view.is_none() {
            let last = self.tabs.get(self.active_tab);
            let last = last.map(|tab| tab.panes[tab.active.min(1)].prefs());
            self.default_view = Some(last.unwrap_or_default());
        }
    }

    pub fn default_prefs(&self) -> ViewPrefs {
        self.default_view.unwrap_or_default().for_folders()
    }

    pub fn folder_view(&self, location: &SavedLocation) -> Option<ViewPrefs> {
        let found = self.folders.iter().find(|f| f.location == *location);
        found.map(|f| f.prefs)
    }

    /// 目前的顯示方式套到所有資料夾：設成預設，個別紀錄清掉。
    pub fn use_view_everywhere(&mut self, prefs: ViewPrefs) {
        self.default_view = Some(prefs.for_folders());
        self.folders.clear();
    }

    /// 記下（或更新）一個資料夾；最近改的排最後面。改回預設就把那一筆拿掉。
    pub fn remember_folder(&mut self, folder: FolderView) {
        self.folders.retain(|f| f.location != folder.location);
        if folder.prefs == self.default_prefs() {
            return;
        }
        self.folders.push(folder);
        let extra = self.folders.len().saturating_sub(FOLDERS_MAX);
        self.folders.drain(..extra);
    }
}

/// 跨視窗的改動紀錄放在設定資料夾底下的這裡。
const CHANGES_NAME: &str = "own-changes";

/// 設定資料夾。
#[derive(Clone)]
pub struct Store {
    folder: PathBuf,
    /// 自己的改動紀錄開著的那個檔案；關掉（或行程結束）系統就刪掉它。
    changes: Arc<Mutex<Option<fs::File>>>,
}

impl Store {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            changes: Arc::default(),
        }
    }

    pub fn file(&self) -> PathBuf {
        self.folder.join(FILE_NAME)
    }

    /// 只看上次的視窗大小。壞掉的檔案原封不動，留給 `load` 處理並告訴使用者。
    pub fn window_size(&self) -> Option<WindowSize> {
        let bytes = fs::read(self.file()).ok()?;
        serde_json::from_slice::<Settings>(&bytes).ok()?.window
    }

    /// 只看選的語言（任何訊息出現之前就要知道）。讀不到就當沒選過。
    pub fn language(&self) -> Option<Language> {
        let bytes = fs::read(self.folder.join(LANGUAGE_NAME)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// 沒選過不寫也不刪。
    fn write_language(&self, chosen: Option<Language>) -> io::Result<()> {
        let Some(chosen) = chosen else {
            return Ok(());
        };
        if self.language() == Some(chosen) {
            return Ok(());
        }
        let temp = self
            .folder
            .join(format!("{LANGUAGE_NAME}.{}.tmp", std::process::id()));
        fs::write(
            &temp,
            serde_json::to_vec(&chosen).map_err(io::Error::other)?,
        )?;
        fs::rename(&temp, self.folder.join(LANGUAGE_NAME))
    }

    fn with_language(&self, mut settings: Settings) -> Settings {
        settings.language = self.language();
        settings
    }

    /// 讀設定。沒有檔案用預設值；內容壞掉就改名保留、用預設值。
    /// 第二個值是要告訴使用者的話。讀不出來（例如沒權限）時回錯誤，呼叫端不可以覆寫它。
    pub fn load(&self) -> io::Result<(Settings, Option<String>)> {
        let bytes = match fs::read(self.file()) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok((self.with_language(Settings::default()), None));
            }
            Err(error) => return Err(error),
        };
        match serde_json::from_slice(&bytes) {
            Ok(settings) => Ok((self.with_language(settings), None)),
            Err(_) => {
                let kept = self.keep_broken()?;
                let message =
                    crate::t!(core::misc::settings_unreadable(&kept.display().to_string()));
                Ok((self.with_language(Settings::default()), Some(message)))
            }
        }
    }

    fn keep_broken(&self) -> io::Result<PathBuf> {
        self.set_aside(&self.file(), "settings")
    }

    fn set_aside(&self, file: &Path, stem: &str) -> io::Result<PathBuf> {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let kept = self.folder.join(format!("{stem}.broken-{stamp}.json"));
        fs::rename(file, &kept)?;
        Ok(kept)
    }

    pub fn sites_file(&self) -> PathBuf {
        self.folder.join(SITES_NAME)
    }

    /// 連線清單由好幾個視窗共用：讀寫都先鎖住。放掉回傳值就解鎖。
    fn lock_sites(&self) -> io::Result<fs::File> {
        self.lock(SITES_LOCK)
    }

    fn lock(&self, name: &str) -> io::Result<fs::File> {
        fs::create_dir_all(&self.folder)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.folder.join(name))?;
        let deadline = Instant::now() + LOCK_WAIT;
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(fs::TryLockError::WouldBlock) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            crate::t!(core::misc::lock_timeout),
                        ));
                    }
                    std::thread::sleep(left.min(LOCK_RETRY));
                }
                Err(fs::TryLockError::Error(error)) => return Err(error),
            }
        }
    }

    /// 呼叫前要先鎖住。沒有檔案是 `None`；內容讀不懂是 `InvalidData`。
    fn parse_sites(&self) -> io::Result<Option<Vec<Site>>> {
        match fs::read(self.sites_file()) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn write_sites(&self, sites: &[Site]) -> io::Result<()> {
        let temp = self
            .folder
            .join(format!("{SITES_NAME}.{}.tmp", std::process::id()));
        fs::write(
            &temp,
            serde_json::to_vec_pretty(sites).map_err(io::Error::other)?,
        )?;
        fs::rename(&temp, self.sites_file())
    }

    /// 開程式時讀連線清單。還沒有 `sites.json` 時，把 `legacy`（以前寫在設定檔裡的）搬過去。
    /// 內容壞掉和設定檔一樣：改名保留、用空清單、告訴使用者。
    pub fn init_sites(&self, legacy: Vec<Site>) -> io::Result<(Vec<Site>, Option<String>)> {
        let _lock = self.lock_sites()?;
        match self.parse_sites() {
            Ok(Some(sites)) => Ok((sites, None)),
            Ok(None) => {
                if !legacy.is_empty() {
                    self.write_sites(&legacy)?;
                }
                Ok((legacy, None))
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                let kept = self.set_aside(&self.sites_file(), "sites")?;
                let message = crate::t!(core::misc::sites_unreadable(&kept.display().to_string()));
                Ok((Vec::new(), Some(message)))
            }
            Err(error) => Err(error),
        }
    }

    /// 另一個視窗可能改過：重讀。還沒有檔案是 `None`。
    pub fn read_sites(&self) -> io::Result<Option<Vec<Site>>> {
        let _lock = self.lock_sites()?;
        self.parse_sites()
    }

    /// 鎖住、重讀、讓 `change` 只改它要改的那一筆、換檔。回傳改完的整份清單。
    /// 讀不了或讀不懂時回錯誤，檔案原封不動。
    pub fn update_sites(&self, change: impl FnOnce(&mut Vec<Site>)) -> io::Result<Vec<Site>> {
        let _lock = self.lock_sites()?;
        let before = self.parse_sites()?.unwrap_or_default();
        let mut after = before.clone();
        change(&mut after);
        if after != before {
            self.write_sites(&after)?;
        }
        Ok(after)
    }

    /// 先寫暫存檔再改名，寫到一半斷電也不會留下半個設定檔。
    pub fn save(&self, settings: &Settings) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        // 暫存檔名帶行程編號，兩個視窗同時存檔不會互相踩到。
        let temp = self
            .folder
            .join(format!("{FILE_NAME}.{}.tmp", std::process::id()));
        // 跟預設一樣的資料夾紀錄不用留（以前寫進去的也在這裡清掉）。
        let mut settings = settings.clone();
        let default = settings.default_prefs();
        settings.folders.retain(|f| f.prefs != default);
        let json = serde_json::to_vec_pretty(&settings).map_err(io::Error::other)?;
        fs::write(&temp, json)?;
        fs::rename(&temp, self.file())?;
        self.write_language(settings.language)
    }

    /// 這個視窗正在改、剛改完哪些資料夾，寫給同一台電腦上的其他視窗看。一個行程一個檔。
    /// 裡面有資料夾路徑，所以只在有話要說的時候存在：空字串就刪掉（視窗正常關閉時也這樣叫）。
    /// 當掉或停電留下的，下次啟動由 [`Store::remove_old_changes`] 清掉。
    pub fn write_own_changes(&self, text: &str) -> io::Result<()> {
        let mut held = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        if text.is_empty() {
            *held = None;
            return match fs::remove_file(self.own_changes_file()) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let file = match &mut *held {
            Some(file) => file,
            none => none.insert(self.create_own_changes()?),
        };
        file.seek(SeekFrom::Start(0))?;
        file.write_all(text.as_bytes())?;
        file.set_len(text.len() as u64)
    }

    fn own_changes_file(&self) -> PathBuf {
        let name = format!("{}.txt", std::process::id());
        self.folder.join(CHANGES_NAME).join(name)
    }

    fn create_own_changes(&self) -> io::Result<fs::File> {
        fs::create_dir_all(self.folder.join(CHANGES_NAME))?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1;
            // 不讓別人刪，啟動清理才分得出哪些還有主人。
            options.share_mode(FILE_SHARE_READ);
        }
        options.open(self.own_changes_file())
    }

    /// 其他開著的視窗寫的內容。刪得掉的是沒有主人的舊紀錄（當掉的視窗留下的），
    /// 刪掉、不算；還開著的視窗的檔案刪不動。
    pub fn other_changes(&self) -> Vec<String> {
        let mine = self.own_changes_file();
        self.changes_files()
            .filter(|path| *path != mine && fs::remove_file(path).is_err())
            .filter_map(|path| fs::read_to_string(path).ok())
            .collect()
    }

    /// 啟動時叫一次（自己還沒開始寫）：沒有主人的舊紀錄刪掉，行程編號剛好跟自己一樣的也是。
    pub fn remove_old_changes(&self) {
        for path in self.changes_files() {
            let _ = fs::remove_file(path);
        }
    }

    fn changes_files(&self) -> impl Iterator<Item = PathBuf> {
        fs::read_dir(self.folder.join(CHANGES_NAME))
            .into_iter()
            .flatten()
            .flatten()
            .map(|file| file.path())
    }

    /// 磁碟上現在的設定。沒有檔案是 `None`；內容讀不懂是 `InvalidData`，檔案原封不動。
    pub fn read(&self) -> io::Result<Option<Settings>> {
        match fs::read(self.file()) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(|settings| Some(self.with_language(settings)))
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// [`Store::read`]，但 1.5 每次都寫、檔案裡卻整個沒有的欄位用 `mine` 的：
    /// 那是還開著的舊版（1.4.3）存檔時丟掉的，不是誰改回預設。第二個值是「有沒有缺」。
    pub fn read_over(&self, mine: &Settings) -> io::Result<Option<(Settings, bool)>> {
        let bytes = match fs::read(self.file()) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let invalid = |e| io::Error::new(io::ErrorKind::InvalidData, e);
        let mut settings: Settings = serde_json::from_slice(&bytes).map_err(invalid)?;
        let written: serde_json::Value = serde_json::from_slice(&bytes).map_err(invalid)?;
        let mut missing = false;
        if written.get("downloads").is_none() {
            settings.downloads = mine.downloads.clone();
            missing = true;
        }
        if written.get("rename_presets").is_none() {
            settings.rename_presets = mine.rename_presets.clone();
            missing = true;
        }
        if written.get("custom_commands").is_none() {
            settings.custom_commands = mine.custom_commands.clone();
            missing = true;
        }
        for (key, which) in [("propose", AiSwitch::Propose), ("fetch", AiSwitch::Fetch)] {
            let there = written.pointer(&format!("/remote/allow/{key}"));
            if there.is_none() {
                settings
                    .remote
                    .allow
                    .set(which, mine.remote.allow.get(which));
                missing = true;
            }
        }
        Ok(Some((self.with_language(settings), missing)))
    }

    /// 鎖住、重讀、只套用自己改過的部分、換檔。回傳合併後的整份。
    /// 重讀失敗（檔案壞掉、被占用）回錯誤，什麼都不寫。
    pub fn update(&self, base: &Settings, mine: &Settings) -> io::Result<Settings> {
        let _lock = self.lock(SETTINGS_LOCK)?;
        let (theirs, missing) = match self.read_over(mine)? {
            Some((theirs, missing)) => (Some(theirs), missing),
            None => (None, false),
        };
        let merged = Settings::merged(base, mine, theirs.as_ref().unwrap_or(base));
        // `sites` 不在這個檔案裡，比較時不算。
        let written = theirs.map(|t| Settings {
            sites: merged.sites.clone(),
            ..t
        });
        if missing || written.as_ref() != Some(&merged) {
            self.save(&merged)?;
        }
        Ok(merged)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

impl Store {
    /// 讀紀錄。沒有檔案、解不開、讀不懂都當成空的。
    pub fn read_recent(&self, open: &Seal) -> io::Result<Recent> {
        let bytes = match fs::read(self.folder().join(recent::FILE_NAME)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Recent::default()),
            Err(error) => return Err(error),
        };
        Ok(open(&bytes)
            .and_then(|plain| serde_json::from_slice(&plain).ok())
            .unwrap_or_default())
    }

    /// 鎖住、重讀、套用 `change`、換檔。好幾個視窗共用同一份。回傳改完的內容。
    pub fn update_recent(
        &self,
        seal: &Seal,
        open: &Seal,
        change: impl FnOnce(&mut Recent),
    ) -> io::Result<Recent> {
        let _lock = self.lock("recent.lock")?;
        let before = self.read_recent(open)?;
        let mut after = before.clone();
        change(&mut after);
        let file = self.folder().join(recent::FILE_NAME);
        if after.items.is_empty() {
            // 清除就是整個拿掉。
            match fs::remove_file(file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        } else if after != before {
            let plain = serde_json::to_vec(&after).map_err(io::Error::other)?;
            let sealed = seal(&plain)
                .ok_or_else(|| io::Error::other(crate::t!(core::misc::encrypt_failed)))?;
            let temp =
                self.folder()
                    .join(format!("{}.{}.tmp", recent::FILE_NAME, std::process::id()));
            fs::write(&temp, sealed)?;
            fs::rename(&temp, file)?;
        }
        Ok(after)
    }
}

/// 暫存籃（[`crate::shelf`]）：所有視窗共用，最後一個關掉就不算數。
impl Store {
    /// 開著的視窗拿著回傳的檔案；沒有別人拿著時，上次留下的清單丟掉。
    pub fn hold_shelf(&self) -> io::Result<fs::File> {
        let _lock = self.lock("shelf.lock")?;
        let alive = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.folder().join("shelf.alive"))?;
        if alive.try_lock().is_ok() {
            match fs::remove_file(self.folder().join(shelf::FILE_NAME)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            alive.unlock()?;
        }
        alive.lock_shared()?;
        Ok(alive)
    }

    pub fn read_shelf(&self, open: &Seal) -> io::Result<Vec<ShelfItem>> {
        let sealed = match fs::read(self.folder().join(shelf::FILE_NAME)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        // 解不開、讀不懂就當空的。
        let plain = open(&sealed);
        Ok(plain
            .and_then(|p| serde_json::from_slice(&p).ok())
            .unwrap_or_default())
    }

    pub fn update_shelf(
        &self,
        seal: &Seal,
        open: &Seal,
        change: impl FnOnce(&mut Vec<ShelfItem>),
    ) -> io::Result<Vec<ShelfItem>> {
        let _lock = self.lock("shelf.lock")?;
        let mut items = self.read_shelf(open)?;
        change(&mut items);
        let file = self.folder().join(shelf::FILE_NAME);
        let plain = serde_json::to_vec(&items).map_err(io::Error::other)?;
        let sealed =
            seal(&plain).ok_or_else(|| io::Error::other(crate::t!(core::misc::encrypt_failed)))?;
        let temp = self
            .folder()
            .join(format!("{}.{}.tmp", shelf::FILE_NAME, std::process::id()));
        fs::write(&temp, sealed)?;
        fs::rename(&temp, file)?;
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 測試資料一律放在 workspace 的 target 底下。
    fn scratch(name: &str) -> PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/testdata/settings")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    /// 還開著的舊版視窗用沒有語言欄位的格式整個蓋掉 `settings.json`。
    #[test]
    fn an_older_window_rewriting_the_settings_keeps_the_language() {
        let store = Store::new(scratch("language"));
        let mine = Settings {
            language: Some(Language::En),
            ..Settings::default()
        };
        store.update(&Settings::default(), &mine).unwrap();
        assert_eq!(store.language(), Some(Language::En));

        fs::write(store.file(), r#"{"show_hidden":true}"#).unwrap();
        assert_eq!(store.language(), Some(Language::En));
        assert_eq!(store.load().unwrap().0.language, Some(Language::En));
        let merged = store.update(&mine, &mine).unwrap();
        assert_eq!(merged.language, Some(Language::En));
        assert!(merged.show_hidden);
    }

    /// 升級當下還開著的 1.4.3 存檔時會丟掉它不認得的欄位。
    #[test]
    fn an_older_window_dropping_new_fields_does_not_reset_them() {
        let store = Store::new(scratch("older-fields"));
        let old = r#"{"show_hidden":true,"remote":{"enabled":true,"folders":[]}}"#;
        // 直接升級：檔案本來就沒有，用預設值，AI 兩個新開關關著。
        fs::create_dir_all(store.folder()).unwrap();
        fs::write(store.file(), old).unwrap();
        let fresh = store.load().unwrap().0;
        assert_eq!(fresh.downloads, Settings::default().downloads);
        assert!(!fresh.remote.allow.propose && !fresh.remote.allow.fetch);

        let mut mine = fresh.clone();
        mine.remote.allow.set(AiSwitch::Propose, true);
        mine.remote.allow.set(AiSwitch::Fetch, true);
        mine.downloads.speed_kb = 1234;
        mine.rename_presets.push(RenamePreset {
            name: "a".into(),
            stem_only: true,
            rule: SavedRule::Affix {
                before: "x".into(),
                after: String::new(),
            },
        });
        let mine = store.update(&fresh, &mine).unwrap();
        fs::write(store.file(), old).unwrap();
        assert_eq!(store.update(&mine, &mine).unwrap(), mine);
        assert_eq!(store.load().unwrap().0, mine);

        // 1.5 的另一個視窗關掉的照樣算數。
        let mut other = mine.clone();
        other.remote.allow.set(AiSwitch::Propose, false);
        store.update(&mine, &other).unwrap();
        assert!(!store.update(&mine, &mine).unwrap().remote.allow.propose);
    }

    #[test]
    fn save_and_load() {
        let store = Store::new(scratch("round"));
        assert_eq!(store.load().unwrap(), (Settings::default(), None));
        let mut settings = Settings::default();
        settings.toggle_pin(&Location::Folder(r"D:\a".into()));
        settings.columns.kind = 200.0;
        store.save(&settings).unwrap();
        store.save(&settings).unwrap();
        assert_eq!(store.load().unwrap().0, settings);
        assert_eq!(fs::read_dir(store.folder()).unwrap().count(), 1);
    }

    #[test]
    fn view_modes_survive_and_old_files_still_load() {
        let store = Store::new(scratch("views"));
        let pane = |view| SavedPane {
            group: None,
            columns: None,
            location: SavedLocation::ThisPc,
            sort: Sort::default(),
            view,
            thumb: ThumbSize::Medium,
            list: false,
        };
        let settings = Settings {
            tabs: vec![SavedTab {
                panes: [pane(ViewMode::Compact), pane(ViewMode::Details)],
                dual: true,
                active: 0,
            }],
            ..Settings::default()
        };
        store.save(&settings).unwrap();
        assert_eq!(store.load().unwrap().0, settings);

        // 舊版寫的檔案只有「詳細」與「縮圖」。
        let old = serde_json::to_string(&settings)
            .unwrap()
            .replace("\"Compact\"", "\"Thumbnails\"");
        let loaded: Settings = serde_json::from_str(&old).unwrap();
        assert_eq!(loaded.tabs[0].panes[0].view, ViewMode::Thumbnails);
        assert_eq!(loaded.tabs[0].panes[1].view, ViewMode::Details);
    }

    #[test]
    fn two_windows_save_different_column_widths() {
        let store = Store::new(scratch("columns"));
        let base = Settings::default();
        store.save(&base).unwrap();
        let mut first = base.clone();
        first.columns.modified = 180.0;
        store.update(&base, &first).unwrap();
        let mut second = base.clone();
        second.columns.size = 125.0;
        let merged = store.update(&base, &second).unwrap();
        assert_eq!(merged.columns.modified, 180.0);
        assert_eq!(merged.columns.size, 125.0);
        assert_eq!(store.read().unwrap().unwrap().columns, merged.columns);
    }

    /// 舊設定檔沒有寬度欄位照樣讀得進來；兩個視窗各拉一邊，都留著。
    #[test]
    fn side_widths_default_and_merge() {
        let old: Settings = serde_json::from_str(r#"{"show_hidden":true}"#).unwrap();
        assert_eq!((old.sidebar_width, old.preview_width), (None, None));
        let store = Store::new(scratch("side-widths"));
        let base = Settings::default();
        store.save(&base).unwrap();
        let mut first = base.clone();
        first.sidebar_width = Some(300.0);
        store.update(&base, &first).unwrap();
        let mut second = base.clone();
        second.preview_width = Some(420.0);
        let merged = store.update(&base, &second).unwrap();
        assert_eq!(merged.sidebar_width, Some(300.0));
        assert_eq!(merged.preview_width, Some(420.0));
        assert_eq!(store.load().unwrap().0, merged);
        // 雙按回預設：清掉也要存得下去。
        let mut reset = merged.clone();
        reset.sidebar_width = None;
        assert_eq!(store.update(&merged, &reset).unwrap().sidebar_width, None);
    }

    #[test]
    fn waiting_for_a_settings_lock_times_out() {
        use std::time::{Duration, Instant};

        let store = Store::new(scratch("lock-timeout"));
        let held = store.lock(SETTINGS_LOCK).unwrap();
        let (release, wait) = std::sync::mpsc::channel();
        let holder = std::thread::spawn(move || {
            let _ = wait.recv_timeout(Duration::from_secs(4));
            drop(held);
        });
        let started = Instant::now();
        let result = store.lock(SETTINGS_LOCK);
        let _ = release.send(());
        holder.join().unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(store.lock(SETTINGS_LOCK).is_ok());
    }

    #[test]
    fn old_files_still_load_and_remote_tabs_round_trip() {
        // 1.0 寫的檔案沒有 `sites`。
        let old = r#"{"pins":["ThisPc",{"Folder":"D:\\a"}],"show_hidden":true}"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.sites, Vec::new());
        assert_eq!(settings.pins.len(), 2);
        let location = Location::Site {
            id: "a".into(),
            path: crate::net::RemotePath::parse("/x"),
        };
        let saved = SavedLocation::from(&location);
        let json = serde_json::to_string(&saved).unwrap();
        let again: SavedLocation = serde_json::from_str(&json).unwrap();
        assert_eq!(Location::from(&again), location);
        // 沒有 `recent_off` 就是照記；「最近」分頁存成舊版也讀得懂的寫法。
        assert!(!settings.recent_off);
        let saved = SavedLocation::from(&Location::Recent);
        assert!(matches!(&saved, SavedLocation::Folder(_)));
        assert_eq!(Location::from(&saved), Location::Recent);
    }

    #[test]
    fn broken_file_is_kept_and_defaults_used() {
        let store = Store::new(scratch("broken"));
        fs::create_dir_all(store.folder()).unwrap();
        fs::write(store.file(), b"{ not json").unwrap();
        let (settings, message) = store.load().unwrap();
        assert_eq!(settings, Settings::default());
        assert!(message.unwrap().contains("保留"));
        assert!(!store.file().exists());
        let kept = fs::read_dir(store.folder())
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(kept.path()).unwrap(), b"{ not json");
    }

    #[test]
    fn another_process_temp_file_does_not_get_in_the_way() {
        let store = Store::new(scratch("temp"));
        // 別的行程佔著不帶編號的暫存檔名。
        fs::create_dir_all(store.folder().join("settings.json.tmp")).unwrap();
        store.save(&Settings::default()).unwrap();
        assert!(store.file().is_file());
    }

    #[test]
    fn peeking_the_window_size_keeps_a_broken_file_for_load() {
        let store = Store::new(scratch("peek"));
        fs::create_dir_all(store.folder()).unwrap();
        fs::write(store.file(), b"{ not json").unwrap();
        assert_eq!(store.window_size(), None);
        assert!(store.load().unwrap().1.is_some());
    }

    fn site(id: &str) -> Site {
        let json = format!(
            r#"{{"id":"{id}","name":"n","protocol":"Sftp","host":"h","port":22,"user":"u"}}"#
        );
        serde_json::from_str(&json)
            .or_else(|_| serde_json::from_str(&json.replace("\"Sftp\"", "\"sftp\"")))
            .unwrap()
    }

    fn ids(sites: &[Site]) -> Vec<&str> {
        sites.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn two_stores_change_one_site_each_without_overwriting() {
        let folder = scratch("sites-two");
        let (first, second) = (Store::new(&folder), Store::new(&folder));
        first.update_sites(|list| list.push(site("a"))).unwrap();
        second.update_sites(|list| list.push(site("b"))).unwrap();
        first
            .update_sites(|list| list.retain(|s| s.id != "a"))
            .unwrap();
        // 另一邊只改自己那一筆；刪掉的不會回來。
        let now = second
            .update_sites(|list| {
                for found in list.iter_mut().filter(|s| s.id == "a" || s.id == "b") {
                    found.name = "新名字".into();
                }
            })
            .unwrap();
        assert_eq!(ids(&now), ["b"]);
        assert_eq!(first.read_sites().unwrap().unwrap(), now);
        // 很多次同時寫也不掉。
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let folder = folder.clone();
                std::thread::spawn(move || {
                    let store = Store::new(folder);
                    store
                        .update_sites(|list| list.push(site(&format!("t{n}"))))
                        .unwrap();
                })
            })
            .collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(first.read_sites().unwrap().unwrap().len(), 9);
    }

    #[test]
    fn sites_move_out_of_settings_once_and_a_bad_list_is_not_overwritten() {
        let store = Store::new(scratch("sites-move"));
        let (list, _) = store.init_sites(vec![site("a")]).unwrap();
        assert_eq!(ids(&list), ["a"]);
        store.update_sites(|list| list.clear()).unwrap();
        // 已經有 sites.json：舊設定檔裡的不再搬，刪掉的不會回來。
        assert!(store.init_sites(vec![site("a")]).unwrap().0.is_empty());
        let settings = Settings {
            sites: vec![site("a")],
            ..Settings::default()
        };
        store.save(&settings).unwrap();
        assert!(store.load().unwrap().0.sites.is_empty());

        fs::write(store.sites_file(), b"[ broken").unwrap();
        assert!(store.update_sites(|list| list.push(site("b"))).is_err());
        assert!(store.read_sites().is_err());
        assert_eq!(fs::read(store.sites_file()).unwrap(), b"[ broken");
        let (list, message) = store.init_sites(Vec::new()).unwrap();
        assert!(list.is_empty() && message.unwrap().contains("保留"));
        assert!(!store.sites_file().exists());
    }

    fn folder(name: &str) -> SavedLocation {
        SavedLocation::Folder(name.into())
    }

    #[test]
    fn the_window_goes_back_where_it_was_or_somewhere_visible() {
        let screen = |id, x, width, height| Screen {
            id,
            x,
            y: 0.,
            width,
            height,
        };
        let saved = |x, y, on| WindowSize {
            width: 1000.,
            height: 600.,
            maximized: true,
            at: Some(WindowAt {
                x,
                y,
                screen: on,
                area: None,
            }),
        };
        let place = |w: WindowSize, screens: &[Screen]| {
            w.placed(screens)
                .map(|(i, p)| (i, p.at.unwrap().x, p.at.unwrap().y, p.width, p.height))
        };
        let two = [screen(1, 0., 1920., 1040.), screen(2, -1280., 1280., 720.)];
        // 第二個螢幕（在左邊，座標是負的）。
        assert_eq!(
            place(saved(-1200., 50., 2), &two),
            Some((1, -1200., 50., 1000., 600.))
        );
        // 拔掉第二個螢幕：主螢幕中間（由呼叫端決定）。
        assert_eq!(place(saved(-1200., 50., 2), &two[..1]), None);
        // 解析度變小：拉回裡面，上緣不超出去。
        let small = [screen(1, 0., 800., 500.)];
        assert_eq!(
            place(saved(1500., -30., 1), &small),
            Some((0, 399., 0., 800., 500.))
        );
        // 半邊在螢幕外是使用者自己擺的。
        assert_eq!(
            place(saved(1300., 100., 1), &two),
            Some((0, 1300., 100., 1000., 600.))
        );
        // 縮放比例不同：兩個螢幕換算後重疊，認原本那一個。
        let overlap = [screen(1, 0., 1920., 1040.), screen(2, 960., 1920., 1040.)];
        assert_eq!(place(saved(700., 0., 2), &overlap).unwrap().0, 1);
        // 右邊那個螢幕從 150% 改成 100%：座標的單位變了，照原本螢幕裡的比例換算。
        let mut scaled = saved(1380., 100., 2);
        scaled.at.as_mut().unwrap().area = Some([1280., 0., 1280., 680.]);
        let now = [screen(1, 0., 1920., 1040.), screen(2, 1920., 1920., 1020.)];
        assert_eq!(place(scaled, &now), Some((1, 2070., 150., 1000., 600.)));
        // 比主螢幕大的視窗置中前先縮小，上緣在畫面裡。
        let mut big = saved(0., 0., 9);
        (big.width, big.height) = (3000., 2000.);
        let at = big.centered(&two[0]);
        assert_eq!(
            (at.width, at.height, at.at.unwrap().x, at.at.unwrap().y),
            (1920., 1040., 0., 0.)
        );
        // 沒記位置。
        let mut old = saved(0., 0., 1);
        old.at = None;
        assert_eq!(old.placed(&two), None);
    }

    #[test]
    fn a_settings_file_without_a_window_position_still_loads() {
        let settings: Settings = serde_json::from_str(
            r#"{"window":{"width":900.0,"height":500.0,"maximized":true},"show_hidden":true}"#,
        )
        .unwrap();
        let window = settings.window.unwrap();
        assert_eq!(
            (window.width, window.maximized, window.at),
            (900., true, None)
        );
        assert!(settings.show_hidden);
    }

    #[test]
    fn lists_merge_by_what_was_added_and_removed() {
        let list = |names: &[&str]| names.iter().map(|n| folder(n)).collect::<Vec<_>>();
        let merge = |base: &[&str], mine: &[&str], theirs: &[&str]| {
            merged_list(&list(base), &list(mine), &list(theirs))
        };
        assert_eq!(merge(&["a"], &["a"], &["a", "b"]), list(&["a", "b"]));
        assert_eq!(merge(&["a"], &["a", "c"], &["b"]), list(&["b", "c"]));
        assert_eq!(
            merge(&["a", "b"], &["b"], &["a", "b", "c"]),
            list(&["b", "c"])
        );
        // 自己換順序、別人同時新增。
        assert_eq!(
            merge(&["a", "b"], &["b", "a"], &["a", "b", "c"]),
            list(&["b", "a", "c"])
        );
        // 別人刪掉的不會因為自己換順序而回來。
        assert_eq!(merge(&["a", "b"], &["b", "a"], &["a"]), list(&["a"]));
    }

    #[test]
    fn update_keeps_the_other_processes_changes() {
        let folder_path = scratch("update");
        let (first, second) = (Store::new(&folder_path), Store::new(&folder_path));
        let mut base = Settings::default();
        base.remote.enabled = true;
        first.save(&base).unwrap();

        let mut theirs = base.clone();
        theirs.pins.push(folder("p"));
        second.update(&base, &theirs).unwrap();
        let mut off = base.clone();
        off.remote.enabled = false;
        let merged = first.update(&base, &off).unwrap();
        assert_eq!(merged.pins, [folder("p")]);
        assert!(!merged.remote.enabled);
        // 第二個行程還以為開著，但它沒改過這一欄。
        let mut again = theirs.clone();
        again.show_hidden = true;
        let merged = second.update(&theirs, &again).unwrap();
        assert!(!merged.remote.enabled && merged.show_hidden);
        assert_eq!(first.load().unwrap().0, merged);
    }

    #[test]
    fn update_never_writes_over_what_it_cannot_read() {
        let store = Store::new(scratch("unreadable"));
        fs::create_dir_all(store.folder()).unwrap();
        fs::write(store.file(), b"{ half").unwrap();
        let mine = Settings {
            show_hidden: true,
            ..Settings::default()
        };
        assert!(store.update(&Settings::default(), &mine).is_err());
        assert_eq!(fs::read(store.file()).unwrap(), b"{ half");
        // 被占用（不讓讀）也一樣。
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            store.save(&Settings::default()).unwrap();
            let held = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(store.file())
                .unwrap();
            assert!(store.update(&Settings::default(), &mine).is_err());
            drop(held);
            assert_eq!(store.load().unwrap().0, Settings::default());
        }
    }

    #[test]
    fn pins_reorder() {
        let mut settings = Settings::default();
        let a = Location::Folder("a".into());
        let b = Location::Folder("b".into());
        settings.toggle_pin(&a);
        settings.toggle_pin(&b);
        settings.move_pin(1, -1);
        assert_eq!(settings.pins[0], (&b).into());
        settings.move_pin(0, -1);
        settings.toggle_pin(&b);
        assert_eq!(settings.pins, vec![(&a).into()]);
    }

    fn flip(bytes: &[u8]) -> Option<Vec<u8>> {
        Some(bytes.iter().map(|b| !b).collect())
    }

    fn item(name: &str, file: bool) -> crate::recent::RecentItem {
        crate::recent::RecentItem {
            at: SavedLocation::Folder(name.into()),
            file,
            opened: 1,
        }
    }

    #[test]
    fn recent_is_saved_sealed_and_cleared() {
        let folder = scratch("recent");
        let store = Store::new(&folder);
        assert_eq!(store.read_recent(&flip).unwrap(), Recent::default());
        store
            .update_recent(&flip, &flip, |r| r.push(item("secret-name", true)))
            .unwrap();
        let bytes = fs::read(folder.join(recent::FILE_NAME)).unwrap();
        assert!(!bytes.windows(11).any(|w| w == b"secret-name"));
        assert_eq!(store.read_recent(&flip).unwrap().items.len(), 1);
        // 解不開當成空的。
        assert_eq!(store.read_recent(&|_| None).unwrap(), Recent::default());
        store
            .update_recent(&flip, &flip, |r| r.items.clear())
            .unwrap();
        assert!(!folder.join(recent::FILE_NAME).exists());
    }
}

#[cfg(test)]
mod own_changes_tests {
    use super::*;

    fn fresh(name: &str) -> (PathBuf, Store) {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/testdata/settings")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let store = Store::new(&folder);
        (folder, store)
    }

    #[test]
    fn only_what_other_windows_wrote_comes_back() {
        let (folder, store) = fresh("own-changes");
        assert!(store.other_changes().is_empty());
        store.write_own_changes("mine").unwrap();
        assert!(store.other_changes().is_empty());
        let other = folder.join(CHANGES_NAME).join("1.txt");
        let held = open_window(&other, "theirs");
        assert_eq!(store.other_changes(), ["theirs"]);
        store.remove_old_changes();
        assert!(other.exists());
        drop(held);
    }

    /// 另一個還開著的視窗的紀錄檔：開著不放、不讓別人刪。
    fn open_window(path: &Path, text: &str) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(1)
            .open(path)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
        file
    }

    #[test]
    fn a_crashed_window_is_not_listened_to() {
        let (folder, store) = fresh("own-changes-crashed");
        let shared = folder.join(CHANGES_NAME);
        fs::create_dir_all(&shared).unwrap();
        fs::write(shared.join("1.txt"), "0\tc:\\gone").unwrap();
        assert!(store.other_changes().is_empty());
        assert!(!shared.join("1.txt").exists());
    }

    #[test]
    fn own_record_is_gone_when_empty() {
        let (folder, store) = fresh("own-changes-gone");
        let mine = folder
            .join(CHANGES_NAME)
            .join(format!("{}.txt", std::process::id()));
        store.write_own_changes("a longer line").unwrap();
        store.write_own_changes("short").unwrap();
        assert_eq!(fs::read_to_string(&mine).unwrap(), "short");
        // 還開著的視窗的紀錄刪不掉。
        assert!(!cfg!(windows) || fs::remove_file(&mine).is_err());
        store.write_own_changes("").unwrap();
        assert!(!mine.exists());
        // 本來就沒有也不算錯。
        store.write_own_changes("").unwrap();
        // 沒清就結束（當掉）：檔案留著，下次啟動的清理刪得掉。
        store.write_own_changes("again").unwrap();
        drop(store);
        assert!(mine.exists());
        fs::remove_file(&mine).unwrap();
    }

    #[test]
    fn leftovers_are_removed_at_start() {
        let (folder, store) = fresh("own-changes-left");
        let shared = folder.join(CHANGES_NAME);
        fs::create_dir_all(&shared).unwrap();
        fs::write(shared.join("1.txt"), "0\tc:\\gone").unwrap();
        // 行程編號被重用：上一個同號行程留下的。
        let reused = shared.join(format!("{}.txt", std::process::id()));
        fs::write(&reused, "0\tc:\\gone").unwrap();
        store.remove_old_changes();
        assert!(!shared.join("1.txt").exists());
        assert!(!reused.exists());
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    fn folder(name: &str, view: ViewMode) -> FolderView {
        FolderView {
            location: SavedLocation::Folder(name.into()),
            prefs: ViewPrefs {
                view,
                ..ViewPrefs::default()
            },
        }
    }

    #[test]
    fn old_settings_without_folders_or_groups_still_load() {
        let old = r#"{"tabs":[{"panes":[
            {"location":"ThisPc","sort":{"column":"Name","descending":false},"view":"Details","thumb":"Medium"},
            {"location":"ThisPc","sort":{"column":"Name","descending":false},"view":"Details","thumb":"Medium"}
        ],"dual":false,"active":0}]}"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.tabs[0].panes[0].group, None);
        assert!(settings.folders.is_empty());
        assert!(!settings.recent_off, "1.4.0 沒有這一項：照記");
    }

    #[test]
    fn only_the_most_recent_folders_are_kept() {
        let mut settings = Settings::default();
        for n in 0..FOLDERS_MAX + 3 {
            settings.remember_folder(folder(&n.to_string(), ViewMode::Compact));
        }
        assert_eq!(settings.folders.len(), FOLDERS_MAX);
        assert_eq!(settings.folders[0], folder("3", ViewMode::Compact));
    }

    #[test]
    fn a_folder_put_back_to_default_is_forgotten() {
        let mut base = Settings::default();
        base.remember_folder(folder("a", ViewMode::Compact));
        let mut mine = base.clone();
        mine.remember_folder(folder("a", ViewMode::Details));
        assert!(mine.folders.is_empty());
        // 另一個視窗同時記了別的資料夾：拿掉的不會被帶回來。
        let mut theirs = base.clone();
        theirs.remember_folder(folder("b", ViewMode::List));
        let merged = Settings::merged(&base, &mine, &theirs);
        assert_eq!(merged.folders, [folder("b", ViewMode::List)]);
    }

    #[test]
    fn upgrading_keeps_the_last_used_view_as_the_default() {
        let old = r#"{"tabs":[{"panes":[
            {"location":"ThisPc","sort":{"column":"Name","descending":false},"view":"Details","thumb":"Medium"},
            {"location":"ThisPc","sort":{"column":"Size","descending":true},"view":"Details","thumb":"Medium","list":true}
        ],"dual":true,"active":1}],"active_tab":0}"#;
        let mut settings: Settings = serde_json::from_str(old).unwrap();
        settings.fill_default_view();
        let used = settings.default_prefs();
        assert_eq!(used.view, ViewMode::List);
        assert!(used.sort.descending);
        // 定下來以後不再跟著分頁變。
        settings.tabs.clear();
        settings.fill_default_view();
        assert_eq!(settings.default_prefs(), used);

        let mut fresh = Settings::default();
        fresh.fill_default_view();
        assert_eq!(fresh.default_view, Some(ViewPrefs::default()));
    }

    #[test]
    fn a_view_used_everywhere_replaces_the_folder_records() {
        let mut base = Settings::default();
        base.fill_default_view();
        base.remember_folder(folder("a", ViewMode::Compact));
        let mut mine = base.clone();
        mine.use_view_everywhere(folder("", ViewMode::List).prefs);
        assert!(mine.folders.is_empty());
        // 跟新的預設一樣就不記；舊的預設反而要記。
        mine.remember_folder(folder("b", ViewMode::List));
        assert!(mine.folders.is_empty());
        mine.remember_folder(folder("c", ViewMode::Details));
        assert_eq!(mine.folders, [folder("c", ViewMode::Details)]);
        // 磁碟上那份還是舊的（或舊版寫的，沒有預設）：我的不被蓋掉。
        let mut theirs = base.clone();
        theirs.default_view = None;
        let merged = Settings::merged(&base, &mine, &theirs);
        assert_eq!(merged.default_view, mine.default_view);
        assert_eq!(merged.folders, mine.folders);
    }

    #[test]
    fn saving_clears_old_records_that_equal_the_default() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/testdata/settings")
            .join(format!("defaults-{}", std::process::id()));
        let store = Store::new(path);
        let settings = Settings {
            folders: vec![folder("a", ViewMode::Details), folder("b", ViewMode::List)],
            ..Settings::default()
        };
        store.save(&settings).unwrap();
        assert_eq!(
            store.load().unwrap().0.folders,
            [folder("b", ViewMode::List)]
        );
    }

    #[test]
    fn two_processes_keep_each_others_folders() {
        let mut base = Settings::default();
        base.remember_folder(folder("a", ViewMode::List));
        let mut mine = base.clone();
        mine.remember_folder(folder("b", ViewMode::Thumbnails));
        let mut theirs = base.clone();
        theirs.remember_folder(folder("a", ViewMode::Compact));
        let merged = Settings::merged(&base, &mine, &theirs);
        assert_eq!(
            merged.folders,
            [
                folder("a", ViewMode::Compact),
                folder("b", ViewMode::Thumbnails)
            ]
        );
    }

    #[test]
    fn presets_overwrite_by_name_stop_at_twenty_and_merge_between_windows() {
        let preset = |name: &str, before: &str| RenamePreset {
            name: name.into(),
            stem_only: true,
            rule: SavedRule::Affix {
                before: before.into(),
                after: String::new(),
            },
        };
        // 舊版設定檔沒有這個欄位。
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.rename_presets.is_empty());
        let mut full = old.clone();
        for n in 0..PRESETS_MAX {
            assert!(full.save_preset(preset(&n.to_string(), "a")));
        }
        assert!(!full.save_preset(preset("多一個", "a")));
        assert!(full.save_preset(preset("3", "b")));
        assert_eq!(full.rename_presets.len(), PRESETS_MAX);
        assert_eq!(full.rename_presets[3], preset("3", "b"));
        let text = serde_json::to_string(&full).unwrap();
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.rename_presets, full.rename_presets);
        // 兩個視窗各存一個，都留著。
        let mut mine = old.clone();
        mine.save_preset(preset("甲", "a"));
        let mut theirs = old.clone();
        theirs.save_preset(preset("乙", "a"));
        let merged = Settings::merged(&old, &mine, &theirs);
        assert_eq!(merged.rename_presets.len(), 2);
    }
}

#[cfg(test)]
mod shelf_tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/testdata/shelf")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    /// 兩個視窗同時加：鎖住讀改寫，不會互相蓋掉。
    #[test]
    fn two_writers_at_once_keep_every_item() {
        let folder = scratch("two-writers");
        let writers: Vec<_> = ["a", "b"]
            .into_iter()
            .map(|who| {
                let store = Store::new(&folder);
                std::thread::spawn(move || {
                    let plain = |bytes: &[u8]| Some(bytes.to_vec());
                    for n in 0..25 {
                        let item = ShelfItem::Local(format!("D:\\{who}{n}").into());
                        // 這裡是連著寫、中間不停，忙碌的機器上另一邊偶爾整秒搶不到鎖。
                        // 逾時是整筆沒寫（畫面會報錯），再試一次；要看的是寫進去的不會被蓋掉。
                        while let Err(error) =
                            store.update_shelf(&plain, &plain, |list| list.push(item.clone()))
                        {
                            assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
                        }
                    }
                })
            })
            .collect();
        writers.into_iter().for_each(|w| w.join().unwrap());
        let plain = |bytes: &[u8]| Some(bytes.to_vec());
        assert_eq!(Store::new(&folder).read_shelf(&plain).unwrap().len(), 50);
        let _ = fs::remove_dir_all(folder);
    }

    #[test]
    fn the_shelf_is_shared_while_open_and_gone_after_the_last_window() {
        let folder = scratch("shelf");
        let store = Store::new(&folder);
        let plain = |bytes: &[u8]| Some(bytes.to_vec());
        let first = store.hold_shelf().unwrap();
        let item = ShelfItem::Local("D:\\a.txt".into());
        store
            .update_shelf(&plain, &plain, |list| list.push(item.clone()))
            .unwrap();
        // 第二個視窗看得到，也不會清掉。
        let second = store.hold_shelf().unwrap();
        assert_eq!(
            store.read_shelf(&plain).unwrap(),
            std::slice::from_ref(&item)
        );
        drop(first);
        let third = store.hold_shelf().unwrap();
        assert_eq!(store.read_shelf(&plain).unwrap(), [item]);
        drop(second);
        drop(third);
        let _again = store.hold_shelf().unwrap();
        assert!(store.read_shelf(&plain).unwrap().is_empty());
        let _ = fs::remove_dir_all(folder);
    }
}
