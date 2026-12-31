//! fm-win/src/remote（C）：AI 介面伺服器給 AI 的話、紀錄與工作列上的字。

// 每個指令（answer）

pub fn indexing() -> &'static str {
    "The search index is still being built, so results may be incomplete. Search again shortly, and don't say something doesn't exist yet. NAS, USB and optical drives aren't indexed; use list for them."
}

pub fn not_allowed() -> &'static str {
    "That isn't in an allowed folder."
}

pub fn no_app() -> &'static str {
    "File Manager FM isn't responding."
}

pub fn timed_out() -> &'static str {
    "It didn't finish in time."
}

pub fn bad_search() -> &'static str {
    "The search text is empty or too long."
}

pub fn open_unsure() -> &'static str {
    "File Manager FM didn't respond, so it isn't clear whether it switched."
}

// 紀錄上寫的那一行

pub fn log_state() -> &'static str {
    "Check state"
}

pub fn log_list(folder: &str) -> String {
    format!("List: {folder}")
}

pub fn log_search(text: &str) -> String {
    format!("Search: {text}")
}

pub fn log_search_under(text: &str, under: &str) -> String {
    format!("Search: {text} (in {under})")
}

pub fn log_open(path: &str) -> String {
    format!("Open: {path}")
}

pub fn log_archive_list(archive: &str) -> String {
    format!("View archive: {archive}")
}

pub fn log_hash(path: &str) -> String {
    format!("Hash: {path}")
}

pub fn log_compare(first: &str, second: &str) -> String {
    format!("Compare: {first}, {second}")
}

pub fn log_duplicates(folder: &str) -> String {
    format!("Find duplicates: {folder}")
}

pub fn log_git_status(folder: &str) -> String {
    format!("Git status: {folder}")
}

pub fn log_who_locks(file: &str) -> String {
    format!("Who's using: {file}")
}

pub fn log_image(sources: &[String]) -> String {
    format!("Convert images: {}", sources.join(", "))
}

pub fn log_encode(file: &str, to: &str) -> String {
    format!("Convert encoding: {file} ({to})")
}

pub fn log_split(file: &str) -> String {
    format!("Split: {file}")
}

pub fn log_join(file: &str) -> String {
    format!("Join: {file}")
}

pub fn log_extract(archive: &str) -> String {
    format!("Extract: {archive}")
}

pub fn log_extract_into(archive: &str, into: &str) -> String {
    format!("Extract: {archive} (to {into})")
}

pub fn log_compress(output: &str) -> String {
    format!("Compress: {output}")
}

pub fn log_mount(iso: &str) -> String {
    format!("Mount: {iso}")
}

pub fn log_unmount(iso: &str) -> String {
    format!("Eject disc: {iso}")
}

pub fn log_job(id: u64) -> String {
    format!("Check job {id}")
}

pub fn log_cancel_job(id: u64) -> String {
    format!("Cancel job {id}")
}

pub fn log_remote_sites() -> &'static str {
    "View remote connections"
}

pub fn log_remote_add(name: &str, user: &str, host: &str, direct: bool) -> String {
    let how = if direct {
        ", uploads go straight to the final name"
    } else {
        ""
    };
    format!("Add remote connection: {name} ({user}@{host}){how}")
}

pub fn log_remote_list(connection: &str, folder: Option<&str>) -> String {
    format!(
        "List remote: {connection} {}",
        folder.unwrap_or("start folder")
    )
}

pub fn log_remote_download(connection: &str, paths: &[String], into: &str) -> String {
    format!(
        "Download from remote: {connection} {} (to {into})",
        paths.join(", ")
    )
}

pub fn log_remote_upload(
    connection: &str,
    sources: &[String],
    into: &str,
    replace: bool,
) -> String {
    format!(
        "Upload to remote{}: {} (to {connection} {into})",
        if replace { " and overwrite" } else { "" },
        sources.join(", ")
    )
}

pub fn log_remote_rename(connection: &str, path: &str, name: &str) -> String {
    format!("Rename on remote: {connection} {path} (to {name})")
}

pub fn log_remote_delete(connection: &str, paths: &[String]) -> String {
    format!("Delete on remote: {connection} {}", paths.join(", "))
}

pub fn log_remote_move(connection: &str, paths: &[String], into: &str) -> String {
    format!(
        "Move on remote: {connection} {} (to {into})",
        paths.join(", ")
    )
}

// 其他指令（tools、extra）

pub fn too_many_jobs() -> &'static str {
    "Too many jobs are still running. Wait a moment."
}

pub fn need_file() -> &'static str {
    "That's a folder; a file is needed."
}

pub fn no_thread() -> &'static str {
    "Couldn't start a thread."
}

pub fn title_archive_list(name: &str) -> String {
    format!("View contents of \"{name}\"")
}

pub fn title_hash(name: &str) -> String {
    format!("SHA-256 of \"{name}\"")
}

pub fn hash_interrupted() -> &'static str {
    "Hashing was interrupted."
}

pub fn same_kind() -> &'static str {
    "Both must be files, or both must be folders."
}

pub fn title_compare(first: &str, second: &str) -> String {
    format!("Compare \"{first}\" and \"{second}\"")
}

pub fn title_extract(name: &str) -> String {
    format!("Extract \"{name}\"")
}

pub fn bad_output_name() -> &'static str {
    "The output name must end in .zip, .7z, .tar.gz, .tgz or .rar."
}

pub fn nothing_to_compress() -> &'static str {
    "There's nothing to compress."
}

pub fn title_compress(name: &str) -> String {
    format!("Compress to \"{name}\"")
}

pub fn title_disc(eject: bool, name: &str) -> String {
    let verb = if eject { "Eject" } else { "Mount" };
    format!("{verb} \"{name}\"")
}

pub fn no_such_job() -> &'static str {
    "There's no job with that number (it may be too old, or File Manager FM was restarted)."
}

pub fn listing_interrupted() -> &'static str {
    "Reading the list was interrupted."
}

pub fn too_many_items() -> &'static str {
    "It holds more than 100,000 items, so they aren't listed. File Manager FM will ask the user when extracting."
}

pub fn very_large() -> &'static str {
    "It's very large once extracted, so the list may be incomplete. File Manager FM will ask the user when extracting."
}

pub fn diff_too_big() -> &'static str {
    "The files are over 2 MB, so only whether they're identical was checked."
}

pub fn diff_not_text() -> &'static str {
    "These aren't text files, so only whether they're identical was checked."
}

pub fn diff_same_text() -> &'static str {
    "The text is the same; the bytes differ only in encoding or line breaks."
}

pub fn diff_too_long() -> &'static str {
    "The diff is too long; only the first part is shown."
}

pub fn interrupted() -> &'static str {
    "It was interrupted."
}

pub fn bad_encoding() -> &'static str {
    "The encoding must be utf-8, utf-8-bom, utf-16le, utf-16be, big5, gbk, shift-jis or windows-1252."
}

pub fn bad_image_format() -> &'static str {
    "to must be jpg, png, webp, bmp, gif, tif, ico, tga or qoi."
}

pub fn bad_size() -> &'static str {
    "percent, width and height must be whole numbers greater than 0."
}

pub fn percent_or_size() -> &'static str {
    "Give either percent, or width and height, not both."
}

pub fn bad_rotate() -> &'static str {
    "rotate must be 90, 180 or 270 (clockwise)."
}

pub fn bad_flip() -> &'static str {
    "flip must be horizontal, vertical or both."
}

pub fn bad_quality() -> &'static str {
    "quality must be from 1 to 100."
}

pub fn nothing_to_do() -> &'static str {
    "Nothing to do was given (to, percent, width, height, rotate, flip, quality)."
}

pub fn title_duplicates(name: &str) -> String {
    format!("Find duplicate files in \"{name}\"")
}

pub fn title_compare_folders(first: &str, second: &str) -> String {
    format!("Compare \"{first}\" and \"{second}\"")
}

pub fn title_git(name: &str) -> String {
    format!("Git status of \"{name}\"")
}

pub fn title_who(name: &str) -> String {
    format!("Check who's using \"{name}\"")
}

pub fn no_images() -> &'static str {
    "There are no images to convert."
}

pub fn title_images(count: usize) -> String {
    let noun = if count == 1 { "image" } else { "images" };
    format!("Convert {count} {noun}")
}

pub fn bad_split_size() -> &'static str {
    "mb must be a whole number greater than 0."
}

pub fn title_split(name: &str) -> String {
    format!("Split \"{name}\"")
}

pub fn need_part() -> &'static str {
    "Give one of the split parts (the name ends in .001, .002, ...)."
}

pub fn title_join(name: &str) -> String {
    format!("Join \"{name}\"")
}

pub fn bad_newline() -> &'static str {
    "newline must be crlf, lf or cr."
}

pub fn title_encode(name: &str) -> String {
    format!("Convert the encoding of \"{name}\"")
}

// 管道伺服器

pub fn cannot_start() -> &'static str {
    "AI access couldn't start."
}

pub fn cannot_start_because(what: &str) -> String {
    format!("AI access couldn't start: {what}")
}

pub fn no_mark() -> &'static str {
    "Couldn't create the marker."
}

pub fn bad_pipe_name() -> &'static str {
    "The pipe name is invalid."
}

pub fn no_user() -> &'static str {
    "Couldn't find the current user."
}

pub fn no_event() -> &'static str {
    "Couldn't create the event."
}

pub fn name_taken(reason: &str) -> String {
    format!("The pipe name may already be in use. {reason}")
}

pub fn request_too_big() -> &'static str {
    "The request is too large (over 64 KB)."
}

pub fn log_too_big() -> &'static str {
    "Request too large"
}

pub fn just_turned_off() -> &'static str {
    "\"AI access\" was just turned off, so no result was given."
}

pub fn folders_changed() -> &'static str {
    "The allowed folders just changed, so no result was given. Try again."
}

pub fn log_unknown() -> &'static str {
    "Unrecognized request"
}

pub fn unknown_request() -> &'static str {
    "That request wasn't understood. Close File Manager FM and open it again."
}

pub fn disk_waiting() -> &'static str {
    "Too many requests are still waiting for the disk."
}

pub fn processing_interrupted() -> &'static str {
    "Processing was interrupted."
}

// 遠端連線（sites）

pub fn bad_remote_path() -> &'static str {
    "A remote path must start with / and can't contain \"..\"."
}

pub fn bad_protocol() -> &'static str {
    "protocol must be auto, sftp, ftps_explicit, ftps_implicit or ftp."
}

pub fn need_connection() -> &'static str {
    "Give a connection name or id; use remote_sites to find it."
}

pub fn not_the_root() -> &'static str {
    "The whole root folder can't be handled. Name the items inside it."
}

pub fn nothing_to_handle() -> &'static str {
    "There are no items to handle."
}

pub fn title_remote_list(to: &str) -> String {
    format!("List remote folder ({to})")
}

pub fn no_root_download() -> &'static str {
    "The whole root folder can't be downloaded. Name the items inside it."
}

pub fn nothing_to_download() -> &'static str {
    "There's nothing to download."
}

pub fn title_download(to: &str) -> String {
    format!("Download from remote ({to})")
}

pub fn nothing_to_upload() -> &'static str {
    "There's nothing to upload."
}

pub fn title_upload(to: &str) -> String {
    format!("Upload to remote ({to})")
}

pub fn root_rename() -> &'static str {
    "The root folder can't be renamed."
}

pub fn bad_new_name() -> &'static str {
    "The new name can't be empty, \".\" or \"..\", and can't contain \"/\"."
}

pub fn title_rename(to: &str) -> String {
    format!("Rename on remote ({to})")
}

pub fn too_many_deletes(most: usize) -> String {
    format!("At most {most} items can be deleted at once. Split the request.")
}

pub fn title_delete(to: &str) -> String {
    format!("Delete on remote ({to})")
}

pub fn title_move(to: &str) -> String {
    format!("Move on remote ({to})")
}

pub fn keep_out() -> &'static str {
    "AI can't write to this location: File Manager's settings folder, %LOCALAPPDATA%\\Programs and the folder File Manager itself is in. A Startup folder and what is already in it can't be moved or recycled, and entries extracted elsewhere can't land in it (to add files, give it as the destination and the user is asked). Don't retry."
}

pub fn too_many_proposed(most: usize) -> String {
    format!("At most {most} items can be proposed at once.")
}

pub fn overlapping() -> &'static str {
    "An item was listed twice, or one listed item contains another."
}

pub fn bad_url() -> &'static str {
    "The address must start with http:// or https:// and cannot contain a user name, password or spaces."
}

pub fn download_local_only() -> &'static str {
    "Downloads can only be saved to a folder on this computer."
}

pub fn title_propose_rename(count: usize) -> String {
    format!("Proposed renames: {count}")
}

pub fn title_propose_move(count: usize) -> String {
    format!("Proposed moves: {count}")
}

pub fn title_propose_trash(count: usize) -> String {
    format!("Proposed to Recycle Bin: {count}")
}

pub fn title_download_url(host: &str) -> String {
    format!("Download from {host}")
}

pub fn log_propose_rename(count: usize) -> String {
    format!("Proposed renaming {count} item(s)")
}

pub fn log_propose_move(count: usize, into: &str) -> String {
    format!("Proposed moving {count} item(s) to {into}")
}

pub fn log_propose_trash(count: usize) -> String {
    format!("Proposed moving {count} item(s) to the Recycle Bin")
}

pub fn log_download_url(what: &str, into: &str) -> String {
    format!("Asked to download {what} to {into}")
}

pub fn propose_bad_name(name: &str) -> String {
    format!("\"{name}\" cannot be used as a new name: give a name only, without a path.")
}

pub fn download_needs_name() -> &'static str {
    "The address has no usable file name, so it cannot be downloaded into a Startup folder."
}

pub fn bad_task() -> &'static str {
    "task must be 1-40 letters, digits, - or _."
}

pub fn log_space(folder: &str) -> String {
    format!("space used in {folder}")
}

pub fn log_overview(folder: &str) -> String {
    format!("overview of {folder}")
}

pub fn title_space(name: &str) -> String {
    format!("Checking space in {name}")
}

pub fn title_overview(name: &str) -> String {
    format!("Summarizing {name}")
}

pub fn bad_limit() -> &'static str {
    "limit must be 1-50."
}

pub fn log_undo_list() -> &'static str {
    "list AI actions that can be undone"
}

pub fn log_undo(id: u64) -> String {
    format!("undo AI action {id}")
}

pub fn title_undo(what: &str, name: &str) -> String {
    format!("Undo {what} ({name})")
}

pub fn no_such_undo() -> &'static str {
    "No such AI action to undo. Use undo_list to see what is available."
}

pub fn undo_note() -> &'static str {
    "Only local actions the AI did itself that can still be undone are listed. Remote uploads, downloads, renames and deletes, and items removed from an emptied Recycle Bin, cannot be undone."
}

pub fn log_propose_plan(n: usize) -> String {
    format!("propose a plan of {n} steps")
}

pub fn title_propose_plan(n: usize) -> String {
    format!("Carry out a plan ({n} steps)")
}

pub fn plan_step_count(most: usize) -> String {
    format!("A plan needs 1 to {most} steps.")
}

pub fn plan_step_bad(n: usize, why: &str) -> String {
    format!("Step {n}: {why}")
}

pub fn plan_not_folder(path: &str) -> String {
    format!("\"{path}\" is a file by this step, not a folder, so nothing can go into it.")
}

pub fn plan_missing(path: &str) -> String {
    format!("{path} does not exist and no earlier step creates it.")
}

pub fn plan_gone(path: &str) -> String {
    format!("{path} is moved or removed by an earlier step.")
}

pub fn plan_name_taken(name: &str) -> String {
    format!("“{name}” already exists.")
}

pub fn plan_into_itself(path: &str) -> String {
    format!("{path} cannot be moved into itself.")
}

pub fn plan_not_listed() -> &'static str {
    "This item is not on the plan's list, so it was not done."
}
