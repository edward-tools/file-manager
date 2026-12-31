//! `fm.exe --preview-worker` 的本體（見 `fm_preview::protocol`）。

use std::ffi::OsString;
use std::io::{self, BufRead, Read, Write};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use fm_core::api::Document;
use fm_core::preview::RichKind;
use fm_core::search::Needle;
use fm_preview::protocol::{self, SearchAnswer, SearchTask, Task};
use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
};

use crate::html_preview;

/// `fm.exe --search-worker`：一件接一件，讀到結尾就結束。
pub(crate) fn search() -> i32 {
    // SAFETY: 只改自己行程的錯誤模式。
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut input).take(1 << 20).read_until(b'\n', &mut line) {
            Ok(0) => return 0,
            Ok(_) => {}
            Err(_) => return 1,
        }
        let Ok(task) = serde_json::from_slice::<SearchTask>(&line) else {
            return 1;
        };
        let mut data = Vec::new();
        let read = (&mut input).take(task.size).read_to_end(&mut data);
        if read.is_err() || data.len() as u64 != task.size {
            return 1;
        }
        let file = PathBuf::from(OsString::from_wide(&task.path));
        let answer: SearchAnswer = match Needle::new(&task.text) {
            Some(needle) => fm_preview::search::find(&file, data, &needle),
            None => Ok(None),
        };
        let sent = serde_json::to_writer(&mut output, &answer)
            .map_err(io::Error::from)
            .and_then(|()| output.write_all(b"\n"))
            .and_then(|()| output.flush());
        if sent.is_err() {
            return 1;
        }
    }
}

pub(crate) fn run() -> i32 {
    // 壞檔讓這個行程當掉時不要跳視窗。
    // SAFETY: 只改自己行程的錯誤模式。
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX) };
    let mut input = io::stdin().lock();
    let mut line = Vec::new();
    if (&mut input)
        .take(1 << 20)
        .read_until(b'\n', &mut line)
        .is_err()
    {
        return 1;
    }
    let Ok(task) = serde_json::from_slice::<Task>(&line) else {
        return 1;
    };
    // 檔案是主程式讀好傳過來的（同一個檔案翻頁不必重讀）。
    let mut data = Vec::new();
    let read = input.take(task.size).read_to_end(&mut data);
    if read.is_err() || data.len() as u64 != task.size {
        return 1;
    }
    let result = handle(task, data);
    match protocol::write_answer(&mut io::stdout().lock(), &result) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

fn handle(task: Task, data: Vec<u8>) -> Result<Document, String> {
    let file = PathBuf::from(OsString::from_wide(&task.path));
    match task.kind {
        RichKind::Html => {
            let data_dir = task.data_dir.ok_or(fm_core::t!(win::preview::web_failed))?;
            html_preview::render(&file, data, task.request, &data_dir)
        }
        kind => fm_preview::parse(&file, kind, data, task.request),
    }
}
