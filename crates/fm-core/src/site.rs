//! 「遠端連線」的畫面規則：清單的鍵、清單項目、顯示的文字、連線欄位檢查。
//! 只做字串與型別的轉換，不連線。
//!
//! 遠端項目的 `Entry::location` 只拿來當清單的鍵：以 `|` 與控制字元組成，在 Windows 一定無效，
//! 裡面的 `/`、`\` 也換掉，整串只是一個路徑元件。就算哪裡漏接，也動不到本機檔案。
//! 遠端動作一律從 `Entry::remote` 取路徑。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::api::{Entry, EntryFlags, EntryKind, Location};
use crate::net::{Protocol, RemoteEntry, RemoteKind, RemotePath, RemoteTarget, Site};

const PREFIX: &str = "|\u{1}";

fn flat(text: &str) -> String {
    text.replace('/', "\u{2}").replace('\\', "\u{3}")
}

/// 遠端項目在清單上的鍵。大小寫不同就是不同的鍵。
pub fn key(site: &str, path: &RemotePath) -> PathBuf {
    format!("{PREFIX}{}\u{4}{}", flat(site), flat(path.as_str())).into()
}

/// 這個 `PathBuf` 是遠端項目的鍵，任何本機動作都不可以碰它。
pub fn is_key(path: &Path) -> bool {
    path.as_os_str().to_string_lossy().starts_with(PREFIX)
}

pub fn location(site: &str, path: Option<RemotePath>) -> Location {
    Location::Site {
        id: site.to_owned(),
        path,
    }
}

/// 照數字大小排、不分大小寫。
pub fn sort_key(name: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(name.len() + 8);
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            let mut digits = String::from(c);
            while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                digits.push(*d);
                chars.next();
            }
            let trimmed = digits.trim_start_matches('0');
            key.push(b'0');
            key.extend_from_slice(&(trimmed.len() as u32).to_be_bytes());
            key.extend_from_slice(trimmed.as_bytes());
        } else {
            let mut buffer = [0; 4];
            for lower in c.to_lowercase() {
                key.extend_from_slice(lower.encode_utf8(&mut buffer).as_bytes());
            }
        }
    }
    key
}

fn type_name(kind: RemoteKind, name: &str) -> Arc<str> {
    match kind {
        RemoteKind::Folder => crate::t!(core_net::kind_folder).into(),
        RemoteKind::Link => crate::t!(core_net::kind_link).into(),
        RemoteKind::Other => crate::t!(core_net::kind_special).into(),
        RemoteKind::File => match name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
                crate::t!(core_net::kind_extension(extension.to_uppercase())).into()
            }
            _ => crate::t!(core_net::kind_file).into(),
        },
    }
}

pub fn time(seconds: i64) -> SystemTime {
    let span = Duration::from_secs(seconds.unsigned_abs());
    let found = if seconds < 0 {
        UNIX_EPOCH.checked_sub(span)
    } else {
        UNIX_EPOCH.checked_add(span)
    };
    found.unwrap_or(UNIX_EPOCH)
}

/// 伺服器的一項做成清單的一列。`index` 只用來替不能操作的項目分出不同的鍵。
pub fn entry(site: &str, item: &RemoteEntry, index: usize) -> Entry {
    let location = match &item.path {
        Some(path) => key(site, path),
        None => format!("{PREFIX}{}\u{5}{index}", flat(site)).into(),
    };
    Entry {
        name: item.name.clone().into(),
        display: item.name.as_str().into(),
        location,
        kind: match item.kind {
            RemoteKind::Folder => EntryKind::Folder,
            _ => EntryKind::File,
        },
        size: item.size.filter(|_| item.kind == RemoteKind::File),
        modified: item.modified.map(time),
        type_name: type_name(item.kind, &item.name),
        flags: EntryFlags {
            hidden: item.name.starts_with('.'),
            link: item.kind == RemoteKind::Link,
            ..EntryFlags::default()
        },
        sort_key: sort_key(&item.name).into(),
        id: None,
        remote: item.path.clone().map(|path| {
            Box::new(RemoteTarget {
                path,
                kind: item.kind,
                size: item.size,
                // `LIST` 的大概時間不能拿來比對「還是不是同一個」。
                modified: item.modified.filter(|_| !item.approximate_time),
            })
        }),
        created: None,
        media: None,
        drive: None,
    }
}

pub fn scheme(protocol: Protocol) -> &'static str {
    match protocol {
        // 還沒認出類型的沒有列過任何東西，不會用到。
        Protocol::Auto | Protocol::Sftp => "sftp",
        Protocol::FtpsExplicit | Protocol::FtpsImplicit => "ftps",
        Protocol::Ftp => "ftp",
    }
}

/// 複製路徑用：`sftp://主機/路徑`，不含帳號與密碼；不是預設埠才寫埠。
pub fn url(site: &Site, path: &RemotePath) -> String {
    let host = if site.host.contains(':') && !site.host.starts_with('[') {
        format!("[{}]", site.host)
    } else {
        site.host.clone()
    };
    let port = if site.port == site.protocol.default_port() {
        String::new()
    } else {
        format!(":{}", site.port)
    };
    format!("{}://{host}{port}{path}", scheme(site.protocol))
}

/// 「連線名稱 › 資料夾 › …」。第一層回到根目錄。
pub fn breadcrumbs(name: &str, id: &str, path: Option<&RemotePath>) -> Vec<(String, Location)> {
    let mut crumbs = vec![(name.to_owned(), location(id, Some(RemotePath::root())))];
    let mut built = RemotePath::root();
    let text = path.map_or("", RemotePath::as_str);
    for part in text.split('/').filter(|p| !p.is_empty()) {
        let Some(next) = built.join(part) else { break };
        built = next;
        crumbs.push((part.to_owned(), location(id, Some(built.clone()))));
    }
    crumbs
}

/// 連線設定視窗填的字。
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub name: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub key: String,
    pub start: String,
}

/// 密碼會送到哪裡、用什麼方式登入。任何一項不同，記住的密碼就不能沿用。
pub fn same_destination(a: &Site, b: &Site) -> bool {
    a.protocol == b.protocol
        && a.host == b.host
        && a.port == b.port
        && a.user == b.user
        && a.login == b.login
}

/// `now` 只是把「自動」的 `before` 認出類型後寫回來（不是使用者改了目的地）。
/// 認出來的類型沒填埠時用的是那一種的預設埠；不一樣代表使用者自己改了埠。
pub fn only_detected(before: &Site, now: &Site) -> bool {
    before.protocol == Protocol::Auto
        && now.protocol != Protocol::Auto
        && now.detected
        && (before.port == now.port
            || (before.port == 0 && now.port == now.protocol.default_port()))
        && before.host == now.host
        && before.user == now.user
        && before.login == now.login
}

/// 把編輯視窗改過的欄位套到現在存著的那一筆上。`original` 是打開視窗時的內容：
/// 使用者沒動的欄位（例如開著視窗時引擎記下的指紋）保持原樣。
pub fn apply_edit(target: &mut Site, original: &Site, edited: &Site) {
    let before = target.clone();
    macro_rules! take {
        ($($field:ident),*) => {
            $(if edited.$field != original.$field {
                target.$field = edited.$field.clone();
            })*
        };
    }
    take!(
        name,
        protocol,
        host,
        port,
        user,
        login,
        start,
        remember,
        encoding,
        tls,
        trusted,
        plain_accepted,
        direct,
        ai
    );
    // 視窗開著時引擎認出了類型，使用者卻改了主機或埠：那是舊目的地的結果，重新判斷。
    if original.protocol == Protocol::Auto
        && edited.protocol == Protocol::Auto
        && (edited.host != original.host || edited.port != original.port)
    {
        target.protocol = Protocol::Auto;
        target.port = edited.port;
        target.tls = edited.tls;
        target.plain_accepted = false;
    }
    // 使用者自己改了類型：不再是自動認出來的。
    if target.protocol != before.protocol {
        target.detected = false;
    }
    if !same_destination(&before, target) {
        target.remember = false;
    }
    // 換了主機、埠或類型，之前確認過的身分就不能沿用。
    if before.protocol != target.protocol
        || before.host != target.host
        || before.port != target.port
    {
        target.trusted = None;
    }
}

/// 檢查欄位。成功時回傳整理好的連線（`id` 與其他選項沿用 `base`）。
pub fn validate(base: &Site, draft: &Draft) -> Result<Site, String> {
    use crate::net::Login;
    let mut site = base.clone();
    site.name = draft.name.trim().to_owned();
    if site.name.is_empty() {
        return Err(crate::t!(core_net::need_name).into());
    }
    site.host = draft.host.trim().to_owned();
    if site.host.is_empty() {
        return Err(crate::t!(core_net::need_host).into());
    }
    if site.host.contains("://") {
        return Err(crate::t!(core_net::host_no_scheme).into());
    }
    if site.host.contains(['/', '\\', '@'])
        || site
            .host
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(crate::t!(core_net::host_bad_chars).into());
    }
    site.port = match draft.port.trim().parse::<u16>() {
        Ok(port) if port > 0 => port,
        _ if site.protocol == Protocol::Auto && draft.port.trim().is_empty() => 0,
        _ => return Err(crate::t!(core_net::bad_port).into()),
    };
    site.user = draft.user.trim().to_owned();
    if site.user.is_empty() {
        return Err(crate::t!(core_net::need_user).into());
    }
    if site.user.chars().any(char::is_control) {
        return Err(crate::t!(core_net::user_bad_chars).into());
    }
    if !matches!(site.protocol, Protocol::Sftp | Protocol::Auto) {
        site.login = Login::Password;
    }
    // 重新判斷：之前確認過的都不沿用。
    if site.protocol == Protocol::Auto {
        site.trusted = None;
        site.plain_accepted = false;
        site.tls = Default::default();
    }
    if let Login::Key(_) = site.login {
        let key = PathBuf::from(draft.key.trim().trim_matches('"'));
        let text = key.to_string_lossy();
        let drive = text.as_bytes().get(1) == Some(&b':') && text.as_bytes().get(2) == Some(&b'\\');
        if !drive && !text.starts_with(r"\\") {
            return Err(crate::t!(core_net::key_full_path).into());
        }
        site.login = Login::Key(key);
    }
    let start = draft.start.trim();
    site.start = if start.is_empty() {
        String::new()
    } else {
        match RemotePath::parse(start) {
            Some(path) => path.as_str().to_owned(),
            None => return Err(crate::t!(core_net::bad_start).into()),
        }
    };
    if site.protocol == Protocol::Ftp && !site.plain_accepted {
        return Err(crate::t!(core_net::ftp_unencrypted).into());
    }
    // 換了主機、埠或類型，之前確認過的身分就不能沿用。
    if site.host != base.host || site.port != base.port || site.protocol != base.protocol {
        site.trusted = None;
    }
    Ok(site)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Login;

    fn path(text: &str) -> RemotePath {
        RemotePath::parse(text).unwrap()
    }

    fn item(name: &str, kind: RemoteKind) -> RemoteEntry {
        RemoteEntry {
            name: name.into(),
            path: path("/h").join(name),
            kind,
            size: Some(3),
            modified: Some(100),
            approximate_time: false,
        }
    }

    #[test]
    fn a_type_filled_in_by_detection_is_still_the_same_destination() {
        let auto = Site {
            id: "1".into(),
            name: "n".into(),
            protocol: Protocol::Auto,
            host: "h".into(),
            port: 0,
            user: "u".into(),
            login: Login::Password,
            start: String::new(),
            remember: false,
            encoding: Default::default(),
            tls: Default::default(),
            trusted: None,
            plain_accepted: false,
            direct: false,
            detected: false,
            ai_added: false,
            ai_uploaded: false,
            ai: Default::default(),
        };
        let found = Site {
            protocol: Protocol::Sftp,
            port: 22,
            detected: true,
            ..auto.clone()
        };
        assert!(only_detected(&auto, &found));
        let changed: [fn(&mut Site); 5] = [
            |s| s.host = "other".into(),
            |s| s.user = "other".into(),
            |s| s.port = 2222,
            // 使用者自己指定類型。
            |s| s.detected = false,
            |s| s.login = Login::Agent,
        ];
        for change in changed {
            let mut now = found.clone();
            change(&mut now);
            assert!(!only_detected(&auto, &now), "{now:?}");
        }
        // 已經指定類型的不算認出來。
        assert!(!only_detected(&found, &auto));
    }

    #[test]
    fn keys_are_invalid_windows_paths_and_keep_case_and_backslashes_apart() {
        let key_of = |p: &str| key("s", &path(p));
        for name in ["/h/a", "/h/a\\b", "/h/a/b", "/C:/Windows"] {
            let k = key_of(name);
            assert!(is_key(&k));
            assert_eq!(k.components().count(), 1, "{k:?}");
            assert!(!k.is_absolute());
            let text = k.to_string_lossy();
            assert!(text.contains('|') && text.contains('\u{1}'));
        }
        assert_ne!(key_of("/h/Readme"), key_of("/h/readme"));
        assert_ne!(key_of("/h/a\\b"), key_of("/h/a/b"));
        assert_ne!(key("s", &path("/a")), key("t", &path("/a")));
        assert!(!is_key(Path::new(r"C:\a|b")));
    }

    #[test]
    fn entries_carry_the_remote_target_only_when_the_name_is_usable() {
        let good = entry("s", &item(".bashrc", RemoteKind::File), 0);
        assert!(good.flags.hidden);
        assert_eq!(good.remote.unwrap().path, path("/h/.bashrc"));
        let mut bad = item("x", RemoteKind::File);
        bad.path = None;
        let first = entry("s", &bad, 1);
        assert!(first.remote.is_none() && is_key(&first.location));
        assert_ne!(first.location, entry("s", &bad, 2).location);
        let link = entry("s", &item("l", RemoteKind::Link), 0);
        assert_eq!((link.kind, link.size), (EntryKind::File, None));
        assert!(link.flags.link);
    }

    fn base() -> Site {
        Site {
            id: "1".into(),
            name: "n".into(),
            protocol: Protocol::Sftp,
            host: "h".into(),
            port: 22,
            user: "u".into(),
            login: Login::Password,
            start: String::new(),
            remember: false,
            encoding: Default::default(),
            tls: Default::default(),
            trusted: Some("SHA256:abc".into()),
            plain_accepted: false,
            direct: false,
            detected: false,
            ai_added: false,
            ai_uploaded: false,
            ai: Default::default(),
        }
    }

    fn draft() -> Draft {
        Draft {
            name: " 名 ".into(),
            host: "h".into(),
            port: "22".into(),
            user: "u".into(),
            key: String::new(),
            start: "/a//b/".into(),
        }
    }

    #[test]
    fn fields_are_checked_in_plain_words() {
        let site = validate(&base(), &draft()).unwrap();
        assert_eq!((site.name.as_str(), site.start.as_str()), ("名", "/a/b"));
        assert_eq!(site.trusted.as_deref(), Some("SHA256:abc"));
        let bad = |change: fn(&mut Draft)| {
            let mut d = draft();
            change(&mut d);
            validate(&base(), &d).unwrap_err()
        };
        assert!(bad(|d| d.name = " ".into()).contains("名稱"));
        assert!(bad(|d| d.host = "sftp://h".into()).contains("sftp://"));
        assert!(bad(|d| d.host = "a b".into()).contains("空白"));
        assert!(bad(|d| d.port = "70000".into()).contains("埠"));
        assert!(bad(|d| d.user = String::new()).contains("帳號"));
        assert!(bad(|d| d.start = "a".into()).contains('/'));
        let mut moved = draft();
        moved.host = "other".into();
        assert_eq!(validate(&base(), &moved).unwrap().trusted, None);
    }

    #[test]
    fn plain_ftp_needs_the_tick_and_key_login_needs_a_full_path() {
        let mut ftp = base();
        ftp.protocol = Protocol::Ftp;
        assert!(validate(&ftp, &draft()).unwrap_err().contains("沒有加密"));
        ftp.plain_accepted = true;
        assert!(validate(&ftp, &draft()).is_ok());
        let mut with_key = base();
        with_key.login = Login::Key(PathBuf::new());
        let mut d = draft();
        d.key = "id".into();
        assert!(validate(&with_key, &d).is_err());
        d.key = r#""C:\k\id""#.into();
        let site = validate(&with_key, &d).unwrap();
        assert_eq!(site.login, Login::Key(r"C:\k\id".into()));
    }

    #[test]
    fn an_edit_keeps_what_the_user_did_not_touch_and_drops_secrets_on_a_new_destination() {
        let mut original = base();
        original.trusted = None;
        original.remember = true;
        // 視窗開著時引擎記下了指紋與 TLS。
        let mut stored = original.clone();
        stored.trusted = Some("SHA256:new".into());
        stored.tls = crate::net::TlsVersion::Only12;
        let mut edited = original.clone();
        edited.name = "改名".into();
        let mut target = stored.clone();
        apply_edit(&mut target, &original, &edited);
        assert_eq!(target.trusted.as_deref(), Some("SHA256:new"));
        assert_eq!(target.tls, stored.tls);
        assert!(target.remember);
        assert_eq!(target.name, "改名");

        let changes: [fn(&mut Site); 5] = [
            |s| s.host = "other".into(),
            |s| s.port = 2222,
            |s| s.protocol = Protocol::FtpsExplicit,
            |s| s.user = "someone".into(),
            |s| s.login = Login::Key(r"C:\k".into()),
        ];
        for (index, change) in changes.iter().enumerate() {
            let mut edited = original.clone();
            change(&mut edited);
            let mut target = stored.clone();
            apply_edit(&mut target, &original, &edited);
            assert!(!target.remember, "{index}");
            assert_eq!(target.trusted.is_none(), index < 3, "{index}");
        }
    }

    #[test]
    fn only_auto_may_leave_the_port_blank() {
        let mut auto = base();
        auto.protocol = Protocol::Auto;
        auto.login = Login::Agent;
        auto.plain_accepted = true;
        let mut blank = draft();
        blank.port = " ".into();
        let site = validate(&auto, &blank).unwrap();
        assert_eq!(
            (site.port, site.trusted, site.plain_accepted, site.login),
            (0, None, false, Login::Agent)
        );
        assert_eq!(validate(&auto, &draft()).unwrap().port, 22);
        for bad in ["0", "x", "70000"] {
            let mut d = draft();
            d.port = bad.into();
            assert!(validate(&auto, &d).is_err(), "{bad}");
        }
        assert!(validate(&base(), &blank).unwrap_err().contains("埠"));
    }

    #[test]
    fn a_type_found_while_the_window_was_open_stays_with_its_host() {
        let mut original = base();
        (original.protocol, original.port, original.trusted) = (Protocol::Auto, 0, None);
        let mut stored = original.clone();
        (stored.protocol, stored.port) = (Protocol::Ftp, 21);
        stored.plain_accepted = true;
        stored.remember = true;

        // 只改名字：以認出來的為準。
        let mut edited = original.clone();
        edited.name = "改名".into();
        let mut target = stored.clone();
        apply_edit(&mut target, &original, &edited);
        assert_eq!((target.protocol, target.port), (Protocol::Ftp, 21));
        assert!(target.plain_accepted && target.remember);

        // 改了主機：不可以把同意用 FTP 帶到另一台。
        edited.host = "other".into();
        let mut target = stored.clone();
        apply_edit(&mut target, &original, &edited);
        assert_eq!((target.protocol, target.port), (Protocol::Auto, 0));
        assert!(!target.plain_accepted && !target.remember);
    }

    #[test]
    fn urls_and_crumbs() {
        let mut site = base();
        assert_eq!(url(&site, &path("/a b")), "sftp://h/a b");
        site.port = 2222;
        site.host = "::1".into();
        assert_eq!(url(&site, &path("/")), "sftp://[::1]:2222/");
        let labels: Vec<String> = breadcrumbs("NAS", "1", Some(&path("/a/b")))
            .into_iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(labels, ["NAS", "a", "b"]);
    }
}
