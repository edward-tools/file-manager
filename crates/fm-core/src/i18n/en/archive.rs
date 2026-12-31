//! fm-archive（C）：壓縮、解壓、光碟。也給 `fm-core::archive` 與 `fm-win` 的壓縮、光碟部分用。

// fm-core

pub fn changed() -> &'static str {
    "The archive changed. Try again"
}

pub fn default_name() -> &'static str {
    "Archive"
}

pub fn disc_stopped() -> &'static str {
    "Canceled. Nothing was done."
}

// fm-archive：壓縮

pub fn disk_full() -> &'static str {
    "Not enough disk space"
}

pub fn cannot_write(error: &str) -> String {
    format!("Can't write: {error}")
}

pub fn whole_disk() -> &'static str {
    "A whole drive can't be compressed. Select the items inside it"
}

pub fn cannot_read(error: &str) -> String {
    format!("Can't read: {error}")
}

pub fn link_not_followed() -> &'static str {
    "It's a link, so it wasn't followed"
}

pub fn unrepresentable_name() -> &'static str {
    "The name has characters that can't be stored"
}

pub fn cannot_open_folder(error: &str) -> String {
    format!("Can't open the folder: {error}")
}

pub fn in_use() -> &'static str {
    "In use by another program"
}

pub fn cannot_compress(error: &str) -> String {
    format!("Can't compress: {error}")
}

pub fn no_winrar() -> &'static str {
    "WinRAR isn't installed on this PC"
}

pub fn rar_cannot_start(error: &str) -> String {
    format!("Can't start Rar.exe: {error}")
}

pub fn rar_cannot_wait(error: &str) -> String {
    format!("Lost track of Rar.exe: {error}")
}

pub fn rar_cannot_write() -> &'static str {
    "Can't write (is the disk full?)"
}

pub fn rar_failed(code: &str) -> String {
    format!("Rar.exe failed (code {code})")
}

pub fn verify_unexpected() -> &'static str {
    "Check failed: the RAR file has unexpected items"
}

pub fn verify_size() -> &'static str {
    "Size in the RAR file doesn't match the source"
}

pub fn verify_missing() -> &'static str {
    "This item isn't in the RAR file"
}

pub fn verify_fewer() -> &'static str {
    "Check failed: items are missing"
}

pub fn verify_failed(why: &str) -> String {
    format!("Check failed: {why}")
}

pub fn password_formats() -> &'static str {
    "Only ZIP and 7z can have a password"
}

pub fn nothing_to_pack() -> &'static str {
    "There's nothing to compress"
}

pub fn temp_exists() -> &'static str {
    "The temporary file already exists"
}

pub fn cannot_read_source(error: &str) -> String {
    format!("Can't read the source: {error}")
}

// fm-archive：解壓與清單

pub fn same_place_taken() -> &'static str {
    "Something is already there"
}

pub fn no_open_file() -> &'static str {
    "No file is open"
}

pub fn more_than_declared() -> &'static str {
    "The extracted data is larger than the archive says"
}

pub fn no_content() -> &'static str {
    "Its contents can't be read from the archive"
}

pub fn extract_fallback() -> &'static str {
    "Extracted"
}

pub fn network_path() -> &'static str {
    "It's a network path"
}

pub fn absolute_path() -> &'static str {
    "It's an absolute path"
}

pub fn drive_letter() -> &'static str {
    "It has a drive letter"
}

pub fn climbs_out() -> &'static str {
    "It contains \"..\" and would leave the destination folder"
}

pub fn colon_name() -> &'static str {
    "The name has a colon"
}

pub fn not_normal() -> &'static str {
    "Normal archives don't do this. If you don't know where this one came from, don't use it."
}

pub fn bad_part(part: &str, problem: &str) -> String {
    format!("\"{part}\" can't be used: {problem}")
}

pub fn no_name() -> &'static str {
    "It has no name"
}

pub fn unsupported_method() -> &'static str {
    "This compression method isn't supported"
}

pub fn link_not_created() -> &'static str {
    "It's a link, so it isn't created"
}

pub fn not_a_file() -> &'static str {
    "It isn't a regular file or folder"
}

pub fn duplicate_entry() -> &'static str {
    "The archive has items with the same name; only one can be extracted"
}

pub fn cannot_open(error: &str) -> String {
    format!("Can't open: {error}")
}

pub fn unknown_format() -> &'static str {
    "This isn't a recognized archive"
}

pub fn damaged(error: &str) -> String {
    format!("The archive is damaged or incomplete ({error})")
}

pub fn use_mount() -> &'static str {
    "This disc image (such as UDF 2.50) can't be extracted directly. Use Mount instead."
}

pub fn iso_outside() -> &'static str {
    "points outside the image"
}

pub fn iso_file_entry(tag: u16) -> String {
    format!("unknown File Entry {tag}")
}

pub fn iso_descriptor_range() -> &'static str {
    "allocation descriptor out of range"
}

pub fn iso_embedded_short() -> &'static str {
    "embedded data is shorter than declared"
}

pub fn iso_allocation(kind: u16) -> String {
    format!("unsupported allocation type {kind}")
}

pub fn iso_descriptor_loop() -> &'static str {
    "descriptors loop"
}

pub fn iso_descriptor_next() -> &'static str {
    "bad descriptor continuation"
}

pub fn iso_descriptor_next_range() -> &'static str {
    "descriptor continuation out of range"
}

pub fn iso_too_many_runs() -> &'static str {
    "too many extents"
}

pub fn iso_incomplete() -> &'static str {
    "file data is incomplete"
}

pub fn iso_too_many_items() -> &'static str {
    "too many items"
}

pub fn iso_too_deep() -> &'static str {
    "folders are nested too deeply or loop"
}

pub fn iso_no_directory() -> &'static str {
    "no directory found"
}

pub fn rar_unsupported(error: &str) -> String {
    format!("This RAR file can't be extracted ({error})")
}

pub fn rar_resources(error: &str) -> String {
    format!("Extracting needs too many resources ({error})")
}

pub fn list_mismatch() -> &'static str {
    "The file list doesn't match"
}

pub fn sevenz_method(method: &str) -> String {
    format!("This 7z file uses an unsupported compression method ({method})")
}

pub fn too_much_memory() -> &'static str {
    "Extracting needs too much memory"
}

pub fn less_than_declared() -> &'static str {
    "the data is shorter than declared"
}

pub fn zip_unsupported(what: &str) -> String {
    format!("This ZIP file can't be extracted ({what})")
}

pub fn not_staging() -> &'static str {
    "This isn't a temporary folder for compressing or extracting"
}

pub fn no_work() -> &'static str {
    "No work to do"
}

// fm-win：工作行程與清單

pub fn line_too_long() -> &'static str {
    "A line is too long"
}

pub fn is_folder() -> &'static str {
    "This is a folder, not an archive."
}

pub fn bad_list() -> &'static str {
    "Stopped: the archive helper returned an invalid file list."
}

pub fn bad_summary() -> &'static str {
    "Stopped: the archive helper returned an inconsistent list summary."
}

pub fn crashed() -> &'static str {
    "The archive helper stopped unexpectedly (the file may be bad or need too much memory)."
}

pub fn cancelled() -> &'static str {
    "Canceled."
}

pub fn wrong_password() -> &'static str {
    "Wrong password."
}

pub fn need_password() -> &'static str {
    "A password is required."
}

// fm-win：光碟

pub fn iso_corrupt() -> &'static str {
    "Can't mount: this ISO file is damaged or isn't a disc image."
}

pub fn mounted_unreadable() -> &'static str {
    "The disc was mounted, but its contents can't be read."
}

pub fn mounted_no_letter() -> &'static str {
    "The disc was mounted, but Windows didn't give it a drive letter."
}

pub fn rollback_failed(reason: &str, error: &str) -> String {
    format!("{reason} Undoing it also failed, so the ISO is still mounted: {error}")
}

pub fn disc_busy(shown: &str) -> String {
    format!("Not ejected. Close the files and windows open on {shown} first.")
}

pub fn not_a_disc_drive() -> &'static str {
    "This isn't a disc drive."
}

pub fn not_an_iso() -> &'static str {
    "Not ejected: can't confirm this is a mounted ISO."
}

pub fn iso_not_mounted() -> &'static str {
    "This ISO isn't mounted."
}

pub fn drive_changed() -> &'static str {
    "Not ejected: the drive now holds a different device."
}

pub fn this_disc() -> &'static str {
    "this disc"
}

// fm-win：解壓、壓縮

pub fn network_no_replace() -> &'static str {
    "Items can't be replaced on a network location."
}

pub fn extract_label(name: &str) -> String {
    format!("Extract \"{name}\"")
}

pub fn case_clash() -> &'static str {
    "The archive has names that differ only in case. Windows can't keep both in one place."
}

pub fn target_is_link() -> &'static str {
    "The destination is a link, so items can't be merged into it."
}

pub fn file_folder_clash() -> &'static str {
    "One is a file and the other a folder, so it can't be replaced."
}

pub fn no_room(need: u64, free: u64) -> String {
    format!("Not enough space: {need} MB needed, {free} MB free.")
}

pub fn zone_warning() -> &'static str {
    "The destination drive can't keep the \"from the internet\" mark, so extracted files won't have it."
}

pub fn recycle_nearly_full() -> &'static str {
    "The Recycle Bin is nearly full. If you choose Replace, Windows will permanently delete its oldest items."
}

pub fn only_zip_7z_password() -> &'static str {
    "Only ZIP and 7z can have a password."
}

pub fn no_winrar_for_rar() -> &'static str {
    "WinRAR isn't installed on this PC, so a RAR file can't be created."
}

pub fn compress_label(name: &str) -> String {
    format!("Compress to \"{name}\"")
}

pub fn unanswered() -> &'static str {
    "Nothing was done because a question wasn't answered."
}

pub fn leftovers(error: &str) -> String {
    format!("Couldn't remove temporary files; will try again next time: {error}")
}

pub fn all_skipped() -> &'static str {
    "No files were extracted (all skipped)"
}

pub fn extracted(files: u64) -> String {
    match files {
        1 => "Extracted 1 file".to_string(),
        _ => format!("Extracted {files} files"),
    }
}

pub fn stopped_because(why: &str) -> String {
    format!("Stopped because: {why}")
}

pub fn zone_lost() -> &'static str {
    "The destination drive can't keep the \"from the internet\" mark"
}

pub fn not_replaced_partial() -> &'static str {
    "Extraction was incomplete, so old items weren't replaced; new ones got new names"
}

pub fn cancelled_replacing(done: u64, left: u64) -> String {
    format!("Canceled: {done} replaced, {left} not replaced (old files untouched)")
}

pub fn extract_done_label(name: &str) -> String {
    format!("Extract {name}")
}

pub fn one_file_one_folder() -> &'static str {
    "one is a file and the other a folder"
}

pub fn target_link() -> &'static str {
    "the destination is a link"
}

pub fn not_replaced_saved_as(why: &str, other: &str) -> String {
    format!("Not replaced ({why}); the new one was saved as \"{other}\"")
}

pub fn replace_note(path: &str) -> String {
    format!("Replace: moving the old {path} to the Recycle Bin")
}

pub fn new_saved_as(name: &str) -> String {
    format!("; the new one was saved as \"{name}\"")
}

pub fn new_not_placed() -> &'static str {
    "; the new one wasn't added"
}

/// `new` 是 [`new_saved_as`] 或 [`new_not_placed`]。
pub fn appeared_while_replacing(aside: &str, new: &str) -> String {
    format!(
        "A file with the same name appeared during the replace and was left alone. The old file was put back as \"{aside}\"{new}."
    )
}

pub fn changed_while_packing() -> &'static str {
    "It changed while being compressed, so the copy in the archive may be incomplete."
}

pub fn same_name_folder() -> &'static str {
    "A folder or link has the same name."
}

pub fn no_free_name() -> &'static str {
    "No available name was found."
}

pub fn old_not_recycled() -> &'static str {
    "The old file didn't go to the Recycle Bin"
}

pub fn old_not_replaced(why: &str) -> String {
    format!("The old file wasn't replaced: {why}")
}

pub fn item_done() -> &'static str {
    "Done"
}

pub fn item_not_done() -> &'static str {
    "Not done"
}

pub fn packed(name: &str, files: u64) -> String {
    let unit = if files == 1 { "file" } else { "files" };
    format!("Created \"{name}\" ({files} {unit})")
}

pub fn not_packed(why: &str) -> String {
    format!("Not compressed: {why}")
}

pub fn skipped_count(count: usize) -> String {
    match count {
        1 => "1 item wasn't compressed".to_string(),
        _ => format!("{count} items weren't compressed"),
    }
}

pub fn changed_count(count: usize, first: &str) -> String {
    match count {
        1 => format!("1 source changed while compressing ({first})"),
        _ => format!("{count} sources changed while compressing (for example, {first})"),
    }
}

pub fn compress_done_label(name: &str) -> String {
    format!("Compress {name}")
}
