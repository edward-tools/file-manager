//! 假的壓縮檔與光碟：內容由檔名決定，全部在記憶體裡。
//!
//! 檔名裡的字決定狀況：「加密」密碼是 1234（7z 連檔名都加密）、「超大」解開前要先問、
//! 「邊解邊問」解到一半問、「部分」有一個不會解的項目、「截斷」解到一半壞掉、
//! 「壞掉」打不開、「舊編碼」改編碼看得到不同的檔名、「大量」有十萬個項目、
//! 「單一」最上層只有一個資料夾、「空的」什麼都沒有。「使用中」的光碟退不出來。

use super::words::{d, path as localized, zh};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use fm_core::api::{ErrorKind, FmError, Reply};
use fm_core::archive::{
    ArchiveEntry, ArchiveFormat, Archives, Discs, Listing, NameEncoding, Need, Release, Secret,
};
use fm_core::fileops::file_name;

use super::world::World;
use super::{HUGE_COUNT, time};

/// 示範用壓縮檔的密碼。
pub const DEMO_PASSWORD: &str = "1234";
/// 放示範壓縮檔的資料夾。
pub const DEMO_ARCHIVES: &str = r"D:\壓縮示範";

fn error(message: &str) -> FmError {
    FmError {
        kind: ErrorKind::Other,
        message: message.into(),
        code: None,
    }
}

pub(super) struct Pack {
    pub entries: Vec<ArchiveEntry>,
    pub password: bool,
    /// 檔名也加密：沒有密碼連清單都看不到。
    header_locked: bool,
    legacy: bool,
}

fn entry(index: usize, path: &str, size: Option<u64>) -> ArchiveEntry {
    ArchiveEntry {
        index: index as u32,
        path: path.trim_end_matches('/').to_owned(),
        folder: path.ends_with('/'),
        size,
        modified: Some(time(index as u64 + 3)),
        encrypted: false,
        problem: None,
    }
}

/// 同一串位元組用不同編碼讀出來的名字。
fn legacy_name(encoding: NameEncoding) -> &'static str {
    match encoding {
        NameEncoding::Auto | NameEncoding::Big5 => d("會議紀錄", "Meeting notes"),
        NameEncoding::Utf8 => "�|ij����",
        NameEncoding::Gbk => "穦某魁",
        NameEncoding::ShiftJis => "ｷｼﾄｳｬ",
        NameEncoding::Cp437 => "╖|─│",
    }
}

pub(super) fn open_pack(archive: &Path, encoding: NameEncoding) -> Result<Pack, FmError> {
    let name = zh(&file_name(archive));
    let has = |word: &str| name.contains(word);
    if has("壞掉") {
        return Err(error(d(
            "壓縮檔壞了或不是支援的格式，打不開。",
            "The archive is damaged or in an unsupported format and can't be opened.",
        )));
    }
    let listed: Vec<(String, Option<u64>)> = if has("空的") {
        Vec::new()
    } else if has("大量") {
        (0..HUGE_COUNT)
            .map(|n| {
                (
                    format!("{}-{n:06}.log", d("紀錄", "log")),
                    Some(512 + n as u64 % 4_096),
                )
            })
            .collect()
    } else if has("舊編碼") {
        let base = legacy_name(encoding);
        vec![
            (format!("{base}/"), None),
            (
                format!("{base}/{base}{}.txt", d("-一月", "-January")),
                Some(2_048),
            ),
            (format!("{base}.txt"), Some(512)),
        ]
    } else {
        let mut list = vec![
            (localized("相片/"), None),
            (localized("相片/海邊.jpg"), Some(2_480_113)),
            (localized("相片/山上.jpg"), Some(1_902_554)),
            (localized("相片/2026/"), None),
            (
                format!(
                    "{}{}",
                    localized("相片/2026/"),
                    d("夜景.png", "Night view.png")
                ),
                Some(3_102_007),
            ),
        ];
        if !has("單一") {
            list.push((d("說明.txt", "About.txt").to_owned(), Some(812)));
            list.push((d("行程.docx", "Itinerary.docx").to_owned(), Some(48_213)));
        }
        list
    };
    let password = has("加密");
    let mut entries: Vec<ArchiveEntry> = listed
        .iter()
        .enumerate()
        .map(|(index, (path, size))| {
            let mut found = entry(index, path, *size);
            found.encrypted = password && !found.folder;
            found
        })
        .collect();
    if has("部分") {
        let mut bad = entry(
            entries.len(),
            d("..\\壞東西.txt", "..\\Bad thing.txt"),
            Some(10),
        );
        bad.problem = Some(
            d(
                "名稱想跳出目的資料夾。",
                "The name tries to escape the destination folder.",
            )
            .to_owned(),
        );
        entries.push(bad);
    }
    Ok(Pack {
        entries,
        password,
        header_locked: password && name.to_lowercase().ends_with(".7z"),
        legacy: has("舊編碼"),
    })
}

/// 解開後太大、要先問的。
pub(super) fn too_large(archive: &Path) -> Option<Need> {
    zh(&file_name(archive))
        .contains("超大")
        .then_some(Need::HighRatio {
            unpacked: 48 << 30,
            packed: 4 << 20,
        })
}

fn reply<T: Send + 'static>(result: Result<T, FmError>) -> Reply<T> {
    let (sender, receiver) = async_channel::unbounded();
    let _ = sender.try_send(result);
    receiver
}

/// 假的 `Archives`。
pub struct DemoArchives {
    /// 假裝裝了 WinRAR。
    pub rar: bool,
}

impl Archives for DemoArchives {
    fn list(
        &self,
        archive: &Path,
        passwords: Vec<Secret>,
        encoding: NameEncoding,
        allow_large: bool,
    ) -> Reply<Listing> {
        let listing = open_pack(archive, encoding).map(|pack| {
            let password = passwords.iter().position(|p| p.expose() == DEMO_PASSWORD);
            let locked = pack.header_locked && password.is_none();
            // 跟引擎一樣：檔名看得到的不用密碼就能列；給了密碼才驗。
            let need = if password.is_none() && (locked || !passwords.is_empty()) {
                Some(Need::Password {
                    wrong: !passwords.is_empty(),
                })
            } else if allow_large {
                None
            } else {
                too_large(archive)
            };
            let format = match archive.extension().and_then(|e| e.to_str()) {
                Some("7z") => ArchiveFormat::SevenZ,
                Some("iso") => ArchiveFormat::Iso,
                _ => ArchiveFormat::Zip,
            };
            let entries = if locked { Vec::new() } else { pack.entries };
            Listing {
                stamp: None,
                password,
                format,
                encoding: match encoding {
                    NameEncoding::Auto if pack.legacy => NameEncoding::Big5,
                    NameEncoding::Auto => NameEncoding::Utf8,
                    chosen => chosen,
                },
                legacy_names: pack.legacy,
                total: entries.iter().filter_map(|e| e.size).sum(),
                entries,
                need,
            }
        });
        reply(listing)
    }

    fn rar_available(&self) -> bool {
        self.rar
    }
}

/// 假的 `Discs`：掛上去的光碟出現在「本機」。
pub struct DemoDiscs {
    pub(super) world: Arc<World>,
    /// 不開執行緒：退出的結果當下就排進通道（測試用）。
    pub(super) instant: bool,
}

impl Discs for DemoDiscs {
    fn mounted(&self, iso: &Path) -> Reply<Option<PathBuf>> {
        reply(Ok(self.world.mounted(iso)))
    }

    fn mount(&self, iso: &Path) -> Reply<PathBuf> {
        if zh(&file_name(iso)).contains("壞掉") {
            return reply(Err(error(d(
                "這個映像檔壞了或不是 ISO，掛不起來。",
                "This image is damaged or isn't an ISO and can't be mounted.",
            ))));
        }
        reply(Ok(self.world.mount(iso)))
    }

    fn eject(&self, target: &Path, release: Release) -> Reply<()> {
        let Some((iso, root)) = self.world.disc(target) else {
            return reply(Err(error(d(
                "這台光碟機裡沒有可以退出的東西。",
                "There is nothing to eject in this drive.",
            ))));
        };
        let left = release(&root);
        let (sender, receiver) = async_channel::unbounded();
        let world = self.world.clone();
        let finish = move || {
            let result = if zh(&file_name(&iso)).contains("使用中") {
                let drive = root.to_string_lossy();
                Err(error(&format!(
                    "{}{}",
                    drive.trim_end_matches('\\'),
                    d(
                        " 上還有檔案或視窗開著，先關掉再退出。沒有退出。",
                        " still has open files or windows. Close them, then eject. It wasn't ejected.",
                    )
                )))
            } else {
                world.unmount(&root);
                Ok(())
            };
            let _ = sender.try_send(result);
        };
        if self.instant {
            finish();
            return receiver;
        }
        // 跟真的引擎一樣：畫面回話之後才退（最多等 5 秒）。
        thread::spawn(move || {
            for _ in 0..100 {
                if !matches!(left.try_recv(), Err(async_channel::TryRecvError::Empty)) {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            finish();
        });
        receiver
    }
}
