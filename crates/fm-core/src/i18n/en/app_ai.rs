//! fm-app 的 AI 要求與紀錄（C）。

pub fn closing() -> &'static str {
    "File Manager FM is closing, so nothing was done."
}

pub fn no_file_ops() -> &'static str {
    "This File Manager can't do file operations."
}

pub fn no_mount() -> &'static str {
    "This File Manager can't mount ISOs."
}

pub fn mounted(prefix: &str, name: &str, drive: &str) -> String {
    format!("{prefix}mounted \"{name}\" on {drive}")
}

pub fn not_mounted(why: &str) -> String {
    format!("Not mounted: {why}")
}

pub fn mount_interrupted() -> &'static str {
    "Mounting was interrupted."
}

pub fn no_eject() -> &'static str {
    "This File Manager can't eject discs."
}

pub fn not_ejected(why: &str) -> String {
    format!("Not ejected: {why}")
}

pub fn password() -> &'static str {
    "Password"
}

pub fn named_reason(name: &str, reason: &str) -> String {
    format!("{name}: {reason}")
}

pub fn nothing_to_do() -> &'static str {
    "There's nothing that can be done."
}

pub fn did_nothing(why: &[String]) -> String {
    format!("Nothing was done. {}", why.join("; "))
}

pub fn moved_before_start() -> &'static str {
    "The location to work on was replaced before starting, so nothing was done."
}

pub fn not_done() -> &'static str {
    "Not done"
}

pub fn all_failed(count: usize, why: &[String]) -> String {
    let noun = if count == 1 { "item" } else { "items" };
    format!("It didn't work ({count} {noun}). {}", why.join("; "))
}

pub fn unknown_job() -> &'static str {
    "Unrecognized job."
}

pub fn command_copied() -> &'static str {
    "Command copied"
}

pub fn user_busy() -> &'static str {
    "The user is using File Manager, so it didn't switch."
}

pub fn no_service() -> &'static str {
    "This version has no remote connections."
}

pub fn changed_after() -> &'static str {
    "Something on the server or computer changed after confirmation, so nothing was done. List it again and ask again."
}

pub fn site_changed() -> &'static str {
    "The connection settings changed, so nothing was done. Ask again."
}

pub fn stopped_by_change() -> &'static str {
    "This connection's settings changed, so it stopped halfway. It isn't clear how far it got; list it again and ask again."
}

pub fn unsure() -> &'static str {
    "It isn't clear how far it got; list it again."
}

pub fn try_again() -> &'static str {
    "You can try again; if it still fails, ask the user to check the reason in File Manager."
}

pub fn connection_lost(why: &str) -> String {
    format!("The connection was lost. {why}")
}

pub fn protocol_auto() -> &'static str {
    "Automatic"
}

pub fn protocol_ftps_implicit() -> &'static str {
    "FTPS (implicit)"
}

pub fn protocol_ftp() -> &'static str {
    "FTP, not encrypted"
}

pub fn server_line(protocol: &str, user: &str, host: &str, port: u16) -> String {
    format!("{protocol}  {user}@{host}:{port}")
}

pub fn verb_rename() -> &'static str {
    "rename"
}

pub fn verb_delete() -> &'static str {
    "delete"
}

pub fn verb_move() -> &'static str {
    "move"
}

pub fn verb_overwrite() -> &'static str {
    "overwrite"
}

pub fn same_folder(moving: bool) -> String {
    let verb = if moving { "move" } else { "upload" };
    format!(
        "A folder with the same name already exists and can't be replaced; you can {verb} the items inside into that folder instead"
    )
}

pub fn goes_with_folder(path: &dyn std::fmt::Display, parent: &dyn std::fmt::Display) -> String {
    format!(
        "\"{path}\" is inside the folder \"{parent}\" being deleted, so it's handled with that folder."
    )
}

pub fn unreadable_names(count: u64) -> String {
    if count == 1 {
        "1 item with an unreadable name isn't listed.".to_owned()
    } else {
        format!("{count} items with unreadable names aren't listed.")
    }
}

pub fn one_item(name: &str) -> String {
    format!(" \"{name}\"")
}

pub fn many_items(count: usize) -> String {
    format!(" {count} items")
}

pub fn title_list(name: &str) -> String {
    format!("List a folder on \"{name}\"")
}

pub fn title_download(what: &str, into: &str) -> String {
    format!("Download{what} to {into}")
}

pub fn title_rename(from: &str, to: &str) -> String {
    format!("Rename \"{from}\" to \"{to}\"")
}

pub fn title_delete(what: &str) -> String {
    format!("Delete{what}")
}

pub fn title_move(what: &str, into: &dyn std::fmt::Display) -> String {
    format!("Move{what} to {into}")
}

pub fn site_closed(name: &str) -> String {
    format!(
        "The user hasn't allowed AI to use the connection \"{name}\", so nothing was done. To use it, ask the user to turn on \"AI can use it\" in that connection's edit window from the navigation pane. Don't retry."
    )
}

pub fn site_bad_folder(name: &str) -> String {
    format!(
        "\"AI can only use this folder\" of the connection \"{name}\" isn't a remote path, so nothing was done. Ask the user to fix it in that connection's edit window. Don't retry."
    )
}

pub fn outside_folder(path: &dyn std::fmt::Display, root: &str) -> String {
    format!(
        "\"{path}\" is outside what AI can use: this connection only allows what's under \"{root}\". Nothing was done; to change that, ask the user to use the connection's edit window. Don't retry."
    )
}

pub fn fact_folder() -> &'static str {
    "Folder"
}

pub fn fact_size_unknown() -> &'static str {
    "Size unknown"
}

pub fn fact_line(size: &str, time: &str) -> String {
    format!("{size}  {time}")
}

pub fn card_connection(name: &str, server: &str) -> String {
    format!("Connection: {name} ({server})")
}

pub fn card_from_name(path: &dyn std::fmt::Display) -> String {
    format!("Current: {path}")
}

pub fn card_to_name(path: &dyn std::fmt::Display) -> String {
    format!("New: {path}")
}

pub fn card_rename() -> &'static str {
    "AI request: rename"
}

pub fn button_rename() -> &'static str {
    "Rename"
}

pub fn card_folder_counts(files: u64, folders: u64) -> String {
    let file = if files == 1 { "file" } else { "files" };
    let folder = if folders == 1 { "folder" } else { "folders" };
    format!(" (folder; the {files} {file} and {folders} {folder} inside are deleted too)")
}

pub fn card_folder_contents() -> &'static str {
    " (folder; its contents are deleted too)"
}

pub fn card_link_only() -> &'static str {
    " (link; only the link itself is deleted)"
}

pub fn card_no_recycle() -> &'static str {
    "The server has no Recycle Bin. Deleted items can't be recovered."
}

pub fn card_delete(count: usize) -> String {
    let noun = if count == 1 { "item" } else { "items" };
    format!("AI request: permanently delete {count} {noun}")
}

pub fn button_delete() -> &'static str {
    "Delete permanently"
}

pub fn card_skip_same() -> &'static str {
    " (same name at destination; skipped)"
}

pub fn card_from(path: &dyn std::fmt::Display, note: &str) -> String {
    format!("From: {path}{note}")
}

pub fn card_move_to(into: &dyn std::fmt::Display) -> String {
    format!("Move to: {into}")
}

pub fn card_move(count: usize) -> String {
    let noun = if count == 1 { "item" } else { "items" };
    format!("AI request: move {count} {noun}")
}

pub fn button_move() -> &'static str {
    "Move"
}

pub fn card_upload(item: &str) -> String {
    format!("Upload: {item}")
}

pub fn card_upload_to(into: &dyn std::fmt::Display) -> String {
    format!("To: {into}")
}

pub fn card_direct() -> &'static str {
    "Upload method: straight to the final name"
}

pub fn card_no_clash() -> &'static str {
    "Nothing on the server has the same name, so nothing will be overwritten."
}

pub fn card_overwrite() -> &'static str {
    "AI request: upload and overwrite"
}

pub fn button_overwrite() -> &'static str {
    "Overwrite"
}

pub fn card_other() -> &'static str {
    "AI request"
}

pub fn card_first_use() -> &'static str {
    "Connection added by AI: first use"
}

pub fn button_allow() -> &'static str {
    "Allow"
}

pub fn server_line_auto(protocol: &str, user: &str, host: &str) -> String {
    format!("{protocol}  {user}@{host} (port detected automatically)")
}

pub fn button_ok() -> &'static str {
    "OK"
}

pub fn card_will_overwrite(path: &dyn std::fmt::Display) -> String {
    format!("Will overwrite: {path}")
}

pub fn card_existing(facts: &str) -> String {
    format!("  Current: {facts}")
}

pub fn card_incoming(facts: &str) -> String {
    format!("  New: {facts}")
}

pub fn card_skip(path: &dyn std::fmt::Display, why: &str) -> String {
    format!("Skipped: {path} ({why})")
}

pub fn card_cannot_restore() -> &'static str {
    "Overwritten files can't be recovered."
}

pub fn card_refused(path: &str, why: &str) -> String {
    format!("Can't do: {path} ({why})")
}

pub fn sites_closed(count: usize) -> String {
    if count == 1 {
        "1 more connection isn't open to AI (set in the connection's edit window).".to_owned()
    } else {
        format!(
            "{count} more connections aren't open to AI (set in each connection's edit window)."
        )
    }
}

pub fn key_or_agent() -> &'static str {
    "Give either key or agent, not both."
}

pub fn password_only() -> &'static str {
    "FTP and FTPS only support password sign-in; don't give key or agent."
}

pub fn ai_turned_off() -> &'static str {
    "\"AI access\" is turned off, so nothing was done."
}

pub fn not_added() -> &'static str {
    "The connection wasn't added."
}

pub fn no_connection(connection: &str) -> String {
    format!("No connection named \"{connection}\". Use remote_sites to see the connections.")
}

pub fn ambiguous_connection(connection: &str) -> String {
    format!(
        "Two or more connections are named \"{connection}\". Use the id instead (see remote_sites)."
    )
}

pub fn site_gone() -> &'static str {
    "This connection no longer exists."
}

pub fn folder_is_link(folder: &dyn std::fmt::Display) -> String {
    format!(
        "\"{folder}\" is a link and may point outside the allowed range; this connection is limited to a folder, so nothing was done."
    )
}

pub fn folder_not_listed(folder: &dyn std::fmt::Display) -> String {
    format!(
        "The server's list has no folder \"{folder}\" (it doesn't exist, or isn't listed), so nothing was done."
    )
}

pub fn same_name_exists() -> &'static str {
    "An item with the same name already exists."
}

pub fn not_on_server() -> &'static str {
    "The server doesn't have this item."
}

pub fn identity_not_accepted(why: &str) -> String {
    format!("{why} Not connected; AI can't accept this.")
}

pub fn item_cancelled() -> &'static str {
    "Canceled; this item wasn't done."
}

pub fn new_location(said: &str, new: &dyn std::fmt::Display) -> String {
    format!("{said}  New location: {new}")
}

pub fn account_cannot(verb: &str, said: &str) -> String {
    format!("This account can't {verb}. {said}")
}

pub fn maybe_not_done(said: &str) -> String {
    format!("It may or may not have finished: {said}")
}

pub fn maybe_deleted() -> &'static str {
    "It may or may not have been deleted."
}

pub fn still_there() -> &'static str {
    "Still there; it wasn't deleted."
}

pub fn resumable() -> &'static str {
    "Partly transferred files were kept; making the same request again resumes them."
}

pub fn from_start() -> &'static str {
    " Files uploaded straight to the final name start over."
}

pub fn closed_unfinished(unsure: &str) -> String {
    format!("It wasn't finished when File Manager closed. {unsure}")
}

pub fn log_empty() -> &'static str {
    "No AI activity has been logged yet."
}

pub fn uploading_notice(since: &str, files: u64, name: &dyn std::fmt::Display) -> String {
    match files {
        1 => format!("AI started uploading 1 file to \"{name}\" at {since}"),
        _ => format!("AI started uploading {files} files to \"{name}\" at {since}"),
    }
}

pub fn notice_title() -> &'static str {
    "File Manager"
}

pub fn view_log() -> &'static str {
    "View log"
}

pub fn close_notice() -> &'static str {
    "Close"
}

pub fn log_cleared() -> &'static str {
    "AI activity log cleared."
}

pub fn log_not_cleared(why: &str) -> String {
    format!("Could not clear the AI activity log: {why}")
}

pub fn ask_gone() -> &'static str {
    "This item is no longer there."
}

pub fn ask_changed() -> &'static str {
    "It changed while this window was open; not done."
}

pub fn ask_same_name() -> &'static str {
    "The name is unchanged."
}

pub fn ask_name_taken() -> &'static str {
    "The new name is already taken; it cannot be renamed."
}

pub fn ask_name_twice() -> &'static str {
    "Another item gets the same new name."
}

pub fn ask_already_there() -> &'static str {
    "Already in the destination."
}

pub fn ask_replaces() -> &'static str {
    "Replaces the file of the same name there (the old one goes to the Recycle Bin)."
}

pub fn ask_keep_both() -> &'static str {
    "The name exists there; both are kept under different names."
}

pub fn ask_timed_out() -> &'static str {
    "The user did not answer in time; treated as not approved."
}

pub fn ask_expired() -> &'static str {
    "An AI request was not answered in time and was treated as declined."
}

pub fn ask_declined() -> &'static str {
    "The user pressed Cancel."
}

pub fn ask_folder_removed() -> &'static str {
    "The folder is no longer allowed in \"AI access\"; nothing was done."
}

pub fn no_downloads() -> &'static str {
    "This window cannot download."
}

pub fn fetch_started(host: &str) -> String {
    format!("AI: started downloading from {host}")
}

pub fn ask_rename_title(count: usize) -> String {
    format!("AI proposes renaming (items: {count})")
}

pub fn ask_move_title(count: usize) -> String {
    format!("AI proposes moving (items: {count})")
}

pub fn ask_trash_title(count: usize) -> String {
    format!("AI proposes moving to the Recycle Bin (items: {count})")
}

pub fn ask_fetch_title() -> &'static str {
    "AI asks to download"
}

pub fn ask_by_ai() -> &'static str {
    "This was proposed by AI. Nothing happens until you press OK; unticked items are left alone."
}

pub fn ask_move_to(into: &str) -> String {
    format!("Move to: {into}")
}

pub fn ask_count(chosen: usize, total: usize) -> String {
    format!("Ticked: {chosen} of {total}")
}

pub fn ask_ok() -> &'static str {
    "OK"
}

pub fn ask_url(url: &str) -> String {
    format!("Address: {url}")
}

pub fn ask_host(host: &str) -> String {
    format!("Host: {host}")
}

pub fn ask_file(name: &str) -> String {
    format!("File name: {name} (the server may rename it)")
}

pub fn ask_file_unknown() -> &'static str {
    "decided by the server"
}

pub fn ask_size_unknown() -> &'static str {
    "Size: known once the download starts (nothing is contacted before OK)"
}

pub fn ask_save_to(folder: &str) -> String {
    format!("Save to: {folder}")
}

pub fn startup_title() -> &'static str {
    "AI asks to put files in a Startup folder"
}

pub fn startup_by_ai() -> &'static str {
    "This was requested by AI. Nothing happens unless you press Allow once."
}

pub fn startup_warning() -> &'static str {
    "Files put here run automatically the next time you sign in to Windows."
}

pub fn startup_warning_all() -> &'static str {
    "Files put here run automatically whenever anyone signs in."
}

pub fn startup_ok() -> &'static str {
    "Allow once"
}

pub fn startup_not_allowed() -> &'static str {
    "The user did not allow writing into the Startup folder; nothing was done."
}

pub fn startup_unlisted() -> &'static str {
    "The archive contents cannot be listed, so it cannot be extracted into a Startup folder."
}

pub fn startup_by_ai_rows() -> &'static str {
    "This was proposed by AI. Nothing happens unless you press Allow once; unticked items are left alone."
}

pub fn ask_name_swap() -> &'static str {
    "Swaps names with another item, which can't be done"
}

pub fn items_busy() -> &'static str {
    "These items are all busy with another operation; nothing was done."
}

pub fn fetch_paused() -> &'static str {
    "The user paused this download."
}

pub fn fetch_left_in_list() -> &'static str {
    "File Manager closed before the download finished; it is still in the download list, not cancelled."
}

pub fn ask_file_exact(name: &str) -> String {
    format!("File name: {name}")
}

pub fn ask_more(count: usize) -> String {
    format!("{count} more")
}
