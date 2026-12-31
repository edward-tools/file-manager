//! fm-app 的壓縮、解壓、光碟（C）。

pub fn chain_left(count: usize) -> String {
    if count == 1 {
        "1 remaining archive wasn't extracted.".to_owned()
    } else {
        format!("{count} remaining archives weren't extracted.")
    }
}

pub fn password() -> &'static str {
    "Password"
}

pub fn where_hint() -> &'static str {
    "Folder to extract into"
}

pub fn need_folder() -> &'static str {
    "Enter the full path of a folder for the location."
}

pub fn file_name() -> &'static str {
    "File name"
}

pub fn put_hint() -> &'static str {
    "Folder to put it in"
}

pub fn no_password_hint() -> &'static str {
    "Leave empty for no password"
}

pub fn again_hint() -> &'static str {
    "Enter it again"
}

pub fn need_name() -> &'static str {
    "Enter a file name."
}

pub fn bad_name_chars() -> &'static str {
    r#"A file name can't contain any of these characters: \ / : * ? " < > |"#
}

pub fn passwords_differ() -> &'static str {
    "The two passwords don't match."
}

pub fn filter() -> &'static str {
    "Filter"
}

pub fn mounting(name: &str) -> String {
    format!("Mounting \"{name}\"...")
}

pub fn not_mounted(name: &str, why: &str) -> String {
    format!("\"{name}\" wasn't mounted: {why}")
}

pub fn mount_no_answer() -> &'static str {
    "Mounting didn't respond."
}

pub fn ejecting() -> &'static str {
    "Ejecting..."
}

pub fn ejected(drive: &str) -> String {
    format!("Ejected {drive}")
}

pub fn eject_no_answer() -> &'static str {
    "Ejecting didn't respond."
}

pub fn not_ejected(why: &str) -> String {
    format!("Not ejected: {why}")
}

pub fn still_busy_paste() -> &'static str {
    "Some items are still being worked on. Paste again when that's done."
}

pub fn archive_busy(name: &str) -> String {
    format!("\"{name}\" is already being worked on. Try again when that's done.")
}

pub fn archive_busy_skipped(name: &str) -> String {
    format!("\"{name}\" is already being worked on, so it was skipped.")
}

pub fn check_failed() -> &'static str {
    "The check didn't finish. No files were changed."
}

pub fn same_name() -> &'static str {
    "An item with the same name already exists."
}

pub fn did_nothing(what: &str) -> String {
    format!("Nothing was done: {what}")
}

pub fn cannot_undo_step() -> &'static str {
    "This step can no longer be undone. Press Ctrl+Z again to undo an earlier action."
}

pub fn all_skipped() -> &'static str {
    "No files were extracted (all skipped)"
}

pub fn nothing_inside(name: &str) -> String {
    format!("There's nothing to extract in \"{name}\"")
}

pub fn receiving() -> &'static str {
    "Receiving"
}

pub fn stalled() -> &'static str {
    "Not responding; it isn't clear whether it finished"
}

pub fn stopping() -> &'static str {
    "Stopping..."
}

pub fn queued() -> &'static str {
    "Queued"
}

pub fn paused() -> &'static str {
    "Paused"
}

pub fn pause() -> &'static str {
    "Pause"
}

pub fn resume() -> &'static str {
    "Resume"
}

pub fn start_now() -> &'static str {
    "Start now"
}

pub fn working() -> &'static str {
    "Working"
}

pub fn items_done(done: usize, total: usize) -> String {
    format!(" ({done} of {total})")
}

pub fn waiting_you() -> &'static str {
    "Waiting for you"
}

pub fn band_doing(title: &str, status: &str) -> String {
    format!("{title}: {status}")
}

pub fn band_paused(title: &str, percent: Option<u64>) -> String {
    match percent {
        Some(n) => format!("Paused: {title}: {n}%"),
        None => format!("Paused: {title}"),
    }
}

pub fn queued_count(count: usize) -> String {
    format!("{count} queued")
}

pub fn panel_jobs(count: usize) -> String {
    format!("File tasks ({count})")
}

pub fn panel_transfers(count: usize) -> String {
    format!("Transfers ({count})")
}

pub fn panel_downloads(count: usize) -> String {
    format!("Downloads ({count})")
}

pub fn band_checking(title: &str) -> String {
    format!("Checking: {title}")
}

pub fn band_ai(prefix: &str, title: &str, status: &str) -> String {
    format!("{prefix}{title}: {status}")
}

pub fn collapse() -> &'static str {
    "Show less"
}

pub fn expand_more(count: usize) -> String {
    format!("Show all ({count})")
}

pub fn expand() -> &'static str {
    "Show more"
}

pub fn undo() -> &'static str {
    "Undo"
}

pub fn cancel() -> &'static str {
    "Cancel"
}

pub fn checking() -> &'static str {
    "Checking"
}

pub fn report_line(name: &str, text: &str) -> String {
    format!("{name}: {text}")
}

pub fn close() -> &'static str {
    "Close"
}

pub fn from_ai() -> &'static str {
    "AI request. The password is used only here and isn't given to the AI."
}

pub fn high_ratio(unpacked: &str, packed: &str) -> String {
    format!(
        "It's over {unpacked} when extracted, but the archive is only {packed}. That compression ratio is unusually high."
    )
}

pub fn too_many(items: u64) -> String {
    format!("It contains more than {items} items.")
}

pub fn needs_password() -> &'static str {
    "A password is needed."
}

pub fn enter_password() -> &'static str {
    "Enter password"
}

pub fn has_password(name: &str) -> String {
    format!("\"{name}\" is password protected.")
}

pub fn wrong_password() -> &'static str {
    "Wrong password. Try again."
}

pub fn ok() -> &'static str {
    "OK"
}

pub fn continue_title() -> &'static str {
    "Continue extracting?"
}

pub fn proceed() -> &'static str {
    "Continue"
}

pub fn over_limit(why: &str) -> String {
    format!("The limit was passed partway through. {why}")
}

pub fn stop() -> &'static str {
    "Stop"
}

pub fn keep_extracting() -> &'static str {
    "Keep extracting"
}

pub fn location() -> &'static str {
    "Location"
}

pub fn browse() -> &'static str {
    "Browse..."
}

pub fn extract_to(name: &str) -> String {
    format!("Extract \"{name}\" to")
}

pub fn extract() -> &'static str {
    "Extract"
}

pub fn compress_title(count: usize) -> String {
    if count == 1 {
        "Compress 1 item".to_owned()
    } else {
        format!("Compress {count} items")
    }
}

pub fn fast() -> &'static str {
    "Fast"
}

pub fn normal() -> &'static str {
    "Normal"
}

pub fn smallest() -> &'static str {
    "Smallest"
}

pub fn format() -> &'static str {
    "Format"
}

pub fn level() -> &'static str {
    "Compression"
}

pub fn confirm_password() -> &'static str {
    "Confirm"
}

pub fn zip_hint() -> &'static str {
    "Windows may not be able to open password-protected ZIP files."
}

pub fn unicode_hint() -> &'static str {
    "The password has characters such as Chinese or accented letters, so other programs may not be able to open it."
}

pub fn no_password_format() -> &'static str {
    "This format doesn't support passwords."
}

pub fn compress() -> &'static str {
    "Compress"
}

pub fn contents_of(name: &str) -> String {
    format!("Contents of \"{name}\"")
}

pub fn loading() -> &'static str {
    "Loading..."
}

pub fn cannot_read(why: &str) -> String {
    format!("Couldn't read the contents: {why}")
}

pub fn encrypted_contents() -> &'static str {
    "The contents are encrypted. Enter the password."
}

pub fn top_level() -> &'static str {
    "Top level"
}

pub fn up() -> &'static str {
    "Up"
}

pub fn encoding_auto() -> &'static str {
    "Automatic"
}

pub fn encoding_western() -> &'static str {
    "Western European"
}

pub fn name_encoding() -> &'static str {
    "File name encoding"
}

pub fn partial_list() -> &'static str {
    "Too many or too large, so only part is listed."
}

pub fn list_all() -> &'static str {
    "List all"
}

pub fn column_name() -> &'static str {
    "Name"
}

pub fn column_size() -> &'static str {
    "Size"
}

pub fn column_modified() -> &'static str {
    "Date modified"
}

pub fn footer_into(total: usize, chosen: usize, into: &str) -> String {
    let noun = if total == 1 { "item" } else { "items" };
    format!("{total} {noun}, {chosen} selected. Extract to {into}")
}

pub fn footer(total: usize) -> String {
    if total == 1 {
        "1 item".to_owned()
    } else {
        format!("{total} items")
    }
}

pub fn extract_selected() -> &'static str {
    "Extract selected"
}

pub fn not_extractable(name: &str, why: &str) -> String {
    format!("{name} (won't be extracted: {why})")
}

pub fn expand_short() -> &'static str {
    "More"
}

pub fn collapse_short() -> &'static str {
    "Less"
}
