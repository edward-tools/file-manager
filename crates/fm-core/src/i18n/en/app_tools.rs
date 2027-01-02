//! fm-app 的工具箱、批次改名、Git（D）。

pub fn changed_since_scan(count: usize) -> String {
    let count_word0 = if count == 1 { "file" } else { "files" };
    let was = if count == 1 { "wasn't" } else { "weren't" };
    format!("{count} {count_word0} changed or disappeared after the scan and {was} touched.")
}

pub fn cancel() -> &'static str {
    "Cancel"
}

pub fn close() -> &'static str {
    "Close"
}

pub fn name_why(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("{name} ({why})")
}

pub mod batch {
    pub fn preset_name() -> &'static str {
        "Preset name"
    }

    pub fn reading_taken() -> &'static str {
        "Reading dates taken…"
    }

    pub fn find() -> &'static str {
        "Find"
    }

    pub fn replace_with() -> &'static str {
        "Replace with (can be empty)"
    }

    pub fn prefix() -> &'static str {
        "Add to start"
    }

    pub fn suffix() -> &'static str {
        "Add to end"
    }

    pub fn new_name() -> &'static str {
        "New name (can be empty)"
    }
}

pub mod git {
    pub fn detached(branch: impl std::fmt::Display) -> String {
        format!("Git: detached at {branch}")
    }

    pub fn branch(branch: impl std::fmt::Display) -> String {
        format!("Git: {branch}")
    }

    pub fn changed() -> &'static str {
        "Modified"
    }

    pub fn added() -> &'static str {
        "Added"
    }

    pub fn untracked() -> &'static str {
        "Untracked"
    }

    pub fn deleted() -> &'static str {
        "Deleted"
    }

    pub fn clean() -> &'static str {
        "No changes"
    }
}

pub mod drive {
    pub fn connect_failed(why: impl std::fmt::Display) -> String {
        format!("Couldn't map the network drive: {why}")
    }

    pub fn busy(jobs: usize, name: impl std::fmt::Display) -> String {
        let jobs_word0 = if jobs == 1 { "task is" } else { "tasks are" };
        let after = if jobs == 1 {
            "it finishes"
        } else {
            "they finish"
        };
        format!(r#"{jobs} {jobs_word0} still using "{name}". Eject it after {after}."#)
    }

    pub fn ejecting() -> &'static str {
        "Ejecting…"
    }

    pub fn ejected(name: impl std::fmt::Display) -> String {
        format!(r#""{name}" was ejected and can be removed."#)
    }

    pub fn no_answer() -> &'static str {
        "No response."
    }

    pub fn eject_failed(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!(r#"Couldn't eject "{name}": {why}"#)
    }

    pub fn disconnecting() -> &'static str {
        "Disconnecting…"
    }

    pub fn disconnected(name: impl std::fmt::Display) -> String {
        format!("Disconnected: {name}")
    }

    pub fn disconnect_failed(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!(r#"Couldn't disconnect "{name}": {why}"#)
    }

    pub fn disconnect_no_answer(name: impl std::fmt::Display) -> String {
        format!(r#"Couldn't disconnect "{name}": no response."#)
    }
}

pub mod image {
    pub fn quality_hint() -> &'static str {
        "1–100"
    }

    pub fn percent() -> &'static str {
        "Percent"
    }

    pub fn width_hint() -> &'static str {
        "Width (can be empty)"
    }

    pub fn height_hint() -> &'static str {
        "Height (can be empty)"
    }

    pub fn bad_quality() -> &'static str {
        "Enter a JPG quality from 1 to 100."
    }

    pub fn bad_percent() -> &'static str {
        "Enter a whole number greater than 0 for the percentage."
    }

    pub fn need_side() -> &'static str {
        "Enter a width or a height."
    }

    pub fn bad_size() -> &'static str {
        "Width and height must be whole numbers greater than 0."
    }

    pub fn title_one(name: impl std::fmt::Display) -> String {
        format!("Picture: {name}")
    }

    pub fn title_many(count: usize) -> String {
        format!("Pictures: {count} processed together")
    }

    pub fn same_format() -> &'static str {
        "Same as original"
    }

    pub fn keep_size() -> &'static str {
        "Original size"
    }

    pub fn fit() -> &'static str {
        "Width and height (keep aspect ratio)"
    }

    pub fn no_turn() -> &'static str {
        "No rotation"
    }

    pub fn turn_right() -> &'static str {
        "Right 90°"
    }

    pub fn turn_left() -> &'static str {
        "Left 90°"
    }

    pub fn flip_horizontal() -> &'static str {
        "Flip horizontal"
    }

    pub fn flip_vertical() -> &'static str {
        "Flip vertical"
    }

    pub fn save_as() -> &'static str {
        "Save as type"
    }

    pub fn quality() -> &'static str {
        "JPG quality"
    }

    pub fn size() -> &'static str {
        "Size"
    }

    pub fn width() -> &'static str {
        "Width (pixels)"
    }

    pub fn height() -> &'static str {
        "Height (pixels)"
    }

    pub fn rotate() -> &'static str {
        "Rotate"
    }

    pub fn flip() -> &'static str {
        "Flip"
    }

    pub fn note() -> &'static str {
        "New files are saved next to the originals, which don't change; names get a number if taken. Phone photos are turned the right way up."
    }

    pub fn webp_note() -> &'static str {
        "WebP can only be saved lossless, so files may be larger than JPG."
    }

    pub fn start() -> &'static str {
        "Start"
    }
}

pub mod shell {
    pub fn failed(what: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("{what}: {why}")
    }

    pub fn putty_key() -> &'static str {
        "Windows' ssh can't read PPK keys. Convert the key to OpenSSH format."
    }

    pub fn terminal() -> &'static str {
        "Couldn't open the terminal"
    }

    pub fn window() -> &'static str {
        "Couldn't open a new window"
    }

    pub fn open() -> &'static str {
        "Couldn't open"
    }

    pub fn not_run() -> &'static str {
        "Didn't run"
    }

    pub fn properties() -> &'static str {
        "Couldn't open Properties"
    }

    pub fn shortcuts_made(count: usize) -> String {
        let count_word0 = if count == 1 { "shortcut" } else { "shortcuts" };
        format!("Created {count} {count_word0}")
    }

    pub fn no_shortcuts() -> &'static str {
        "Couldn't create shortcuts"
    }

    pub fn sent(name: impl std::fmt::Display) -> String {
        format!(r#"Sent to "{name}""#)
    }

    pub fn not_sent() -> &'static str {
        "Couldn't send"
    }

    pub fn wallpaper_set() -> &'static str {
        "Set as desktop background"
    }

    pub fn no_wallpaper() -> &'static str {
        "Couldn't set as desktop background"
    }

    pub fn names_copied(count: usize) -> String {
        let count_word0 = if count == 1 {
            "file name"
        } else {
            "file names"
        };
        format!("Copied {count} {count_word0}")
    }
}

pub mod hash {
    pub fn paste() -> &'static str {
        "Paste the SHA-256 to compare"
    }

    pub fn copied() -> &'static str {
        "SHA-256 copied"
    }

    pub fn computing() -> &'static str {
        "Calculating…"
    }

    pub fn progress(
        percent: f64,
        done: impl std::fmt::Display,
        total: impl std::fmt::Display,
    ) -> String {
        format!("Calculating… {percent:.0}% ({done}/{total})")
    }

    pub fn failed(why: impl std::fmt::Display) -> String {
        format!("Couldn't calculate: {why}")
    }

    pub fn matches() -> &'static str {
        "Match"
    }

    pub fn differs() -> &'static str {
        "Doesn't match"
    }

    pub fn not_sha() -> &'static str {
        "What you pasted isn't a SHA-256"
    }

    pub fn copy() -> &'static str {
        "Copy"
    }
}

pub mod holders {
    pub fn see_in_task_manager() -> &'static str {
        "See who in Task Manager TM"
    }

    pub fn no_task_manager() -> &'static str {
        "Couldn't open Task Manager TM"
    }

    pub fn no_answer() -> &'static str {
        "No response to the query."
    }

    pub fn title() -> &'static str {
        "What's using this file"
    }

    pub fn looking() -> &'static str {
        "Checking…"
    }

    pub fn none() -> &'static str {
        "No program is using this file."
    }

    pub fn holder(name: impl std::fmt::Display, pid: impl std::fmt::Display) -> String {
        format!("{name} (PID {pid})")
    }

    pub fn failed(why: impl std::fmt::Display) -> String {
        format!("Couldn't check: {why}")
    }

    pub fn note() -> &'static str {
        "This only lists them; no program is closed. Programs of other users or the system may not show."
    }

    pub fn again() -> &'static str {
        "Check again"
    }
}

pub mod progress {
    pub fn preparing() -> &'static str {
        "Preparing…"
    }

    pub fn of(
        text: impl std::fmt::Display,
        done: impl std::fmt::Display,
        total: impl std::fmt::Display,
    ) -> String {
        format!("{text}  {done}/{total}")
    }

    pub fn done(text: impl std::fmt::Display, done: impl std::fmt::Display) -> String {
        format!("{text}  {done}")
    }

    pub fn bytes(
        text: impl std::fmt::Display,
        done: impl std::fmt::Display,
        total: impl std::fmt::Display,
    ) -> String {
        format!("{text} ({done}/{total})")
    }
}

pub mod dup {
    pub fn selected(count: usize) -> String {
        let count_word0 = if count == 1 {
            "selected item"
        } else {
            "selected items"
        };
        format!("{count} {count_word0}")
    }

    pub fn title() -> &'static str {
        "Find duplicate files"
    }

    pub fn none(scanned: u64) -> String {
        let scanned_word0 = if scanned == 1 { "file" } else { "files" };
        format!("Checked {scanned} {scanned_word0}; no duplicate contents.")
    }

    pub fn found(scanned: u64, groups: usize, wasted: impl std::fmt::Display) -> String {
        let scanned_word0 = if scanned == 1 { "file" } else { "files" };
        let groups_word1 = if groups == 1 { "set" } else { "sets" };
        format!(
            "Checked {scanned} {scanned_word0}: {groups} {groups_word1} of duplicates, {wasted} extra. Nothing is selected."
        )
    }

    pub fn hard_links(count: u64) -> String {
        let count_word0 = if count == 1 {
            "hard link"
        } else {
            "hard links"
        };
        format!(
            "Also {count} {count_word0} (other names of the same file), not counted as duplicates."
        )
    }

    pub fn skipped(
        count: usize,
        names: impl std::fmt::Display,
        more: impl std::fmt::Display,
    ) -> String {
        let count_word0 = if count == 1 { "item" } else { "items" };
        format!("Couldn't compare {count} {count_word0}: {names}{more}")
    }

    pub fn emptied(count: usize) -> String {
        let count_word0 = if count == 1 { "set" } else { "sets" };
        format!(
            "In {count} {count_word0} every copy is selected: none of that content will remain."
        )
    }

    pub fn chosen(count: usize, size: impl std::fmt::Display) -> String {
        let count_word0 = if count == 1 { "file" } else { "files" };
        format!("{count} {count_word0} selected ({size})")
    }

    pub fn nothing() -> &'static str {
        "No files selected"
    }

    pub fn check_newer() -> &'static str {
        "Select newer"
    }

    pub fn check_none() -> &'static str {
        "Clear all"
    }

    pub fn recycle() -> &'static str {
        "Move to Recycle Bin"
    }

    pub fn group(number: usize, count: usize, size: impl std::fmt::Display) -> String {
        format!("Set {number}: {count} identical files, {size} each")
    }
}

pub mod compare {
    pub fn side(label: impl std::fmt::Display, path: impl std::fmt::Display) -> String {
        format!("{label}: {path}")
    }

    pub fn title() -> &'static str {
        "Compare two folders"
    }

    pub fn left() -> &'static str {
        "Left"
    }

    pub fn right() -> &'static str {
        "Right"
    }

    pub fn contents() -> &'static str {
        "Compare contents (otherwise only size and date modified)"
    }

    pub fn left_only() -> &'static str {
        "Left only"
    }

    pub fn right_only() -> &'static str {
        "Right only"
    }

    pub fn different() -> &'static str {
        "Different content"
    }

    pub fn same() -> &'static str {
        "Same"
    }

    pub fn skipped(count: usize, names: impl std::fmt::Display) -> String {
        let count_word0 = if count == 1 { "item" } else { "items" };
        format!("Couldn't compare {count} {count_word0}: {names}")
    }

    pub fn nothing() -> &'static str {
        "There's nothing to compare on either side."
    }

    pub fn filtered_out() -> &'static str {
        "Nothing in the selected categories."
    }

    pub fn to_left() -> &'static str {
        "← Copy left"
    }

    pub fn to_right() -> &'static str {
        "Copy right →"
    }

    pub fn checked(count: usize) -> String {
        format!("{count} selected")
    }

    pub fn all() -> &'static str {
        "All"
    }

    pub fn none() -> &'static str {
        "None"
    }

    pub fn folder() -> &'static str {
        "Folder"
    }

    pub fn size_time(size: impl std::fmt::Display, time: impl std::fmt::Display) -> String {
        format!("{size}  {time}")
    }

    pub fn differs() -> &'static str {
        "Different"
    }
}

pub mod diff {
    pub fn title(pair: impl std::fmt::Display) -> String {
        format!("Compare files: {pair}")
    }

    pub fn identical() -> &'static str {
        "The two files are identical."
    }

    pub fn not_identical() -> &'static str {
        "The two files are different."
    }

    pub fn binary(same: impl std::fmt::Display) -> String {
        let same = same.to_string();
        let same = same.trim_end_matches('.');
        format!("{same} (not a text file, contents not shown).")
    }

    pub fn too_large(same: impl std::fmt::Display, limit: impl std::fmt::Display) -> String {
        let same = same.to_string();
        let same = same.trim_end_matches('.');
        format!("{same} ({limit}, too large to show line by line).")
    }

    pub fn same_text() -> &'static str {
        "Same text, but the encoding, line breaks or ending differ."
    }

    pub fn differences(count: usize, at: usize) -> String {
        let count_word0 = if count == 1 {
            "difference"
        } else {
            "differences"
        };
        format!("{count} {count_word0}; showing number {at}.")
    }

    pub fn head(
        name: impl std::fmt::Display,
        encoding: impl std::fmt::Display,
        newline: impl std::fmt::Display,
    ) -> String {
        format!("{name}  {encoding}  {newline}")
    }

    pub fn previous() -> &'static str {
        "↑ Previous"
    }

    pub fn next() -> &'static str {
        "↓ Next"
    }
}

pub mod encode {
    pub fn auto() -> &'static str {
        "Auto"
    }

    pub fn auto_detected(encoding: impl std::fmt::Display) -> String {
        format!("Auto ({encoding})")
    }

    pub fn title(name: impl std::fmt::Display) -> String {
        format!("Convert text encoding: {name}")
    }

    pub fn from() -> &'static str {
        "From"
    }

    pub fn to() -> &'static str {
        "To"
    }

    pub fn newlines() -> &'static str {
        "Line breaks"
    }

    pub fn save() -> &'static str {
        "Save a copy"
    }

    pub fn lines(lines: impl std::fmt::Display, newlines: impl std::fmt::Display) -> String {
        format!("Lines: {lines}. Original line breaks: {newlines}")
    }

    pub fn save_anyway() -> &'static str {
        "Save anyway"
    }

    pub fn unreadable(encoding: impl std::fmt::Display, count: u64) -> String {
        let count_word0 = if count == 1 { "place" } else { "places" };
        format!(
            "Reading as {encoding}, {count} {count_word0} couldn't be read (shown as �). Check the original encoding."
        )
    }

    pub fn place(
        line: impl std::fmt::Display,
        column: impl std::fmt::Display,
        ch: impl std::fmt::Display,
    ) -> String {
        format!(r#"line {line}, column {column} "{ch}""#)
    }

    pub fn unmappable(
        encoding: impl std::fmt::Display,
        count: u64,
        places: impl std::fmt::Display,
        more: impl std::fmt::Display,
    ) -> String {
        let count_word0 = if count == 1 {
            "character"
        } else {
            "characters"
        };
        format!(
            r#"{encoding} lacks {count} {count_word0}, which will be saved as "?": {places}{more}"#
        )
    }

    pub fn preview_cut() -> &'static str {
        "\n… (preview shows the start only)"
    }

    pub fn note() -> &'static str {
        "The new file is saved next to the original, which doesn't change."
    }
}

pub mod split {
    pub fn custom() -> &'static str {
        "Custom"
    }

    pub fn title(name: impl std::fmt::Display) -> String {
        format!("Split: {name}")
    }

    pub fn file_size(size: impl std::fmt::Display) -> String {
        format!("File size {size}")
    }

    pub fn each() -> &'static str {
        "Part size"
    }

    pub fn size_mb() -> &'static str {
        "Size (MB)"
    }

    pub fn need_number() -> &'static str {
        "Enter a whole number of 1 or more (MB)."
    }

    pub fn not_needed() -> &'static str {
        "The file isn't larger than one part, so it doesn't need splitting."
    }

    pub fn parts(count: u64) -> String {
        let count_word0 = if count == 1 { "part" } else { "parts" };
        format!(
            "Splits into {count} {count_word0} (.001, .002…) plus a .sha256 to verify when joining. The original doesn't change."
        )
    }

    pub fn ok() -> &'static str {
        "Split"
    }

    pub fn fat32() -> &'static str {
        "4 GB (FAT32)"
    }
}

pub mod join {
    pub fn title(name: impl std::fmt::Display) -> String {
        format!("Join: {name}")
    }

    pub fn summary(
        name: impl std::fmt::Display,
        parts: u32,
        size: impl std::fmt::Display,
    ) -> String {
        let parts_word0 = if parts == 1 { "part" } else { "parts" };
        format!(r#"Join into "{name}": {parts} {parts_word0}, {size} in total"#)
    }

    pub fn will_verify() -> &'static str {
        "A .sha256 was found and will be checked after joining; if it doesn't match, no file is kept."
    }

    pub fn cannot_verify() -> &'static str {
        "Not verified: there's no .sha256 next to the parts, so missing end parts or wrong contents can't be detected."
    }

    pub fn missing(
        count: u32,
        names: impl std::fmt::Display,
        more: impl std::fmt::Display,
    ) -> String {
        let count_word0 = if count == 1 { "part is" } else { "parts are" };
        format!("{count} {count_word0} missing, so they can't be joined: {names}{more}")
    }

    pub fn no_overwrite() -> &'static str {
        "A file with the same name isn't overwritten; a number is added."
    }

    pub fn ok() -> &'static str {
        "Join"
    }
}
