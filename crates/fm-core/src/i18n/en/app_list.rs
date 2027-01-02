//! fm-app 的清單、工具列、側欄、搜尋、預覽面板、對話框（A）。

pub mod actions {
    pub fn no_reply() -> &'static str {
        "No response in time"
    }

    pub fn cannot_open(name: &str, reason: &str) -> String {
        format!("Can't open “{name}”: {reason}")
    }

    pub fn waiting(place: &str) -> String {
        format!("Waiting for a response: {place}")
    }

    pub fn no_remote_window() -> &'static str {
        "Folders on remote connections can't open in a new window."
    }

    pub fn no_remote_properties() -> &'static str {
        "Remote items don't have Properties."
    }

    pub fn open_failed(why: &str) -> String {
        format!("Couldn't open: {why}")
    }

    pub fn copied_paths(count: usize) -> String {
        match count {
            1 => format!("Copied {count} path"),
            _ => format!("Copied {count} paths"),
        }
    }
}

pub mod external {
    pub fn and_more(count: usize) -> String {
        match count {
            1 => String::new(),
            _ => format!(" and others ({count} items)"),
        }
    }

    pub fn already_gone(name: &str, more: &str) -> String {
        let exists = if more.is_empty() { "exists" } else { "exist" };
        format!("“{name}”{more} no longer {exists}, so nothing was dragged out.")
    }

    pub fn not_added(why: &str) -> String {
        format!("Nothing was added: {why}")
    }

    pub fn receiving(count: usize) -> String {
        match count {
            1 => format!("Receiving {count} item"),
            _ => format!("Receiving {count} items"),
        }
    }

    pub fn receive_interrupted() -> &'static str {
        "Receiving was interrupted."
    }

    pub fn receiving_paste() -> &'static str {
        "Receiving content to paste"
    }

    pub fn cancelled() -> &'static str {
        "Canceled."
    }

    pub fn clipboard_empty() -> &'static str {
        "There are no files on the clipboard."
    }

    pub fn not_pasted(why: &str) -> String {
        format!("Nothing was pasted: {why}")
    }
}

pub mod files {
    pub fn unavailable() -> &'static str {
        "This version can't change files yet, so nothing was done."
    }

    pub fn jobs_using(count: usize) -> String {
        match count {
            1 => format!(
                "{count} task is still using this location and will fail if you disconnect."
            ),
            _ => format!(
                "{count} tasks are still using this location and will fail if you disconnect."
            ),
        }
    }

    pub fn open_files() -> &'static str {
        "Files are still open. Forcing a disconnect may lose unsaved changes."
    }

    pub fn maybe_open() -> &'static str {
        "If a program has files open here, unsaved changes may be lost."
    }

    pub fn stopping() -> &'static str {
        "Stopping and closing, so nothing new will start."
    }

    pub fn clipboard_failed(why: &str) -> String {
        format!("Couldn't put it on the clipboard: {why}")
    }

    pub fn cut_count(count: usize) -> String {
        match count {
            1 => format!("Cut {count} item. It moves when you paste"),
            _ => format!("Cut {count} items. They move when you paste"),
        }
    }

    pub fn copied_count(count: usize) -> String {
        match count {
            1 => format!("Copied {count} item"),
            _ => format!("Copied {count} items"),
        }
    }

    pub fn clipboard_unreadable() -> &'static str {
        "Couldn't read the clipboard, so nothing was pasted."
    }

    pub fn not_pasted(why: &str) -> String {
        format!("Nothing was pasted: {why}")
    }

    pub fn no_permanent_delete() -> &'static str {
        "This app doesn't permanently delete files"
    }

    pub fn text_document() -> &'static str {
        "Text Document"
    }

    pub fn wait_before_undo() -> &'static str {
        "Something is still running. Undo after it finishes."
    }

    pub fn journal_unreadable(why: &str) -> String {
        format!("Couldn't read the last operation log: {why}")
    }
}

pub mod groups {
    pub fn view_everywhere_done() -> &'static str {
        "All folders will use this view from now on."
    }
}

pub mod loading {
    pub fn lost() -> &'static str {
        "This folder is no longer available. Auto-refresh stopped."
    }

    pub fn shortcut_gone(place: &str) -> String {
        format!("The folder this shortcut points to can't be found: {place}")
    }

    pub fn read_interrupted() -> &'static str {
        "Reading was interrupted."
    }

    pub fn waiting(place: &str) -> String {
        format!("Waiting for a response: {place}")
    }

    pub fn cannot_open(place: &str, why: &str) -> String {
        format!("Can't open “{place}”: {why}")
    }

    pub fn places_unreadable(why: &str) -> String {
        format!("Couldn't read Quick access: {why}")
    }
}

pub mod window {
    pub fn settings_unreadable(error: &str) -> String {
        format!("Couldn't read the settings file ({error}), so no settings are saved this time.")
    }

    pub fn sites_unreadable(error: &str) -> String {
        format!("Couldn't read the connection list ({error}), so no settings are saved this time.")
    }

    pub fn address_hint() -> &'static str {
        "Type a path and press Enter"
    }

    pub fn filter_hint() -> &'static str {
        "Filter (Ctrl+F)"
    }

    pub fn search_computer_hint() -> &'static str {
        "Search this PC"
    }

    pub fn search_content_hint() -> &'static str {
        "Search file contents"
    }

    pub fn search_under_hint() -> &'static str {
        "Search with subfolders"
    }

    pub fn title(place: &str) -> String {
        format!("{place} - File Manager FM")
    }

    pub fn save_failed(error: &str) -> String {
        format!("Couldn't save settings: {error}")
    }
}

pub mod recent {
    pub fn clear_failed(error: &str) -> String {
        format!("Couldn't clear Recent: {error}")
    }

    pub fn remote_entry(connection: &str, text: &str) -> String {
        format!("{connection}: {text}")
    }
}

pub mod recycle {
    pub fn not_in_bin() -> &'static str {
        "Restore items from Recycle Bin before using them."
    }

    pub fn reading() -> &'static str {
        "Reading Recycle Bin…"
    }

    pub fn unfinished() -> &'static str {
        "Recycle Bin wasn't read completely."
    }

    pub fn empty() -> &'static str {
        "Recycle Bin is empty."
    }
}

pub mod rename {
    pub fn target_gone() -> &'static str {
        "The item to rename no longer exists, so it wasn't renamed."
    }
}

pub mod search {
    pub fn no_changes_here() -> &'static str {
        "You can't do that in search results. Use Open file location first."
    }

    pub fn no_changes_in_recent() -> &'static str {
        "You can't do that in Recent. Open the containing folder first."
    }

    pub fn under_remote() -> &'static str {
        "Remote (SFTP, FTP) folders can't search file contents."
    }

    pub fn under_nowhere() -> &'static str {
        "Open a folder first to search it and its subfolders."
    }

    pub fn any_date() -> &'static str {
        "Any date"
    }

    pub fn today() -> &'static str {
        "Today"
    }

    pub fn yesterday() -> &'static str {
        "Yesterday"
    }

    pub fn this_week() -> &'static str {
        "This week"
    }

    pub fn last_week() -> &'static str {
        "Last week"
    }

    pub fn this_month() -> &'static str {
        "This month"
    }

    pub fn last_month() -> &'static str {
        "Last month"
    }

    pub fn this_year() -> &'static str {
        "This year"
    }

    pub fn last_year() -> &'static str {
        "Last year"
    }

    pub fn no_answer() -> &'static str {
        "Search did not respond."
    }

    pub fn gone_from_list(name: &str) -> String {
        format!("“{name}” no longer exists and was removed from the list.")
    }

    pub fn gone_from_results(name: &str) -> String {
        format!("“{name}” no longer exists and was removed from the search results.")
    }

    pub fn failed() -> &'static str {
        "Search failed"
    }

    pub fn searching() -> &'static str {
        "Searching…"
    }

    pub fn found(total: &str) -> String {
        format!("{total} found")
    }

    pub fn first_listed(shown: &str) -> String {
        format!(", showing the first {shown}")
    }

    pub fn still_searching() -> &'static str {
        "  Searching…"
    }

    pub fn usable_now() -> &'static str {
        "you can search now, but results are incomplete"
    }

    pub fn usable_soon() -> &'static str {
        "search is available in a moment"
    }

    pub fn scanning(items: &str, can: &str) -> String {
        format!("Building the list, {items} scanned; {can}")
    }

    pub fn index_failed(why: &str) -> String {
        format!("Couldn't build the list: {why}")
    }

    pub fn shown(shown: &str) -> String {
        format!(", showing {shown}")
    }

    pub fn folders_seen(folders: &str) -> String {
        format!(" (folders checked: {folders})")
    }

    pub fn stopped_incomplete() -> &'static str {
        "  Stopped, results are incomplete"
    }

    pub fn over_limit(limit: &str) -> String {
        format!("  More than {limit}, only the first ones are listed")
    }

    pub fn skipped_large(count: u64) -> String {
        let files = if count == 1 { "file" } else { "files" };
        format!("  Skipped {count} large {files} (text over 64 MB, Office and PDF over 256 MB)")
    }

    pub fn skipped_cloud(count: u64) -> String {
        let files = if count == 1 { "file" } else { "files" };
        format!("  {count} online-only {files} not searched")
    }

    pub fn skipped_unreadable(count: u64) -> String {
        let files = if count == 1 { "file" } else { "files" };
        format!(
            "  Skipped {count} {files} that could not be opened (damaged, password or no access)"
        )
    }

    pub fn skipped_no_text(count: u64) -> String {
        let files = if count == 1 { "PDF" } else { "PDFs" };
        format!("  {count} {files} without text (scans) not searched")
    }

    pub fn hit_page(number: u32, text: &str) -> String {
        format!("Page {number}: {text}")
    }

    pub fn hit_line(line: u32, text: &str) -> String {
        format!("Line {line}: {text}")
    }

    pub fn hit_paragraph(number: u32, text: &str) -> String {
        format!("Paragraph {number}: {text}")
    }

    pub fn hit_row(sheet: &str, row: u32, text: &str) -> String {
        format!("{sheet} row {row}: {text}")
    }

    pub fn hit_slide(number: u32, text: &str) -> String {
        format!("Slide {number}: {text}")
    }

    pub fn unreadable_folders(count: u64, shown: &str) -> String {
        match count {
            1 => format!("  {shown} folder couldn't be read and was skipped"),
            _ => format!("  {shown} folders couldn't be read and were skipped"),
        }
    }
}

pub mod sizes {
    pub fn at_least() -> &'static str {
        "At least "
    }

    pub fn incomplete(size: &str) -> String {
        format!("{size} (incomplete)")
    }

    pub fn calculating() -> &'static str {
        "Calculating…"
    }

    pub fn failed() -> &'static str {
        "Can't calculate"
    }

    pub fn cannot(name: &str, why: &str) -> String {
        format!("Can't calculate the size of “{name}”: {why}")
    }
}

pub mod tree {
    pub fn no_answer() -> &'static str {
        "No response."
    }

    pub fn not_in_sidebar() -> &'static str {
        "The current location isn't inside a folder the sidebar can expand."
    }
}

pub mod chrome {
    pub fn new_tab() -> &'static str {
        "New tab (Ctrl+T)"
    }

    pub fn back() -> &'static str {
        "Back (Alt+←)"
    }

    pub fn forward() -> &'static str {
        "Forward (Alt+→)"
    }

    pub fn up() -> &'static str {
        "Up (Alt+↑)"
    }

    pub fn refresh() -> &'static str {
        "Refresh (F5)"
    }

    pub fn unpin_current() -> &'static str {
        "Unpin this folder"
    }

    pub fn pin_current() -> &'static str {
        "Pin this folder to Quick access"
    }

    pub fn dual() -> &'static str {
        "Dual pane (F9)"
    }

    pub fn downloads() -> &'static str {
        "Downloads"
    }

    pub fn ai() -> &'static str {
        "AI access"
    }

    pub fn help() -> &'static str {
        "Help (F1)"
    }

    pub fn scope_folder_short() -> &'static str {
        "Folder"
    }

    pub fn scope_under_short() -> &'static str {
        "Subfolders"
    }

    pub fn scope_content_short() -> &'static str {
        "Contents"
    }

    pub fn scope_content() -> &'static str {
        "File contents"
    }

    pub fn search_content_tip() -> &'static str {
        "Find files in this folder and subfolders whose contents include these words"
    }

    pub fn scope_computer_short() -> &'static str {
        "This PC"
    }

    pub fn scope_tip() -> &'static str {
        "Search scope"
    }

    pub fn search_under_remote() -> &'static str {
        "Search subfolders"
    }

    pub fn search_under_tip() -> &'static str {
        "Search this folder and subfolders"
    }

    pub fn scope_folder() -> &'static str {
        "This folder"
    }

    pub fn scope_under() -> &'static str {
        "Include subfolders"
    }

    pub fn scope_computer() -> &'static str {
        "This PC"
    }

    pub fn new_folder_tip() -> &'static str {
        "New folder (Ctrl+Shift+N)"
    }

    pub fn undo_tip(label: &str) -> String {
        format!("Undo: {label} (Ctrl+Z)")
    }

    pub fn nothing_to_undo() -> &'static str {
        "Nothing to undo"
    }

    pub fn quick_access() -> &'static str {
        "Quick access"
    }

    pub fn move_up() -> &'static str {
        "Move up"
    }

    pub fn move_down() -> &'static str {
        "Move down"
    }

    pub fn unpin() -> &'static str {
        "Unpin"
    }

    pub fn local_disks() -> &'static str {
        "Local disks"
    }

    pub fn network_places() -> &'static str {
        "Network locations"
    }

    pub fn map_drive() -> &'static str {
        "Map network drive"
    }

    pub fn server_hint() -> &'static str {
        "Type \\\\server in the address bar, then select the pin"
    }

    pub fn waiting() -> &'static str {
        "Waiting for a response…"
    }

    pub fn reading() -> &'static str {
        "Loading…"
    }

    pub fn unreadable(message: &str) -> String {
        format!("Couldn't read: {message}")
    }

    pub fn retry() -> &'static str {
        "Retry"
    }

    pub fn selected_count(count: usize) -> String {
        format!(", {count} selected")
    }

    pub fn items(count: usize) -> String {
        match count {
            1 => format!("{count} item"),
            _ => format!("{count} items"),
        }
    }

    pub fn shown_of(shown: usize, total: usize) -> String {
        match total {
            1 => format!("{shown} of {total} item"),
            _ => format!("{shown} of {total} items"),
        }
    }

    pub fn selected_size(size: &str) -> String {
        format!(" ({size})")
    }

    pub fn status_loading() -> &'static str {
        "  Loading…"
    }

    pub fn status_waiting() -> &'static str {
        "  Waiting for a response…"
    }

    pub fn status_incomplete() -> &'static str {
        "  List incomplete"
    }

    pub fn thumb_small() -> &'static str {
        "S"
    }

    pub fn thumb_medium() -> &'static str {
        "M"
    }

    pub fn thumb_large() -> &'static str {
        "L"
    }

    pub fn free(size: &str) -> String {
        format!("{size} free")
    }

    pub fn ai_connected() -> &'static str {
        "AI connected"
    }

    pub fn ai_ready() -> &'static str {
        "AI ready"
    }

    pub fn hidden_files() -> &'static str {
        "Hidden"
    }

    pub fn show_hidden_tip() -> &'static str {
        "Show hidden files (Ctrl+H)"
    }

    pub fn view_details() -> &'static str {
        "Details"
    }

    pub fn view_compact() -> &'static str {
        "Compact"
    }

    pub fn view_list() -> &'static str {
        "List"
    }

    pub fn view_thumbs() -> &'static str {
        "Thumbnails"
    }
}

pub mod mass_rename {
    pub fn found(count: usize, extension: &str) -> String {
        format!(
            "The names of {count} files in this folder changed to .{extension} within 1 minute, and File Manager did not do it. If neither you nor a program of yours did, unplug the network cable first, then get someone to look."
        )
    }
}

pub mod common {
    pub fn got_it() -> &'static str {
        "Got it"
    }
}

pub mod dialogs {
    pub fn batch_replace() -> &'static str {
        "Replace text"
    }

    pub fn batch_affix() -> &'static str {
        "Add before or after"
    }

    pub fn batch_date() -> &'static str {
        "Date"
    }

    pub fn batch_text() -> &'static str {
        "Edit list"
    }

    pub fn batch_presets() -> &'static str {
        "Presets"
    }

    pub fn regex() -> &'static str {
        "Regular expression"
    }

    pub fn date_source() -> &'static str {
        "Date from"
    }

    pub fn date_modified() -> &'static str {
        "Modified"
    }

    pub fn date_taken() -> &'static str {
        "Date taken"
    }

    pub fn date_place() -> &'static str {
        "Position"
    }

    pub fn date_before() -> &'static str {
        "Before name"
    }

    pub fn date_after() -> &'static str {
        "After name"
    }

    pub fn date_whole() -> &'static str {
        "Replace name"
    }

    pub fn date_format() -> &'static str {
        "Format"
    }

    pub fn separator() -> &'static str {
        "Separator"
    }

    pub fn text_hint() -> &'static str {
        "One name per line, in the order shown below. You can paste a column from Excel."
    }

    pub fn preset_save() -> &'static str {
        "Save current"
    }

    pub fn preset_none() -> &'static str {
        "No presets saved yet."
    }

    pub fn preset_hint() -> &'static str {
        "Click a name to use it. Saving under the same name replaces it."
    }

    pub fn preset_full() -> &'static str {
        "You can keep up to 20 presets. Delete one first."
    }

    pub fn preset_no_text() -> &'static str {
        "Names typed in \"Edit list\" belong to these items only and can't be saved."
    }

    pub fn batch_number() -> &'static str {
        "Numbering"
    }

    pub fn find() -> &'static str {
        "Find"
    }

    pub fn replace_with() -> &'static str {
        "Replace with"
    }

    pub fn prefix() -> &'static str {
        "Add to start"
    }

    pub fn suffix() -> &'static str {
        "Add to end"
    }

    pub fn new_name() -> &'static str {
        "New name"
    }

    pub fn start_number() -> &'static str {
        "Start number"
    }

    pub fn digits() -> &'static str {
        "Digits"
    }

    pub fn stem_only() -> &'static str {
        "Change the name only (keep the extension)"
    }

    pub fn ignore_case() -> &'static str {
        "Ignore case"
    }

    pub fn batch_problems(count: usize) -> String {
        match count {
            1 => format!("{count} problem. Fix it to continue"),
            _ => format!("{count} problems. Fix them to continue"),
        }
    }

    pub fn batch_changes(count: usize) -> String {
        match count {
            1 => format!("{count} item will change; unchanged ones are skipped"),
            _ => format!("{count} items will change; unchanged ones are skipped"),
        }
    }

    pub fn batch_title(count: usize) -> String {
        match count {
            1 => format!("Rename {count} item"),
            _ => format!("Rename {count} items"),
        }
    }

    pub fn ok() -> &'static str {
        "OK"
    }

    pub fn ai_allow() -> &'static str {
        "Let AI connect:"
    }

    pub fn ai_off() -> &'static str {
        "Off"
    }

    pub fn ai_on() -> &'static str {
        "On"
    }

    pub fn ai_title() -> &'static str {
        "AI access"
    }

    pub fn ai_local_note() -> &'static str {
        "Only checked actions are allowed. Local files: AI can use only files in these folders: view names and contents, extract, compress and mount ISOs. What it does is listed in the task bar and can be canceled. Deleting, renaming and moving can only be proposed (off by default); nothing happens until you press OK."
    }

    pub fn ai_remote_note() -> &'static str {
        "Remote servers: AI can list, download and upload. Renaming, deleting, moving or overwriting opens a prompt and runs only if you select OK."
    }

    pub fn ai_error(error: &str) -> String {
        format!("Couldn't start: {error}")
    }

    pub fn ai_close() -> &'static str {
        "Close"
    }

    pub fn can_do() -> &'static str {
        "Allowed:"
    }

    pub fn remove() -> &'static str {
        "Remove"
    }

    pub fn no_folders() -> &'static str {
        "No folders are allowed yet, so AI can't see files on this PC."
    }

    pub fn folder_already() -> &'static str {
        "The current folder is already in the list."
    }

    pub fn folder_not_allowed() -> &'static str {
        "This page can't be added (This PC, for example). Close this window, go to the folder you want to allow, then come back."
    }

    pub fn allowed_folders() -> &'static str {
        "Allowed folders"
    }

    pub fn add_current() -> &'static str {
        "Add current folder"
    }

    pub fn ai_mounted(root: &str, iso: &str) -> String {
        format!("Mounted by AI (usable until ejected): {root}  {iso}")
    }

    pub fn paste_command() -> &'static str {
        "Paste this command into Claude Code"
    }

    pub fn copy() -> &'static str {
        "Copy"
    }

    pub fn denied(why: &str) -> String {
        format!("Not allowed: {why}")
    }

    pub fn no_requests() -> &'static str {
        "No requests yet."
    }

    pub fn open_log() -> &'static str {
        "Open log"
    }

    pub fn clear_log() -> &'static str {
        "Clear log"
    }

    pub fn recent_requests() -> &'static str {
        "Recent requests"
    }

    pub fn connections() -> &'static str {
        "Connections"
    }

    pub fn auto() -> &'static str {
        "Auto"
    }

    pub fn fixed() -> &'static str {
        "Set"
    }

    pub fn connection_range() -> &'static str {
        "1 to 32"
    }

    pub fn download_title() -> &'static str {
        "Download file"
    }

    pub fn url() -> &'static str {
        "URL"
    }

    pub fn save_to() -> &'static str {
        "Save to"
    }

    pub fn sha_note() -> &'static str {
        "SHA-256 is the file's checksum. Fill it in only if the site provides one. Downloaded files aren't opened automatically."
    }

    pub fn start_download() -> &'static str {
        "Start download"
    }

    pub fn downloading_all_resume(count: usize) -> String {
        match count {
            1 => format!(
                "{count} download is still running. Progress is kept when you close; select Resume next time to continue."
            ),
            _ => format!(
                "{count} downloads are still running. Progress is kept when you close; select Resume next time to continue."
            ),
        }
    }

    pub fn downloading_none_resume(count: usize) -> String {
        match count {
            1 => format!(
                "{count} download is still running and can't resume. Selecting Resume next time starts it over."
            ),
            _ => format!(
                "{count} downloads are still running and can't resume. Selecting Resume next time starts them over."
            ),
        }
    }

    pub fn downloading_some_resume(count: usize, single: usize) -> String {
        format!(
            "{count} downloads are still running. Select Resume next time to continue; {single} of them can't resume and will start over."
        )
    }

    pub fn still_downloading() -> &'static str {
        "Downloads are still running"
    }

    pub fn stay() -> &'static str {
        "Don't close"
    }

    pub fn close_app() -> &'static str {
        "Close app"
    }
}

pub mod overlay {
    pub fn folder() -> &'static str {
        "Folder"
    }

    pub fn size_unknown() -> &'static str {
        "Unknown size"
    }

    pub fn facts(size: &str, time: &str) -> String {
        format!("{size}  {time}")
    }

    pub fn empty_bin_title() -> &'static str {
        "Empty Recycle Bin?"
    }

    pub fn empty_ok() -> &'static str {
        "Empty"
    }

    pub fn purge_title() -> &'static str {
        "Permanently delete?"
    }

    pub fn purge_ok() -> &'static str {
        "Delete permanently"
    }

    pub fn purge_one(name: &str, size: &str) -> String {
        format!("“{name}” ({size})")
    }

    pub fn purge_many(count: usize, size: &str) -> String {
        match count {
            1 => format!("{count} item, {size} total"),
            _ => format!("{count} items, {size} total"),
        }
    }

    pub fn no_way_back() -> &'static str {
        "This can't be undone."
    }

    pub fn missing_not_included(why: &str) -> String {
        format!("{why} Items there aren't included.")
    }

    pub fn cancel() -> &'static str {
        "Cancel"
    }

    pub fn look_first() -> &'static str {
        "Check before continuing"
    }

    pub fn some_blocked() -> &'static str {
        "Some items can't be processed"
    }

    pub fn found(name: &str, text: &str) -> String {
        format!("{name}: {text}")
    }

    pub fn continue_question() -> &'static str {
        "Continue?"
    }

    pub fn extract_rest_question() -> &'static str {
        "Extract the rest?"
    }

    pub fn rest_question(count: usize) -> String {
        match count {
            1 => format!("Continue with the other {count} item?"),
            _ => format!("Continue with the other {count} items?"),
        }
    }

    pub fn continue_button() -> &'static str {
        "Continue"
    }

    pub fn skip() -> &'static str {
        "Skip"
    }

    pub fn keep_both() -> &'static str {
        "Keep both"
    }

    pub fn replace() -> &'static str {
        "Replace"
    }

    pub fn apply_all() -> &'static str {
        "Apply to all:"
    }

    pub fn conflicts_title(count: usize) -> String {
        match count {
            1 => format!("{count} item has the same name"),
            _ => format!("{count} items have the same name"),
        }
    }

    pub fn replace_note_extract() -> &'static str {
        "Replace: old files go to Recycle Bin. In folders, only files with the same name are replaced; others stay."
    }

    pub fn replace_note() -> &'static str {
        "Replace: the old item goes to Recycle Bin. Folders are replaced entirely, not merged."
    }

    pub fn extension_title() -> &'static str {
        "Change extension?"
    }

    pub fn extension_warning() -> &'static str {
        "If you change the file name extension, the file might not open. Change it anyway?"
    }

    pub fn extension_back() -> &'static str {
        "Keep editing"
    }

    pub fn extension_confirm() -> &'static str {
        "Change anyway"
    }

    pub fn closing_title() -> &'static str {
        "Tasks are still running"
    }

    pub fn closing_count(count: usize) -> String {
        match count {
            1 => format!("{count} task is still running. How do you want to close?"),
            _ => format!("{count} tasks are still running. How do you want to close?"),
        }
    }

    /// Nothing is running: everything is paused or queued.
    pub fn closing_unfinished(count: usize, paused: usize, queued: usize) -> String {
        let parts: Vec<String> = [(paused, "paused"), (queued, "queued")]
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}"))
            .collect();
        let tasks = match count {
            1 => "1 task isn't".to_owned(),
            _ => format!("{count} tasks aren't"),
        };
        format!(
            "{tasks} finished ({}). How do you want to close?",
            parts.join(", ")
        )
    }

    pub fn stalled() -> &'static str {
        "A task isn't responding. If you close now, it's unclear whether it finished; it will be listed next time."
    }

    pub fn close_now() -> &'static str {
        "Close now"
    }

    pub fn stay() -> &'static str {
        "Don't close"
    }

    pub fn stop_close() -> &'static str {
        "Stop and close"
    }

    pub fn resume_close() -> &'static str {
        "Resume and finish"
    }

    pub fn wait_close() -> &'static str {
        "Wait to finish"
    }

    pub fn unfinished_line(time: &str, label: &str) -> String {
        format!("{time}  {label}")
    }

    pub fn more(count: usize) -> String {
        format!("…and {count} more")
    }

    pub fn unfinished_title() -> &'static str {
        "Some tasks didn't finish last time"
    }

    pub fn unfinished_note() -> &'static str {
        "The app won't redo them automatically. Check the files on both sides."
    }

    pub fn got_it() -> &'static str {
        "Got it"
    }

    pub fn side_folder(label: &str, folder: &str) -> String {
        format!("  {label}: {folder}")
    }

    pub fn folder_mark() -> &'static str {
        " (folder)"
    }

    pub fn remote_old_gone() -> &'static str {
        "The old remote file will be permanently lost"
    }

    pub fn same_names_replaced() -> &'static str {
        "Same-named files are replaced, others stay"
    }

    pub fn folder_swapped() -> &'static str {
        "Replaced entirely; old goes to Recycle Bin"
    }

    pub fn old_to_bin() -> &'static str {
        "The old one goes to Recycle Bin"
    }

    pub fn incoming(facts: &str) -> String {
        format!("Incoming: {facts}")
    }

    pub fn from() -> &'static str {
        "From"
    }

    pub fn existing(facts: &str) -> String {
        format!("Existing: {facts}")
    }

    pub fn at() -> &'static str {
        "In"
    }
}

pub mod pane {
    pub fn find_name(text: &str) -> String {
        format!("Find name: {text}")
    }

    pub fn offline() -> &'static str {
        "Disconnected"
    }

    pub fn reconnect() -> &'static str {
        "Reconnect"
    }

    pub fn incomplete() -> &'static str {
        "List incomplete"
    }

    pub fn retry() -> &'static str {
        "Retry"
    }

    pub fn banner(head: &str, why: &str) -> String {
        format!("{head}: {why}")
    }

    pub fn search_failed() -> &'static str {
        "Search failed"
    }

    pub fn searching() -> &'static str {
        "Searching…"
    }

    pub fn search_stopped() -> &'static str {
        "Search stopped"
    }

    pub fn no_match_search(text: &str) -> String {
        format!("No items match “{text}”")
    }

    pub fn no_recent() -> &'static str {
        "No recent items yet"
    }

    pub fn recording_off() -> &'static str {
        "Recording is off"
    }

    pub fn not_connected() -> &'static str {
        "Not connected yet"
    }

    pub fn loading() -> &'static str {
        "Loading…"
    }

    pub fn waiting() -> &'static str {
        "Waiting for a response…"
    }

    pub fn unreachable() -> &'static str {
        "Can't connect"
    }

    pub fn access_denied() -> &'static str {
        "Access denied"
    }

    pub fn not_found() -> &'static str {
        "Not found"
    }

    pub fn server_busy() -> &'static str {
        "This server is busy"
    }

    pub fn unreadable() -> &'static str {
        "Can't read"
    }

    pub fn folder_empty() -> &'static str {
        "This folder is empty"
    }

    pub fn no_match_filter(text: &str) -> String {
        format!("No items match “{text}”")
    }

    pub fn click_connect() -> &'static str {
        "Click to connect"
    }

    pub fn kind() -> &'static str {
        "Type"
    }

    pub fn name() -> &'static str {
        "Name"
    }

    pub fn size() -> &'static str {
        "Size"
    }

    pub fn date_modified() -> &'static str {
        "Date modified"
    }

    pub fn busy() -> &'static str {
        "Working…"
    }
}

pub mod marks {
    pub fn program() -> &'static str {
        "Program"
    }

    pub fn program_tip() -> &'static str {
        "The name looks like a document or picture, but this is a program or script. Opening it may run it."
    }

    pub fn shortcut() -> &'static str {
        "Shortcut"
    }

    pub fn shortcut_tip() -> &'static str {
        "This is a shortcut. Opening it opens whatever it points to, which may not be the kind of file named."
    }

    pub fn hidden() -> &'static str {
        "Hidden characters"
    }

    pub fn hidden_tip() -> &'static str {
        "The name contains right-to-left override characters, so the order you see may be fake. ⟨U+…⟩ shows where they are."
    }
}

pub mod shortcut {
    pub fn target() -> &'static str {
        "Target"
    }

    pub fn arguments() -> &'static str {
        "Arguments"
    }

    pub fn no_target() -> &'static str {
        "(not an ordinary path)"
    }

    pub fn no_arguments() -> &'static str {
        "(none)"
    }

    pub fn elsewhere() -> &'static str {
        "On another computer"
    }

    pub fn runs_command() -> &'static str {
        "Caution: this shortcut runs a command"
    }

    pub fn many_blanks() -> &'static str {
        "Caution: the arguments hide a lot of blank space"
    }

    pub fn long_arguments() -> &'static str {
        "Caution: the arguments are unusually long"
    }
}

pub mod drive {
    pub fn usage() -> &'static str {
        "Used"
    }

    pub fn free_total() -> &'static str {
        "Free / total"
    }

    pub fn format() -> &'static str {
        "Format"
    }

    pub fn disk() -> &'static str {
        "Disk"
    }

    pub fn space(free: &str, total: &str) -> String {
        format!("{free} / {total}")
    }

    pub fn free_of(free: &str, total: &str) -> String {
        format!("{free} free of {total}")
    }

    pub fn model_and_kind(model: &str, kind: &str) -> String {
        format!("{model}, {kind}")
    }

    pub fn and() -> &'static str {
        "; "
    }

    pub fn network() -> &'static str {
        "Network drive"
    }

    pub fn hdd() -> &'static str {
        "HDD"
    }

    pub fn spaces() -> &'static str {
        "Storage Spaces"
    }

    pub fn model() -> &'static str {
        "Model"
    }

    pub fn bus() -> &'static str {
        "Connection"
    }

    pub fn capacity() -> &'static str {
        "Capacity"
    }

    pub fn others() -> &'static str {
        "Other drives on it"
    }

    pub fn none() -> &'static str {
        "None"
    }

    pub fn health() -> &'static str {
        "Health"
    }

    pub fn healthy() -> &'static str {
        "Healthy"
    }

    pub fn warning() -> &'static str {
        "Needs attention"
    }

    pub fn unreadable() -> &'static str {
        "Unavailable"
    }

    pub fn reading() -> &'static str {
        "Reading…"
    }

    pub fn nth(n: usize, count: usize) -> String {
        format!("{n} of {count}")
    }
}

pub mod preview {
    pub fn folded() -> &'static str {
        "Widen the window to see the preview"
    }

    pub fn word() -> &'static str {
        "Content only; open in Word for the real layout"
    }

    pub fn cut() -> &'static str {
        "Large file. Only the beginning is shown."
    }

    pub fn page_cut() -> &'static str {
        "Page is too large. Only part of it is shown."
    }

    pub fn web() -> &'static str {
        "This file is actually a web page"
    }

    pub fn kind() -> &'static str {
        "Type"
    }

    pub fn bytes(size: &str, bytes: &str) -> String {
        format!("{size} ({bytes} bytes)")
    }

    pub fn size() -> &'static str {
        "Size"
    }

    pub fn modified() -> &'static str {
        "Date modified"
    }

    pub fn remote_folder() -> &'static str {
        "Remote folder"
    }

    pub fn location() -> &'static str {
        "Location"
    }

    pub fn remote_large(size: &str) -> String {
        format!("This picture is {size} and wasn't fetched automatically.")
    }

    pub fn fetch() -> &'static str {
        "Fetch and show"
    }

    pub fn stop() -> &'static str {
        "Cancel"
    }

    pub fn offline() -> &'static str {
        "Not connected, so there's no preview."
    }

    pub fn no_kind() -> &'static str {
        "There's no preview for this kind of file."
    }

    pub fn too_large() -> &'static str {
        "Larger than 256 MB. Download it to view it."
    }

    pub fn no_remote() -> &'static str {
        "Open the folder that holds this file to preview it."
    }

    pub fn no_folder() -> &'static str {
        "Folders don't have a content preview."
    }

    pub fn cloud_only() -> &'static str {
        "This file is online-only. Preview won't download it."
    }

    pub fn encoding() -> &'static str {
        "Encoding"
    }

    pub fn web_failed() -> &'static str {
        "Couldn't draw the web page"
    }

    pub fn source_shown(why: &str) -> String {
        format!("{why}. Showing the source.")
    }

    pub fn bad_picture() -> &'static str {
        "The image data is damaged."
    }

    pub fn empty_sheet() -> &'static str {
        "This sheet has no data."
    }

    pub fn dimensions() -> &'static str {
        "Dimensions"
    }

    pub fn page_previous() -> &'static str {
        "Previous page"
    }

    pub fn page_next() -> &'static str {
        "Next page"
    }

    pub fn slide_previous() -> &'static str {
        "Previous slide"
    }

    pub fn slide_next() -> &'static str {
        "Next slide"
    }

    pub fn page_of(page: usize, pages: usize) -> String {
        format!("Page {page} of {pages}")
    }

    pub fn slide_of(page: usize, pages: usize) -> String {
        format!("Slide {page} of {pages}")
    }

    pub fn tab_web() -> &'static str {
        "Web page"
    }

    pub fn tab_source() -> &'static str {
        "Source"
    }

    pub fn close_tip() -> &'static str {
        "Close preview (Space)"
    }

    pub fn title() -> &'static str {
        "Preview"
    }

    pub fn pick() -> &'static str {
        "Select a file to preview"
    }

    pub fn log_top() -> &'static str {
        "Start"
    }

    pub fn log_end() -> &'static str {
        "Jump to end"
    }

    pub fn loading() -> &'static str {
        "Loading preview…"
    }

    pub fn load() -> &'static str {
        "Load preview"
    }
}

pub mod search_bar {
    pub fn kind() -> &'static str {
        "Type"
    }

    pub fn modified() -> &'static str {
        "Date modified"
    }

    pub fn size() -> &'static str {
        "Size"
    }

    pub fn stop() -> &'static str {
        "Stop"
    }

    pub fn stop_tip() -> &'static str {
        "Stop searching and keep the results"
    }

    pub fn clear_recent_title() -> &'static str {
        "Clear Recent?"
    }

    pub fn clear_recent_note() -> &'static str {
        "Clears the list of recently opened files and visited folders. The files themselves aren't touched."
    }

    pub fn clear() -> &'static str {
        "Clear"
    }

    pub fn bin_empty() -> &'static str {
        "Recycle Bin is empty"
    }

    pub fn bin_hint() -> &'static str {
        "Deleted files are here and can be restored"
    }

    pub fn restore() -> &'static str {
        "Restore"
    }

    pub fn purge() -> &'static str {
        "Delete permanently"
    }

    pub fn empty_bin() -> &'static str {
        "Empty Recycle Bin"
    }

    pub fn recent_note() -> &'static str {
        "Recently opened files and visited folders, stored only on this PC"
    }

    pub fn record() -> &'static str {
        "Record"
    }

    pub fn record_tip() -> &'static str {
        "Keep recording?"
    }

    pub fn clear_all_tip() -> &'static str {
        "Clear everything"
    }
}
