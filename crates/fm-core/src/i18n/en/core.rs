//! fm-core 的清單、路徑、拖放、搜尋、分組、檔案動作、預覽文字（A）。

pub mod path {
    pub fn this_pc() -> &'static str {
        "This PC"
    }

    pub fn recent() -> &'static str {
        "Recent"
    }

    pub fn recycle_bin() -> &'static str {
        "Recycle Bin"
    }

    pub fn enter_path() -> &'static str {
        "Enter a path"
    }

    pub fn enter_server() -> &'static str {
        "Enter a server name"
    }

    pub fn missing_backslash(text: &str, drive: char) -> String {
        format!("“{text}” isn't a full path. Put \\ after {drive}:")
    }

    pub fn not_full(text: &str) -> String {
        format!("“{text}” isn't a full path")
    }

    pub fn remote() -> &'static str {
        "Remote"
    }
}

pub mod fileops {
    pub fn new_folder() -> &'static str {
        "New folder"
    }

    pub fn new_file(kind: &str, extension: &str) -> String {
        format!("New {kind}{extension}")
    }

    pub fn new_file_numbered(kind: &str, number: u32, extension: &str) -> String {
        format!("New {kind} ({number}){extension}")
    }

    pub fn one(name: &str) -> String {
        format!("“{name}”")
    }

    pub fn many(count: usize) -> String {
        match count {
            1 => format!("{count} item"),
            _ => format!("{count} items"),
        }
    }

    pub fn create_folder(name: &str) -> String {
        format!("Create folder “{name}”")
    }

    pub fn create_file(name: &str) -> String {
        format!("Create “{name}”")
    }

    pub fn rename(from: &str, to: &str) -> String {
        format!("Rename “{from}” to “{to}”")
    }

    pub fn copy(what: &str, into: &str) -> String {
        format!("Copy {what} to {into}")
    }

    pub fn move_to(what: &str, into: &str) -> String {
        format!("Move {what} to {into}")
    }

    pub fn recycle(what: &str) -> String {
        format!("Move {what} to Recycle Bin")
    }

    pub fn restore(count: usize) -> String {
        match count {
            1 => format!("Restore {count} item"),
            _ => format!("Restore {count} items"),
        }
    }

    pub fn purge(count: usize) -> String {
        match count {
            1 => format!("Permanently delete {count} item"),
            _ => format!("Permanently delete {count} items"),
        }
    }

    pub fn rename_many(what: &str) -> String {
        format!("Rename {what}")
    }

    pub fn extract(name: &str, into: &str) -> String {
        format!("Extract “{name}” to {into}")
    }

    pub fn compress(what: &str, name: &str) -> String {
        format!("Compress {what} to “{name}”")
    }

    pub fn undo(label: &str) -> String {
        format!("Undo: {label}")
    }

    pub fn convert_one(name: &str) -> String {
        format!("Convert “{name}”")
    }

    pub fn convert_many(count: usize) -> String {
        match count {
            1 => format!("Convert {count} image"),
            _ => format!("Convert {count} images"),
        }
    }

    pub fn save_as(name: &str, to: &str) -> String {
        format!("Save “{name}” as {to}")
    }

    pub fn split(name: &str) -> String {
        format!("Split “{name}”")
    }

    pub fn join(name: &str) -> String {
        format!("Join “{name}”")
    }

    pub fn done_create_folder(name: &str) -> String {
        format!("Created folder “{name}”")
    }

    pub fn done_create_file(name: &str) -> String {
        format!("Created “{name}”")
    }

    pub fn done_rename(name: &str) -> String {
        format!("Renamed to “{name}”")
    }

    pub fn done_copy(count: usize) -> String {
        match count {
            1 => format!("Copied {count} item"),
            _ => format!("Copied {count} items"),
        }
    }

    pub fn done_move(count: usize) -> String {
        match count {
            1 => format!("Moved {count} item"),
            _ => format!("Moved {count} items"),
        }
    }

    pub fn done_recycle(count: usize) -> String {
        match count {
            1 => format!("Moved {count} item to Recycle Bin"),
            _ => format!("Moved {count} items to Recycle Bin"),
        }
    }

    pub fn done_restore(count: usize) -> String {
        match count {
            1 => format!("Restored {count} item"),
            _ => format!("Restored {count} items"),
        }
    }

    pub fn done_purge(count: usize) -> String {
        match count {
            1 => format!("Permanently deleted {count} item"),
            _ => format!("Permanently deleted {count} items"),
        }
    }

    pub fn done_rename_many(count: usize) -> String {
        match count {
            1 => format!("Renamed {count} item"),
            _ => format!("Renamed {count} items"),
        }
    }

    pub fn done_extract() -> &'static str {
        "Extracted"
    }

    pub fn done_compress() -> &'static str {
        "Compressed"
    }

    pub fn done_images(count: usize) -> String {
        match count {
            1 => format!("Converted {count} image. The original didn't change"),
            _ => format!("Converted {count} images. The originals didn't change"),
        }
    }

    pub fn done_text_file() -> &'static str {
        "Saved as a new file. The original didn't change"
    }

    pub fn done_split() -> &'static str {
        "Split"
    }

    pub fn done_join() -> &'static str {
        "Joined"
    }

    pub fn done_undo(label: &str) -> String {
        format!("Undone: {label}")
    }

    pub fn verb_create_folder() -> &'static str {
        "Creating the folder"
    }

    pub fn verb_create_file() -> &'static str {
        "Creating the file"
    }

    pub fn verb_rename() -> &'static str {
        "Renaming"
    }

    pub fn verb_copy() -> &'static str {
        "Copying"
    }

    pub fn verb_move() -> &'static str {
        "Moving"
    }

    pub fn verb_recycle() -> &'static str {
        "Moving to Recycle Bin"
    }

    pub fn verb_restore() -> &'static str {
        "Restoring"
    }

    pub fn verb_purge() -> &'static str {
        "Permanently deleting"
    }

    pub fn verb_extract() -> &'static str {
        "Extracting"
    }

    pub fn verb_compress() -> &'static str {
        "Compressing"
    }

    pub fn verb_undo() -> &'static str {
        "Undo"
    }

    pub fn inside(inside: &str, text: &str) -> String {
        format!("{inside}: {text}")
    }

    pub fn to_folder(folder: &str) -> String {
        format!(" to {folder}")
    }

    pub fn to_original() -> &'static str {
        " to the original location"
    }

    pub fn not_done_cancelled() -> &'static str {
        "Canceled, not done"
    }

    pub fn skipped_untouched() -> &'static str {
        "Skipped, not changed"
    }

    pub fn uncertain(detail: &str) -> String {
        format!("Not sure it finished: {detail}")
    }

    pub fn with_skipped(text: &str, skipped: usize) -> String {
        format!("{text}, {skipped} skipped")
    }

    pub fn sentences(parts: &[String]) -> String {
        parts
            .iter()
            .map(|p| p.trim_end_matches(['.', ' ']))
            .collect::<Vec<_>>()
            .join(". ")
    }

    pub fn list(parts: &[String]) -> String {
        parts.join(", ")
    }

    pub fn count_done(done: usize) -> String {
        format!("{done} done")
    }

    pub fn count_skipped(skipped: usize) -> String {
        format!("{skipped} skipped as you chose")
    }

    pub fn count_rest(rest: usize) -> String {
        format!("{rest} not finished")
    }

    pub fn count_unsure(unsure: usize) -> String {
        format!("{unsure} may not have finished")
    }

    pub fn no_results() -> &'static str {
        "No results came back. Check the files yourself"
    }

    pub fn cancelled() -> &'static str {
        " (canceled)"
    }

    pub fn not_all_done(verb: &str, cancelled: &str) -> String {
        format!("{verb}{cancelled} didn't finish completely")
    }

    pub fn summary(verb: &str, cancelled: &str, parts: &str) -> String {
        format!("{verb}{cancelled}: {parts}")
    }
}

pub mod group {
    pub fn today() -> &'static str {
        "Today"
    }

    pub fn yesterday() -> &'static str {
        "Yesterday"
    }

    pub fn this_week() -> &'static str {
        "Earlier this week"
    }

    pub fn last_week() -> &'static str {
        "Last week"
    }

    pub fn this_month() -> &'static str {
        "Earlier this month"
    }

    pub fn last_month() -> &'static str {
        "Last month"
    }

    pub fn this_year() -> &'static str {
        "Earlier this year"
    }

    pub fn long_ago() -> &'static str {
        "A long time ago"
    }

    pub fn no_date() -> &'static str {
        "No date"
    }

    pub fn empty() -> &'static str {
        "Empty (0 KB)"
    }

    pub fn tiny() -> &'static str {
        "Tiny (0 - 16 KB)"
    }

    pub fn small() -> &'static str {
        "Small (16 KB - 1 MB)"
    }

    pub fn medium() -> &'static str {
        "Medium (1 - 128 MB)"
    }

    pub fn large() -> &'static str {
        "Large (128 MB - 1 GB)"
    }

    pub fn huge() -> &'static str {
        "Huge (1 - 4 GB)"
    }

    pub fn gigantic() -> &'static str {
        "Gigantic (>4 GB)"
    }

    pub fn unspecified() -> &'static str {
        "Unspecified"
    }

    pub fn han() -> &'static str {
        "Chinese characters"
    }

    pub fn other() -> &'static str {
        "Other"
    }
}

pub mod search {
    pub fn all_kinds() -> &'static str {
        "All types"
    }

    pub fn folder() -> &'static str {
        "Folders"
    }

    pub fn document() -> &'static str {
        "Documents"
    }

    pub fn picture() -> &'static str {
        "Pictures"
    }

    pub fn video() -> &'static str {
        "Videos"
    }

    pub fn audio() -> &'static str {
        "Music"
    }

    pub fn archive() -> &'static str {
        "Compressed"
    }

    pub fn program() -> &'static str {
        "Programs"
    }

    pub fn all_sizes() -> &'static str {
        "Any size"
    }
}

pub mod drag {
    pub fn blocked() -> &'static str {
        "Remote items can't be dragged from here"
    }

    pub fn items(count: usize) -> String {
        match count {
            1 => format!("{count} item"),
            _ => format!("{count} items"),
        }
    }

    pub fn recycle(count: usize) -> String {
        match count {
            1 => format!("Move {count} item to Recycle Bin"),
            _ => format!("Move {count} items to Recycle Bin"),
        }
    }

    pub fn remote_no_bin() -> &'static str {
        "Remote items can't go to Recycle Bin"
    }

    pub fn not_here() -> &'static str {
        "Can't drop here"
    }

    pub fn not_connected() -> &'static str {
        "Not connected yet"
    }

    pub fn between_hosts() -> &'static str {
        "Can't transfer directly between two hosts"
    }

    pub fn open_first() -> &'static str {
        "Open this connection first"
    }

    pub fn upload() -> &'static str {
        "Upload"
    }

    pub fn download() -> &'static str {
        "Download"
    }

    pub fn move_verb() -> &'static str {
        "Move"
    }

    pub fn copy_verb() -> &'static str {
        "Copy"
    }

    pub fn to(verb: &str, count: usize, name: &str) -> String {
        match count {
            1 => format!("{verb} {count} item to {name}"),
            _ => format!("{verb} {count} items to {name}"),
        }
    }
}

pub mod misc {
    pub fn error_code(message: &str, code: u32) -> String {
        format!("{message} (error code {code})")
    }

    pub fn image_open() -> &'static str {
        "[Image: "
    }

    pub fn image_close() -> &'static str {
        "]"
    }

    pub fn settings_unreadable(kept: &str) -> String {
        format!(
            "The settings file couldn't be read, so defaults are used. The original is kept at {kept}"
        )
    }

    pub fn lock_timeout() -> &'static str {
        "Timed out waiting for the settings file lock"
    }

    pub fn sites_unreadable(kept: &str) -> String {
        format!("The connection list couldn't be read. The original is kept at {kept}")
    }

    pub fn encrypt_failed() -> &'static str {
        "Encryption failed"
    }
}
