//! fm-win 的 servers、downloads、netdrive（B）。

pub fn downloads_failed_start(error: impl std::fmt::Display) -> String {
    format!("Couldn't start downloads: {error}")
}

pub fn downloader_launch_failed(error: impl std::fmt::Display) -> String {
    format!("Couldn't start the downloader: {error}")
}

pub fn downloader_send_failed() -> &'static str {
    "Couldn't send the command to the downloader. Try again."
}

pub fn downloader_slow_exit() -> &'static str {
    "The downloader didn't exit in time."
}

pub fn downloader_crashed() -> &'static str {
    "The downloader stopped unexpectedly. Select Resume to continue unfinished downloads."
}

pub fn remote_failed_start(error: impl std::fmt::Display) -> String {
    format!("Couldn't start remote connections: {error}")
}

pub fn check_expired() -> &'static str {
    "The check results are out of date. Run it again."
}

pub fn connector_launch_failed(error: impl std::fmt::Display) -> String {
    format!("Couldn't start the connection process: {error}")
}

pub fn connector_not_started() -> &'static str {
    "Couldn't start the connection process."
}

pub fn connector_send_failed() -> &'static str {
    "Couldn't send the command to the connection process. Try again."
}

pub fn connector_died() -> &'static str {
    "The connection process stopped unexpectedly."
}

pub fn connector_slow_exit() -> &'static str {
    "The connection process didn't exit in time."
}

pub fn connector_died_unsure() -> &'static str {
    "The connection process stopped unexpectedly, so it's not known whether it finished. Refresh to check."
}
