//! 自訂右鍵指令：使用者自己的程式或腳本。參數一個一個交給它，檔名永遠只是參數的內容。
//!
//! 接受 `.exe`、`.com`、`.bat`、`.cmd`、`.ps1`；各自怎麼啟動在 `fm-win`。
//! AI 介面看不到這裡的東西。

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 參數裡代表「選到的檔案」的字；要自己占一個參數，選幾個就展開成幾個。
pub const FILES: &str = "{files}";
/// 參數裡代表「目前資料夾」的字。
pub const FOLDER: &str = "{folder}";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomCommand {
    /// 改名、換順序之後還認得是哪一個。
    pub id: u64,
    /// 右鍵上顯示的名稱。
    pub name: String,
    /// 程式的完整路徑。
    pub program: String,
    /// 一項就是一個參數。
    pub args: Vec<String>,
    /// 適用的副檔名（空白或逗號分開）；空的是不限。
    pub extensions: String,
}

/// 為什麼不能存。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    NoName,
    /// 程式要是完整路徑。
    Relative,
    /// `cmd.exe`：它後面的字是指令，沒辦法保證原樣。批次檔直接選那個 `.bat`。
    Cmd,
    /// 不是程式，也不是支援的腳本。
    NotProgram,
    /// PowerShell 的 `-File` 之前放了檔名：會被當成指令解讀。
    PowerShell,
    /// `{files}` 跟別的字混在同一個參數。
    FilesNotAlone,
}

/// Windows 開檔時會丟掉結尾的點與空白，判斷前先丟。
fn program_name(program: &str) -> String {
    let trimmed = program.trim_end_matches(['.', ' ']);
    let name = trimmed.rsplit(['\\', '/']).next().unwrap_or_default();
    name.to_ascii_lowercase()
}

/// `X:\…` 或 `\\伺服器\…`。
fn full_path(program: &str) -> bool {
    let bytes = program.as_bytes();
    program.starts_with(r"\\")
        || matches!(bytes, [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

/// 要怎麼啟動。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Program,
    /// `.bat`、`.cmd`：經過 `cmd`。
    Batch,
    /// `.ps1`：用 PowerShell（有 7 用 7）。
    Script,
}

/// 程式本身能不能用、是哪一種。啟動前也再看一次（設定檔可以手改）。
pub fn kind(program: &str) -> Result<Kind, Problem> {
    if !full_path(program) {
        return Err(Problem::Relative);
    }
    let name = program_name(program);
    match name.rsplit_once('.').map(|(_, extension)| extension) {
        _ if name == "cmd.exe" => Err(Problem::Cmd),
        Some("exe" | "com") => Ok(Kind::Program),
        Some("bat" | "cmd") => Ok(Kind::Batch),
        Some("ps1") => Ok(Kind::Script),
        _ => Err(Problem::NotProgram),
    }
}

fn holds_name(arg: &str) -> bool {
    arg.contains(FILES) || arg.contains(FOLDER)
}

impl CustomCommand {
    pub fn problem(&self) -> Option<Problem> {
        if self.name.trim().is_empty() {
            return Some(Problem::NoName);
        }
        if let Err(problem) = kind(&self.program) {
            return Some(problem);
        }
        if self.args.iter().any(|a| a.contains(FILES) && a != FILES) {
            return Some(Problem::FilesNotAlone);
        }
        let shell = matches!(
            program_name(&self.program).as_str(),
            "powershell.exe" | "pwsh.exe"
        );
        if shell {
            // `-File` 之後的才照原樣交給腳本。
            let script = self.args.iter().position(|a| {
                let a = a.to_ascii_lowercase();
                matches!(a.as_str(), "-f" | "-fi" | "-fil" | "-file" | "/file")
            });
            if let Some(first) = self.args.iter().position(|a| holds_name(a))
                && script.is_none_or(|script| script > first)
            {
                return Some(Problem::PowerShell);
            }
        }
        None
    }

    /// 適用的副檔名，小寫、不帶點。
    pub fn extension_list(&self) -> Vec<String> {
        self.extensions
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '，' | '、' | '；')) // i18n-ok: 分隔符號
            .map(|e| e.trim_start_matches(['*', '.']).to_lowercase())
            .filter(|e| !e.is_empty())
            .collect()
    }

    /// 這次右鍵要不要列它。`items` 是（路徑、是不是資料夾）。
    pub fn applies(&self, items: &[(PathBuf, bool)], folder: Option<&Path>) -> bool {
        if self.problem().is_some() {
            return false;
        }
        if folder.is_none() && self.args.iter().any(|a| a.contains(FOLDER)) {
            return false;
        }
        if items.is_empty() && self.args.iter().any(|a| a == FILES) {
            return false;
        }
        let wanted = self.extension_list();
        // 有限定副檔名：選的要全是符合的檔案。
        wanted.is_empty()
            || !items.is_empty()
                && items.iter().all(|(path, is_folder)| {
                    let name = path.file_name().unwrap_or_default();
                    let name = name.to_string_lossy().to_lowercase();
                    !is_folder && wanted.iter().any(|e| name.ends_with(&format!(".{e}")))
                })
    }

    /// 實際要傳的參數。代換只做一次：檔名裡剛好有 `{folder}` 也照原樣。
    pub fn arguments(&self, files: &[PathBuf], folder: Option<&Path>) -> Vec<OsString> {
        let folder = folder.map_or(OsStr::new(""), Path::as_os_str);
        let mut out = Vec::new();
        for arg in &self.args {
            if arg == FILES {
                out.extend(files.iter().map(|f| f.as_os_str().to_owned()));
                continue;
            }
            let mut pieces = arg.split(FOLDER);
            let mut one = OsString::from(pieces.next().unwrap_or_default());
            for piece in pieces {
                one.push(folder);
                one.push(piece);
            }
            out.push(one);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(program: &str, args: &[&str]) -> CustomCommand {
        CustomCommand {
            id: 1,
            name: "n".into(),
            program: program.into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            extensions: String::new(),
        }
    }

    #[test]
    fn two_windows_keep_each_others_commands() {
        use crate::settings::Settings;
        let with = |ids: &[u64]| Settings {
            custom_commands: ids
                .iter()
                .map(|&id| CustomCommand {
                    id,
                    ..command(r"C:\a.exe", &[])
                })
                .collect(),
            ..Settings::default()
        };
        let merged = Settings::merged(&with(&[1]), &with(&[1, 2]), &with(&[1, 3]));
        let mut ids: Vec<u64> = merged.custom_commands.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 2, 3]);
        // 舊版的設定檔沒有這一欄。
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.custom_commands.is_empty());
    }

    #[test]
    fn editing_one_command_keeps_its_place() {
        use crate::settings::Settings;
        let with = |names: &[(u64, &str)]| Settings {
            custom_commands: names
                .iter()
                .map(|&(id, name)| CustomCommand {
                    id,
                    name: name.into(),
                    ..command(r"C:\a.exe", &[])
                })
                .collect(),
            ..Settings::default()
        };
        let base = with(&[(1, "a"), (2, "b"), (3, "c")]);
        let mine = with(&[(1, "a"), (2, "B"), (3, "c")]);
        let theirs = with(&[(1, "a"), (2, "b"), (3, "C"), (4, "d")]);
        let names = |s: &Settings| -> Vec<String> {
            s.custom_commands.iter().map(|c| c.name.clone()).collect()
        };
        let merged = Settings::merged(&base, &mine, &theirs);
        assert_eq!(names(&merged), ["a", "B", "C", "d"]);
        // 磁碟上那份沒變：自己改的那個留在原位。
        assert_eq!(
            names(&Settings::merged(&base, &mine, &base)),
            ["a", "B", "c"]
        );
        // 自己刪掉的不會因為別人沒動就回來。
        let gone = with(&[(1, "a"), (3, "c")]);
        assert_eq!(
            names(&Settings::merged(&base, &gone, &theirs)),
            ["a", "C", "d"]
        );
    }

    #[test]
    fn only_programs_that_get_their_arguments_as_written() {
        use Problem::*;
        for (program, problem) in [
            (r"C:\a\b.exe", None),
            (r"\\nas\tools\x.COM", None),
            (r"C:\a\b.bat", None),
            (r"C:\a\b.CMD . ", None),
            (r"C:\a\b.Ps1", None),
            (r"C:\Windows\System32\cmd.exe", Some(Cmd)),
            (r"C:\a\b.py", Some(NotProgram)),
            (r"C:\a\b", Some(NotProgram)),
            ("notepad.exe", Some(Relative)),
            (r"\tools\b.exe", Some(Relative)),
        ] {
            assert_eq!(command(program, &[]).problem(), problem, "{program}");
        }
        let ps = r"C:\p\pwsh.exe";
        assert_eq!(
            command(ps, &["-NoProfile", "-File", "a.ps1", FILES]).problem(),
            None
        );
        for bad in [
            &["-Command", "x", FILES][..],
            &[FILES],
            &["{folder}", "-File"],
        ] {
            assert_eq!(command(ps, bad).problem(), Some(PowerShell), "{bad:?}");
        }
        assert_eq!(
            command(r"C:\a.exe", &["-i={files}"]).problem(),
            Some(FilesNotAlone)
        );
    }

    #[test]
    fn each_file_is_one_argument_and_nothing_is_expanded_twice() {
        let run = command(r"C:\a.exe", &["-o", "--in={folder}\\out", FILES, "{x}"]);
        let files = [PathBuf::from(r"C:\d\{folder} & %a%.txt"), "C:\\d\\b".into()];
        assert_eq!(
            run.arguments(&files, Some(Path::new(r"C:\d"))),
            [
                "-o",
                r"--in=C:\d\out",
                r"C:\d\{folder} & %a%.txt",
                r"C:\d\b",
                "{x}"
            ]
        );
    }

    #[test]
    fn extensions_and_selection_decide_when_it_is_listed() {
        let items = |names: &[&str]| -> Vec<(PathBuf, bool)> {
            names.iter().map(|n| (PathBuf::from(n), false)).collect()
        };
        let folder = Some(Path::new(r"C:\d"));
        let mut run = command(r"C:\a.exe", &[FILES]);
        assert!(run.applies(&items(&["a.txt"]), folder));
        assert!(!run.applies(&[], folder));
        run.extensions = "*.JPG, png、.tar.gz".into();
        assert!(run.applies(&items(&[r"C:\a.jpg", r"C:\b.PNG", r"C:\c.tar.gz"]), folder));
        assert!(!run.applies(&items(&["a.jpg", "b.txt"]), folder));
        assert!(!run.applies(&[(PathBuf::from("a.jpg"), true)], folder));
        let blank = command(r"C:\a.exe", &[FOLDER]);
        assert!(blank.applies(&[], folder));
        assert!(!blank.applies(&[], None));
    }
}
