//! 「說明」：使用說明、這一版更新了什麼、關於。
//! 手冊與套件授權清單放在程式資料夾的 `docs`，跟程式同一版。不連網。

use std::path::PathBuf;

use fm_core::i18n::{self, Lang};
use fm_core::t;
use gpui_kit::*;

use super::Main;
use super::files::Dialog;

const MANUAL: &str = "使用說明.html"; // i18n-ok: 檔名
/// 沒附英文版就開中文版。
const MANUAL_EN: &str = "user-guide.html";
const LICENSES: &str = "THIRD-PARTY-LICENSES.html";
/// 手冊裡「這一版更新了什麼」那一段的代號。
const NEWS: &str = "new";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUILT: &str = env!("FM_BUILD_DATE");

/// 放 `fm.exe` 的資料夾。
pub(crate) fn program_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
        .unwrap_or_default()
}

/// 把路徑裡認得出使用者的部分換掉：幾個常見資料夾寫成變數名稱，其他地方出現的
/// 使用者名稱寫成 `<使用者>`（英文是 `<user>`）。`env` 回傳環境變數的值。
pub fn hide_user(path: &str, env: impl Fn(&str) -> Option<String>) -> String {
    let mut text = path.to_owned();
    for name in ["LOCALAPPDATA", "APPDATA", "USERPROFILE"] {
        let Some(folder) = env(name).filter(|f| !f.is_empty()) else {
            continue;
        };
        let folder = folder.trim_end_matches('\\');
        let head = text.get(..folder.len());
        let rest = text.get(folder.len()..);
        if head.is_some_and(|h| h.eq_ignore_ascii_case(folder))
            && rest.is_some_and(|r| r.is_empty() || r.starts_with('\\'))
        {
            text = format!("%{name}%{}", &text[folder.len()..]);
            break;
        }
    }
    let user = env("USERNAME").filter(|u| !u.is_empty());
    let mut previous_is_users = false;
    let parts: Vec<&str> = text
        .split('\\')
        .map(|part| {
            let named = user
                .as_deref()
                .is_some_and(|u| part.eq_ignore_ascii_case(u));
            // `C:\Users\` 底下那一層一定是某個人（短檔名、別的帳號）。
            let under_users = previous_is_users && !part.is_empty();
            previous_is_users = part.eq_ignore_ascii_case("Users");
            match named || under_users {
                true => t!(app_settings::hidden_user),
                false => part,
            }
        })
        .collect();
    parts.join("\\")
}

fn environment(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

impl Main {
    /// F1 或「使用說明」。
    pub fn open_manual(&mut self, cx: &mut Context<Self>) {
        if let Some(manual) = self.manual(cx) {
            self.open_file(manual, cx);
        }
    }

    /// 目前語言的使用說明。
    fn manual(&mut self, cx: &mut Context<Self>) -> Option<PathBuf> {
        let english =
            i18n::lang() == Lang::En && self.program_dir.join("docs").join(MANUAL_EN).is_file();
        let name = if english { MANUAL_EN } else { MANUAL };
        self.document(name, t!(app_settings::manual_name), cx)
    }

    pub(crate) fn open_whats_new(&mut self, cx: &mut Context<Self>) {
        let Some(manual) = self.manual(cx) else {
            return;
        };
        self.notice = None;
        let receiver = self.backend.open_at(&manual, NEWS);
        cx.spawn(async move |this, cx| {
            let Ok(Err(error)) = receiver.recv().await else {
                return;
            };
            let _ = this.update(cx, |main, cx| {
                main.notice = Some(t!(app_settings::open_failed(&error.message)).into());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn show_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.dialog.is_none() {
            self.show_dialog(Dialog::About, window, cx);
        }
    }

    pub(crate) fn open_licenses(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.document(LICENSES, t!(app_settings::licenses_name), cx) {
            Some(file) => self.open_file(file, cx),
            // 提醒列在視窗後面，先收掉才看得到。
            None => {
                self.end_dialog(window, cx);
            }
        }
    }

    pub(crate) fn copy_version(&mut self, cx: &mut Context<Self>) {
        let text = self.version_text();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notice = Some(t!(app_settings::version_copied).into());
        cx.notify();
    }

    /// 「關於」視窗上的幾行。
    pub(crate) fn about_lines(&self) -> [String; 5] {
        let data = self
            .settings_folder()
            .unwrap_or_else(|| t!(app_settings::not_saved).into());
        [
            t!(app_settings::version_line(VERSION, BUILT)),
            t!(app_settings::install_location(
                &self.program_dir.display().to_string()
            )),
            t!(app_settings::data_location(&data)),
            t!(app_settings::publisher).into(),
            t!(app_settings::license).into(),
        ]
    }

    /// 貼出去回報問題用：路徑不帶使用者名稱。
    pub fn version_text(&self) -> String {
        let hide = |path: &str| hide_user(path, environment);
        let data = self.settings_folder().map_or_else(
            || t!(app_settings::not_saved).into(),
            |folder| hide(&folder),
        );
        t!(app_settings::version_text(
            VERSION,
            BUILT,
            fm_win::system_look().build,
            &hide(&self.program_dir.display().to_string()),
            &data
        ))
    }

    fn settings_folder(&self) -> Option<String> {
        self.config_dir
            .as_ref()
            .map(|folder| folder.display().to_string())
    }

    /// 程式資料夾裡的說明檔；不在就說清楚找不到哪一個。
    fn document(&mut self, name: &str, what: &str, cx: &mut Context<Self>) -> Option<PathBuf> {
        let file = self.program_dir.join("docs").join(name);
        if file.is_file() {
            return Some(file);
        }
        self.warning = Some(
            t!(app_settings::document_missing(
                what,
                &file.display().to_string()
            ))
            .into(),
        );
        cx.notify();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::hide_user;

    fn env(name: &str) -> Option<String> {
        match name {
            "USERNAME" => Some("someone".into()),
            "USERPROFILE" => Some(r"C:\Users\someone".into()),
            "APPDATA" => Some(r"C:\Users\someone\AppData\Roaming".into()),
            "LOCALAPPDATA" => Some(r"C:\Users\someone\AppData\Local".into()),
            _ => None,
        }
    }

    #[test]
    fn copied_paths_have_no_user_name() {
        for (from, to) in [
            (
                r"C:\Users\someone\AppData\Local\Programs\FileManagerFm",
                r"%LOCALAPPDATA%\Programs\FileManagerFm",
            ),
            (r"c:\users\SOMEONE\appdata\local", "%LOCALAPPDATA%"),
            (r"C:\Users\someone\AppData\Roaming\x", r"%APPDATA%\x"),
            (r"C:\Users\someone\Desktop", r"%USERPROFILE%\Desktop"),
            // 名稱只是開頭一樣的別人、短檔名、別的磁碟上同名的資料夾。
            (r"C:\Users\someone2\x", r"C:\Users\<使用者>\x"),
            (r"C:\Users\SOMEON~1\x", r"C:\Users\<使用者>\x"),
            (r"D:\home\Someone\fm", r"D:\home\<使用者>\fm"),
            (r"D:\Apps\FM", r"D:\Apps\FM"),
        ] {
            assert_eq!(hide_user(from, env), to, "{from}");
        }
    }
}
