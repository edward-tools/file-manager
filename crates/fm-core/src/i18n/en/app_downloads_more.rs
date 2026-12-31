//! fm-app downloads (new in 1.5).

pub fn advanced() -> &'static str {
    "Advanced"
}
pub fn extract() -> &'static str {
    "Extract into a same-named folder when done"
}
pub fn start_at() -> &'static str {
    "Start at"
}
pub fn only_between() -> &'static str {
    "Only from"
}
pub fn time_example() -> &'static str {
    "e.g. 23:00"
}
pub fn to() -> &'static str {
    "to"
}
pub fn timer_note() -> &'static str {
    "Timers work only while File Manager FM is open and the PC is awake."
}
pub fn bad_time() -> &'static str {
    "Write times as HH:MM. A time range needs two different times."
}
pub fn headers() -> &'static str {
    "Headers"
}
pub fn headers_example() -> &'static str {
    "One \"Name: value\" per line"
}
pub fn login_note() -> &'static str {
    "Sign-in data stays in memory and goes only to the host in the address. Paste it again after closing File Manager FM."
}
pub fn bad_headers() -> &'static str {
    "Write headers as \"Name: value\", one per line. Host, Range and similar are set by the downloader."
}
pub fn sort_note() -> &'static str {
    "Sorting by type is on: unless you change the folder above, known types go to their own folders."
}
pub fn many() -> &'static str {
    "Several URLs…"
}
pub fn many_title() -> &'static str {
    "Download several"
}
pub fn settings() -> &'static str {
    "Download settings"
}
pub fn settings_short() -> &'static str {
    "Settings"
}
pub fn speed() -> &'static str {
    "Speed limit"
}
pub fn speed_unit() -> &'static str {
    "KB/s in total; empty = no limit"
}
pub fn unlimited() -> &'static str {
    "No limit"
}
pub fn parallel() -> &'static str {
    "At once"
}
pub fn parallel_unit() -> &'static str {
    "downloads (1–10)"
}
pub fn bad_settings() -> &'static str {
    "The speed limit must be a number and downloads at once 1–10."
}
pub fn sort_by_type() -> &'static str {
    "Sort into folders by type"
}
pub fn categories() -> [&'static str; 5] {
    ["Documents", "Images", "Videos", "Archives", "Programs"]
}
pub fn compressed_folder() -> &'static str {
    "Compressed"
}
pub fn programs_folder() -> &'static str {
    "Programs"
}
pub fn clipboard_hint_setting() -> &'static str {
    "Show a hint when a file URL is copied"
}
pub fn bad_folder() -> &'static str {
    "Type folders need a full path on this PC."
}
pub fn save() -> &'static str {
    "Save"
}
pub fn list_urls() -> &'static str {
    "List"
}
pub fn urls_note() -> &'static str {
    "One URL per line; number ranges like [001-120] work. Up to 500 at a time."
}
pub fn too_many() -> &'static str {
    "Up to 500 URLs at a time."
}
pub fn bad_line(url: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("{url}: {why}")
}
pub fn all() -> &'static str {
    "All"
}
pub fn none() -> &'static str {
    "None"
}
pub fn as_typed() -> &'static str {
    "Download the URL as typed"
}
pub fn download_count(n: usize) -> String {
    format!("Download {n}")
}
pub fn new_url() -> &'static str {
    "New URL"
}
pub fn new_url_note() -> &'static str {
    "Paste a new address for the same file. The download continues if it checks out."
}
pub fn accept() -> &'static str {
    "Continue anyway"
}
pub fn unsure() -> &'static str {
    "Your call"
}
pub fn sign_in() -> &'static str {
    "Paste sign-in"
}
pub fn needs_sign_in() -> &'static str {
    "Sign-in data needed"
}
pub fn need_something() -> &'static str {
    "Paste a cookie or headers."
}
pub fn login_tag() -> &'static str {
    "Sign-in"
}
pub fn start_now() -> &'static str {
    "Start now"
}
pub fn starts_at(time: impl std::fmt::Display) -> String {
    format!("Starts at {time}")
}
pub fn waits_for(from: impl std::fmt::Display, to: impl std::fmt::Display) -> String {
    format!("Waits for {from}–{to}")
}
pub fn move_up() -> &'static str {
    "Move up"
}
pub fn move_down() -> &'static str {
    "Move down"
}
pub fn pause_all() -> &'static str {
    "Pause all"
}
pub fn resume_all() -> &'static str {
    "Resume all"
}
pub fn clear_done() -> &'static str {
    "Clear finished"
}
pub fn pause_all_body(n: usize) -> String {
    match n {
        1 => "1 download can't resume; pausing it means starting over.".to_owned(),
        _ => format!("{n} downloads can't resume; pausing them means starting over."),
    }
}
pub fn pause_resumable_only() -> &'static str {
    "Keep those going"
}
pub fn pause_everything() -> &'static str {
    "Pause everything"
}
pub fn finished_title() -> &'static str {
    "Download finished"
}
pub fn copied_url() -> &'static str {
    "Copied download URL:"
}
pub fn download_it() -> &'static str {
    "Download"
}
pub fn dismiss() -> &'static str {
    "Dismiss"
}
