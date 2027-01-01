//! 一個資料夾的項目：排序、過濾、隱藏檔與選取。

use std::cmp::Ordering;
use std::collections::hash_map::Entry as Slot;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{self, AtomicU64};

use serde::{Deserialize, Serialize};

use crate::api::{Entry, EntryKind, NameNow};
use crate::columns::{Column, Media};
use crate::drive::{DriveFacts, known_first, used_fraction};
use crate::group::{self, DateCuts, GroupBy};
use crate::site;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortColumn {
    #[default]
    Name,
    Modified,
    Kind,
    Size,
    Created,
    Taken,
    Dimensions,
    Duration,
    /// 以下只有「本機」頁：使用比例、可用／總共、格式、硬碟。
    Usage,
    Space,
    Format,
    Disk,
}

impl SortColumn {
    pub fn of(column: Column) -> Self {
        match column {
            Column::Modified => Self::Modified,
            Column::Kind => Self::Kind,
            Column::Size => Self::Size,
            Column::Created => Self::Created,
            Column::Taken => Self::Taken,
            Column::Dimensions => Self::Dimensions,
            Column::Duration => Self::Duration,
        }
    }

    /// 只有「本機」頁有的欄。
    pub fn is_drive(self) -> bool {
        matches!(self, Self::Usage | Self::Space | Self::Format | Self::Disk)
    }

    /// 要在背景讀完才排得出來的。
    pub fn is_media(self) -> bool {
        matches!(self, Self::Taken | Self::Dimensions | Self::Duration)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedSort", into = "SavedSort")]
pub struct Sort {
    pub column: SortColumn,
    pub descending: bool,
}

/// 設定檔裡的排序。舊版認不得新的欄位名稱，整份設定會讀不進去：
/// 新欄位另外記在 `extra`，`column` 給舊版看的是名稱。
#[derive(Serialize, Deserialize)]
struct SavedSort {
    column: SortColumn,
    descending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    extra: Option<SortColumn>,
    /// 「本機」頁的欄：再分開記，上一版讀到也不會認不得。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    drive: Option<SortColumn>,
}

impl From<SavedSort> for Sort {
    fn from(saved: SavedSort) -> Self {
        Self {
            column: saved.drive.or(saved.extra).unwrap_or(saved.column),
            descending: saved.descending,
        }
    }
}

impl From<Sort> for SavedSort {
    fn from(sort: Sort) -> Self {
        let new = matches!(
            sort.column,
            SortColumn::Created | SortColumn::Taken | SortColumn::Dimensions | SortColumn::Duration
        );
        Self {
            column: if new || sort.column.is_drive() {
                SortColumn::Name
            } else {
                sort.column
            },
            descending: sort.descending,
            extra: new.then_some(sort.column),
            drive: sort.column.is_drive().then_some(sort.column),
        }
    }
}

impl Sort {
    /// 點欄位標題：換欄位一律先遞增，同一欄再點就反向。
    pub fn clicked(self, column: SortColumn) -> Self {
        Self {
            column,
            descending: self.column == column && !self.descending,
        }
    }
}

/// [`group::key`] 的結果。
type GroupKey = (u8, String);

/// 分組後的一段：看得到的是 `rows[start..start + len]`，收合的項目在 `hidden`。
pub struct Group {
    pub title: String,
    /// 是哪一組（不隨語言改）。收合狀態照它記。
    key: GroupKey,
    pub start: usize,
    pub len: usize,
    hidden: Vec<u32>,
}

impl Group {
    pub fn is_collapsed(&self) -> bool {
        !self.hidden.is_empty()
    }

    /// 這一組有幾項（收合的也算）。
    pub fn count(&self) -> usize {
        self.len + self.hidden.len()
    }
}

/// 清單。`rows` 是畫面上看得到的順序；其他方法的 `row` 都指它。
#[derive(Default)]
pub struct Listing {
    entries: Vec<Entry>,
    /// 小寫顯示名稱，過濾用。
    lower: Lowered,
    rows: Vec<u32>,
    sort: Sort,
    /// 照放進來的順序（搜尋結果的相關度）；點欄位標題之後才照欄位排。
    ranked: bool,
    filter: String,
    show_hidden: bool,
    selected: HashSet<u32>,
    cursor: Option<u32>,
    anchor: Option<u32>,
    selected_size: u64,
    /// 有新資料還沒重排。
    stale: bool,
    /// 使用者動過選取（含取消）。
    touched: bool,
    /// 使用者每動一次選取就加一；換資料夾也不歸零。
    epoch: u64,
    /// 顯示中的名稱每變一次換一個號碼（全程式不重複）。
    names_version: u64,
    group: Option<GroupBy>,
    cuts: DateCuts,
    /// 收合的組（照代號記）。
    collapsed: BTreeSet<GroupKey>,
    groups: Vec<Group>,
    /// 照片資料還在讀，讀完再排。
    reading: bool,
    /// 第一次讀（還什麼都沒有）：照那些欄位排的先照名稱。
    by_name: bool,
    media_at: usize,
}

/// 0 是空清單。
static NEXT_NAMES: AtomicU64 = AtomicU64::new(1);

/// 與 `entries` 一一對應的小寫顯示名稱，全部接在同一塊字串裡：
/// 不必每一項各配一次記憶體，過濾時也是照順序讀。
#[derive(Default)]
struct Lowered {
    text: String,
    /// 第 n 個名稱在 `text` 裡的結尾位置。
    ends: Vec<usize>,
}

impl Lowered {
    fn push(&mut self, name: &str) {
        self.text.push_str(&name.to_lowercase());
        self.ends.push(self.text.len());
    }

    fn get(&self, id: usize) -> &str {
        let start = id.checked_sub(1).map_or(0, |before| self.ends[before]);
        &self.text[start..self.ends[id]]
    }

    fn shrink(&mut self) {
        self.text.shrink_to_fit();
        self.ends.shrink_to_fit();
    }
}

/// 依檔名記住的選取，重新列出後用來找回。
#[derive(Default)]
pub struct Selection {
    names: HashSet<OsString>,
    cursor: Option<OsString>,
    anchor: Option<OsString>,
    /// 記住的時候清單裡就有、跟記住的名稱不分大小寫相同的：重列後它們不是改名來的。
    others: HashSet<OsString>,
}

impl Listing {
    pub fn new(sort: Sort, show_hidden: bool) -> Self {
        Self {
            sort,
            show_hidden,
            ..Self::default()
        }
    }

    /// 搜尋結果用：先照放進來的順序，`sort` 只記著、不套用。
    pub fn ranked(sort: Sort, show_hidden: bool) -> Self {
        Self {
            ranked: true,
            ..Self::new(sort, show_hidden)
        }
    }

    pub fn is_ranked(&self) -> bool {
        self.ranked
    }

    /// 完整清單（含被過濾、隱藏的），順序是收到的順序。
    pub fn all_entries(&self) -> &[Entry] {
        &self.entries
    }

    /// 填入算出來的資料夾大小；照大小排時會重排。
    pub fn set_size(&mut self, path: &Path, size: u64) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.location == path) else {
            return;
        };
        if entry.size == Some(size) {
            return;
        }
        entry.size = Some(size);
        self.stale |= self.sort.column == SortColumn::Size && !self.ranked
            || self.group == Some(GroupBy::Size);
        self.recount();
        self.refresh();
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// 資料夾裡看得見的總數（不受過濾影響，但扣掉沒顯示的隱藏檔）。
    pub fn total(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| self.shows_kind_of(e))
            .count()
    }

    pub fn entry(&self, row: usize) -> Option<&Entry> {
        self.rows.get(row).map(|&id| &self.entries[id as usize])
    }

    pub fn sort(&self) -> Sort {
        self.sort
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    /// 清掉全部項目（換資料夾），保留排序與隱藏檔設定。
    pub fn reset(&mut self) {
        let (epoch, group, cuts) = (self.epoch, self.group, self.cuts);
        *self = Self::new(self.sort, self.show_hidden);
        self.epoch = epoch;
        self.group = group;
        self.cuts = cuts;
    }

    /// 顯示中的名稱有沒有變：量寬度之類的結果照它快取。
    pub fn names_version(&self) -> u64 {
        self.names_version
    }

    fn renamed(&mut self) {
        self.names_version = NEXT_NAMES.fetch_add(1, atomic::Ordering::Relaxed);
    }

    /// 加一批項目；呼叫 `refresh` 之後才看得到。
    pub fn append(&mut self, mut batch: Vec<Entry>) {
        self.renamed();
        let words = words(&self.filter);
        let start = self.entries.len();
        // 空清單直接接手這一批，不再逐筆搬一次。
        if start == 0 {
            self.entries = batch;
        } else {
            self.entries.append(&mut batch);
        }
        for id in start..self.entries.len() {
            self.lower.push(&self.entries[id].display);
            if self.matches(id as u32, &words) {
                self.rows.push(id as u32);
                self.stale = true;
            }
        }
    }

    /// 只換掉有變的幾項，不重列：`changes` 是名稱與它現在的樣子（`None`：不在了）。
    /// 原本就有的就地換（選取、游標跟著），新的加在後面，不在的拿掉。
    pub fn patch(&mut self, changes: Vec<NameNow>) {
        let mut touched: HashSet<OsString> = HashSet::with_capacity(changes.len());
        let mut fresh: Vec<Entry> = Vec::with_capacity(changes.len());
        let mut at: HashMap<OsString, usize> = HashMap::new();
        for (asked, now) in changes {
            touched.insert(asked);
            let Some(entry) = now else {
                continue;
            };
            // 同一個檔可能用兩個名稱問到（只改大小寫）。
            match at.entry(entry.name.clone()) {
                Slot::Occupied(slot) => fresh[*slot.get()] = entry,
                Slot::Vacant(slot) => {
                    slot.insert(fresh.len());
                    fresh.push(entry);
                }
            }
        }
        let mut fresh: Vec<Option<Entry>> = fresh.into_iter().map(Some).collect();
        let mut gone = vec![false; self.entries.len()];
        let mut missing = Vec::new();
        for (id, entry) in self.entries.iter_mut().enumerate() {
            if let Some(&found) = at.get(&entry.name)
                && let Some(mut now) = fresh[found].take()
            {
                keep_media(&mut now, entry);
                *entry = now;
            } else if touched.contains(&entry.name) {
                missing.push(id);
            }
        }
        // 舊名稱不在了、但有只差大小寫的新名稱（原本沒有的）：是同一個檔，就地換。
        // 遠端分大小寫，不這樣認。
        let mut removed = false;
        if !missing.is_empty() {
            let folded: HashMap<String, usize> = fresh
                .iter()
                .enumerate()
                .filter_map(|(at, entry)| Some((lowercase(&entry.as_ref()?.name), at)))
                .collect();
            for id in missing {
                let entry = &mut self.entries[id];
                let found = folded
                    .get(&lowercase(&entry.name))
                    .filter(|_| !site::is_key(&entry.location));
                if let Some(mut now) = found.and_then(|&at| fresh[at].take()) {
                    keep_media(&mut now, entry);
                    *entry = now;
                } else {
                    gone[id] = true;
                    removed = true;
                }
            }
        }
        // 名稱可能換了大小寫，顯示與過濾用的跟著重建。
        self.lower = Lowered::default();
        for entry in &self.entries {
            self.lower.push(&entry.display);
        }
        if removed {
            self.drop_entries(&gone);
        }
        let start = self.entries.len();
        self.entries.extend(fresh.into_iter().flatten());
        for id in start..self.entries.len() {
            self.lower.push(&self.entries[id].display);
        }
        self.rebuild();
        self.recount();
    }

    /// 拿掉標記的項目，其他人的編號（選取、游標）跟著往前移。
    fn drop_entries(&mut self, gone: &[bool]) {
        const NONE: u32 = u32::MAX;
        let mut next = 0;
        let to: Vec<u32> = gone
            .iter()
            .map(|&gone| {
                if gone {
                    NONE
                } else {
                    next += 1;
                    next - 1
                }
            })
            .collect();
        let moved = |id: u32| Some(to[id as usize]).filter(|&id| id != NONE);
        self.selected = self.selected.iter().filter_map(|&id| moved(id)).collect();
        self.cursor = self.cursor.and_then(moved);
        self.anchor = self.anchor.and_then(moved);
        let mut keep = gone.iter().map(|gone| !gone);
        self.entries.retain(|_| keep.next() == Some(true));
        // 分組與看得到的列都由呼叫端重建。
        self.lower = Lowered::default();
        for entry in &self.entries {
            self.lower.push(&entry.display);
        }
    }

    /// 列完了：把逐批累加時多要的容量還回去（十萬項可省好幾 MB）。
    pub fn shrink(&mut self) {
        self.entries.shrink_to_fit();
        self.lower.shrink();
        self.rows.shrink_to_fit();
    }

    /// 重排。已排好的部分在前面，標準函式庫的排序遇到這種資料很快。
    pub fn refresh(&mut self) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        match self.group {
            // 重排、重新分組後可能有項目換到收合的組裡：看不到的不留在選取裡。
            Some(by) => {
                self.regroup(by);
                self.drop_invisible();
            }
            // 照相關度（收到的順序）：取消分組後排回來。
            None if self.ranked => self.rows.sort_unstable(),
            None => {
                let (entries, sort) = (&self.entries, self.effective_sort());
                self.rows
                    .sort_by(|&a, &b| compare(&entries[a as usize], &entries[b as usize], sort));
            }
        }
    }

    /// 收合的放回來、照「組、欄位」排好，再把收合的組拿出畫面。
    fn regroup(&mut self, by: GroupBy) {
        self.ungroup();
        let sort = self.effective_sort();
        let (entries, cuts) = (&self.entries, &self.cuts);
        let ranked = self.ranked;
        let key = |id: u32| group::key(&entries[id as usize], by, cuts);
        // 排序欄就是分組欄時，組的順序跟著遞增遞減；否則照固定順序。
        let same = matches!(
            (by, sort.column),
            (GroupBy::Name, SortColumn::Name)
                | (GroupBy::Modified, SortColumn::Modified)
                | (GroupBy::Kind, SortColumn::Kind)
                | (GroupBy::Size, SortColumn::Size)
        );
        // 日期的固定順序是新到舊，等於遞減。
        let reversed = !ranked && same && (sort.descending != (by == GroupBy::Modified));
        self.rows.sort_by(|&a, &b| {
            let groups = key(a).cmp(&key(b));
            let groups = if reversed { groups.reverse() } else { groups };
            groups.then_with(|| match ranked {
                // 組裡面照相關度。
                true => a.cmp(&b),
                false => compare(&entries[a as usize], &entries[b as usize], sort),
            })
        });
        let all = std::mem::take(&mut self.rows);
        let mut at = 0;
        while at < all.len() {
            let here = key(all[at]);
            let end = at + all[at..].iter().take_while(|&&id| key(id) == here).count();
            let title = group::title(by, here);
            let mut group = Group {
                start: self.rows.len(),
                len: 0,
                hidden: Vec::new(),
                title,
                key: (here.0, here.1.to_owned()),
            };
            if self.collapsed.contains(&group.key) {
                group.hidden = all[at..end].to_vec();
            } else {
                group.len = end - at;
                self.rows.extend_from_slice(&all[at..end]);
            }
            self.groups.push(group);
            at = end;
        }
    }

    fn effective_sort(&self) -> Sort {
        match self.reading && self.by_name && self.sort.column.is_media() {
            // 方向照舊：還沒有資料時，這就是畫面上原本的順序。
            true => Sort {
                column: SortColumn::Name,
                ..self.sort
            },
            false => self.sort,
        }
    }

    /// 背景正在讀照片資料（`false`：讀完了，照那些欄位排的這時重排）。
    pub fn set_reading(&mut self, reading: bool) {
        if self.reading == reading {
            return;
        }
        self.reading = reading;
        self.by_name = reading && self.entries.iter().all(|e| e.media.is_none());
        if self.sort.column.is_media() {
            self.stale = true;
            self.refresh();
        }
    }

    /// 重新列出同一個資料夾時，「讀取中」要接著算。
    pub(crate) fn reading_state(&self) -> (bool, bool) {
        (self.reading, self.by_name)
    }

    pub(crate) fn keep_reading(&mut self, (reading, by_name): (bool, bool)) {
        self.reading = reading;
        self.by_name = by_name;
    }

    pub fn is_reading(&self) -> bool {
        self.reading
    }

    /// 填入讀到的照片資料；順序等 `set_reading(false)` 才動。
    /// 讀的順序就是清單原本的順序，從上次的位置往下找，不用每次掃整份。
    pub fn set_media(&mut self, read: Vec<(PathBuf, Media)>) {
        let count = self.entries.len();
        for (path, media) in read {
            for step in 0..count {
                let at = (self.media_at + step) % count;
                if self.entries[at].location == path {
                    self.entries[at].media = Some(Box::new(media));
                    self.media_at = at + 1;
                    break;
                }
            }
        }
    }

    /// 「本機」頁背景查到的磁碟資訊填進清單；照那些欄排的這時重排。回傳有沒有變。
    pub fn set_drives(&mut self, facts: impl Fn(&Path) -> Option<DriveFacts>) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            let found = facts(&entry.location).map(Box::new);
            if entry.drive != found {
                entry.drive = found;
                changed = true;
            }
        }
        if changed && self.sort.column.is_drive() {
            self.stale = true;
            self.refresh();
        }
        changed
    }

    /// 重新列出同一個資料夾：時間與大小沒變的檔，讀過的照片資料直接搬過來。
    pub(crate) fn carry_media(&self, fresh: &mut [Entry]) {
        let known: HashMap<&OsStr, &Entry> = self
            .entries
            .iter()
            .filter(|e| e.media.is_some())
            .map(|e| (e.name.as_os_str(), e))
            .collect();
        if known.is_empty() {
            return;
        }
        for entry in fresh {
            if let Some(old) = known.get(entry.name.as_os_str()) {
                keep_media(entry, old);
            }
        }
    }

    fn ungroup(&mut self) {
        for group in &mut self.groups {
            self.rows.append(&mut group.hidden);
        }
        self.groups.clear();
    }

    pub fn group_by(&self) -> Option<GroupBy> {
        self.group
    }

    /// 換了語言：組標題重取，收合的組照舊。
    pub fn relabel_groups(&mut self) {
        if self.group.is_some() {
            self.regrouped();
        }
    }

    /// 分好的段；沒分組（或搜尋結果照相關度）時是空的。
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn set_group(&mut self, group: Option<GroupBy>) {
        if self.group == group {
            return;
        }
        self.ungroup();
        self.group = group;
        self.collapsed.clear();
        self.renamed();
        self.stale = true;
        self.refresh();
    }

    /// 日期分組的分界；換日之後重新列出時會傳新的。
    pub fn set_date_cuts(&mut self, cuts: DateCuts) {
        if self.cuts != cuts {
            self.cuts = cuts;
            if self.group == Some(GroupBy::Modified) {
                self.stale = true;
                self.refresh();
            }
        }
    }

    /// 收合或展開第 `index` 組。
    pub fn set_collapsed(&mut self, index: usize, collapsed: bool) {
        let Some(group) = self.groups.get(index) else {
            return;
        };
        let key = group.key.clone();
        let changed = match collapsed {
            true => self.collapsed.insert(key),
            false => self.collapsed.remove(&key),
        };
        if changed {
            self.regrouped();
        }
    }

    pub fn set_all_collapsed(&mut self, collapsed: bool) {
        self.collapsed = match collapsed {
            true => self.groups.iter().map(|g| g.key.clone()).collect(),
            false => BTreeSet::new(),
        };
        self.regrouped();
    }

    fn regrouped(&mut self) {
        self.renamed();
        self.stale = true;
        self.refresh();
    }

    /// 看不到的項目不留在選取裡，狀態列的數字才對得上畫面。
    fn drop_invisible(&mut self) {
        if self.selected.is_empty() && self.cursor.is_none() {
            return;
        }
        let visible: HashSet<u32> = self.rows.iter().copied().collect();
        self.selected.retain(|id| visible.contains(id));
        self.cursor = self.cursor.filter(|id| visible.contains(id));
        self.anchor = self.anchor.filter(|id| visible.contains(id));
        self.recount();
    }

    /// 重新列出同一個資料夾時，收合的組要留著。
    pub(crate) fn take_collapsed(&mut self) -> BTreeSet<GroupKey> {
        std::mem::take(&mut self.collapsed)
    }

    pub(crate) fn keep_collapsed(&mut self, collapsed: BTreeSet<GroupKey>) {
        self.collapsed = collapsed;
    }

    /// 換成另一批內容時（搜尋結果重找、「最近」重讀），分組與收合照舊。
    pub fn group_like(&mut self, other: &Listing) {
        self.group = other.group;
        self.cuts = other.cuts;
        self.collapsed = other.collapsed.clone();
    }

    /// 選取一整組（`add`：原本選的留著）。
    pub fn select_group(&mut self, index: usize, add: bool) {
        let Some(group) = self.groups.get(index) else {
            return;
        };
        let range = group.start..group.start + group.len;
        if range.is_empty() {
            return;
        }
        self.touch();
        if !add {
            self.selected.clear();
        }
        self.cursor = Some(self.rows[range.start]);
        self.anchor = self.cursor;
        self.selected.extend(&self.rows[range]);
        self.recount();
    }

    /// 符合過濾、沒被隱藏的全部項目數（收合起來的也算）。
    pub fn matched(&self) -> usize {
        self.rows.len() + self.groups.iter().map(|g| g.hidden.len()).sum::<usize>()
    }

    /// 同上，逐項；收合的排在後面。
    pub fn matched_entries(&self) -> impl Iterator<Item = &Entry> {
        let hidden = self.groups.iter().flat_map(|g| g.hidden.iter());
        self.rows
            .iter()
            .chain(hidden)
            .map(|&id| &self.entries[id as usize])
    }

    pub fn set_sort(&mut self, sort: Sort) {
        if self.sort != sort || self.ranked {
            self.sort = sort;
            self.ranked = false;
            self.stale = true;
            self.refresh();
        }
    }

    pub fn set_filter(&mut self, filter: &str) {
        if self.filter != filter {
            self.filter = filter.to_owned();
            self.rebuild();
        }
    }

    pub fn set_show_hidden(&mut self, show: bool) {
        if self.show_hidden != show {
            self.show_hidden = show;
            self.rebuild();
        }
    }

    fn shows_kind_of(&self, entry: &Entry) -> bool {
        // 磁碟機有時帶系統屬性，永遠要看得到。
        self.show_hidden
            || entry.kind == EntryKind::Drive
            || !(entry.flags.hidden || entry.flags.system)
    }

    /// 這一項看得到而且符合過濾的每個詞。
    fn matches(&self, id: u32, words: &[String]) -> bool {
        let lower = self.lower.get(id as usize);
        self.shows_kind_of(&self.entries[id as usize])
            && words.iter().all(|word| lower.contains(word.as_str()))
    }

    fn rebuild(&mut self) {
        self.groups.clear();
        self.renamed();
        let words = words(&self.filter);
        self.rows = (0..self.entries.len() as u32)
            .filter(|&id| self.matches(id, &words))
            .collect();
        self.stale = true;
        self.refresh();
        self.drop_invisible();
    }

    pub fn row_of_id(&self, id: u32) -> Option<usize> {
        self.rows.iter().position(|&other| other == id)
    }

    pub fn row_of_name(&self, name: &OsStr) -> Option<usize> {
        self.rows
            .iter()
            .position(|&id| self.entries[id as usize].name == name)
    }

    pub fn row_of_path(&self, path: &Path) -> Option<usize> {
        self.rows
            .iter()
            .position(|&id| self.entries[id as usize].location == path)
    }

    /// 這些項目是不是全都看得到。貼上幾千個檔之後要問一次，不可以一個一個找。
    pub fn has_all(&self, paths: &[PathBuf]) -> bool {
        if paths.is_empty() {
            return true;
        }
        let here: HashSet<&Path> = self
            .matched_entries()
            .map(|entry| entry.location.as_path())
            .collect();
        paths.iter().all(|path| here.contains(path.as_path()))
    }

    /// 從第 `from` 列往下找名稱開頭是 `prefix`（小寫）的，到底了從頭繼續。
    pub fn find_prefix(&self, prefix: &str, from: usize) -> Option<usize> {
        let count = self.rows.len();
        (0..count)
            .map(|step| (from + step) % count)
            .find(|&row| self.lower.get(self.rows[row] as usize).starts_with(prefix))
    }

    pub fn cursor_row(&self) -> Option<usize> {
        self.cursor.and_then(|id| self.row_of_id(id))
    }

    pub fn cursor_entry(&self) -> Option<&Entry> {
        self.cursor.map(|id| &self.entries[id as usize])
    }

    pub fn is_selected(&self, row: usize) -> bool {
        self.rows
            .get(row)
            .is_some_and(|id| self.selected.contains(id))
    }

    pub fn is_cursor(&self, row: usize) -> bool {
        self.rows
            .get(row)
            .is_some_and(|&id| self.cursor == Some(id))
    }

    pub fn selected_count(&self) -> usize {
        self.selected.len()
    }

    /// 選取項目的大小合計（資料夾不算）。
    pub fn selected_size(&self) -> u64 {
        self.selected_size
    }

    /// 選取項目的完整路徑，照畫面順序。
    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.rows
            .iter()
            .filter(|id| self.selected.contains(id))
            .map(|&id| self.entries[id as usize].location.clone())
            .collect()
    }

    /// 單擊：只選這一列。
    pub fn click(&mut self, row: usize) {
        let Some(&id) = self.rows.get(row) else {
            return;
        };
        self.touch();
        self.selected.clear();
        self.selected.insert(id);
        self.cursor = Some(id);
        self.anchor = Some(id);
        self.recount();
    }

    /// Ctrl+單擊：切換這一列。
    pub fn toggle(&mut self, row: usize) {
        let Some(&id) = self.rows.get(row) else {
            return;
        };
        self.touch();
        if !self.selected.remove(&id) {
            self.selected.insert(id);
        }
        self.cursor = Some(id);
        self.anchor = Some(id);
        self.recount();
    }

    /// Shift：從錨點選到這一列；`add` 為真時保留原本的選取（Ctrl+Shift）。
    pub fn extend_to(&mut self, row: usize, add: bool) {
        let Some(&id) = self.rows.get(row) else {
            return;
        };
        let anchor_row = self
            .anchor
            .and_then(|anchor| self.row_of_id(anchor))
            .unwrap_or(row);
        self.touch();
        if !add {
            self.selected.clear();
        }
        let (from, to) = (anchor_row.min(row), anchor_row.max(row));
        self.selected.extend(&self.rows[from..=to]);
        self.cursor = Some(id);
        self.anchor = Some(self.rows[anchor_row]);
        self.recount();
    }

    /// 鍵盤移動。`delta` 可以很大（Home／End）。回傳移到的列。
    pub fn move_cursor(&mut self, delta: isize, extend: bool) -> Option<usize> {
        if self.rows.is_empty() {
            return None;
        }
        let last = self.rows.len() - 1;
        let row = match self.cursor_row() {
            Some(row) => row.saturating_add_signed(delta).min(last),
            None if delta == isize::MIN => 0,
            None if delta < 0 || delta == isize::MAX => last,
            None => 0,
        };
        self.go_to(row, extend);
        Some(row)
    }

    /// 鍵盤移到某一列（`extend`：Shift 連選）。
    pub fn go_to(&mut self, row: usize, extend: bool) {
        if extend {
            self.extend_to(row, false);
        } else {
            self.click(row);
        }
    }

    pub fn select_all(&mut self) {
        self.touch();
        self.selected = self.rows.iter().copied().collect();
        if self.cursor.is_none() {
            self.cursor = self.rows.first().copied();
            self.anchor = self.cursor;
        }
        self.recount();
    }

    /// 反向選取：看得到的列裡，選著的放掉、沒選的選起來。
    pub fn invert_selection(&mut self) {
        self.touch();
        self.selected = self
            .rows
            .iter()
            .copied()
            .filter(|id| !self.selected.contains(id))
            .collect();
        self.recount();
    }

    /// 選取同類型：跟選著的任何一項同類型的都選起來。
    /// `by_extension`：類型欄借去放位置的清單（搜尋結果、回收筒、最近）照副檔名認。
    pub fn select_same_type(&mut self, by_extension: bool) {
        let key = |e: &Entry| {
            let file = e.kind == EntryKind::File;
            let kind = match by_extension {
                false => e.type_name.to_string(),
                true if !file => String::new(),
                true => Path::new(&e.name)
                    .extension()
                    .map_or_else(String::new, lowercase),
            };
            (file, kind)
        };
        let wanted: HashSet<_> = self
            .selected
            .iter()
            .map(|&id| key(&self.entries[id as usize]))
            .collect();
        if wanted.is_empty() {
            return;
        }
        self.touch();
        self.selected = self
            .rows
            .iter()
            .copied()
            .filter(|&id| wanted.contains(&key(&self.entries[id as usize])))
            .collect();
        self.recount();
    }

    pub fn clear_selection(&mut self) {
        self.touch();
        self.deselect();
    }

    fn touch(&mut self) {
        self.touched = true;
        self.epoch += 1;
    }

    /// 用來判斷使用者在某件事進行中有沒有改選別的。
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// 選取的項目，照畫面順序。
    pub fn selected_entries(&self) -> impl Iterator<Item = &Entry> {
        self.rows
            .iter()
            .filter(|id| self.selected.contains(id))
            .map(|&id| &self.entries[id as usize])
    }

    /// 全部項目的名稱，含被過濾或隱藏的。
    pub fn all_names(&self) -> impl Iterator<Item = &OsString> {
        self.entries.iter().map(|e| &e.name)
    }

    /// 程式替使用者選取（新增、改名、貼上之後）。一個都找不到就不動原本的選取。
    pub fn select_paths(&mut self, paths: &[PathBuf]) -> Option<usize> {
        let wanted: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
        // 要選的項目在收合的組裡：先展開那一組。
        let entries = &self.entries;
        let folded: Vec<GroupKey> = self
            .groups
            .iter()
            .filter(|g| {
                g.hidden
                    .iter()
                    .any(|&id| wanted.contains(entries[id as usize].location.as_path()))
            })
            .map(|g| g.key.clone())
            .collect();
        if !folded.is_empty() {
            for key in folded {
                self.collapsed.remove(&key);
            }
            self.renamed();
            self.stale = true;
            self.refresh();
        }
        let found: Vec<(usize, u32)> = self
            .rows
            .iter()
            .enumerate()
            .filter(|&(_, &id)| wanted.contains(self.entries[id as usize].location.as_path()))
            .map(|(row, &id)| (row, id))
            .collect();
        let &(row, first) = found.first()?;
        self.deselect();
        self.selected.extend(found.iter().map(|f| f.1));
        self.cursor = Some(first);
        self.anchor = Some(first);
        self.recount();
        Some(row)
    }

    /// 上次問過之後使用者有沒有動過選取。
    pub fn take_touched(&mut self) -> bool {
        std::mem::take(&mut self.touched)
    }

    fn deselect(&mut self) {
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
        self.selected_size = 0;
    }

    fn recount(&mut self) {
        self.selected_size = self
            .selected
            .iter()
            .filter_map(|&id| self.entries[id as usize].size)
            .sum();
    }

    /// 框選：原本要留的（按 Ctrl 加選）加上框到的這些列。`rows` 照列號排，
    /// `up` 表示框是往上（或往左）拉的：游標停在離起點遠的那一頭。
    /// `keep` 用完整位置認：搜尋結果裡不同資料夾可能有同名的。
    pub fn select_frame(&mut self, keep: &HashSet<PathBuf>, rows: &[usize], up: bool) {
        self.touch();
        self.deselect();
        if !keep.is_empty() {
            for &id in &self.rows {
                if keep.contains(&self.entries[id as usize].location) {
                    self.selected.insert(id);
                }
            }
        }
        for &row in rows {
            if let Some(&id) = self.rows.get(row) {
                self.selected.insert(id);
            }
        }
        let (from, to) = match up {
            true => (rows.last(), rows.first()),
            false => (rows.first(), rows.last()),
        };
        self.anchor = from.and_then(|&row| self.rows.get(row).copied());
        self.cursor = to.and_then(|&row| self.rows.get(row).copied());
        self.recount();
    }

    pub fn selection(&self) -> Selection {
        let name = |id: &u32| self.entries[*id as usize].name.clone();
        let mut selection = Selection {
            names: self.selected.iter().map(name).collect(),
            cursor: self.cursor.as_ref().map(name),
            anchor: self.anchor.as_ref().map(name),
            others: HashSet::new(),
        };
        let kept = || {
            let marks = selection.cursor.iter().chain(&selection.anchor);
            selection.names.iter().chain(marks)
        };
        let folded: HashSet<String> = kept().map(|name| lowercase(name)).collect();
        if !folded.is_empty() {
            selection.others = self
                .all_names()
                .filter(|name| folded.contains(&lowercase(name)))
                .cloned()
                .collect();
        }
        selection
    }

    /// 依檔名把選取找回來。
    pub fn restore(&mut self, selection: &Selection) {
        self.deselect();
        // 名稱一樣的找不到時，認新出現、只差大小寫的（改名只改大小寫）；遠端不認。
        let here: HashSet<&OsStr> = self.entries.iter().map(|e| e.name.as_os_str()).collect();
        let renamed: HashMap<String, &OsString> = selection
            .names
            .iter()
            .chain(&selection.cursor)
            .chain(&selection.anchor)
            .filter(|name| !here.contains(name.as_os_str()))
            .map(|name| (lowercase(name), name))
            .collect();
        for &id in &self.rows {
            let entry = &self.entries[id as usize];
            let mut name = &entry.name;
            if !renamed.is_empty()
                && !selection.others.contains(name)
                && !site::is_key(&entry.location)
                && let Some(old) = renamed.get(&lowercase(name))
            {
                name = old;
            }
            if selection.names.contains(name) {
                self.selected.insert(id);
            }
            if selection.cursor.as_ref() == Some(name) {
                self.cursor = Some(id);
            }
            if selection.anchor.as_ref() == Some(name) {
                self.anchor = Some(id);
            }
        }
        self.recount();
    }
}

fn lowercase(name: &OsStr) -> String {
    name.to_string_lossy().to_lowercase()
}

fn keep_media(now: &mut Entry, old: &Entry) {
    if now.media.is_none() && now.modified == old.modified && now.size == old.size {
        now.media = old.media.clone();
    }
}

/// 過濾框的字：小寫、以空白分開。
fn words(filter: &str) -> Vec<String> {
    filter
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

fn is_container(kind: EntryKind) -> bool {
    kind != EntryKind::File
}

/// 照名稱、類型、大小排時資料夾永遠在前面；照修改日期時資料夾與檔案混在一起。相同值再比名稱。
fn compare(a: &Entry, b: &Entry, sort: Sort) -> Ordering {
    let by_name = || {
        a.sort_key
            .cmp(&b.sort_key)
            .then_with(|| a.name.cmp(&b.name))
    };
    let containers_first = match sort.column {
        SortColumn::Modified | SortColumn::Created => Ordering::Equal,
        _ => is_container(b.kind).cmp(&is_container(a.kind)),
    };
    if sort.column.is_drive() {
        return compare_drives(a, b, sort).then_with(by_name);
    }
    containers_first.then_with(|| {
        let order = match sort.column {
            SortColumn::Name => by_name(),
            SortColumn::Modified => a.modified.cmp(&b.modified).then_with(by_name),
            SortColumn::Kind => a.type_name.cmp(&b.type_name).then_with(by_name),
            SortColumn::Size => a.size.cmp(&b.size).then_with(by_name),
            SortColumn::Created => a.created.cmp(&b.created).then_with(by_name),
            SortColumn::Taken => {
                let taken = |e: &Entry| e.media.as_ref().and_then(|m| m.taken.clone());
                taken(a).cmp(&taken(b)).then_with(by_name)
            }
            SortColumn::Dimensions => {
                let pixels = |e: &Entry| {
                    let size = e.media.as_ref().and_then(|m| m.dimensions);
                    size.map(|(w, h)| u64::from(w) * u64::from(h))
                };
                pixels(a).cmp(&pixels(b)).then_with(by_name)
            }
            SortColumn::Duration => {
                let length = |e: &Entry| e.media.as_ref().and_then(|m| m.duration);
                length(a).cmp(&length(b)).then_with(by_name)
            }
            SortColumn::Usage | SortColumn::Space | SortColumn::Format | SortColumn::Disk => {
                by_name()
            }
        };
        if sort.descending {
            order.reverse()
        } else {
            order
        }
    })
}

/// 「本機」頁的欄；讀不到的排最後。
fn compare_drives(a: &Entry, b: &Entry, sort: Sort) -> Ordering {
    let down = sort.descending;
    let space = |e: &Entry| e.drive.as_ref().and_then(|d| d.space);
    match sort.column {
        SortColumn::Usage => known_first(space(a), space(b), down, |a, b| {
            used_fraction(*a).total_cmp(&used_fraction(*b))
        }),
        SortColumn::Space => known_first(space(a), space(b), down, |a, b| {
            (a.free, a.total).cmp(&(b.free, b.total))
        }),
        SortColumn::Format => {
            let format = |e: &Entry| Some(e.drive.as_ref()?.format()?.to_lowercase());
            known_first(format(a), format(b), down, |a, b| a.cmp(b))
        }
        SortColumn::Disk => {
            let disk = |e: &Entry| Some(e.drive.as_ref()?.disk_text(&e.type_name)?.to_lowercase());
            known_first(disk(a), disk(b), down, |a, b| a.cmp(b))
        }
        _ => Ordering::Equal,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::api::EntryFlags;

    /// 大量貼上後自動選取的前後量測：舊做法逐個找，新做法建一次表。
    /// `cargo test --release -p fm-core paste_reveal -- --ignored --nocapture`
    #[test]
    #[ignore = "量測用"]
    fn measure_paste_reveal() {
        for count in [1_000usize, 5_000, 20_000] {
            let names: Vec<String> = (0..count).map(|i| format!("file_{i:06}.txt")).collect();
            let mut listing = Listing::new(Sort::default(), false);
            listing.append(names.iter().map(|n| entry(n, EntryKind::File, 1)).collect());
            listing.refresh();
            let paths: Vec<PathBuf> = names
                .iter()
                .map(|n| PathBuf::from(r"C:\t").join(n))
                .collect();
            let start = std::time::Instant::now();
            assert!(paths.iter().all(|p| listing.row_of_path(p).is_some()));
            let before = start.elapsed();
            let start = std::time::Instant::now();
            assert!(listing.has_all(&paths));
            let after = start.elapsed();
            println!("{count} 個：改前 {before:?}，改後 {after:?}");
        }
    }

    #[test]
    fn sorting_by_date_mixes_folders_with_files() {
        let at = |name: &str, kind, seconds| {
            let mut one = entry(name, kind, 1);
            one.modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds));
            one
        };
        let mut listing = Listing::new(Sort::default(), false);
        listing.append(vec![
            at("新檔.txt", EntryKind::File, 300),
            at("舊資料夾", EntryKind::Folder, 100),
            at("新資料夾", EntryKind::Folder, 400),
        ]);
        let names = |listing: &Listing| -> Vec<String> {
            (0..listing.len())
                .map(|row| listing.entry(row).unwrap().display.to_string())
                .collect()
        };
        for (descending, wanted) in [
            (false, ["舊資料夾", "新檔.txt", "新資料夾"]),
            (true, ["新資料夾", "新檔.txt", "舊資料夾"]),
        ] {
            listing.set_sort(Sort {
                column: SortColumn::Modified,
                descending,
            });
            listing.refresh();
            assert_eq!(names(&listing), wanted);
        }
        // 開著的清單多了一項：插在它的時間該在的地方。
        listing.append(vec![at("中間.txt", EntryKind::File, 200)]);
        listing.refresh();
        assert_eq!(
            names(&listing),
            ["新資料夾", "新檔.txt", "中間.txt", "舊資料夾"]
        );
        // 照名稱排還是資料夾在前。
        listing.set_sort(Sort::default());
        listing.refresh();
        assert_eq!(names(&listing)[2..], ["中間.txt", "新檔.txt"]);
    }

    pub(crate) fn entry(name: &str, kind: EntryKind, size: u64) -> Entry {
        Entry {
            name: name.into(),
            display: name.into(),
            location: PathBuf::from(r"C:\t").join(name),
            kind,
            size: (kind == EntryKind::File).then_some(size),
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(size)),
            type_name: Arc::from("x"),
            flags: EntryFlags::default(),
            sort_key: name.to_lowercase().into_bytes().into(),
            id: None,
            remote: None,
            created: None,
            media: None,
            drive: None,
        }
    }

    fn sample() -> Listing {
        let mut listing = Listing::new(Sort::default(), false);
        listing.append(vec![
            entry("b.txt", EntryKind::File, 20),
            entry("zeta", EntryKind::Folder, 0),
            entry("A report.txt", EntryKind::File, 30),
            entry("alpha", EntryKind::Folder, 0),
            entry("c.log", EntryKind::File, 10),
        ]);
        listing.refresh();
        listing
    }

    fn names(listing: &Listing) -> Vec<String> {
        (0..listing.len())
            .map(|row| listing.entry(row).unwrap().display.to_string())
            .collect()
    }

    #[test]
    fn has_all_counts_only_the_rows_that_can_be_seen() {
        let mut listing = sample();
        let path = |name: &str| PathBuf::from(r"C:\t").join(name);
        assert!(listing.has_all(&[]));
        assert!(listing.has_all(&[path("b.txt"), path("zeta")]));
        assert!(!listing.has_all(&[path("b.txt"), path("沒有.txt")]));
        listing.set_filter("log");
        assert!(!listing.has_all(&[path("b.txt")]));
        assert!(listing.has_all(&[path("c.log")]));
    }

    #[test]
    fn folders_stay_first_in_both_directions() {
        let mut listing = sample();
        assert_eq!(
            names(&listing),
            ["alpha", "zeta", "A report.txt", "b.txt", "c.log"]
        );
        let sort = listing.sort().clicked(SortColumn::Name);
        assert!(sort.descending);
        listing.set_sort(sort);
        assert_eq!(
            names(&listing),
            ["zeta", "alpha", "c.log", "b.txt", "A report.txt"]
        );
        let sort = listing.sort().clicked(SortColumn::Size);
        assert!(!sort.descending);
        listing.set_sort(sort);
        assert_eq!(names(&listing)[2..], ["c.log", "b.txt", "A report.txt"]);
    }

    #[test]
    fn filter_needs_every_word_ignoring_case() {
        let mut listing = sample();
        listing.set_filter("TXT report");
        assert_eq!(names(&listing), ["A report.txt"]);
        assert_eq!(listing.total(), 5);
        listing.set_filter("");
        assert_eq!(listing.len(), 5);
    }

    #[test]
    fn hidden_and_system_entries_toggle_together() {
        let mut listing = sample();
        let mut hidden = entry("h", EntryKind::File, 1);
        hidden.flags.hidden = true;
        let mut system = entry("s", EntryKind::File, 1);
        system.flags.system = true;
        listing.append(vec![hidden, system]);
        listing.refresh();
        assert_eq!(listing.len(), 5);
        listing.set_show_hidden(true);
        assert_eq!(listing.len(), 7);
    }

    #[test]
    fn selection_click_toggle_range_all() {
        let mut listing = sample();
        listing.click(2);
        listing.toggle(4);
        assert_eq!(listing.selected_count(), 2);
        assert_eq!(listing.selected_size(), 40);
        listing.click(1);
        listing.extend_to(3, false);
        assert_eq!(listing.selected_count(), 3);
        listing.extend_to(0, false);
        assert_eq!(listing.selected_count(), 2);
        listing.select_all();
        assert_eq!(listing.selected_count(), 5);
        listing.clear_selection();
        assert_eq!((listing.selected_count(), listing.selected_size()), (0, 0));
        assert_eq!(listing.move_cursor(1, false), Some(0));
        assert_eq!(listing.move_cursor(isize::MAX, true), Some(4));
        assert_eq!(listing.selected_count(), 5);
    }

    #[test]
    fn selection_survives_relisting_by_name() {
        let mut listing = sample();
        listing.click(3);
        listing.toggle(4);
        let saved = listing.selection();
        let mut again = Listing::new(Sort::default(), false);
        again.append(vec![
            entry("c.log", EntryKind::File, 10),
            entry("b.txt", EntryKind::File, 20),
            entry("new.txt", EntryKind::File, 1),
        ]);
        again.refresh();
        again.restore(&saved);
        assert_eq!(again.selected_count(), 2);
        assert_eq!(again.cursor_entry().unwrap().name, "c.log");
    }

    #[test]
    fn regrouping_drops_what_moved_into_a_collapsed_group() {
        let mut listing = sample();
        listing.set_group(Some(GroupBy::Size));
        let path = |name: &str| PathBuf::from(r"C:\t").join(name);
        let file = listing.row_of_path(&path("b.txt")).unwrap();
        let small = listing
            .groups()
            .iter()
            .position(|g| (g.start..g.start + g.len).contains(&file))
            .unwrap();
        listing.set_collapsed(small, true);
        // 選著一個還沒算大小的資料夾；大小算出來後它進了收合的那一組。
        listing.select_paths(&[path("alpha")]);
        assert_eq!(listing.selected_count(), 1);
        listing.set_size(&path("alpha"), 10);
        assert_eq!(listing.row_of_path(&path("alpha")), None);
        assert_eq!(listing.selected_count(), 0);
        assert_eq!(listing.selected_size(), 0);
        assert!(listing.cursor_entry().is_none());
    }

    #[test]
    fn filtering_drops_invisible_selection() {
        let mut listing = sample();
        listing.select_all();
        listing.set_filter("log");
        assert_eq!(listing.selected_count(), 1);
        assert_eq!(listing.selected_size(), 10);
    }
}

#[cfg(test)]
mod ranked_tests {
    use super::tests::entry;
    use super::*;
    use crate::api::EntryKind;

    fn names(listing: &Listing) -> Vec<String> {
        (0..listing.len())
            .map(|row| listing.entry(row).unwrap().display.to_string())
            .collect()
    }

    #[test]
    fn ranked_results_group_in_relevance_order_and_go_back() {
        let mut listing = Listing::ranked(Sort::default(), false);
        let found = ["b2", "a2", "b1", "a1"];
        listing.append(found.map(|n| entry(n, EntryKind::File, 1)).to_vec());
        listing.refresh();
        listing.set_group(Some(GroupBy::Name));
        assert_eq!(names(&listing), ["a2", "a1", "b2", "b1"]);
        // 之後來的排進自己那一組的後面。
        listing.append(vec![entry("a0", EntryKind::File, 1)]);
        listing.refresh();
        assert_eq!(names(&listing), ["a2", "a1", "a0", "b2", "b1"]);
        listing.set_group(None);
        assert_eq!(names(&listing), ["b2", "a2", "b1", "a1", "a0"]);
    }

    #[test]
    fn adding_to_a_box_keeps_only_the_very_item_among_same_names() {
        let mut listing = Listing::ranked(Sort::default(), false);
        let mut other = entry("同名", EntryKind::File, 1);
        other.location = r"C:\另一個\同名".into();
        listing.append(vec![entry("同名", EntryKind::File, 1), other]);
        listing.refresh();
        let keep = [PathBuf::from(r"C:\另一個\同名")].into();
        listing.select_frame(&keep, &[], false);
        assert_eq!(listing.selected_paths(), [PathBuf::from(r"C:\另一個\同名")]);
    }

    fn change(name: &str, size: Option<u64>) -> NameNow {
        let now = size.map(|size| entry(name, EntryKind::File, size));
        (name.into(), now)
    }

    #[test]
    fn patch_keeps_selection_cursor_filter_and_sort() {
        let mut list = Listing::new(
            Sort {
                column: SortColumn::Size,
                descending: false,
            },
            false,
        );
        list.append(
            [("a.txt", 1), ("b.txt", 2), ("c.txt", 3), ("d.log", 4)]
                .map(|(name, size)| entry(name, EntryKind::File, size))
                .into(),
        );
        list.refresh();
        list.set_filter("txt");
        list.click(1);
        list.toggle(2);
        assert_eq!(names(&list), ["a.txt", "b.txt", "c.txt"]);
        let before = list.epoch();

        // a 不見了、b 變大、多一個 e；沒問到的不動。
        list.patch(vec![
            change("a.txt", None),
            change("b.txt", Some(9)),
            change("e.txt", Some(0)),
            change("gone-already", None),
        ]);
        assert_eq!(names(&list), ["e.txt", "c.txt", "b.txt"]);
        assert_eq!(list.epoch(), before);
        let selected: Vec<_> = list
            .selected_entries()
            .map(|e| e.display.to_string())
            .collect();
        assert_eq!(selected, ["c.txt", "b.txt"]);
        assert_eq!(list.cursor_entry().unwrap().display.as_ref(), "c.txt");
        assert_eq!(list.selected_size(), 12);
        assert_eq!(list.total(), 4);
        list.set_filter("");
        assert_eq!(names(&list), ["e.txt", "c.txt", "d.log", "b.txt"]);
    }

    #[test]
    fn patch_follows_a_case_only_rename_and_drops_the_selected_one() {
        let mut list = Listing::new(Sort::default(), false);
        list.append(
            ["keep", "old.txt"]
                .map(|name| entry(name, EntryKind::File, 1))
                .into(),
        );
        list.refresh();
        list.click(1);
        // 兩個名稱問到的是同一個檔。
        let renamed = entry("Old.txt", EntryKind::File, 1);
        list.patch(vec![
            ("old.txt".into(), Some(renamed.clone())),
            ("Old.txt".into(), Some(renamed)),
        ]);
        assert_eq!(names(&list), ["keep", "Old.txt"]);
        list.click(1);
        list.patch(vec![change("Old.txt", None)]);
        assert_eq!(names(&list), ["keep"]);
        assert_eq!((list.selected_count(), list.cursor_row()), (0, None));
        assert_eq!(list.selected_size(), 0);
    }

    #[test]
    fn new_sort_columns_stay_readable_by_older_versions() {
        let sort = Sort {
            column: SortColumn::Taken,
            descending: true,
        };
        let json = serde_json::to_string(&sort).unwrap();
        assert_eq!(
            json,
            r#"{"column":"Name","descending":true,"extra":"Taken"}"#
        );
        assert_eq!(serde_json::from_str::<Sort>(&json).unwrap(), sort);
        // 原本的欄位寫法不變。
        let old = r#"{"column":"Size","descending":false}"#;
        let size: Sort = serde_json::from_str(old).unwrap();
        assert_eq!(size.column, SortColumn::Size);
        assert_eq!(serde_json::to_string(&size).unwrap(), old);
    }

    #[test]
    fn invert_and_same_type_work_on_what_is_shown() {
        let mut list = Listing::new(Sort::default(), false);
        let typed = |name: &str, kind| {
            let mut e = entry(name, kind, 1);
            e.type_name = std::sync::Arc::from(name.rsplit('.').next().unwrap());
            e
        };
        list.append(
            ["a.txt", "b.log", "c.txt", "d.log", "e.txt"]
                .map(|name| typed(name, EntryKind::File))
                .into(),
        );
        list.refresh();
        let selected = |list: &Listing| {
            list.selected_entries()
                .map(|e| e.display.to_string())
                .collect::<Vec<_>>()
        };
        // 沒選東西時選同類型不做事。
        list.select_same_type(false);
        assert_eq!(list.selected_count(), 0);
        list.click(0);
        list.select_same_type(false);
        assert_eq!(selected(&list), ["a.txt", "c.txt", "e.txt"]);
        list.invert_selection();
        assert_eq!(selected(&list), ["b.log", "d.log"]);
        assert_eq!(list.selected_size(), 2);
        list.set_filter("txt");
        list.invert_selection();
        assert_eq!(selected(&list), ["a.txt", "c.txt", "e.txt"]);
    }
}
#[cfg(test)]
mod rename_tests {
    use super::tests::entry;
    use super::*;

    fn selected(listing: &Listing) -> Vec<OsString> {
        listing.selected_entries().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn changing_only_the_case_keeps_the_selection() {
        let mut listing = Listing::new(Sort::default(), false);
        listing.append(vec![
            entry("a.txt", EntryKind::File, 1),
            entry("b.txt", EntryKind::File, 1),
        ]);
        listing.refresh();
        listing.click(0);
        let renamed = entry("A.txt", EntryKind::File, 1);
        listing.patch(vec![
            ("a.txt".into(), Some(renamed.clone())),
            ("A.txt".into(), Some(renamed.clone())),
        ]);
        assert_eq!(listing.len(), 2);
        assert_eq!(selected(&listing), [OsString::from("A.txt")]);
        // 舊名稱回報成不在了也一樣。
        listing.patch(vec![
            ("A.txt".into(), None),
            ("a.TXT".into(), Some(entry("a.TXT", EntryKind::File, 1))),
        ]);
        assert_eq!(selected(&listing), [OsString::from("a.TXT")]);
        // 整個重列也一樣。
        let before = listing.selection();
        listing.reset();
        listing.append(vec![renamed, entry("b.txt", EntryKind::File, 1)]);
        listing.refresh();
        listing.restore(&before);
        assert_eq!(selected(&listing), [OsString::from("A.txt")]);
        assert_eq!(listing.cursor_entry().unwrap().name, "A.txt");
    }

    #[test]
    fn a_name_that_was_already_there_is_not_taken_for_a_rename() {
        for remote in [false, true] {
            let item = |name: &str| {
                let mut entry = entry(name, EntryKind::File, 1);
                if remote {
                    entry.location = format!("|\u{1}site\u{4}/{name}").into();
                    assert!(crate::site::is_key(&entry.location));
                    assert!(crate::site::is_key(&entry.location));
                }
                entry
            };
            let mut listing = Listing::new(Sort::default(), false);
            listing.append(vec![item("Readme.txt"), item("readme.txt")]);
            listing.refresh();
            let row = listing.row_of_name(OsStr::new("Readme.txt")).unwrap();
            // 選中的那個刪掉了：整個重列。
            listing.click(row);
            let before = listing.selection();
            listing.reset();
            listing.append(vec![item("readme.txt")]);
            listing.refresh();
            listing.restore(&before);
            assert!(selected(&listing).is_empty(), "重列 remote={remote}");
            assert!(listing.cursor_entry().is_none());
            // 部分更新也一樣。
            listing.append(vec![item("Readme.txt")]);
            listing.refresh();
            listing.click(listing.row_of_name(OsStr::new("Readme.txt")).unwrap());
            listing.patch(vec![("Readme.txt".into(), None)]);
            assert!(selected(&listing).is_empty(), "部分更新 remote={remote}");
        }
    }

    /// 只差大小寫的兩個檔，刪掉一個後重列：另一個不可以被當成它改名。
    #[test]
    fn a_deleted_twin_is_not_taken_for_a_rename() {
        for (kept, deleted) in [("A.txt", "a.txt"), ("a.txt", "A.txt")] {
            let item = |name: &str| entry(name, EntryKind::File, 1);
            let row =
                |listing: &Listing, name: &str| listing.row_of_name(OsStr::new(name)).unwrap();
            let relisted = |steps: &[(bool, &str)]| {
                let mut listing = Listing::new(Sort::default(), false);
                listing.append(vec![item("a.txt"), item("A.txt")]);
                listing.refresh();
                for &(toggle, name) in steps {
                    let at = row(&listing, name);
                    match toggle {
                        true => listing.toggle(at),
                        false => listing.click(at),
                    }
                }
                let before = listing.selection();
                listing.reset();
                listing.append(vec![item(kept)]);
                listing.refresh();
                listing.restore(&before);
                let cursor = listing.cursor_entry().map(|e| e.name.clone());
                (selected(&listing), cursor)
            };
            let only = OsString::from(kept);
            // 兩個都選著，游標在刪掉的那個：不可以換到另一個身上。
            let (chosen, cursor) = relisted(&[(false, kept), (true, deleted)]);
            assert_eq!((chosen, cursor), (vec![only.clone()], None), "{deleted}");
            // 游標在留下的那個：照樣在。
            let (chosen, cursor) = relisted(&[(false, deleted), (true, kept)]);
            assert_eq!(
                (chosen, cursor),
                (vec![only.clone()], Some(only.clone())),
                "{deleted}"
            );
            // 只選著刪掉的那個、游標在另一個：另一個不可以被選到。
            let (chosen, cursor) = relisted(&[(false, deleted), (true, kept), (true, kept)]);
            assert_eq!((chosen, cursor), (Vec::new(), Some(only)), "{deleted}");
        }
    }

    #[test]
    fn remote_names_are_never_folded() {
        let item = |name: &str| {
            let mut entry = entry(name, EntryKind::File, 1);
            entry.location = format!("|\u{1}site\u{4}/{name}").into();
            assert!(crate::site::is_key(&entry.location));
            entry
        };
        let mut listing = Listing::new(Sort::default(), false);
        listing.append(vec![item("Readme.txt")]);
        listing.refresh();
        listing.click(0);
        let before = listing.selection();
        listing.patch(vec![
            ("Readme.txt".into(), None),
            ("readme.txt".into(), Some(item("readme.txt"))),
        ]);
        assert!(selected(&listing).is_empty(), "部分更新");
        listing.reset();
        listing.append(vec![item("readme.txt")]);
        listing.refresh();
        listing.restore(&before);
        assert!(selected(&listing).is_empty(), "重列");
    }

    #[test]
    fn the_first_photo_keeps_a_descending_order() {
        let sort = Sort {
            column: SortColumn::Taken,
            descending: true,
        };
        let mut listing = Listing::new(sort, false);
        listing.append(vec![
            entry("a.txt", EntryKind::File, 1),
            entry("b.txt", EntryKind::File, 1),
        ]);
        listing.refresh();
        let names = |l: &Listing| -> Vec<OsString> {
            (0..l.len())
                .map(|r| l.entry(r).unwrap().name.clone())
                .collect()
        };
        assert_eq!(names(&listing), ["b.txt", "a.txt"]);
        listing.append(vec![entry("c.jpg", EntryKind::File, 1)]);
        listing.set_reading(true);
        listing.refresh();
        assert_eq!(names(&listing), ["c.jpg", "b.txt", "a.txt"]);
    }
}
