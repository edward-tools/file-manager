//! 常用位置與磁碟機清單。不讀網路磁碟的標籤，離線的不會卡住；
//! 本機磁碟的標籤各自讀、只等一下子，一個卡住不拖累其他的。

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::api::{Entry, EntryFlags, EntryKind, FmError, Location, Place, PlaceKind, Reply};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WNet::{
    NETRESOURCEW, RESOURCE_CONNECTED, RESOURCETYPE_DISK, WNET_OPEN_ENUM_USAGE, WNetCloseEnum,
    WNetEnumResourceW, WNetOpenEnumW,
};
use windows::Win32::Storage::FileSystem::{GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::Win32::System::WindowsProgramming::{DRIVE_CDROM, DRIVE_REMOTE, DRIVE_REMOVABLE};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Videos, KF_FLAG_DONT_VERIFY, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath,
};
use windows::core::{GUID, PCWSTR};

use crate::list::Sink;
use crate::meta::sort_key;
use crate::path::{self, from_wide, wide};
use crate::reply;

/// `reread`：這些代號（A 是最低位）的磁碟名稱要重讀；F5 與啟動時是全部。
pub(crate) fn start(reread: u32) -> Reply<Vec<Place>> {
    // 在呼叫端就先作廢，同時在列「本機」的工作才不會拿到舊名稱。
    SOURCES.expire(reread);
    reply::on_own_thread(|| Ok(places()))
}

pub(crate) fn list_drives(sink: &Sink) -> Result<(), FmError> {
    for drive in SOURCES.gather().drives {
        let letter = drive.letter;
        let root = format!("{}:\\", letter as char);
        let name = OsString::from(format!("{}:", letter as char));
        let entry = Entry {
            sort_key: sort_key(&name),
            id: None,
            remote: None,
            name,
            display: drive.display.into(),
            location: PathBuf::from(root),
            kind: EntryKind::Drive,
            size: None,
            modified: None,
            type_name: drive_type_name(drive.kind).into(),
            flags: EntryFlags::default(),
            created: None,
            media: None,
            drive: None,
        };
        if !sink.push(entry) {
            break;
        }
    }
    Ok(())
}

fn letters() -> impl Iterator<Item = u8> {
    // SAFETY: 沒有參數。
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(move |i| mask & (1 << i) != 0)
        .map(|i| b'A' + i)
}

fn drive_type_name(kind: u32) -> &'static str {
    match kind {
        DRIVE_REMOTE => fm_core::t!(win::places::network_drive),
        DRIVE_REMOVABLE => fm_core::t!(win::places::removable),
        DRIVE_CDROM => fm_core::t!(win::places::optical),
        _ => fm_core::t!(win::places::local),
    }
}

/// 磁碟名稱最多等這麼久。
const LABEL_WAIT: Duration = Duration::from_secs(2);
/// 網路磁碟與共用的列舉最多等這麼久；卡住時本機磁碟照常更新。
const NETWORK_WAIT: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Slot {
    /// 正在讀的話，什麼時候開始的。
    since: Option<Instant>,
    /// 上次讀到的。
    label: Option<String>,
    /// 讀過了（讀不到也算），沒被作廢就不再讀。
    known: bool,
    /// 讀的期間又被作廢：回來的不算數。
    again: bool,
}

/// 每個代號同時最多一個讀取；卡住的留在那裡，不再多開。
#[derive(Default)]
struct Labels {
    slots: Mutex<HashMap<u8, Slot>>,
    done: Condvar,
}

impl Labels {
    /// `mask` 指到的代號下次要重讀。
    fn expire(&self, mask: u32) {
        let Ok(mut slots) = self.slots.lock() else {
            return;
        };
        for (&letter, slot) in slots.iter_mut() {
            if mask & (1 << (letter - b'A')) != 0 {
                slot.known = false;
                slot.again = slot.since.is_some();
            }
        }
    }

    /// 只讀沒讀過或被作廢的。超過 `wait` 還沒回的給上次的值；
    /// 之後才回、而且不一樣就叫 `late`。
    fn read(
        self: &Arc<Self>,
        letters: &[u8],
        wait: Duration,
        query: fn(u8) -> Option<String>,
        late: fn(),
    ) -> HashMap<u8, String> {
        let Ok(mut slots) = self.slots.lock() else {
            return HashMap::new();
        };
        // 拿掉的磁碟忘掉它：插回來可能是別的卡片。
        slots.retain(|letter, slot| slot.since.is_some() || letters.contains(letter));
        for &letter in letters {
            let slot = slots.entry(letter).or_default();
            if slot.known || slot.since.is_some() {
                continue;
            }
            let started = Instant::now();
            let this = self.clone();
            let spawned = thread::Builder::new()
                .name("fm-label".into())
                .spawn(move || {
                    let label = query(letter);
                    let Ok(mut slots) = this.slots.lock() else {
                        return;
                    };
                    let slot = slots.entry(letter).or_default();
                    let again = std::mem::take(&mut slot.again);
                    let tell = again || (started.elapsed() >= wait && slot.label != label);
                    slot.known = !again;
                    slot.label = label;
                    slot.since = None;
                    drop(slots);
                    this.done.notify_all();
                    if tell {
                        late();
                    }
                });
            slot.since = spawned.is_ok().then_some(started);
        }
        // 早就卡住的不用再等。
        while let Some(left) = letters
            .iter()
            .filter_map(|letter| slots.get(letter)?.since)
            .filter_map(|since| wait.checked_sub(since.elapsed()))
            .max()
        {
            let Ok((next, _)) = self.done.wait_timeout(slots, left) else {
                return HashMap::new();
            };
            slots = next;
        }
        letters
            .iter()
            .filter_map(|&letter| Some((letter, slots.get(&letter)?.label.clone()?)))
            .collect()
    }
}

/// 網路那一半：對應磁碟指到哪裡、沒有代號但連著的共用。
#[derive(Clone, Default, PartialEq, Eq)]
struct Net {
    targets: HashMap<u8, String>,
    shares: Vec<String>,
}

#[derive(Default)]
struct NetState {
    since: Option<Instant>,
    /// 上次列到的。
    last: Net,
    /// 列的期間磁碟又變了：回來後要再列一次。
    again: bool,
    /// 列的期間中斷掉的共用：這次回來的不算它。
    dropped: Vec<String>,
}

/// 同時最多一個網路列舉；卡住時沿用上次的。
#[derive(Default)]
struct Network {
    state: Mutex<NetState>,
    done: Condvar,
}

impl Network {
    fn expire(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.again = state.since.is_some();
        }
    }

    /// 剛中斷的共用馬上拿掉，不等下一次列舉（它可能正卡著）。
    fn forget(&self, share: &str) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.last.shares.retain(|s| !s.eq_ignore_ascii_case(share));
        if state.since.is_some() {
            state.dropped.push(share.to_owned());
            state.again = true;
        }
    }

    /// 沒有在列的就開始列；`remote` 是現在的網路磁碟代號。
    fn begin(
        self: &Arc<Self>,
        remote: Vec<u8>,
        wait: Duration,
        query: fn(&[u8]) -> Net,
        late: fn(),
    ) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.since.is_some() {
            return;
        }
        let started = Instant::now();
        let this = self.clone();
        let spawned = thread::Builder::new()
            .name("fm-network".into())
            .spawn(move || {
                let mut found = query(&remote);
                let Ok(mut state) = this.state.lock() else {
                    return;
                };
                let dropped = std::mem::take(&mut state.dropped);
                found
                    .shares
                    .retain(|s| !dropped.iter().any(|d| d.eq_ignore_ascii_case(s)));
                let again = std::mem::take(&mut state.again);
                let tell = again || (started.elapsed() >= wait && state.last != found);
                state.last = found;
                state.since = None;
                drop(state);
                this.done.notify_all();
                if tell {
                    late();
                }
            });
        state.since = spawned.is_ok().then_some(started);
    }

    /// 從開始列算起最多等 `wait`。
    fn latest(&self, wait: Duration) -> Net {
        let Ok(mut state) = self.state.lock() else {
            return Net::default();
        };
        while let Some(left) = state
            .since
            .and_then(|since| wait.checked_sub(since.elapsed()))
        {
            let Ok((next, _)) = self.done.wait_timeout(state, left) else {
                return Net::default();
            };
            state = next;
        }
        state.last.clone()
    }
}

struct Drive {
    letter: u8,
    kind: u32,
    display: String,
}

#[derive(Default)]
struct Found {
    drives: Vec<Drive>,
    /// 沒有對應磁碟代號的共用。
    shares: Vec<String>,
}

/// 磁碟清單的來源；測試換成假的。
struct Sources {
    labels: Arc<Labels>,
    network: Arc<Network>,
    /// 代號與磁碟種類，只查本機。
    letters: fn() -> Vec<(u8, u32)>,
    label: fn(u8) -> Option<String>,
    connected: fn(&[u8]) -> Net,
    late: fn(),
    label_wait: Duration,
    network_wait: Duration,
}

/// 這個共用剛中斷了。
pub(crate) fn forget(share: &Path) {
    SOURCES.network.forget(&share.to_string_lossy());
}

static SOURCES: LazyLock<Sources> = LazyLock::new(|| Sources {
    labels: Arc::default(),
    network: Arc::default(),
    letters: || {
        letters()
            .map(|letter| (letter, path::drive_type(letter)))
            .collect()
    },
    label: volume_label,
    connected,
    late: crate::devices::poke,
    label_wait: LABEL_WAIT,
    network_wait: NETWORK_WAIT,
});

impl Sources {
    fn expire(&self, mask: u32) {
        if mask != 0 {
            self.labels.expire(mask);
            self.network.expire();
        }
    }

    fn gather(&self) -> Found {
        let letters = (self.letters)();
        let of = |remote: bool| -> Vec<u8> {
            letters
                .iter()
                .filter(|&&(_, kind)| (kind == DRIVE_REMOTE) == remote)
                .map(|&(letter, _)| letter)
                .collect()
        };
        // 網路的先開始，跟本機的名稱一起等。
        self.network
            .begin(of(true), self.network_wait, self.connected, self.late);
        let labels = self
            .labels
            .read(&of(false), self.label_wait, self.label, self.late);
        let net = self.network.latest(self.network_wait);
        let drives = letters
            .iter()
            .map(|&(letter, kind)| {
                // 網路磁碟不問標籤（離線時會卡），用連線目標組名稱。
                let label = if kind == DRIVE_REMOTE {
                    net.targets.get(&letter).map(|t| network_label(t))
                } else {
                    labels.get(&letter).cloned()
                };
                let label = label.unwrap_or_else(|| drive_type_name(kind).to_string());
                Drive {
                    letter,
                    kind,
                    display: format!("{label} ({}:)", letter as char),
                }
            })
            .collect();
        let mapped: Vec<String> = net.targets.values().map(|t| t.to_lowercase()).collect();
        let shares = net
            .shares
            .into_iter()
            .filter(|t| !t.ends_with('$') && !mapped.contains(&t.to_lowercase()))
            .collect();
        Found { drives, shares }
    }
}

fn connected(remote: &[u8]) -> Net {
    Net {
        targets: remote
            .iter()
            .filter_map(|&letter| {
                let target = path::mapped_target(letter)?;
                Some((letter, target.to_string_lossy().into_owned()))
            })
            .collect(),
        shares: connections(),
    }
}

/// `\\伺服器\共用` → 「共用 (\\伺服器)」。
fn network_label(target: &str) -> String {
    match target.trim_start_matches('\\').split_once('\\') {
        Some((server, share)) => format!(r"{share} (\\{server})"),
        None => target.to_string(),
    }
}

fn volume_label(letter: u8) -> Option<String> {
    let root = wide(format!("{}:\\", letter as char));
    let mut label = [0u16; 261];
    // SAFETY: root 以 0 結尾；label 長度由切片帶入。先關掉「磁碟機裡沒有光碟」的系統對話框
    // （只影響本執行緒）。
    let read = unsafe {
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None);
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            Some(&mut label),
            None,
            None,
            None,
            None,
        )
    };
    read.ok()?;
    let label = from_wide(&label).to_string_lossy().into_owned();
    (!label.is_empty()).then_some(label)
}

/// 只問設定的路徑，不去確認它存在：導向到離線伺服器的資料夾才不會卡住整排清單。
const KNOWN_FOLDER_FLAGS: KNOWN_FOLDER_FLAG = KF_FLAG_DONT_VERIFY;

fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: 成功時回傳以 0 結尾、由呼叫端用 CoTaskMemFree 釋放的字串。
    unsafe {
        let text = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAGS, None).ok()?;
        let path = text.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(text.0.cast_const().cast()));
        path
    }
}

fn places() -> Vec<Place> {
    let known = [
        (fm_core::t!(win::places::desktop), FOLDERID_Desktop),
        (fm_core::t!(win::places::downloads), FOLDERID_Downloads),
        (fm_core::t!(win::places::documents), FOLDERID_Documents),
        (fm_core::t!(win::places::pictures), FOLDERID_Pictures),
        (fm_core::t!(win::places::music), FOLDERID_Music),
        (fm_core::t!(win::places::videos), FOLDERID_Videos),
    ];
    let mut places: Vec<Place> = known
        .iter()
        .filter_map(|(name, id)| {
            Some(Place {
                display: Arc::from(*name),
                location: Location::Folder(known_folder(id)?),
                kind: PlaceKind::Known,
            })
        })
        .collect();
    let found = SOURCES.gather();
    for drive in found.drives {
        places.push(Place {
            display: drive.display.into(),
            location: Location::Folder(PathBuf::from(format!("{}:\\", drive.letter as char))),
            kind: match drive.kind {
                DRIVE_REMOTE => PlaceKind::Network,
                // 只有退得掉的（掛載的 ISO）算光碟；實體光碟機照一般磁碟列。
                DRIVE_CDROM if crate::disc::is_image(drive.letter as char) => PlaceKind::Disc,
                _ if crate::eject::is_removable(drive.letter as char) => PlaceKind::Removable,
                _ => PlaceKind::Drive,
            },
        });
    }
    // 沒有對應磁碟代號、但目前連著的共用。
    for target in found.shares {
        places.push(Place {
            display: network_label(&target).into(),
            location: Location::Folder(PathBuf::from(target)),
            kind: PlaceKind::Network,
        });
    }
    places
}

/// 側欄「網路位置」裡的伺服器（小寫）：對應的磁碟與連著的共用。只查本機的連線表。
pub(crate) fn servers() -> Vec<String> {
    let mapped = letters()
        .filter(|&letter| path::drive_type(letter) == DRIVE_REMOTE)
        .filter_map(path::mapped_target)
        .map(|target| target.to_string_lossy().into_owned());
    let shares = connections().into_iter().filter(|t| !t.ends_with('$'));
    mapped
        .chain(shares)
        .filter_map(|share| {
            let server = share.trim_start_matches('\\').split('\\').next()?;
            Some(server.to_lowercase())
        })
        .collect()
}

/// 目前連著、沒有磁碟代號的磁碟共用。只查本機的連線表。
fn connections() -> Vec<String> {
    let mut found = Vec::new();
    let mut handle = HANDLE::default();
    // SAFETY: handle 接收列舉代號。
    let opened = unsafe {
        WNetOpenEnumW(
            RESOURCE_CONNECTED,
            RESOURCETYPE_DISK,
            WNET_OPEN_ENUM_USAGE(0),
            None,
            &mut handle,
        )
    };
    if opened.0 != 0 {
        return found;
    }
    // u64 保證對齊 NETRESOURCEW。
    let mut buffer = vec![0u64; 2048];
    loop {
        let mut count = u32::MAX;
        let mut bytes = (buffer.len() * 8) as u32;
        // SAFETY: buffer 大小與 bytes 一致；成功時開頭是 count 個 NETRESOURCEW。
        let status = unsafe {
            WNetEnumResourceW(handle, &mut count, buffer.as_mut_ptr().cast(), &mut bytes)
        };
        if status.0 != 0 || count == 0 {
            break;
        }
        // SAFETY: 見上；字串指到同一塊 buffer，下一次呼叫前就複製出來。
        unsafe {
            let items =
                std::slice::from_raw_parts(buffer.as_ptr().cast::<NETRESOURCEW>(), count as usize);
            for item in items {
                if item.lpLocalName.is_null()
                    && !item.lpRemoteName.is_null()
                    && let Ok(remote) = item.lpRemoteName.to_string()
                {
                    found.push(remote);
                }
            }
        }
    }
    // SAFETY: 只關一次。
    let _ = unsafe { WNetCloseEnum(handle) };
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 離線的重新導向資料夾無法在測試裡造出來，只確認旗標沒有被改掉。
    #[test]
    fn known_folders_are_not_verified() {
        assert_ne!(KNOWN_FOLDER_FLAGS.0 & KF_FLAG_DONT_VERIFY.0, 0);
    }

    /// 一個磁碟卡住：只等它一下、不再多開，其他照樣讀；它晚到時通知一次。
    #[test]
    fn a_stuck_drive_label_holds_nobody_up() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        static RELEASE: AtomicBool = AtomicBool::new(false);
        static STUCK: AtomicUsize = AtomicUsize::new(0);
        static LATE: AtomicUsize = AtomicUsize::new(0);
        fn query(letter: u8) -> Option<String> {
            if letter == b'X' {
                STUCK.fetch_add(1, SeqCst);
                while !RELEASE.load(SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
            }
            Some(format!("碟{}", letter as char))
        }
        fn late() {
            LATE.fetch_add(1, SeqCst);
        }
        let labels = Arc::new(Labels::default());
        let wait = Duration::from_millis(300);
        for round in 0..3 {
            let started = Instant::now();
            let found = labels.read(b"CX", wait, query, late);
            assert_eq!(found.get(&b'C').map(String::as_str), Some("碟C"));
            assert_eq!(found.get(&b'X'), None);
            // 已經知道卡住的，之後不再等。
            assert!(
                round == 0 || started.elapsed() < wait,
                "{:?}",
                started.elapsed()
            );
        }
        assert_eq!(STUCK.load(SeqCst), 1);
        RELEASE.store(true, SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        while LATE.load(SeqCst) == 0 {
            assert!(Instant::now() < deadline, "晚到的名稱要通知");
            thread::sleep(Duration::from_millis(5));
        }
        let found = labels.read(b"CX", wait, query, late);
        assert_eq!(found.get(&b'X').map(String::as_str), Some("碟X"));
        assert_eq!(LATE.load(SeqCst), 1);
    }

    /// 只有被指到的代號重讀；全部作廢（F5、啟動）才每個都重讀。
    #[test]
    fn only_expired_drive_labels_are_read_again() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static ASKED: [AtomicUsize; 26] = [const { AtomicUsize::new(0) }; 26];
        fn query(letter: u8) -> Option<String> {
            ASKED[usize::from(letter - b'A')].fetch_add(1, SeqCst);
            // D 是讀不到名稱的（空的讀卡機）。
            (letter != b'D').then(|| format!("碟{}", letter as char))
        }
        let asked = || [2, 3, 4].map(|i: usize| ASKED[i].load(SeqCst));
        let labels = Arc::new(Labels::default());
        let wait = Duration::from_secs(5);
        let read = |letters: &[u8]| labels.read(letters, wait, query, || {});
        read(b"CDE");
        assert_eq!(read(b"CDE").get(&b'C').map(String::as_str), Some("碟C"));
        assert_eq!(asked(), [1, 1, 1], "沒有變就沿用");
        labels.expire(1 << 4);
        read(b"CDE");
        assert_eq!(asked(), [1, 1, 2], "只重讀變動的那個");
        labels.expire(u32::MAX);
        read(b"CDE");
        assert_eq!(asked(), [2, 2, 3]);
        // 拿掉再插回來要重讀。
        read(b"CD");
        read(b"CDE");
        assert_eq!(asked(), [2, 2, 4]);
    }

    /// 列舉正在跑、回來的結果還帶著剛中斷的共用：不算它。
    #[test]
    fn a_late_listing_does_not_bring_a_disconnected_share_back() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        static RELEASE: AtomicBool = AtomicBool::new(false);
        fn query(_: &[u8]) -> Net {
            while !RELEASE.load(SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
            Net {
                targets: HashMap::new(),
                shares: vec![r"\\nas\home".into(), r"\\nas\other".into()],
            }
        }
        let network = Arc::new(Network::default());
        network.begin(Vec::new(), Duration::from_millis(1), query, || {});
        network.forget(r"\\nas\home");
        RELEASE.store(true, SeqCst);
        let shares = network.latest(Duration::from_secs(5)).shares;
        assert_eq!(shares, [r"\\nas\other"]);
    }

    /// 網路列舉卡住：本機磁碟照樣馬上更新，網路的沿用上次的，只開一條執行緒。
    #[test]
    fn a_stuck_network_listing_does_not_hold_the_drives() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        static STUCK: AtomicBool = AtomicBool::new(false);
        static PLUGGED: AtomicBool = AtomicBool::new(false);
        static STARTED: AtomicUsize = AtomicUsize::new(0);
        static LATE: AtomicUsize = AtomicUsize::new(0);
        fn letters() -> Vec<(u8, u32)> {
            let mut found = vec![(b'C', 3), (b'Z', DRIVE_REMOTE)];
            if PLUGGED.load(SeqCst) {
                found.push((b'E', DRIVE_REMOVABLE));
            }
            found
        }
        fn connected(_: &[u8]) -> Net {
            let n = STARTED.fetch_add(1, SeqCst);
            while STUCK.load(SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
            let share = if n < 2 { "舊" } else { "新" };
            Net {
                targets: HashMap::from([(b'Z', r"\\nas\home".to_string())]),
                shares: vec![format!(r"\\nas\{share}")],
            }
        }
        let sources = Arc::new(Sources {
            labels: Arc::default(),
            network: Arc::default(),
            letters,
            label: |letter| Some(format!("碟{}", letter as char)),
            connected,
            late: || {
                LATE.fetch_add(1, SeqCst);
            },
            label_wait: Duration::from_secs(5),
            network_wait: Duration::from_millis(200),
        });
        let gather = || {
            let (sender, receiver) = std::sync::mpsc::channel();
            let sources = sources.clone();
            thread::spawn(move || {
                let found = sources.gather();
                let drives: Vec<String> = found.drives.into_iter().map(|d| d.display).collect();
                let _ = sender.send((drives, found.shares));
            });
            receiver
                .recv_timeout(Duration::from_secs(3))
                .expect("網路卡住不可以拖住整個清單")
        };
        let (drives, shares) = gather();
        assert_eq!(drives, ["碟C (C:)", r"home (\\nas) (Z:)"]);
        assert_eq!(shares, [r"\\nas\舊"]);

        STUCK.store(true, SeqCst);
        PLUGGED.store(true, SeqCst);
        for _ in 0..3 {
            sources.expire(1 << 4);
            let (drives, shares) = gather();
            assert_eq!(drives, ["碟C (C:)", r"home (\\nas) (Z:)", "碟E (E:)"]);
            assert_eq!(shares, [r"\\nas\舊"], "沿用上次的");
        }
        assert_eq!(STARTED.load(SeqCst), 2, "同一時間只有一個網路列舉");
        assert_eq!(LATE.load(SeqCst), 0);

        // 卡著的時候中斷掉：馬上不見，晚回來的也不會把它帶回來。
        sources.network.forget(r"\\NAS\舊");
        assert!(gather().1.is_empty());

        STUCK.store(false, SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        while LATE.load(SeqCst) == 0 {
            assert!(Instant::now() < deadline, "好了要通知重列");
            thread::sleep(Duration::from_millis(5));
        }
        let (_, shares) = gather();
        assert_eq!(shares, [r"\\nas\新"], "補上最新的");
    }
}
