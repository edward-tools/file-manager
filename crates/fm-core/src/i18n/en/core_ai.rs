//! fm-core 的 remote、ai_job、archive（C）。

pub fn switch_look() -> &'static str {
    "View local files"
}

pub fn switch_create() -> &'static str {
    "Create local files"
}

pub fn switch_download() -> &'static str {
    "Download from remote"
}

pub fn switch_upload() -> &'static str {
    "Upload and change remote"
}

/// 拒絕訊息的結尾：`fm-ai` 看到它就不再接別的建議。
pub fn no_retry() -> &'static str {
    "Don't retry."
}

pub fn not_opened(switches: &[&str]) -> String {
    let names: Vec<String> = switches.iter().map(|s| format!("\"{s}\"")).collect();
    let names = names.join(" or ");
    format!(
        "The user hasn't allowed {names}, so nothing was done. To use it, ask the user to turn it on in the \"AI access\" window of File Manager FM. Don't retry."
    )
}

pub fn waiting() -> &'static str {
    "The File Manager FM window is asking the user. Ask the user to answer it there, then check the result with job."
}

pub fn cancelling() -> &'static str {
    "Stopping."
}

pub fn switch_propose() -> &'static str {
    "Propose renames, moves, deletions"
}

pub fn switch_fetch() -> &'static str {
    "Ask to download from URLs"
}
