//! `fm-ai <指令>`：有哪些指令見 `fm-ai help`。
//! 輸出一律 UTF-8 的 JSON；`help`、`guide`、`skill`、`version` 是純文字。

/// 程式旁邊放的同名 DLL 不可以被載入：之後用名稱載入的只從 System32 找（同 `fm_win::system_dlls_only`，
/// 這個程式不依賴 `fm-win`）。
#[cfg(windows)]
fn system_dlls_only() {
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, LOAD_LIBRARY_SEARCH_USER_DIRS, SetDefaultDllDirectories,
    };
    // SAFETY: 只改這個行程的搜尋順序。
    let _ = unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS)
    };
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    system_dlls_only();
    cli::run()
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
mod cli {
    use std::collections::HashMap;
    use std::io::{self, BufReader, Write};
    use std::process::ExitCode;

    use fm_ai::client::{self, Client};
    use fm_ai::{docs, language};
    use fm_core::i18n;
    use fm_core::remote::{Answer, Ask, Refusal, RenameItem};

    /// 測試用（只有偵錯版看）：改連別的本機管道。只收 `\\.\pipe\` 開頭的名稱。
    const PIPE_VARIABLE: &str = "FM_AI_PIPE";

    #[derive(Debug)]
    enum Command {
        Ask(Ask, Option<String>, Vec<String>),
        Mcp,
        /// 直接印出的文字，不用連檔案總管。
        Text(&'static str),
    }

    fn parse(args: &[String]) -> Option<Command> {
        let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
        // 每個工具都可以帶。
        let mut task = None;
        if let Some(at) = args.iter().position(|a| *a == "--task") {
            let value = args
                .get(at + 1)
                .filter(|v| fm_core::ai_log::valid_task(v))?;
            task = Some((*value).to_owned());
            args.drain(at..=at + 1);
            if args.contains(&"--task") {
                return None;
            }
        }
        // 清單類的指令可以帶 `--fields a,b`。
        let mut fields = Vec::new();
        if let Some(at) = args.iter().position(|a| *a == "--fields") {
            let value = args.get(at + 1)?;
            fields = value.split(',').map(str::to_owned).collect();
            args.drain(at..=at + 1);
            if args.contains(&"--fields") {
                return None;
            }
        }
        let ask = match args.as_slice() {
            ["mcp"] => return Some(Command::Mcp),
            ["help" | "--help" | "-h"] => return Some(Command::Text(docs::help())),
            ["version" | "--version"] => return Some(Command::Text(docs::VERSION)),
            ["guide"] => return Some(Command::Text(docs::guide())),
            ["skill"] => return Some(Command::Text(docs::skill())),
            ["state"] => Ask::State,
            ["list", folder] => Ask::List {
                folder: (*folder).into(),
            },
            ["search", text] => Ask::Search {
                text: (*text).into(),
                under: None,
            },
            ["search", text, "--under", under] | ["search", "--under", under, text] => {
                Ask::Search {
                    text: (*text).into(),
                    under: Some((*under).into()),
                }
            }
            ["open", path] => Ask::Open {
                path: (*path).into(),
            },
            ["archive-list", archive] => Ask::ArchiveList {
                archive: (*archive).into(),
                offset: 0,
            },
            ["archive-list", archive, "--offset", offset]
            | ["archive-list", "--offset", offset, archive] => Ask::ArchiveList {
                archive: (*archive).into(),
                offset: offset.parse().ok()?,
            },
            ["hash", path] => Ask::Hash {
                path: (*path).into(),
            },
            ["compare", rest @ ..] => {
                let (names, mut given) = split_flags(rest, &["--offset"], &["--by-content"])?;
                let [first, second] = names.as_slice() else {
                    return None;
                };
                Ask::Compare {
                    first: (*first).into(),
                    second: (*second).into(),
                    by_content: given.remove("--by-content").is_some(),
                    offset: whole(&mut given, "--offset")?.unwrap_or(0),
                }
            }
            [command @ ("duplicates" | "git-status"), rest @ ..] => {
                let (names, mut given) = split_flags(rest, &["--offset"], &[])?;
                let [folder] = names.as_slice() else {
                    return None;
                };
                let folder = (*folder).into();
                let offset = whole(&mut given, "--offset")?.unwrap_or(0);
                if *command == "duplicates" {
                    Ask::Duplicates { folder, offset }
                } else {
                    Ask::GitStatus { folder, offset }
                }
            }
            ["space", rest @ ..] => {
                let (names, mut given) = split_flags(rest, &["--limit"], &[])?;
                let [folder] = names.as_slice() else {
                    return None;
                };
                Ask::Space {
                    folder: (*folder).into(),
                    limit: whole(&mut given, "--limit")?,
                }
            }
            ["overview", folder] => Ask::Overview {
                folder: (*folder).into(),
            },
            ["undo-list"] => Ask::UndoList,
            ["propose-plan", steps] => Ask::ProposePlan {
                steps: serde_json::from_str(steps).ok()?,
            },
            ["undo", id] => Ask::Undo {
                id: id.parse().ok()?,
            },
            ["who-locks", file] => Ask::WhoLocks {
                file: (*file).into(),
            },
            ["image", rest @ ..] => {
                let valued = [
                    "--to",
                    "--percent",
                    "--width",
                    "--height",
                    "--rotate",
                    "--flip",
                    "--quality",
                ];
                let (names, mut given) = split_flags(rest, &valued, &[])?;
                if names.is_empty() {
                    return None;
                }
                Ask::Image {
                    sources: names.iter().map(|s| (*s).into()).collect(),
                    to: given.remove("--to"),
                    percent: whole(&mut given, "--percent")?,
                    width: whole(&mut given, "--width")?,
                    height: whole(&mut given, "--height")?,
                    rotate: whole(&mut given, "--rotate")?,
                    flip: given.remove("--flip"),
                    quality: whole(&mut given, "--quality")?,
                }
            }
            ["encode", rest @ ..] => {
                let (names, mut given) = split_flags(rest, &["--to", "--from", "--newline"], &[])?;
                let [file] = names.as_slice() else {
                    return None;
                };
                Ask::Encode {
                    file: (*file).into(),
                    to: given.remove("--to")?,
                    from: given.remove("--from"),
                    newline: given.remove("--newline"),
                }
            }
            ["split", rest @ ..] => {
                let (names, mut given) = split_flags(rest, &["--mb"], &[])?;
                let [file] = names.as_slice() else {
                    return None;
                };
                Ask::Split {
                    file: (*file).into(),
                    mb: whole(&mut given, "--mb")??,
                }
            }
            ["join", file] => Ask::Join {
                file: (*file).into(),
            },
            ["extract", rest @ ..] => {
                let (names, replace, into) = options(rest, Some("--into"))?;
                let [archive] = names.as_slice() else {
                    return None;
                };
                Ask::Extract {
                    archive: (*archive).into(),
                    into,
                    replace,
                }
            }
            ["compress", rest @ ..] => {
                let (names, replace, _) = options(rest, None)?;
                let [output, sources @ ..] = names.as_slice() else {
                    return None;
                };
                if sources.is_empty() {
                    return None;
                }
                Ask::Compress {
                    output: (*output).into(),
                    sources: sources.iter().map(|s| (*s).into()).collect(),
                    replace,
                }
            }
            ["mount", iso] => Ask::Mount { iso: (*iso).into() },
            ["unmount", iso] => Ask::Unmount { iso: (*iso).into() },
            ["remote-sites"] => Ask::RemoteSites,
            ["remote-add", rest @ ..] => {
                let valued = [
                    "--host",
                    "--user",
                    "--port",
                    "--protocol",
                    "--key",
                    "--start",
                ];
                let (names, mut given) = split_flags(rest, &valued, &["--agent", "--direct"])?;
                let [name] = names.as_slice() else {
                    return None;
                };
                Ask::RemoteAdd {
                    name: (*name).into(),
                    host: given.remove("--host")?,
                    user: given.remove("--user")?,
                    port: whole(&mut given, "--port")?,
                    protocol: given.remove("--protocol"),
                    key: given.remove("--key"),
                    agent: given.remove("--agent").is_some(),
                    start: given.remove("--start"),
                    direct: given.remove("--direct").is_some(),
                }
            }
            ["remote-list", rest @ ..] => {
                let (names, mut given) = split_flags(rest, &["--offset"], &[])?;
                let (connection, folder) = match names.as_slice() {
                    [connection] => (*connection, None),
                    [connection, folder] => (*connection, Some((*folder).into())),
                    _ => return None,
                };
                Ask::RemoteList {
                    connection: connection.into(),
                    folder,
                    offset: whole(&mut given, "--offset")?.unwrap_or(0),
                }
            }
            [command @ ("remote-download" | "remote-upload"), rest @ ..] => {
                let flags: &[&str] = if *command == "remote-upload" {
                    &["--replace"]
                } else {
                    &[]
                };
                let (names, mut given) = split_flags(rest, &["--into"], flags)?;
                let [connection, items @ ..] = names.as_slice() else {
                    return None;
                };
                if items.is_empty() {
                    return None;
                }
                let connection = (*connection).into();
                let items = items.iter().map(|s| (*s).into()).collect();
                let into = given.remove("--into")?;
                if *command == "remote-download" {
                    Ask::RemoteDownload {
                        connection,
                        paths: items,
                        into,
                    }
                } else {
                    Ask::RemoteUpload {
                        connection,
                        sources: items,
                        into,
                        replace: given.contains_key("--replace"),
                    }
                }
            }
            ["remote-rename", connection, path, name] => Ask::RemoteRename {
                connection: (*connection).into(),
                path: (*path).into(),
                name: (*name).into(),
            },
            ["remote-delete", connection, paths @ ..] if !paths.is_empty() => Ask::RemoteDelete {
                connection: (*connection).into(),
                paths: paths.iter().map(|p| (*p).into()).collect(),
            },
            ["remote-move", rest @ ..] => {
                let (names, mut given) = split_flags(rest, &["--into"], &["--replace"])?;
                let [connection, paths @ ..] = names.as_slice() else {
                    return None;
                };
                if paths.is_empty() {
                    return None;
                }
                Ask::RemoteMove {
                    connection: (*connection).into(),
                    paths: paths.iter().map(|p| (*p).into()).collect(),
                    into: given.remove("--into")?,
                    replace: given.contains_key("--replace"),
                }
            }
            ["propose-rename", pairs @ ..] if !pairs.is_empty() && pairs.len() % 2 == 0 => {
                Ask::ProposeRename {
                    items: pairs
                        .chunks(2)
                        .map(|pair| RenameItem {
                            path: pair[0].into(),
                            name: pair[1].into(),
                        })
                        .collect(),
                }
            }
            ["propose-move", rest @ ..] => {
                let (paths, mut given) = split_flags(rest, &["--into"], &["--replace"])?;
                if paths.is_empty() {
                    return None;
                }
                Ask::ProposeMove {
                    paths: paths.iter().map(|p| (*p).into()).collect(),
                    into: given.remove("--into")?,
                    replace: given.contains_key("--replace"),
                }
            }
            ["propose-trash", paths @ ..] if !paths.is_empty() => Ask::ProposeTrash {
                paths: paths.iter().map(|p| (*p).into()).collect(),
            },
            ["download-url", rest @ ..] => {
                let (urls, mut given) = split_flags(rest, &["--into"], &[])?;
                let [url] = urls.as_slice() else {
                    return None;
                };
                Ask::DownloadUrl {
                    url: (*url).into(),
                    into: given.remove("--into")?,
                }
            }
            ["job", rest @ ..] => {
                let (names, mut given) = split_flags(rest, &["--wait-seconds"], &["--cancel"])?;
                let [id] = names.as_slice() else {
                    return None;
                };
                let wait_seconds: Option<u32> = whole(&mut given, "--wait-seconds")?;
                if wait_seconds.is_some_and(|s| s > fm_core::remote::MOST_WAIT_SECONDS) {
                    return None;
                }
                Ask::Job {
                    id: id.parse().ok()?,
                    cancel: given.remove("--cancel").is_some(),
                    wait_seconds,
                    again: false,
                }
            }
            _ => return None,
        };
        if !fields.is_empty() && !fm_ai::fields::takes(&tool_of(&ask)) {
            return None;
        }
        Some(Command::Ask(ask, task, fields))
    }

    /// 這個要求的工具名稱（`cmd`）。
    fn tool_of(ask: &Ask) -> String {
        let value = serde_json::to_value(ask).unwrap_or_default();
        value["cmd"].as_str().unwrap_or_default().to_owned()
    }

    /// 位置參數、`--replace` 有沒有給、`valued` 那個選項的值。不認得的 `--` 選項不收。
    fn options<'a>(
        rest: &[&'a str],
        valued: Option<&str>,
    ) -> Option<(Vec<&'a str>, bool, Option<String>)> {
        let mut names = Vec::new();
        let mut replace = false;
        let mut value = None;
        let mut rest = rest.iter();
        while let Some(&word) = rest.next() {
            if word == "--replace" {
                replace = true;
            } else if Some(word) == valued && value.is_none() {
                value = Some((*rest.next()?).to_string());
            } else if word.starts_with("--") {
                return None;
            } else {
                names.push(word);
            }
        }
        Some((names, replace, value))
    }

    /// 位置參數與選項。`valued` 的後面接一個值，`switches` 沒有值；
    /// 不認得的、重複的、缺值的都不收。
    fn split_flags<'a>(
        rest: &[&'a str],
        valued: &[&'static str],
        switches: &[&'static str],
    ) -> Option<(Vec<&'a str>, HashMap<&'static str, String>)> {
        let mut names = Vec::new();
        let mut given = HashMap::new();
        let mut rest = rest.iter();
        while let Some(&word) = rest.next() {
            if let Some(&flag) = valued.iter().find(|f| **f == word) {
                if given.insert(flag, (*rest.next()?).to_string()).is_some() {
                    return None;
                }
            } else if let Some(&flag) = switches.iter().find(|f| **f == word) {
                given.insert(flag, String::new());
            } else if word.starts_with("--") {
                return None;
            } else {
                names.push(word);
            }
        }
        Some((names, given))
    }

    /// 選項的數字值。沒給是 `Some(None)`，給了但不是數字是 `None`。
    fn whole<T: std::str::FromStr>(
        given: &mut HashMap<&'static str, String>,
        flag: &str,
    ) -> Option<Option<T>> {
        match given.remove(flag) {
            None => Some(None),
            Some(value) => value.parse().ok().map(Some),
        }
    }

    pub fn run() -> ExitCode {
        let mut args: Vec<String> = std::env::args_os()
            .skip(1)
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let forced = language::take(&mut args);
        i18n::set(language::resolve(forced));
        let Some(command) = parse(&args) else {
            eprintln!("{}", docs::usage());
            return ExitCode::from(2);
        };
        if let Command::Text(text) = command {
            return write(text.trim_end());
        }
        let pipe = std::env::var(PIPE_VARIABLE)
            .ok()
            .filter(|_| cfg!(debug_assertions));
        let mut client = match Client::new(pipe) {
            Ok(client) => client,
            Err(message) => {
                // 查詢照樣在標準輸出回 JSON；`mcp` 的標準輸出只能有協定訊息。
                if matches!(command, Command::Ask(..)) {
                    return print(&client::unavailable(message));
                }
                eprintln!("{message}");
                return ExitCode::FAILURE;
            }
        };
        match command {
            Command::Text(text) => write(text),
            Command::Ask(ask, task, fields) => {
                if fields.is_empty() {
                    return print(&client.ask_task(&ask, task.as_deref()));
                }
                let tool = tool_of(&ask);
                let refused = |why| Answer::error(Refusal::BadRequest, why);
                if let Err(why) = fm_ai::fields::check(&tool, &fields) {
                    return print(&refused(why));
                }
                let answer = client.ask_task(&ask, task.as_deref());
                if matches!(answer, Answer::Error { .. }) {
                    return print(&answer);
                }
                let mut value = serde_json::to_value(&answer).unwrap_or_default();
                match fm_ai::fields::apply(&tool, &mut value, &fields) {
                    Ok(()) => write(&value.to_string()),
                    Err(why) => print(&refused(why)),
                }
            }
            Command::Mcp => {
                let input = BufReader::new(io::stdin().lock());
                // 要等一陣子的另外開一條連線問，不擋住別的。
                let waiter_pipe = std::env::var(PIPE_VARIABLE)
                    .ok()
                    .filter(|_| cfg!(debug_assertions));
                let waiter = move |a: &Ask, task: Option<&str>| {
                    i18n::set(language::resolve(forced));
                    match Client::new(waiter_pipe.clone()) {
                        Ok(mut client) => client.ask_task(a, task),
                        Err(message) => client::unavailable(message),
                    }
                };
                let served = fm_ai::mcp::serve(
                    input,
                    io::stdout(),
                    |a, task| {
                        // 使用者切換語言後，下一次呼叫就換。
                        i18n::set(language::resolve(forced));
                        client.ask_task(a, task)
                    },
                    waiter,
                );
                match served {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("{error}");
                        ExitCode::FAILURE
                    }
                }
            }
        }
    }

    fn print(answer: &Answer) -> ExitCode {
        let text = serde_json::to_string(answer).unwrap_or_default();
        let written = write(&text);
        match answer {
            Answer::Error { code, .. } => ExitCode::from(docs::exit_code(*code)),
            _ => written,
        }
    }

    fn write(text: &str) -> ExitCode {
        match writeln!(io::stdout().lock(), "{text}") {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn parsed(line: &[&str]) -> Option<Command> {
            parse(&line.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        }

        #[test]
        fn every_documented_command_parses() {
            for command in docs::COMMANDS {
                let line: &[&str] = match command {
                    "list" | "search" | "open" | "archive-list" | "hash" | "extract" | "mount"
                    | "unmount" | "duplicates" | "git-status" | "who-locks" | "join" | "space"
                    | "overview" => &[command, "x"],
                    "compare" | "compress" => &[command, "x", "y"],
                    "image" => &[command, "x", "--to", "png"],
                    "encode" => &[command, "x", "--to", "big5"],
                    "split" => &[command, "x", "--mb", "5"],
                    "job" | "undo" => &[command, "7"],
                    "propose-plan" => &[command, r#"[{"action":"trash","paths":["p"]}]"#],
                    "remote-add" => &[command, "x", "--host", "h", "--user", "u"],
                    "remote-list" => &[command, "x"],
                    "remote-download" => &[command, "x", "/p", "--into", "d"],
                    "remote-upload" => &[command, "x", "p", "--into", "/d"],
                    "remote-rename" => &[command, "x", "/p", "q"],
                    "remote-delete" => &[command, "x", "/p"],
                    "remote-move" => &[command, "x", "/p", "--into", "/d"],
                    "propose-rename" => &[command, "p", "q"],
                    "propose-move" => &[command, "p", "--into", "d"],
                    "propose-trash" => &[command, "p"],
                    "download-url" => &[command, "http://x", "--into", "d"],
                    _ => &[command],
                };
                assert!(parsed(line).is_some(), "{command}");
            }
            for flag in ["--help", "-h", "--version"] {
                assert!(matches!(parsed(&[flag]), Some(Command::Text(_))), "{flag}");
            }
        }

        #[test]
        fn every_tool_has_its_command() {
            for tool in fm_ai::tools::TOOLS {
                assert!(docs::COMMANDS.contains(&tool.command), "{}", tool.command);
                assert_eq!(tool.command.replace('-', "_"), tool.name);
            }
        }

        #[test]
        fn flags_of_the_tool_commands() {
            let ask = |line: &[&str]| match parsed(line) {
                Some(Command::Ask(ask, _, _)) => ask,
                other => panic!("{line:?} {other:?}"),
            };
            assert_eq!(
                ask(&["compare", "--by-content", "a", "b", "--offset", "3"]),
                Ask::Compare {
                    first: "a".into(),
                    second: "b".into(),
                    by_content: true,
                    offset: 3,
                }
            );
            assert_eq!(
                ask(&[
                    "image", "a.jpg", "--width", "800", "b.jpg", "--rotate", "90"
                ]),
                Ask::Image {
                    sources: vec!["a.jpg".into(), "b.jpg".into()],
                    to: None,
                    percent: None,
                    width: Some(800),
                    height: None,
                    rotate: Some(90),
                    flip: None,
                    quality: None,
                }
            );
            assert_eq!(
                ask(&["encode", "--from", "big5", "a.txt", "--to", "utf-8"]),
                Ask::Encode {
                    file: "a.txt".into(),
                    to: "utf-8".into(),
                    from: Some("big5".into()),
                    newline: None,
                }
            );
            for bad in [
                &["image", "--to", "png"][..],
                &["image", "a", "--percent", "half"],
                &["encode", "a.txt"],
                &["split", "a.bin"],
                &["split", "a.bin", "--mb", "1", "--mb", "2"],
                &["duplicates", "a", "b"],
            ] {
                assert!(parsed(bad).is_none(), "{bad:?}");
            }
        }

        #[test]
        fn remote_add_takes_direct() {
            for (flag, expected) in [(&["--direct"][..], true), (&[][..], false)] {
                let line = [&["remote-add", "x", "--host", "h", "--user", "u"][..], flag].concat();
                let Some(Command::Ask(Ask::RemoteAdd { direct, .. }, _, _)) = parsed(&line) else {
                    panic!("{line:?}");
                };
                assert_eq!(direct, expected);
            }
        }

        #[test]
        fn flags_of_the_new_commands() {
            let ask = |line: &[&str]| match parsed(line) {
                Some(Command::Ask(ask, _, _)) => ask,
                other => panic!("{line:?} {other:?}"),
            };
            assert_eq!(
                ask(&["extract", "--replace", "a.zip", "--into", r"D:\x"]),
                Ask::Extract {
                    archive: "a.zip".into(),
                    into: Some(r"D:\x".into()),
                    replace: true,
                }
            );
            assert_eq!(
                ask(&["compress", "o.zip", "a", "b", "--replace"]),
                Ask::Compress {
                    output: "o.zip".into(),
                    sources: vec!["a".into(), "b".into()],
                    replace: true,
                }
            );
            for line in [
                ["archive-list", "a.zip", "--offset", "200"],
                ["archive-list", "--offset", "200", "a.zip"],
            ] {
                assert_eq!(
                    ask(&line),
                    Ask::ArchiveList {
                        archive: "a.zip".into(),
                        offset: 200
                    }
                );
            }
            assert_eq!(
                ask(&["job", "7", "--cancel"]),
                Ask::Job {
                    id: 7,
                    cancel: true,
                    wait_seconds: None,
                    again: false,
                }
            );
            assert_eq!(
                ask(&["job", "7", "--wait-seconds", "50"]),
                Ask::Job {
                    id: 7,
                    cancel: false,
                    wait_seconds: Some(50),
                    again: false,
                }
            );
            assert!(parsed(&["job", "7", "--wait-seconds", "51"]).is_none());
            assert!(matches!(
                parsed(&["--task", "a-1", "state"]),
                Some(Command::Ask(Ask::State, Some(task), _)) if task == "a-1"
            ));
            assert!(parsed(&["state", "--task", "a b"]).is_none());
            for bad in [
                &["extract"][..],
                &["extract", "a", "b"],
                &["extract", "a", "--into"],
                &["extract", "a", "--password", "p"],
                &["compress", "o.zip"],
                &["job", "x"],
            ] {
                assert!(parsed(bad).is_none(), "{bad:?}");
            }
        }

        #[test]
        fn only_the_listed_commands_exist() {
            assert!(matches!(
                parsed(&["state"]),
                Some(Command::Ask(Ask::State, None, _))
            ));
            assert!(matches!(
                parsed(&["search", "a b", "--under", r"D:\x"]),
                Some(Command::Ask(Ask::Search { under: Some(_), .. }, _, _))
            ));
            for bad in [
                &["delete", "x"][..],
                &["read", "x"],
                &["run", "x"],
                &["list"],
                &["open", "a", "b"],
                &[],
            ] {
                assert!(parsed(bad).is_none(), "{bad:?}");
            }
        }
    }
}
