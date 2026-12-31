//! 一般檔案複製到沒有同名的地方：直接叫 `CopyFile2`。
//!
//! `IFileOperation` 一次只交一項，每一項的啟動成本比複製小檔本身大得多。
//! `CopyFile2` 也是 Windows 自己的複製函式，一定帶 `COPY_FILE_FAIL_IF_EXISTS`，不會覆蓋。
//! 做不成（取消除外）回 `None`，呼叫端照舊交給 `IFileOperation`。
//!
//! 同磁碟搬移同理：`renamable` 的項目直接改名（`act` 裡做）。

use std::ffi::c_void;
use std::fs;
use std::os::windows::fs::MetadataExt as _;
use std::path::Path;
use std::sync::atomic::Ordering;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
use windows::Win32::Security::{ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
use windows::Win32::Storage::FileSystem::{
    COPY_FILE_FAIL_IF_EXISTS, COPYFILE2_CALLBACK_CHUNK_FINISHED, COPYFILE2_CALLBACK_STREAM_STARTED,
    COPYFILE2_EXTENDED_PARAMETERS, COPYFILE2_MESSAGE, COPYFILE2_MESSAGE_ACTION,
    COPYFILE2_PROGRESS_CANCEL, COPYFILE2_PROGRESS_CONTINUE, CopyFile2, FILE_ATTRIBUTE_ENCRYPTED,
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT,
};
use windows::core::{HRESULT, PCWSTR};

use super::shell::{Control, Report};
use super::{check, identity};
use crate::path::wide;

/// 這個來源能不能走這條路。資料夾、連結、雲端未下載、加密、捷徑都不走。
pub(super) fn eligible(source: &Path) -> bool {
    !shortcut(source) && ordinary(source).is_some_and(|m| m.is_file())
}

/// 同一個磁碟區的搬移能不能直接改名：結果要跟交給 Windows 完全一樣。
/// 改名不會重算繼承來的權限（Windows 搬移會），所以只在兩邊資料夾權限相同時做。
pub(super) fn renamable(source: &Path, into: &Path) -> bool {
    let Some(from) = source.parent() else {
        return false;
    };
    let special = |folder: &Path| ordinary(folder).is_none_or(|m| !m.is_dir());
    // 只有一般檔案；資料夾交給 Windows（整棵樹的繼承權限由它重算）。
    eligible(source)
        && !check::is_network(from)
        && !check::is_network(into)
        && !special(into)
        && permissions(from).is_some_and(|p| permissions(into).is_some_and(|q| p == q))
}

fn shortcut(source: &Path) -> bool {
    source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"))
}

/// 不是連結、雲端未下載、加密的東西。
fn ordinary(path: &Path) -> Option<fs::Metadata> {
    let special = FILE_ATTRIBUTE_ENCRYPTED
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_REPARSE_POINT;
    identity::verbatim(path)
        .ok()
        .and_then(|real| fs::symlink_metadata(real).ok())
        .filter(|m| m.file_attributes() & special.0 == 0)
}

/// 存取權限清單（DACL）的原始內容。
fn permissions(folder: &Path) -> Option<Vec<u8>> {
    let name = wide(identity::verbatim(folder).ok()?);
    let mut list: *mut ACL = std::ptr::null_mut();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: 名稱以 0 結尾；只要 DACL，兩個輸出指標有效。
    let status = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(name.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut list),
            None,
            &mut descriptor,
        )
    };
    if status.is_err() {
        return None;
    }
    // SAFETY: 成功時 `list`（可能是空指標）指在 `descriptor` 裡，長度是 `AclSize`。
    let bytes = (!list.is_null()).then(|| unsafe {
        std::slice::from_raw_parts(list.cast::<u8>(), usize::from((*list).AclSize)).to_vec()
    });
    // SAFETY: `descriptor` 由 Windows 配置，只釋放一次。
    unsafe { LocalFree(Some(HLOCAL(descriptor.0))) };
    bytes
}

struct Watch<'a> {
    control: &'a dyn Control,
    /// Windows 開出了目的檔。
    made: bool,
}

unsafe extern "system" fn watch(
    message: *const COPYFILE2_MESSAGE,
    context: *const c_void,
) -> COPYFILE2_MESSAGE_ACTION {
    // SAFETY: context 是 `copy` 傳進來的 `Watch`，只在 CopyFile2 執行期間、同一條執行緒用。
    let watch = unsafe { &mut *context.cast_mut().cast::<Watch>() };
    // SAFETY: message 由 CopyFile2 提供；union 的欄位依 Type 讀。
    let message = unsafe { &*message };
    if message.Type == COPYFILE2_CALLBACK_STREAM_STARTED {
        watch.made = true;
    } else if message.Type == COPYFILE2_CALLBACK_CHUNK_FINISHED {
        // SAFETY: 同上。
        let chunk = unsafe { message.Info.ChunkFinished };
        watch
            .control
            .progress(chunk.uliTotalBytesTransferred, chunk.uliTotalFileSize);
    }
    if watch.control.cancelled().load(Ordering::Acquire) {
        COPYFILE2_PROGRESS_CANCEL
    } else {
        COPYFILE2_PROGRESS_CONTINUE
    }
}

/// 兩個路徑都要是一般寫法且不超過傳統上限。`None`＝沒做成也沒留下東西，照舊方式再做。
pub(super) fn copy(source: &Path, target: &Path, control: &dyn Control) -> Option<Report> {
    let from = wide(identity::verbatim(source).ok()?);
    let to = wide(identity::verbatim(target).ok()?);
    let mut state = Watch {
        control,
        made: false,
    };
    let parameters = COPYFILE2_EXTENDED_PARAMETERS {
        dwSize: size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
        dwCopyFlags: COPY_FILE_FAIL_IF_EXISTS,
        pProgressRoutine: Some(watch),
        pvCallbackContext: (&raw mut state).cast(),
        ..Default::default()
    };
    control.current(source);
    // `current` 在暫停中會停著；按取消解除等待後不抄。
    if control.cancelled().load(Ordering::Acquire) {
        return Some(Report {
            cancelled: true,
            ..Report::default()
        });
    }
    // SAFETY: 兩個字串以 0 結尾；parameters 與 state 活到呼叫返回。
    let result = unsafe {
        CopyFile2(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            Some(&parameters),
        )
    };
    let Err(error) = result else {
        return Some(Report {
            new: Some(target.to_path_buf()),
            ..Report::default()
        });
    };
    let taken = [ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS]
        .iter()
        .any(|code| error.code() == HRESULT::from_win32(code.0));
    // 失敗或取消時 Windows 自己會刪掉寫到一半的目的檔（不是它建的不動）。這裡只確認：
    // 這次建過、卻還在（或問不到，例如網路斷了），就照實回報，不再做第二份。
    if !taken && state.made && !matches!(identity::exists(target), Ok(false)) {
        return Some(Report {
            error: Some(error.code()),
            ..Report::default()
        });
    }
    control.cancelled().load(Ordering::Acquire).then(|| Report {
        cancelled: true,
        ..Report::default()
    })
}

/// 舊做法（`IFileOperation`）與新做法（`CopyFile2`）逐項對照：同一個來源各做一次，比結果。
/// 只動 `target\testdata` 底下自己建的東西。
#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::os::windows::ffi::OsStringExt as _;
    use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows::Win32::Storage::FileSystem::{
        FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard,
        WIN32_FIND_STREAM_DATA,
    };
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::core::PCWSTR;

    use super::super::shell::{self, Control, Report, Verb};
    use super::{copy, eligible, renamable};
    use crate::path::wide;

    #[derive(Default)]
    struct Plain {
        cancel: AtomicBool,
        /// 抄到一半回報進度時取消。
        stop_at_progress: bool,
        /// 在 `current`（暫停中就停在這裡）裡取消。
        stop_at_current: bool,
        reports: Cell<u32>,
        last: Cell<(u64, u64)>,
    }

    impl Control for Plain {
        fn cancelled(&self) -> &AtomicBool {
            &self.cancel
        }
        fn progress(&self, bytes: u64, total: u64) {
            self.reports.set(self.reports.get() + 1);
            self.last.set((bytes, total));
            if self.stop_at_progress && bytes > 0 && bytes < total {
                self.cancel.store(true, Ordering::Release);
            }
        }
        fn current(&self, _: &Path) {
            if self.stop_at_current {
                self.cancel.store(true, Ordering::Release);
            }
        }
    }

    #[test]
    fn cancelling_while_paused_before_an_item_leaves_it_alone() {
        let sandbox = Sandbox::new("paused-cancel");
        let source = sandbox.folder("from").join("a.txt");
        fs::write(&source, b"a").unwrap();
        for (folder, quick) in [("old", false), ("new", true)] {
            let into = sandbox.folder(folder);
            let control = Rc::new(Plain {
                stop_at_current: true,
                ..Plain::default()
            });
            let report = if quick {
                new(&source, &into, &control).unwrap()
            } else {
                old(&source, &into, control)
            };
            assert!(report.cancelled, "{folder}");
            assert!(!into.join("a.txt").exists(), "{folder}");
        }
    }

    /// 搬過去以後的樣子：自己與裡面每一層。連結不往裡走。
    fn snapshot(root: &Path, at: &Path, seen: &mut Vec<String>) {
        let meta = fs::symlink_metadata(at).unwrap();
        let reparse = meta.file_attributes() & 0x400 != 0;
        let file = meta.is_file() && !reparse;
        let streams = if reparse { Vec::new() } else { streams(at) };
        let contents: Vec<Vec<u8>> = streams
            .iter()
            .map(|(name, _)| {
                let name = name.trim_end_matches(":$DATA").trim_end_matches(':');
                let colon = if name.is_empty() { "" } else { ":" };
                fs::read(format!("{}{colon}{name}", at.display())).unwrap_or_default()
            })
            .collect();
        seen.push(format!(
            "{} attr {:#x} mtime {} ctime {} file {file} streams {streams:?} {contents:?} {}",
            at.strip_prefix(root).unwrap().display(),
            meta.file_attributes(),
            // 連結是當場建的，兩份時間本來就差一點。
            if reparse { 0 } else { meta.last_write_time() },
            if reparse { 0 } else { meta.creation_time() },
            acl(at),
        ));
        if meta.is_dir() && !reparse {
            let mut inside: Vec<PathBuf> = fs::read_dir(at)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            inside.sort();
            for path in inside {
                snapshot(root, &path, seen);
            }
        }
    }

    /// 建立與修改時間都調成固定的舊時間，兩份才能直接比。
    fn aged(path: &Path) {
        use std::os::windows::fs::FileTimesExt as _;
        const WRITE_ATTRIBUTES: u32 = 0x100;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let then = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        fs::File::options()
            .access_mode(WRITE_ATTRIBUTES)
            .custom_flags(BACKUP_SEMANTICS)
            .open(path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(then).set_created(then))
            .unwrap();
    }

    fn samples(dir: &Path) -> Vec<PathBuf> {
        let file = |name: &str, content: &[u8]| {
            let path = dir.join(name);
            fs::write(&path, content).unwrap();
            path
        };
        let at = |path: &Path| path.display().to_string();
        let plain = file("一般.txt", b"plain");
        let empty = file("empty.bin", b"");
        let marked = file("marked.exe", b"MZ");
        fs::write(
            format!("{}:Zone.Identifier", at(&marked)),
            "[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .unwrap();
        fs::write(format!("{}:note", at(&marked)), "其他資料流").unwrap();
        let locked = file("readonly.txt", b"r");
        let hidden = file("hidden.txt", b"h");
        let own = file("explicit.txt", b"e");
        run("icacls", &[&at(&own), "/grant", "*S-1-5-32-545:W"]);
        let protected = file("protected.txt", b"p");
        run("icacls", &[&at(&protected), "/inheritance:d"]);

        let folder = dir.join("資料夾");
        let deep = folder.join("deep");
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir(folder.join("空的")).unwrap();
        fs::write(deep.join("in.txt"), b"in").unwrap();
        fs::write(format!("{}:note", at(&deep.join("in.txt"))), "x").unwrap();
        fs::write(folder.join("ro.txt"), b"ro").unwrap();
        fs::write(folder.join("short.lnk"), b"not really").unwrap();
        run("icacls", &[&at(&deep), "/grant", "*S-1-5-32-545:(OI)(CI)W"]);
        let outside = dir.parent().unwrap().join("outside");
        fs::create_dir_all(&outside).unwrap();
        run(
            "cmd",
            &[
                "/c",
                "mklink",
                "/J",
                &at(&folder.join("junction")),
                &at(&outside),
            ],
        );

        for path in [&plain, &empty, &marked, &locked, &hidden, &own, &protected] {
            aged(path);
        }
        for path in [
            deep.join("in.txt"),
            folder.join("ro.txt"),
            folder.join("short.lnk"),
        ] {
            aged(&path);
        }
        for path in [folder.join("空的"), deep, folder.clone()] {
            aged(&path);
        }
        run("attrib", &["+r", &at(&locked)]);
        run("attrib", &["+r", &at(&folder.join("ro.txt"))]);
        run("attrib", &["+h", "+s", &at(&hidden)]);
        vec![plain, empty, marked, locked, hidden, own, protected, folder]
    }

    fn known(path: &Path) -> super::super::step::Known {
        super::super::step::Known {
            path: path.to_path_buf(),
            stamp: super::super::identity::stamp(path).unwrap(),
        }
    }

    /// 同磁碟搬移直接改名，跟交給 `IFileOperation` 搬，結果逐項一樣。
    #[test]
    fn renaming_leaves_the_same_thing_as_a_shell_move() {
        let sandbox = Sandbox::new("move");
        let [old_from, new_from, old_into, new_into] =
            ["old-from", "new-from", "old-into", "new-into"].map(|n| sandbox.folder(n));
        let mut wrong = Vec::new();
        for (a, b) in samples(&old_from).into_iter().zip(samples(&new_from)) {
            let name = a.file_name().unwrap().to_owned();
            // 資料夾不直接改名。
            if fs::symlink_metadata(&b).unwrap().is_dir() {
                assert!(!renamable(&b, &new_into), "{}", b.display());
                continue;
            }
            assert!(renamable(&b, &new_into), "{}", b.display());
            let verb = Verb::Move {
                into: &old_into,
                name: &name,
            };
            let report = shell::perform(verb, &a, Rc::new(Plain::default()), &|| Ok(())).unwrap();
            assert!(report.new.is_some() && !a.exists(), "{report:?}");
            super::super::act::rename_no_replace(&known(&b), &new_into.join(&name)).unwrap();
            let (mut before, mut after) = (Vec::new(), Vec::new());
            snapshot(&old_into, &old_into.join(&name), &mut before);
            snapshot(&new_into, &new_into.join(&name), &mut after);
            if before != after {
                wrong.push(format!("舊 {before:#?}\n新 {after:#?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// 改名結果會跟 Windows 搬移不一樣的，不走這條路。
    #[test]
    fn moves_that_a_rename_would_get_wrong_are_left_to_windows() {
        let sandbox = Sandbox::new("move-not");
        let [from, same, other] = ["from", "same", "other"].map(|n| sandbox.folder(n));
        run(
            "icacls",
            &[&other.display().to_string(), "/grant", "*S-1-1-0:(OI)(CI)R"],
        );
        let file = from.join("a.txt");
        fs::write(&file, b"a").unwrap();
        assert!(renamable(&file, &same));
        let folder = from.join("folder");
        fs::create_dir(&folder).unwrap();
        assert!(!renamable(&folder, &same), "資料夾");
        assert!(!renamable(&file, &other), "繼承的權限不一樣");
        for name in ["a.lnk", "a.URL"] {
            fs::write(from.join(name), b"a").unwrap();
            assert!(!renamable(&from.join(name), &same), "{name}");
        }
        let junction = from.join("junction");
        run(
            "cmd",
            &[
                "/c",
                "mklink",
                "/J",
                &junction.display().to_string(),
                &same.display().to_string(),
            ],
        );
        assert!(!renamable(&junction, &same), "連結");
        let offline = from.join("offline.txt");
        fs::write(&offline, b"o").unwrap();
        run("attrib", &["+o", &offline.display().to_string()]);
        assert!(!renamable(&offline, &same), "雲端未下載");
        let share = format!(
            r"\\localhost\{}",
            same.display().to_string().replacen(':', "$", 1)
        );
        assert!(!renamable(&file, Path::new(&share)), "網路位置");
    }

    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new(name: &str) -> Self {
            // SAFETY: 每個測試自己一條執行緒；IFileOperation 要 STA。
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .nth(2)
                .unwrap()
                .join("target")
                .join("testdata")
                .join(format!("quick-{name}-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn folder(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(&path).unwrap();
            path
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let all = format!("{}\\*", self.0.display());
            run("attrib", &["-r", "-h", "-s", &all, "/s"]);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn run(program: &str, args: &[&str]) {
        Command::new(program).args(args).output().unwrap();
    }

    fn old(source: &Path, into: &Path, control: Rc<Plain>) -> Report {
        let name = source.file_name().unwrap();
        shell::perform(Verb::Copy { into, name }, source, control, &|| Ok(())).unwrap()
    }

    fn new(source: &Path, into: &Path, control: &Plain) -> Option<Report> {
        assert!(eligible(source), "{}", source.display());
        copy(source, &into.join(source.file_name().unwrap()), control)
    }

    fn streams(path: &Path) -> Vec<(String, i64)> {
        let name = wide(path);
        let mut data = WIN32_FIND_STREAM_DATA::default();
        let mut found = Vec::new();
        // SAFETY: 名稱以 0 結尾；data 是對應 FindStreamInfoStandard 的結構。
        let Ok(search) = (unsafe {
            FindFirstStreamW(
                PCWSTR(name.as_ptr()),
                FindStreamInfoStandard,
                (&raw mut data).cast(),
                None,
            )
        }) else {
            return found;
        };
        loop {
            let end = data.cStreamName.iter().position(|&c| c == 0).unwrap_or(0);
            let text = std::ffi::OsString::from_wide(&data.cStreamName[..end]);
            found.push((text.to_string_lossy().into_owned(), data.StreamSize));
            // SAFETY: search 有效，data 同上。
            if unsafe { FindNextStreamW(search, (&raw mut data).cast()) }.is_err() {
                break;
            }
        }
        // SAFETY: search 只關一次。
        let _ = unsafe { FindClose(search) };
        found.sort();
        found
    }

    /// 管理共用的寫法換回本機寫法（同一個檔）。
    fn local(path: &Path) -> PathBuf {
        let text = path.display().to_string();
        match text.strip_prefix(r"\\localhost\") {
            Some(rest) => PathBuf::from(rest.replacen('$', ":", 1)),
            None => path.to_path_buf(),
        }
    }

    /// 權限（SDDL）。主控台輸出的檔名會亂碼，改用 /save（UTF-16）只取那一行。
    fn acl(path: &Path) -> String {
        let local = local(path);
        let saved = local.with_extension("acl-tmp");
        run(
            "icacls",
            &[
                &local.display().to_string(),
                "/save",
                &saved.display().to_string(),
            ],
        );
        let units: Vec<u16> = fs::read(&saved)
            .unwrap_or_default()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let _ = fs::remove_file(&saved);
        let line = String::from_utf16_lossy(&units)
            .lines()
            .find(|l| l.starts_with("D:"))
            .unwrap_or_default()
            .to_string();
        assert!(!line.is_empty(), "icacls 沒有輸出");
        line
    }

    #[derive(Debug, PartialEq)]
    struct Facts {
        bytes: Vec<u8>,
        attributes: u32,
        modified_as_source: bool,
        created_as_source: bool,
        created_is_new: bool,
        streams: Vec<(String, i64)>,
        contents_of_streams: Vec<Vec<u8>>,
        acl: String,
    }

    fn facts(source: &Path, made: &Path, since: u64) -> Facts {
        let (from, to) = (fs::metadata(source).unwrap(), fs::metadata(made).unwrap());
        let streams = streams(made);
        let contents_of_streams = streams
            .iter()
            .map(|(name, _)| {
                let name = name.trim_end_matches(":$DATA").trim_end_matches(':');
                let colon = if name.is_empty() { "" } else { ":" };
                fs::read(format!("{}{colon}{name}", made.display())).unwrap_or_default()
            })
            .collect();
        Facts {
            bytes: fs::read(made).unwrap(),
            attributes: to.file_attributes(),
            modified_as_source: to.last_write_time() == from.last_write_time(),
            created_as_source: to.creation_time() == from.creation_time(),
            created_is_new: to.creation_time() >= since,
            streams,
            contents_of_streams,
            acl: acl(made),
        }
    }

    fn now() -> u64 {
        const UNIX_TICKS: u64 = 116_444_736_000_000_000;
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        // 檔案時間的粗細大約 16 ms，留一點餘裕。
        UNIX_TICKS + since.as_nanos() as u64 / 100 - 1_000_000
    }

    /// 各做一次，回傳不一樣的地方。
    fn differs(source: &Path, old_into: &Path, new_into: &Path) -> Option<String> {
        let since = now();
        let before = old(source, old_into, Rc::new(Plain::default()));
        let after = new(source, new_into, &Plain::default());
        let name = source.file_name().unwrap();
        let label = name.to_string_lossy().into_owned();
        let Some(after) = after else {
            return Some(format!("{label}: 新做法交回舊做法（舊做法 {before:?}）"));
        };
        if before.new.is_some() != after.new.is_some() {
            return Some(format!("{label}: 舊 {before:?} 新 {after:?}"));
        }
        before.new.as_ref()?;
        let a = facts(source, &old_into.join(name), since);
        let b = facts(source, &new_into.join(name), since);
        (a != b).then(|| {
            let short = |f: &Facts| {
                format!(
                    "len {} attr {:#x} mod=src {} cre=src {} cre新 {} streams {:?} {}",
                    f.bytes.len(),
                    f.attributes,
                    f.modified_as_source,
                    f.created_as_source,
                    f.created_is_new,
                    f.streams,
                    f.acl
                )
            };
            format!("{label}:\n 舊 {}\n 新 {}", short(&a), short(&b))
        })
    }

    fn old_file(path: &Path, content: &[u8]) {
        fs::write(path, content).unwrap();
        // 修改時間往回調，才分得出有沒有照抄。
        let file = fs::File::options().write(true).open(path).unwrap();
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(86_400 * 40);
        file.set_times(fs::FileTimes::new().set_modified(then))
            .unwrap();
    }

    fn sources(dir: &Path) -> Vec<PathBuf> {
        let mut made = Vec::new();
        let mut add = |name: &str, content: &[u8]| {
            let path = dir.join(name);
            old_file(&path, content);
            made.push(path.clone());
            path
        };
        add("plain.bin", &vec![7u8; 4096]);
        add("empty.txt", b"");
        add("中文 檔名 😀.txt", "你好".as_bytes());
        add("big.bin", &vec![3u8; 9 << 20]);
        let set = |path: &Path, flag: &str| run("attrib", &[flag, &path.display().to_string()]);
        set(&add("readonly.txt", b"ro"), "+r");
        set(&add("hidden.txt", b"hidden"), "+h");
        set(&add("system.txt", b"system"), "+s");
        set(&add("noarchive.txt", b"x"), "-a");
        set(&add("notindexed.txt", b"t"), "+i");
        let marked = add("downloaded.txt", b"from net");
        fs::write(
            format!("{}:Zone.Identifier", marked.display()),
            "[ZoneTransfer]\r\nZoneId=3\r\n",
        )
        .unwrap();
        fs::write(format!("{}:extra", marked.display()), "more").unwrap();
        let compressed = add("compressed.txt", &vec![b'a'; 100_000]);
        run("compact", &["/c", &compressed.display().to_string()]);
        let explicit = add("explicit-acl.txt", b"acl");
        run(
            "icacls",
            &[&explicit.display().to_string(), "/grant", "*S-1-1-0:(R)"],
        );
        // 接近傳統上限的長檔名：來源與目的都要在 259 以內。
        // 多扣 12：UNC 寫法（\\localhost\D$）比磁碟機代號長。
        let used = dir.as_os_str().to_string_lossy().encode_utf16().count() + 1 + 12;
        let long = format!("{}.txt", "長".repeat(250usize.saturating_sub(used + 4)));
        add(&long, b"long");
        made
    }

    fn reset(dir: &Path) {
        let all = format!("{}\\*", dir.display());
        run("attrib", &["-r", "-h", "-s", &all]);
        fs::remove_dir_all(dir).unwrap();
        fs::create_dir_all(dir).unwrap();
    }

    #[test]
    fn same_result_as_the_old_way() {
        let sandbox = Sandbox::new("same");
        let from = sandbox.folder("s");
        let mut found = Vec::new();
        for (old_name, new_name, prepare) in [
            ("o", "n", None),
            ("oc", "nc", Some("compact")),
            ("oi", "ni", Some("inherit")),
        ] {
            let (a, b) = (sandbox.folder(old_name), sandbox.folder(new_name));
            for dir in [&a, &b] {
                let text = dir.display().to_string();
                match prepare {
                    Some("compact") => run("compact", &["/c", &text]),
                    Some("inherit") => run("icacls", &[&text, "/grant", "*S-1-1-0:(OI)(CI)(R)"]),
                    _ => {}
                }
            }
            for source in sources(&from) {
                if let Some(text) = differs(&source, &a, &b) {
                    found.push(format!("[{new_name}] {text}"));
                }
            }
            reset(&from);
        }
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    /// 網路路徑（本機的管理共用）。開不了就略過。
    #[test]
    fn same_result_over_unc() {
        let sandbox = Sandbox::new("unc");
        let from = sandbox.folder("s");
        let unc = |path: &Path| {
            let text = path.display().to_string();
            let (drive, rest) = text.split_at(2);
            PathBuf::from(format!(r"\\localhost\{}${rest}", &drive[..1]))
        };
        if fs::metadata(unc(&from)).is_err() {
            eprintln!("略過：開不了管理共用");
            return;
        }
        let mut found = Vec::new();
        for (old_name, new_name, up) in [("uo", "un", true), ("do", "dn", false)] {
            let (a, b) = (sandbox.folder(old_name), sandbox.folder(new_name));
            for source in sources(&from) {
                let got = if up {
                    differs(&source, &unc(&a), &unc(&b))
                } else {
                    differs(&unc(&source), &a, &b)
                };
                if let Some(text) = got {
                    found.push(format!("[{new_name}] {text}"));
                }
            }
            reset(&from);
        }
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    #[test]
    fn cancel_midway_leaves_nothing() {
        let sandbox = Sandbox::new("cancel");
        let source = sandbox.0.join("large.bin");
        fs::write(&source, vec![1u8; 64 << 20]).unwrap();
        let (a, b) = (sandbox.folder("o"), sandbox.folder("n"));
        let stopping = || Plain {
            stop_at_progress: true,
            ..Plain::default()
        };
        let before = old(&source, &a, Rc::new(stopping()));
        let after = new(&source, &b, &stopping()).expect("取消不可以改走舊做法");
        assert!(before.cancelled && before.new.is_none(), "{before:?}");
        assert!(after.cancelled && after.new.is_none(), "{after:?}");
        assert!(!a.join("large.bin").exists() && !b.join("large.bin").exists());
        assert!(source.exists());
    }

    #[test]
    fn progress_reaches_the_size() {
        let sandbox = Sandbox::new("progress");
        let source = sandbox.0.join("large.bin");
        fs::write(&source, vec![1u8; 20 << 20]).unwrap();
        let into = sandbox.folder("n");
        let control = Plain::default();
        assert!(new(&source, &into, &control).unwrap().new.is_some());
        assert!(control.reports.get() >= 1);
        assert_eq!(control.last.get(), (20 << 20, 20 << 20));
    }

    #[test]
    fn locked_source_and_taken_name_go_back_to_the_old_way() {
        let sandbox = Sandbox::new("locked");
        let source = sandbox.0.join("locked.txt");
        fs::write(&source, "locked").unwrap();
        let into = sandbox.folder("n");
        let target = into.join("locked.txt");
        {
            let _held = fs::File::options()
                .read(true)
                .share_mode(0)
                .open(&source)
                .unwrap();
            assert!(copy(&source, &target, &Plain::default()).is_none());
            assert!(!target.exists(), "不可以留下半個檔");
        }
        // 目的地冒出同名的：不覆蓋、不刪它，交回舊做法（它會改名）。
        fs::write(&target, "someone else").unwrap();
        assert!(copy(&source, &target, &Plain::default()).is_none());
        assert_eq!(fs::read_to_string(&target).unwrap(), "someone else");
    }
}
