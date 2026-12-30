//! 操作紀錄：`<設定資料夾>\journal\`，每個行程一個檔，一行一個 JSON。
//!
//! 活著的行程一直開著自己的檔且不讓別人開來寫，所以「開得起寫入」＝那個行程不在了
//! （不用比行程編號）。過期的紀錄和已核對身分的暫存項目在這裡清理。

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fm_core::api::{ErrorKind, FileId, FmError};
use fm_core::ops::Unfinished;
use serde_json::{Value, json};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
};

use super::identity;
use crate::error;

const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const EXTENSION: &str = "jsonl";
const SHARE_READ: u32 = 0x1;
const SHARE_READ_WRITE: u32 = 0x3;

pub(crate) type Planned = (PathBuf, Option<PathBuf>);

pub(crate) struct Temp {
    path: OsString,
    id: FileId,
    parent: FileId,
    folder: bool,
}

fn open_temp(path: &Path, delete: bool, follow: bool) -> io::Result<File> {
    let path = identity::verbatim(path).map_err(|error| io::Error::other(error.message))?;
    OpenOptions::new()
        .access_mode(0x80 | if delete { 0x10000 } else { 0 })
        .share_mode(SHARE_READ_WRITE)
        .custom_flags(
            0x0200_0000
                | if follow {
                    0
                } else {
                    identity::OPEN_REPARSE_POINT
                },
        )
        .open(path)
}

fn existing(file: io::Result<File>) -> io::Result<Option<File>> {
    match file {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

impl Temp {
    fn named(path: &Path, folder: bool) -> bool {
        let prefix = if folder {
            fm_archive::staging::PREFIX
        } else {
            fm_archive::compress::TEMP_PREFIX
        };
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(prefix))
    }

    fn record(path: &Path) -> io::Result<Self> {
        let no_id = || io::Error::other("無法確認暫存項目的檔案代號");
        let parent = path.parent().ok_or_else(no_id)?;
        let parent = identity::archive_id(&open_temp(parent, false, true)?).ok_or_else(no_id)?;
        let file = open_temp(path, false, false)?;
        let stamp =
            identity::stamp_handle(&file).map_err(|error| io::Error::other(error.message))?;
        let id = identity::archive_id(&file)
            .filter(|_| !stamp.link && Self::named(path, stamp.folder))
            .ok_or_else(no_id)?;
        Ok(Self {
            path: path.as_os_str().to_owned(),
            id,
            parent,
            folder: stamp.folder,
        })
    }

    /// 回錯誤表示這次沒清完，下次再試。改名、換掉的項目不動。
    pub(crate) fn clear(&self) -> io::Result<()> {
        match self.verified()? {
            Some(file) => self.remove(file),
            None => Ok(()),
        }
    }

    /// 開著核對過的那一個；不在了或已經不是它回 `None`。
    fn verified(&self) -> io::Result<Option<File>> {
        let path = Path::new(&self.path);
        if !Self::named(path, self.folder) {
            return Ok(None);
        }
        let Some(parent) = path.parent() else {
            return Ok(None);
        };
        let Some(parent) = existing(open_temp(parent, false, true))? else {
            return Ok(None);
        };
        if identity::archive_id(&parent) != Some(self.parent) {
            return Ok(None);
        }
        let Some(file) = existing(open_temp(path, true, false))? else {
            return Ok(None);
        };
        let stamp =
            identity::stamp_handle(&file).map_err(|error| io::Error::other(error.message))?;
        if identity::archive_id(&file) != Some(self.id) || stamp.folder != self.folder || stamp.link
        {
            return Ok(None);
        }
        Ok(Some(file))
    }

    /// 只刪 `file` 指到的那一個。資料夾裡面的東西照它現在的真正路徑刪，不照紀錄的路徑走：
    /// 路徑上層的連結之後可能被改指到別處。開著它的期間，這個路徑上的資料夾改不了名。
    fn remove(&self, file: File) -> io::Result<()> {
        if self.folder {
            let real = identity::final_of(&file)
                .ok_or_else(|| io::Error::other("查不到暫存資料夾的真正位置"))?;
            fm_archive::staging::clear_contents(&real)?;
        }
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: 兩個控制代碼仍開著，目標與紀錄一致。結構大小與資訊類別相符。
        unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileDispositionInfo,
                (&raw const disposition).cast(),
                size_of_val(&disposition) as u32,
            )
        }
        .map_err(io::Error::from)
    }
}

pub(crate) struct Journal {
    folder: PathBuf,
    file: Mutex<Option<(PathBuf, File)>>,
    next: AtomicU64,
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn failed(cause: &io::Error) -> FmError {
    error::new(
        ErrorKind::Other,
        format!("寫不進操作紀錄，所以不動手：{cause}"),
    )
}

impl Journal {
    pub(crate) fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            file: Mutex::new(None),
            next: AtomicU64::new(1),
        }
    }

    fn create(&self) -> io::Result<(PathBuf, File)> {
        fs::create_dir_all(&self.folder)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = self
            .folder
            .join(format!("{}-{stamp}.{EXTENSION}", std::process::id()));
        let file = OpenOptions::new()
            .append(true)
            .create_new(true)
            .share_mode(SHARE_READ)
            .open(&path)?;
        Ok((path, file))
    }

    /// 寫一行並確定到磁碟。
    fn write(&self, line: &Value) -> Result<(), FmError> {
        let mut slot = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(self.create().map_err(|e| failed(&e))?);
        }
        let Some((_, file)) = slot.as_mut() else {
            return Ok(());
        };
        file.write_all(format!("{line}\n").as_bytes())
            .and_then(|()| file.sync_data())
            .map_err(|e| failed(&e))
    }

    /// 動手前寫下要做什麼；回傳這件動作的編號。
    pub(crate) fn begin(&self, label: &str, items: &[Planned]) -> Result<u64, FmError> {
        let op = self.next.fetch_add(1, Ordering::Relaxed);
        let items: Vec<Value> = items
            .iter()
            .map(|(from, to)| json!([text(from), to.as_deref().map(text)]))
            .collect();
        self.write(&json!({
            "kind": "begin", "op": op, "time": seconds(SystemTime::now()),
            "label": label, "items": items,
        }))?;
        Ok(op)
    }

    /// 只為了登記暫存項目的一件：沒做完也不列給使用者看（原檔沒有動）。
    pub(crate) fn begin_quiet(&self, label: &str) -> Result<u64, FmError> {
        let op = self.next.fetch_add(1, Ordering::Relaxed);
        self.write(&json!({
            "kind": "begin", "op": op, "time": seconds(SystemTime::now()),
            "label": label, "items": [], "quiet": true,
        }))?;
        Ok(op)
    }

    /// 單一項目中途的重要狀況（例如舊檔現在在回收筒的哪裡）。
    pub(crate) fn note(&self, op: u64, index: usize, note: &str) -> Result<(), FmError> {
        self.write(&json!({"kind": "note", "op": op, "item": index, "note": note}))
    }

    /// 這件動作用的暫存檔或暫存資料夾。整個程式突然不見時，下次啟動照這筆清掉。
    pub(crate) fn temp(&self, op: u64, path: &Path) -> Result<Temp, FmError> {
        let temp = Temp::record(path).map_err(|e| failed(&e))?;
        self.write(&json!({"kind": "temp", "op": op, "path": temp.path, "id": temp.id, "parent": temp.parent, "folder": temp.folder}))?;
        Ok(temp)
    }

    pub(crate) fn item(&self, op: u64, index: usize, result: &str) -> Result<(), FmError> {
        self.write(&json!({"kind": "item", "op": op, "item": index, "result": result}))
    }

    pub(crate) fn end(&self, op: u64) -> Result<(), FmError> {
        self.write(&json!({"kind": "end", "op": op}))
    }

    fn files(&self) -> Result<Vec<PathBuf>, FmError> {
        let listing = match fs::read_dir(&self.folder) {
            Ok(listing) => listing,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(error::from_io(&e)),
        };
        Ok(listing
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|e| e == EXTENSION))
            .collect())
    }

    /// 那個行程已經不在、且沒有做完的動作。順手清掉過期的紀錄。
    pub(crate) fn unfinished(&self) -> Result<Vec<Unfinished>, FmError> {
        let mut found = Vec::new();
        for path in self.files()? {
            let Ok(mut log) = OpenOptions::new()
                .read(true)
                .append(true)
                .share_mode(SHARE_READ)
                .open(&path)
            else {
                continue;
            };
            let mut content = String::new();
            if log.read_to_string(&mut content).is_err() {
                continue;
            }
            let pending = clear_temps(&content);
            let open = open_operations(&path, &content, &pending);
            // 還有清不掉的暫存就留著紀錄，下次再試。
            if open.is_empty() && pending.is_empty() {
                drop(log);
                expire(&path);
            }
            found.extend(open);
        }
        found.sort_by_key(|u| u.started);
        Ok(found)
    }

    /// `id` 是 `unfinished` 給的「檔名#編號」。
    pub(crate) fn dismiss(&self, id: &str) -> Result<(), FmError> {
        let unknown = || error::new(ErrorKind::NotFound, "找不到這筆操作紀錄。");
        let (name, op) = id.rsplit_once('#').ok_or_else(unknown)?;
        let op: u64 = op.parse().map_err(|_| unknown())?;
        let path = self
            .files()?
            .into_iter()
            .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == name))
            .ok_or_else(unknown)?;
        let line = format!("\n{}\n", json!({"kind": "dismiss", "op": op}));
        OpenOptions::new()
            .append(true)
            .share_mode(SHARE_READ_WRITE)
            .open(&path)
            .and_then(|mut file| {
                file.write_all(line.as_bytes())
                    .and_then(|()| file.sync_data())
            })
            .map_err(|e| error::from_io(&e))
    }
}

/// 即使使用者已關閉通知，清不完的暫存還是要再試。
fn clear_temps(content: &str) -> BTreeMap<u64, Vec<String>> {
    let mut pending = BTreeMap::<u64, Vec<String>>::new();
    // 已經結案的：當時就清掉了，不再碰。
    let ended: HashSet<u64> = content
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|value| value["kind"] == "end")
        .filter_map(|value| value["op"].as_u64())
        .collect();
    // 倒著清：登記的檔案在它所在的資料夾之後寫下，要先清。
    for line in content.lines().rev() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value["kind"] != "temp" {
            continue;
        }
        let (Some(op), Ok(path), Ok(id), Ok(parent), Some(folder)) = (
            value["op"].as_u64(),
            serde_json::from_value::<OsString>(value["path"].clone()),
            serde_json::from_value::<FileId>(value["id"].clone()),
            serde_json::from_value::<FileId>(value["parent"].clone()),
            value["folder"].as_bool(),
        ) else {
            continue;
        };
        if ended.contains(&op) {
            continue;
        }
        let temp = Temp {
            path,
            id,
            parent,
            folder,
        };
        if temp.clear().is_err() {
            pending
                .entry(op)
                .or_default()
                .push(format!("暫存檔清不掉：{}", Path::new(&temp.path).display()));
        }
    }
    pending
}

/// 只刪自己資料夾裡、超過保留期限、已經沒有未完成動作的紀錄檔。
fn expire(path: &Path) {
    let old = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > KEEP);
    if old {
        let _ = fs::remove_file(path);
    }
}

/// 一個檔裡沒有 `end` 也沒被看過的動作，只列沒有結果的項目。
fn open_operations(
    path: &Path,
    content: &str,
    pending: &BTreeMap<u64, Vec<String>>,
) -> Vec<Unfinished> {
    let mut begun: BTreeMap<u64, Value> = BTreeMap::new();
    let mut finished: HashSet<(u64, u64)> = HashSet::new();
    // 每個項目最後一則說明。
    let mut notes: BTreeMap<(u64, u64), String> = BTreeMap::new();
    // 當掉時最後一行可能只寫了一半，讀不懂的行略過。
    for line in content.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(op) = value["op"].as_u64() else {
            continue;
        };
        match value["kind"].as_str() {
            Some("begin") if value["quiet"] != true => {
                begun.insert(op, value);
            }
            Some("item") => {
                finished.insert((op, value["item"].as_u64().unwrap_or(u64::MAX)));
            }
            Some("note") => {
                let item = value["item"].as_u64().unwrap_or(u64::MAX);
                let note = value["note"].as_str().unwrap_or("");
                notes.insert((op, item), note.to_string());
            }
            // 按過「知道了」的不再跳出來；清不掉的暫存 `clear_temps` 照樣每次再試。
            Some("end" | "dismiss") => {
                begun.remove(&op);
            }
            _ => {}
        }
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    begun
        .into_iter()
        .map(|(op, value)| Unfinished {
            id: format!("{name}#{op}"),
            started: UNIX_EPOCH + Duration::from_secs(value["time"].as_u64().unwrap_or(0)),
            label: value["label"].as_str().unwrap_or("").to_string(),
            items: value["items"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .filter(|(index, _)| !finished.contains(&(op, *index as u64)))
                .filter_map(|(_, item)| {
                    Some((
                        PathBuf::from(item[0].as_str()?),
                        item[1].as_str().map(PathBuf::from),
                    ))
                })
                .collect(),
            notes: notes
                .range((op, 0)..=(op, u64::MAX))
                .filter(|(key, _)| !finished.contains(key))
                .map(|(_, note)| note.clone())
                .chain(pending.get(&op).into_iter().flatten().cloned())
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_retries_locked_temps_and_keeps_replacements() {
        let root = std::env::temp_dir().join(fm_archive::staging::token());
        fs::create_dir(&root).unwrap();
        let log = root.join("journal");
        let temp = root.join(".fm-compress-locked.tmp");
        let moved = root.join("moved");
        fs::write(&temp, b"original").unwrap();
        let journal = Journal::new(log.clone());
        let op = journal.begin("test", &[]).unwrap();
        journal.temp(op, &temp).unwrap();
        drop(journal);
        let journal = Journal::new(log);
        let held = OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ)
            .open(&temp)
            .unwrap();
        let pending = journal.unfinished().unwrap();
        assert_eq!(pending.len(), 1);
        journal.dismiss(&pending[0].id).unwrap();
        assert!(journal.unfinished().unwrap().is_empty());
        assert!(temp.is_file());
        drop(held);
        assert!(journal.unfinished().unwrap().is_empty());
        assert!(!temp.exists(), "清得掉的那一次要清");
        // 換掉的項目不動。
        fs::write(&temp, b"original").unwrap();
        let writer = Journal::new(root.join("other-journal"));
        let op = writer.begin("test", &[]).unwrap();
        writer.temp(op, &temp).unwrap();
        drop(writer);
        fs::rename(&temp, &moved).unwrap();
        fs::write(&temp, b"replacement").unwrap();
        let found = Journal::new(root.join("other-journal"))
            .unfinished()
            .unwrap();
        assert!(found[0].notes.is_empty(), "{found:?}");
        assert_eq!(fs::read(&temp).unwrap(), b"replacement");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_temp_in_a_replaced_parent_is_left_alone() {
        let root = std::env::temp_dir().join(fm_archive::staging::token());
        let parent = root.join("out");
        let temp = parent.join(".fm-compress-output.tmp");
        fs::create_dir_all(&parent).unwrap();
        fs::write(&temp, b"original").unwrap();
        let record = Temp::record(&temp).unwrap();
        let moved = root.join("moved");
        fs::rename(&parent, &moved).unwrap();
        fs::create_dir(&parent).unwrap();
        fs::rename(moved.join(temp.file_name().unwrap()), &temp).unwrap();
        record.clear().unwrap();
        assert!(temp.is_file());
        fs::remove_dir_all(root).unwrap();
    }

    fn junction(at: &Path, to: &Path) {
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(at)
            .arg(to)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(made.success());
    }

    /// 上層是連結，核對完之後被改指到別處：刪的仍是核對過的那一個。
    #[test]
    fn a_retargeted_parent_link_never_redirects_the_delete() {
        let root = std::env::temp_dir().join(fm_archive::staging::token());
        let name = fm_archive::staging::folder_name("junction");
        let (real, other) = (root.join("real"), root.join("other"));
        for base in [&real, &other] {
            fs::create_dir_all(base.join(&name)).unwrap();
            fs::write(base.join(&name).join("keep.txt"), b"data").unwrap();
        }
        let link = root.join("link");
        junction(&link, &real);
        let record = Temp::record(&link.join(&name)).unwrap();
        let held = record.verified().unwrap().unwrap();
        fs::remove_dir(&link).unwrap();
        junction(&link, &other);
        record.remove(held).unwrap();
        assert!(other.join(&name).join("keep.txt").is_file());
        assert!(!real.join(&name).exists());
        fs::remove_dir(&link).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    /// 暫存資料夾本身被換成連結：連結指到的地方一個都不動。
    #[test]
    fn a_staging_folder_replaced_by_a_link_is_left_alone() {
        let root = std::env::temp_dir().join(fm_archive::staging::token());
        let temp = root.join(fm_archive::staging::folder_name("swapped"));
        let other = root.join("other");
        fs::create_dir_all(&temp).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(other.join("keep.txt"), b"data").unwrap();
        let record = Temp::record(&temp).unwrap();
        fs::rename(&temp, root.join("moved")).unwrap();
        junction(&temp, &other);
        record.clear().unwrap();
        assert!(other.join("keep.txt").is_file());
        fs::remove_dir(&temp).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    /// 壓縮失敗後暫存夾裡除了登記的輸出檔還有別的殘檔：整個清掉，不列為未完成的暫存。
    #[test]
    fn leftovers_next_to_the_recorded_output_are_cleared() {
        let root = std::env::temp_dir().join(fm_archive::staging::token());
        let temp = root.join(fm_archive::staging::folder_name("leftovers"));
        fs::create_dir_all(temp.join("sub")).unwrap();
        let output = temp.join(".fm-compress-output.tmp");
        for file in [&output, &temp.join("rar0001.tmp"), &temp.join("sub/x")] {
            fs::write(file, b"x").unwrap();
        }
        // 裡面的連結只拿掉連結本身。
        let outside = root.join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep.txt"), b"data").unwrap();
        junction(&temp.join("sub").join("link"), &outside);
        let journal = Journal::new(root.join("journal"));
        let op = journal.begin("test", &[]).unwrap();
        journal.temp(op, &temp).unwrap();
        journal.temp(op, &output).unwrap();
        drop(journal);
        let found = Journal::new(root.join("journal")).unfinished().unwrap();
        assert!(!temp.exists(), "{found:?}");
        assert!(found[0].notes.is_empty(), "{found:?}");
        assert!(outside.join("keep.txt").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_finished_operation_is_never_listed_again() {
        let root = std::env::temp_dir().join(fm_archive::staging::token());
        fs::create_dir(&root).unwrap();
        let temp = root.join(".fm-compress-held.tmp");
        fs::write(&temp, b"x").unwrap();
        let journal = Journal::new(root.join("journal"));
        let op = journal.begin("test", &[]).unwrap();
        journal.temp(op, &temp).unwrap();
        journal.end(op).unwrap();
        drop(journal);
        let held = OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ)
            .open(&temp)
            .unwrap();
        let found = Journal::new(root.join("journal")).unfinished().unwrap();
        assert!(found.is_empty(), "{found:?}");
        drop(held);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_operations_without_an_end_are_listed() {
        let content = concat!(
            r#"{"kind":"begin","op":1,"time":5,"label":"a","items":[["x","y"],["z",null]]}"#,
            "\n",
            r#"{"kind":"item","op":1,"item":0,"result":"done"}"#,
            "\n",
            r#"{"kind":"begin","op":2,"time":6,"label":"b","items":[]}"#,
            "\n",
            r#"{"kind":"end","op":2}"#,
            "\n",
            r#"{"kind":"ite"#,
        );
        let open = open_operations(Path::new("j.jsonl"), content, &BTreeMap::new());
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].id, "j.jsonl#1");
        assert_eq!(open[0].items, vec![(PathBuf::from("z"), None)]);
        let dismissed = format!("{content}\n{}", r#"{"kind":"dismiss","op":1}"#);
        assert!(open_operations(Path::new("j.jsonl"), &dismissed, &BTreeMap::new()).is_empty());
    }

    #[test]
    fn notes_of_items_without_a_result_are_kept() {
        let content = concat!(
            r#"{"kind":"begin","op":1,"time":5,"label":"a","items":[["x","y"],["z","w"]]}"#,
            "\n",
            r#"{"kind":"note","op":1,"item":0,"note":"done with this one"}"#,
            "\n",
            r#"{"kind":"item","op":1,"item":0,"result":"done"}"#,
            "\n",
            r#"{"kind":"note","op":1,"item":1,"note":"about to"}"#,
            "\n",
            r#"{"kind":"note","op":1,"item":1,"note":"old one is in the bin"}"#,
        );
        let open = open_operations(Path::new("j.jsonl"), content, &BTreeMap::new());
        assert_eq!(open[0].notes, ["old one is in the bin"]);
    }
}
