//! fm-dl（B）。

pub fn file_replaced() -> &'static str {
    "The file has been replaced"
}

pub fn need_full_folder() -> &'static str {
    "The save location must be a full path."
}

pub fn folder_missing() -> &'static str {
    "The save folder doesn't exist or can't be opened."
}

pub fn not_a_folder() -> &'static str {
    "The save location isn't a folder."
}

pub fn local_disk_only() -> &'static str {
    "You can only download to a drive on this PC. For a network drive, download here first, then copy."
}

pub fn bad_sha() -> &'static str {
    "SHA-256 must be 64 hexadecimal characters."
}

pub fn temp_size_wrong() -> &'static str {
    "The temporary file has the wrong size, so it wasn't renamed."
}

pub fn size_unknown() -> &'static str {
    "The server didn't give a size, so completeness can't be checked."
}

pub fn no_mark_streams() -> &'static str {
    "This drive can't store the \"from the internet\" mark. Check the source before you open the file."
}

pub fn sha_mismatch() -> &'static str {
    "SHA-256 doesn't match, so the file wasn't renamed. Select Resume to download again."
}

pub fn no_temp_record() -> &'static str {
    "There is no record of a temporary file."
}

pub fn mark_failed() -> &'static str {
    "Couldn't mark the file as \"from the internet\", so it wasn't renamed."
}

pub fn no_free_name() -> &'static str {
    "Couldn't find a usable file name."
}

pub fn one_at_a_time() -> &'static str {
    "This drive can only be written from start to end, so only one connection is used."
}

pub fn disk_full() -> &'static str {
    "The disk is full. Free up space, then select Resume."
}

pub fn thread_died() -> &'static str {
    "A download thread stopped unexpectedly."
}

pub fn temp_gone() -> &'static str {
    "The temporary file is missing or was replaced. Select Download again to start over."
}

pub fn too_many_temps() -> &'static str {
    "There are too many temporary files with this name."
}

pub fn no_disk_info() -> &'static str {
    "Couldn't read information about this drive."
}

pub fn part_kept() -> &'static str {
    "The downloaded part is kept."
}

pub fn bad_range() -> &'static str {
    "The server sent the wrong byte range."
}

pub fn resume_refused() -> &'static str {
    "The server isn't accepting resume right now. Select Resume later, or Download again."
}

pub fn compressed_response() -> &'static str {
    "The server sent compressed content, so it wasn't downloaded."
}

pub fn retry_later(seconds: u64) -> String {
    let unit = if seconds == 1 { "second" } else { "seconds" };
    format!("The server asked to retry after {seconds} {unit}. Select Resume later.")
}

pub fn temp_closed() -> &'static str {
    "The temporary file is closed."
}

pub fn retried(times: u32, message: impl std::fmt::Display) -> String {
    let unit = if times == 1 { "retry" } else { "retries" };
    format!("Still failing after {times} {unit}: {message}")
}

pub fn kept_slowing() -> &'static str {
    "The server kept asking to slow down, so the download stopped."
}

pub fn no_room_for_page() -> &'static str {
    "There isn't enough disk space, so the web page wasn't saved. Free up space, then select Resume."
}

pub fn server_busy(status: u16) -> String {
    format!("The server is busy ({status}).")
}

pub fn server_error_status(status: u16) -> String {
    format!("Server error ({status}).")
}

pub fn server_refused_status(status: u16) -> String {
    match status {
        404 => "The server says this file doesn't exist (404).".to_owned(),
        _ => format!("The server refused ({status})."),
    }
}

pub fn bad_gzip() -> &'static str {
    "The compressed web page is incomplete or damaged."
}

pub fn whole_for_part() -> &'static str {
    "The server sent the whole file for a partial request."
}

pub fn short_data() -> &'static str {
    "Received less data than the server announced."
}

pub fn page_too_big() -> &'static str {
    "The web page is over 200 MB after unpacking, so the download stopped."
}

pub fn redirect_no_target() -> &'static str {
    "The server asked to redirect but gave no new address."
}

pub fn redirect_insecure() -> &'static str {
    "The server tried to redirect an encrypted connection to an unencrypted address, so it stopped."
}

pub fn too_many_redirects() -> &'static str {
    "Too many redirects."
}

pub fn need_scheme() -> &'static str {
    "The link must start with http:// or https://."
}

pub fn http_only() -> &'static str {
    "Only http and https links are supported."
}

pub fn url_has_login() -> &'static str {
    "The link contains a user name or password, so it isn't downloaded."
}

pub fn bad_host() -> &'static str {
    "The link's host name or port isn't valid."
}

pub fn certificate_problem() -> &'static str {
    "There's a problem with the server's certificate, so it stopped."
}

pub fn timed_out() -> &'static str {
    "The connection timed out."
}

pub fn host_not_found() -> &'static str {
    "Couldn't find this server."
}

pub fn cant_connect() -> &'static str {
    "Can't connect to the server."
}

pub fn dropped() -> &'static str {
    "The connection was lost."
}

pub fn client_cert() -> &'static str {
    "The server requires a client certificate, which isn't supported."
}

pub fn no_proxy_settings(code: u32) -> String {
    format!("Couldn't find the proxy settings ({code}).")
}

pub fn network_error(code: u32) -> String {
    format!("Network error ({code}).")
}

pub fn bad_header() -> &'static str {
    "The server sent an invalid header."
}

pub fn bad_headers() -> &'static str {
    "The server's response headers aren't valid."
}

pub fn bad_response() -> &'static str {
    "The server's response couldn't be understood."
}

pub fn proxy_wants_password() -> &'static str {
    "The proxy server asks for a separate user name and password (407), which isn't supported yet. Ask your network admin to allow downloads, or use another network."
}

pub fn proxy_old_windows() -> &'static str {
    "The proxy server requires sign-in (407). This version of Windows is too old to send your identity to the proxy only, so it wasn't sent. Update Windows or use another network."
}

pub fn site_wants_proxy() -> &'static str {
    "The site sent a sign-in request that only a proxy should send (407). Your identity wasn't sent, and the download stopped."
}

pub fn proxy_refused() -> &'static str {
    "The proxy server doesn't accept your Windows sign-in (407). It might need a separate user name and password (not supported yet). Ask your network admin."
}

pub fn read_temp(error: impl std::fmt::Display) -> String {
    format!("Couldn't read the temporary file: {error}")
}

pub fn write_disk(error: impl std::fmt::Display) -> String {
    format!("Couldn't write to the disk: {error}")
}

pub fn read_back(error: impl std::fmt::Display) -> String {
    format!("Couldn't read back the temporary file: {error}")
}

pub fn write_progress(error: impl std::fmt::Display) -> String {
    format!("Couldn't write the progress file: {error}")
}

pub fn rename_failed(error: impl std::fmt::Display) -> String {
    format!("Couldn't rename the file: {error}")
}

pub fn file_info(error: impl std::fmt::Display) -> String {
    format!("Couldn't read the file information: {error}")
}

pub fn free_space(error: impl std::fmt::Display) -> String {
    format!("Couldn't read the free disk space: {error}")
}

pub fn create_temp(error: impl std::fmt::Display) -> String {
    format!("Couldn't create the temporary file: {error}")
}

pub fn clear_temp(error: impl std::fmt::Display) -> String {
    format!("Couldn't remove the old temporary file: {error}")
}

pub fn open_temp(error: impl std::fmt::Display) -> String {
    format!("Couldn't open the temporary file: {error}")
}

pub fn fat32(size: impl std::fmt::Display) -> String {
    format!(
        "This drive is FAT32, where a single file can be at most 4 GB, so this file{size} doesn't fit. \
         Save it to another drive, such as drive C."
    )
}

pub fn fat32_size(gb: f64) -> String {
    format!(" ({gb:.1} GB)")
}

pub fn disk_short(need: u64, free: u64) -> String {
    format!("Not enough disk space: {need} MB needed, only {free} MB free.")
}

pub fn cant_create_config(error: impl std::fmt::Display) -> String {
    format!("Couldn't create the settings folder: {error}")
}

pub fn cant_save_records(error: impl std::fmt::Display) -> String {
    format!("Couldn't save the download list: {error}")
}

pub fn cant_read_records(error: impl std::fmt::Display) -> String {
    format!("Couldn't read the download list: {error}")
}

pub fn records_broken(kept: impl std::fmt::Display) -> String {
    let kept = kept.to_string();
    if kept == not_kept() {
        return "The download list was damaged, and the old one couldn't be saved.".into();
    }
    format!("The download list was damaged. The old one was saved as {kept}.")
}

pub fn not_kept() -> &'static str {
    "(not saved)"
}

pub fn unknown_command() -> &'static str {
    "Unrecognized command."
}

pub fn ai_place_changed() -> &'static str {
    "The destination is no longer the one you allowed, or is a place AI cannot write to, so nothing was written."
}

pub fn ai_name_taken() -> &'static str {
    "The file name shown in the window is already taken; nothing was written."
}
