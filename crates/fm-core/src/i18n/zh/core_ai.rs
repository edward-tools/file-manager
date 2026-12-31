//! fm-core 的 remote、ai_job、archive（C）。

pub fn switch_look() -> &'static str {
    "看本機檔案"
}

pub fn switch_create() -> &'static str {
    "在本機新增檔案"
}

pub fn switch_download() -> &'static str {
    "從遠端下載"
}

pub fn switch_upload() -> &'static str {
    "上傳與修改遠端"
}

pub fn switch_propose() -> &'static str {
    "提出改名、搬移、刪除"
}

pub fn switch_fetch() -> &'static str {
    "要求下載網址"
}

/// 拒絕訊息的結尾：`fm-ai` 看到它就不再接別的建議。
pub fn no_retry() -> &'static str {
    "不要重試。"
}

pub fn not_opened(switches: &[&str]) -> String {
    let names: String = switches.iter().map(|s| format!("「{s}」")).collect();
    format!(
        "使用者沒有開放{names}，沒有做任何事。要用的話請使用者在檔案總管的「AI 連線」視窗打開；不要重試。"
    )
}

pub fn waiting() -> &'static str {
    "檔案總管視窗正在問使用者。請使用者到檔案總管回答，之後用 job 查結果。"
}

pub fn cancelling() -> &'static str {
    "正在停止。"
}
