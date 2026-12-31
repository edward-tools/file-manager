//! fm-app 的下載（B）。

pub fn url_hint() -> &'static str {
    "Paste a link that starts with http:// or https://"
}

pub fn paste_url() -> &'static str {
    "Paste a link first."
}

pub fn only_http() -> &'static str {
    "Only http:// and https:// links can be downloaded."
}

pub fn no_credentials() -> &'static str {
    "The link can't contain a user name or password."
}

pub fn incomplete_url() -> &'static str {
    "The link is incomplete."
}

pub fn sha_digits() -> &'static str {
    "SHA-256 must be exactly 64 characters (0-9 and a-f)."
}

pub fn folder_example() -> &'static str {
    "Example: D:\\Downloads"
}

pub fn connections_range() -> &'static str {
    "1-32"
}

pub fn optional() -> &'static str {
    "Optional"
}

pub fn need_folder() -> &'static str {
    "Enter a folder to save to."
}

pub fn local_only() -> &'static str {
    "You can only download to a drive on this PC. Download here first, then copy it over."
}

pub fn connections_invalid() -> &'static str {
    "Connections must be from 1 to 32."
}

pub fn queued() -> &'static str {
    "Queued"
}

pub fn running() -> &'static str {
    "Downloading"
}

pub fn slow_down(seconds: impl std::fmt::Display) -> String {
    format!("The site asked to slow down. Retrying in {seconds} sec")
}

pub fn restart_over() -> &'static str {
    "download again"
}

pub fn resume_by_itself() -> &'static str {
    "resume on its own"
}

pub fn offline_retry(attempt: impl std::fmt::Display, next: impl std::fmt::Display) -> String {
    format!("Can't reach the server, retrying (attempt {attempt}). It will {next} once connected")
}

pub fn paused() -> &'static str {
    "Paused"
}

pub fn checking() -> &'static str {
    "Verifying"
}

pub fn done() -> &'static str {
    "Done"
}

pub fn changed() -> &'static str {
    "The file on the site has changed. Download again?"
}

pub fn failed(message: impl std::fmt::Display) -> String {
    format!("Failed: {message}")
}

pub fn web_after_short() -> &'static str {
    "Got a web page: sign in to Wi-Fi, then Resume. For site sign-ins, use a browser"
}

pub fn web_after_full() -> &'static str {
    "If the Wi-Fi needs sign-in, sign in and select Resume.\nIf the site needs sign-in, FM can't use your browser's session, so download with a browser."
}

pub fn web_first_short() -> &'static str {
    "The server sent a web page. You may need to sign in"
}

pub fn web_first_full() -> &'static str {
    "If the Wi-Fi needs sign-in, sign in, select Cancel, then add the download again.\nIf the site needs sign-in, FM can't use your browser's session, so download with a browser.\nTo save this web page itself, select Save anyway."
}

pub fn left_secs(seconds: u64) -> String {
    format!("{seconds} sec left")
}

pub fn left_mins(m: u64, s: u64) -> String {
    format!("{m} min {s} sec left")
}

pub fn left_hours(h: u64, m: u64) -> String {
    format!("{h} hr {m} min left")
}

pub fn done_of_total(done: impl std::fmt::Display, total: impl std::fmt::Display) -> String {
    format!("{done} / {total}")
}

pub fn per_second(size: impl std::fmt::Display) -> String {
    format!("{size}/s")
}

pub fn connections(n: u8) -> String {
    let n_0 = if n == 1 { "" } else { "s" };
    format!("{n} connection{n_0}")
}

pub fn part_gap() -> &'static str {
    "  "
}

pub fn cancel() -> &'static str {
    "Cancel"
}

pub fn remove() -> &'static str {
    "Remove"
}

pub fn pause() -> &'static str {
    "Pause"
}

pub fn resume() -> &'static str {
    "Resume"
}

pub fn restart() -> &'static str {
    "Download again"
}

pub fn save_anyway() -> &'static str {
    "Save anyway"
}

pub fn restart_from_scratch_body() -> &'static str {
    "This download can't resume, so continuing starts over."
}

pub fn start_over() -> &'static str {
    "Start over"
}

pub fn not_now() -> &'static str {
    "Not now"
}

pub fn remove_partial(size: impl std::fmt::Display) -> String {
    format!("{size} downloaded. Removing it deletes that part.")
}

pub fn delete_remove() -> &'static str {
    "Delete and remove"
}

pub fn keep_in_list() -> &'static str {
    "Keep"
}

pub fn restart_partial(size: impl std::fmt::Display) -> String {
    format!("{size} downloaded. Downloading again deletes that part.")
}

pub fn delete_restart() -> &'static str {
    "Delete and download again"
}

pub fn pause_body() -> &'static str {
    "This download can't resume. After pausing it starts over."
}

pub fn pause_anyway() -> &'static str {
    "Pause anyway"
}

pub fn keep_downloading() -> &'static str {
    "Keep downloading"
}

pub fn cancel_partial(size: impl std::fmt::Display) -> String {
    format!("{size} downloaded. Canceling deletes that part.")
}

pub fn delete_cancel() -> &'static str {
    "Delete and cancel"
}

pub fn keep_download() -> &'static str {
    "Don't cancel"
}

pub fn title() -> &'static str {
    "Downloads"
}

pub fn new_download() -> &'static str {
    "New download"
}

pub fn hide() -> &'static str {
    "Hide"
}

pub fn not_encrypted() -> &'static str {
    "Unsecured"
}

pub fn anonymous() -> &'static str {
    "Anonymous"
}

pub fn no_resume() -> &'static str {
    "No resume"
}

pub fn show_in_folder() -> &'static str {
    "Open file location"
}
