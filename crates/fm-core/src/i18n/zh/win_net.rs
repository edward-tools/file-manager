//! fm-win 的 servers、downloads、netdrive（B）。

pub fn downloads_failed_start(error: impl std::fmt::Display) -> String {
    format!("下載功能啟動失敗：{error}")
}

pub fn downloader_launch_failed(error: impl std::fmt::Display) -> String {
    format!("啟動不了下載程式：{error}")
}

pub fn downloader_send_failed() -> &'static str {
    "指令送不到下載程式，請再試一次。"
}

pub fn downloader_slow_exit() -> &'static str {
    "下載程式沒有在時限內結束。"
}

pub fn downloader_crashed() -> &'static str {
    "下載程式意外結束。沒做完的下載，按「繼續」會接著下載。"
}

pub fn remote_failed_start(error: impl std::fmt::Display) -> String {
    format!("遠端連線功能啟動失敗：{error}")
}

pub fn check_expired() -> &'static str {
    "檢查結果已經失效，請重做一次。"
}

pub fn connector_launch_failed(error: impl std::fmt::Display) -> String {
    format!("啟動不了連線程式：{error}")
}

pub fn connector_not_started() -> &'static str {
    "啟動不了連線程式。"
}

pub fn connector_send_failed() -> &'static str {
    "指令送不到連線程式，請再試一次。"
}

pub fn connector_died() -> &'static str {
    "連線程式意外結束。"
}

pub fn connector_slow_exit() -> &'static str {
    "連線程式沒有在時限內結束。"
}

pub fn connector_died_unsure() -> &'static str {
    "連線程式意外結束，不確定有沒有完成。請重新整理確認。"
}
