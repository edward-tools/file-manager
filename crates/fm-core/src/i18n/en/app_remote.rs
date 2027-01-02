//! fm-app 的遠端連線與傳輸（B）。

pub fn no_service() -> &'static str {
    "This version doesn't support remote connections."
}

pub fn deleted_site() -> &'static str {
    "Deleted connection"
}

pub fn save_list_failed(error: impl std::fmt::Display) -> String {
    format!("Couldn't save the connection list: {error}")
}

pub fn changed_elsewhere() -> &'static str {
    "The connection settings were changed in another window. Select Reconnect."
}

pub fn site_deleted() -> &'static str {
    "This connection has been deleted."
}

pub fn connect_cancelled() -> &'static str {
    "Connection canceled."
}

pub fn disconnected() -> &'static str {
    "Disconnected."
}

pub fn unreadable_name() -> &'static str {
    "This name can't be read, so it can't be opened."
}

pub fn link_not_followed() -> &'static str {
    "This is a link, so it isn't followed."
}

pub fn special_file() -> &'static str {
    "This kind of special file can't be opened."
}

pub fn copied_paths(n: usize) -> String {
    let n_0 = if n == 1 { "" } else { "s" };
    format!("Copied {n} path{n_0}")
}

pub fn no_match() -> &'static str {
    "No matching remote path or connection."
}

pub fn port_hint() -> &'static str {
    "Leave blank to detect"
}

pub fn copy_of(name: impl std::fmt::Display) -> String {
    format!("{name} - Copy")
}

pub fn example_nas() -> &'static str {
    "Example: Home NAS"
}

pub fn name_or_ip() -> &'static str {
    "Name or IP"
}

pub fn user_name() -> &'static str {
    "User name"
}

pub fn key_path() -> &'static str {
    "Full path of the key file"
}

pub fn start_hint() -> &'static str {
    "Leave blank to use the server's default"
}

pub fn example_root() -> &'static str {
    "Example: /srv/share"
}

pub fn bad_ai_root() -> &'static str {
    "\"AI can only use this folder\" must start with / and can't contain \"..\". Leave it blank for no limit."
}

pub fn gone_not_saved() -> &'static str {
    "This connection was deleted, so nothing was saved."
}

pub fn settings_changed() -> &'static str {
    "The connection settings changed. Select Reconnect."
}

pub fn delete_busy() -> &'static str {
    "This connection has unfinished transfers. Delete it after they finish or are canceled."
}

pub fn close_direct() -> &'static str {
    "Direct uploads delete their partly transferred files"
}

pub fn close_overwriting() -> &'static str {
    "; originals being overwritten will be incomplete or lost"
}

pub fn sentence_end() -> &'static str {
    ". "
}

pub fn close_early() -> &'static str {
    "Uploads that just started might not be resumable. "
}

pub fn close_kept(after_other: bool) -> &'static str {
    if after_other {
        "partly transferred files are kept and can be resumed next time. "
    } else {
        "Partly transferred files are kept and can be resumed next time. "
    }
}

pub fn close_other() -> &'static str {
    "For the others, "
}

pub fn close_copying() -> &'static str {
    "Copies on the server: finished files are kept, the unfinished one is deleted, and they can't be resumed."
}

pub fn close_changing() -> &'static str {
    "Deletes (moves, renames) in progress stop partway; what's already done isn't undone."
}

pub fn close_body(n: usize, what: impl std::fmt::Display) -> String {
    let n_0 = if n == 1 { "" } else { "s" };
    format!("{n} transfer{n_0} still running. If you stop: {what}")
}

pub fn quoted(name: impl std::fmt::Display) -> String {
    format!("\"{name}\"")
}

pub fn items_count(n: usize) -> String {
    let n_0 = if n == 1 { "" } else { "s" };
    format!("{n} item{n_0}")
}

pub fn verb_create() -> &'static str {
    "New folder"
}

pub fn verb_rename() -> &'static str {
    "Rename"
}

pub fn verb_delete() -> &'static str {
    "Delete"
}

pub fn verb_download() -> &'static str {
    "Download"
}

pub fn new_folder_named(name: impl std::fmt::Display) -> String {
    format!("New folder \"{name}\"")
}

pub fn rename_to(from: impl std::fmt::Display, name: impl std::fmt::Display) -> String {
    format!("Rename \"{from}\" to \"{name}\"")
}

pub fn move_to(what: impl std::fmt::Display, into: impl std::fmt::Display) -> String {
    format!("Move {what} to {into}")
}

pub fn delete_what(what: impl std::fmt::Display) -> String {
    format!("Delete {what}")
}

pub fn upload_to(what: impl std::fmt::Display, into: impl std::fmt::Display) -> String {
    format!("Upload {what} to {into}")
}

pub fn download_to(what: impl std::fmt::Display, into: impl std::fmt::Display) -> String {
    format!("Download {what} to {into}")
}

pub fn from_start() -> &'static str {
    "Select Resume to transfer what's left; direct uploads start over."
}

pub fn two_servers() -> &'static str {
    "You can't transfer directly between two servers. Download to this PC, then upload."
}

pub fn already_running() -> &'static str {
    "The same action is still running."
}

pub fn connection_gone() -> &'static str {
    "This connection no longer exists."
}

pub fn cancelled_sentence() -> &'static str {
    "Canceled."
}

pub fn remembered_no_rename(name: impl std::fmt::Display) -> String {
    format!("Remembered that this server can't rename: {name}")
}

pub fn remembered_hint() -> &'static str {
    "From now on files are uploaded straight to their final names. You can turn this off under Advanced in the connection settings."
}

pub fn nothing_done(title: impl std::fmt::Display) -> String {
    format!("Nothing was done: {title}")
}

pub fn resume_partial() -> &'static str {
    "Partly transferred files are kept. Select Resume to continue."
}

pub fn not_resumed(title: impl std::fmt::Display) -> String {
    format!("Not resumed yet: {title}")
}

pub fn name_exists() -> &'static str {
    "An item with this name already exists."
}

pub fn uncertain_result(message: impl std::fmt::Display) -> String {
    format!("Not sure it finished: {message}")
}

pub fn cancelled_head() -> &'static str {
    "Canceled"
}

pub fn cancelled_after(done: u32) -> String {
    let done_0 = if done == 1 { "" } else { "s" };
    format!("Canceled after {done} item{done_0}")
}

pub fn skipped_tail(skipped: u32) -> String {
    format!(", skipped {skipped}")
}

pub fn uncertain_mark() -> &'static str {
    "Not sure"
}

pub fn uncertain_head() -> &'static str {
    "Not sure it finished"
}

pub fn backup_left() -> &'static str {
    "Uploaded, but the old file's backup couldn't be deleted"
}

pub fn temp_left() -> &'static str {
    "Uploaded, but a temporary file couldn't be deleted"
}

pub fn moved_backup_left() -> &'static str {
    "Moved, but the old file's backup couldn't be deleted"
}

pub fn not_all_done() -> &'static str {
    "Not everything finished"
}

pub fn head_title(head: impl std::fmt::Display, title: impl std::fmt::Display) -> String {
    format!("{head}: {title}")
}

pub fn ai_not_all_done(prefix: impl std::fmt::Display, title: impl std::fmt::Display) -> String {
    format!("Not everything finished: {prefix}{title}")
}

pub fn reconnect_first() -> &'static str {
    "Disconnected. Select Reconnect first."
}

pub fn one_rename() -> &'static str {
    "You can only rename one remote item at a time."
}

pub fn name_label() -> &'static str {
    "Name"
}

pub fn bad_name() -> &'static str {
    "The name can't be empty, . or .., and can't contain /."
}

pub fn no_downloads_folder() -> &'static str {
    "Can't find your Downloads folder. Open dual panes and use \"Download to other pane\"."
}

pub fn cut_count(count: usize) -> String {
    let count_0 = if count == 1 { "" } else { "s" };
    format!("Cut {count} item{count_0}. They move when you paste.")
}

pub fn copied_count(count: usize) -> String {
    let count_0 = if count == 1 { "" } else { "s" };
    format!(
        "Copied {count} item{count_0}. Paste on the same server to copy, or into a local folder to download."
    )
}

pub fn upload_copies() -> &'static str {
    "Uploading copies; your local files aren't moved."
}

pub fn not_pasted(error: impl std::fmt::Display) -> String {
    format!("Couldn't paste: {error}")
}

pub fn clipboard_empty() -> &'static str {
    "There are no files on the clipboard."
}

pub fn download_copies() -> &'static str {
    "Downloading copies; the files on the server aren't deleted."
}

pub fn done_created(n: u32) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("Created {n} folder{s}")
}

pub fn done_renamed(n: u32) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("Renamed {n} item{s}")
}

pub fn done_moved(n: u32) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("Moved {n} item{s}")
}

pub fn done_deleted(n: u32) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("Deleted {n} item{s}")
}

pub fn done_uploaded(n: u32) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("Uploaded {n} item{s}")
}

pub fn done_downloaded(n: u32) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("Downloaded {n} item{s}")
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

pub fn stopping() -> &'static str {
    "Stopping…"
}

pub fn checking() -> &'static str {
    "Checking"
}

pub fn done_of_total(done: impl std::fmt::Display, total: impl std::fmt::Display) -> String {
    format!("{done} / {total}")
}

pub fn item_of(done: impl std::fmt::Display, total: impl std::fmt::Display) -> String {
    format!("Item {done} of {total}")
}

pub fn per_second(size: impl std::fmt::Display) -> String {
    format!("{size}/s")
}

pub fn in_progress() -> &'static str {
    "In progress"
}

pub fn part_gap() -> &'static str {
    "  "
}

pub fn remote_heading() -> &'static str {
    "Remote connections"
}

pub fn disconnect() -> &'static str {
    "Disconnect"
}

pub fn edit() -> &'static str {
    "Edit"
}

pub fn copy() -> &'static str {
    "Copy"
}

pub fn new_connection() -> &'static str {
    "New connection"
}

pub fn type_label() -> &'static str {
    "Type"
}

pub fn auto() -> &'static str {
    "Automatic"
}

pub fn ftps_implicit() -> &'static str {
    "FTPS (990)"
}

pub fn host() -> &'static str {
    "Host"
}

pub fn port() -> &'static str {
    "Port"
}

pub fn login_method() -> &'static str {
    "Sign-in method"
}

pub fn password() -> &'static str {
    "Password"
}

pub fn key_file() -> &'static str {
    "Key file"
}

pub fn ssh_agent() -> &'static str {
    "Windows SSH agent"
}

pub fn start_at() -> &'static str {
    "Start folder"
}

pub fn ai_allowed() -> &'static str {
    "AI can use it"
}

pub fn ai_root_label() -> &'static str {
    "AI can only use this folder (blank = no limit)"
}

pub fn clear_password() -> &'static str {
    "Forget saved password"
}

pub fn ftp_warning() -> &'static str {
    "FTP isn't encrypted: passwords and file contents can be read along the way. Use SFTP or FTPS if you can."
}

pub fn use_anyway_confirm() -> &'static str {
    "I understand, use it anyway"
}

pub fn advanced() -> &'static str {
    "Advanced"
}

pub fn name_encoding() -> &'static str {
    "File name encoding"
}

pub fn tls_version() -> &'static str {
    "TLS version"
}

pub fn tls12_only() -> &'static str {
    "1.2 only"
}

pub fn tls_note() -> &'static str {
    "Set to this automatically if the server needs 1.2 when connecting. Choose Automatic to change it back."
}

pub fn direct_upload() -> &'static str {
    "Upload straight to the final name (if the server blocks renaming or deleting)"
}

pub fn identity() -> &'static str {
    "Host identity"
}

pub fn clear_identity() -> &'static str {
    "Forget saved host identity"
}

pub fn no_identity() -> &'static str {
    "No saved host identity. You'll be asked to confirm it next time you connect."
}

pub fn connection_settings() -> &'static str {
    "Connection settings"
}

pub fn password_later() -> &'static str {
    "Passwords aren't entered here; you're asked when connecting."
}

pub fn save() -> &'static str {
    "Save"
}

pub fn remove_title() -> &'static str {
    "Delete this connection?"
}

pub fn remove_body() -> &'static str {
    "The saved password is deleted too. Files on the server aren't touched."
}

pub fn force_disconnect() -> &'static str {
    "Disconnect anyway"
}

pub fn disconnect_ok() -> &'static str {
    "Disconnect"
}

pub fn ai_wants_connect() -> &'static str {
    "AI wants to connect"
}

pub fn passphrase_word() -> &'static str {
    "passphrase"
}

pub fn remember_passphrase() -> &'static str {
    "Remember passphrase"
}

pub fn remember_password() -> &'static str {
    "Remember password"
}

pub fn connect_to(name: impl std::fmt::Display) -> String {
    format!("Connect to \"{name}\"")
}

pub fn connect() -> &'static str {
    "Connect"
}

pub fn plain_site_title() -> &'static str {
    "This connection uses unencrypted FTP"
}

pub fn plain_body() -> &'static str {
    "Passwords and file contents can be read along the way."
}

pub fn plain_port_title() -> &'static str {
    "This port only offers unencrypted FTP"
}

pub fn plain_port_body() -> &'static str {
    "Only the port you entered was tried; clear it to search other ports too. With plain FTP, passwords and file contents can be read along the way."
}

pub fn plain_host_title() -> &'static str {
    "This server only offers unencrypted FTP"
}

pub fn plain_host_body() -> &'static str {
    "This server has no SFTP or FTPS. With plain FTP, passwords and file contents can be read along the way."
}

pub fn use_anyway() -> &'static str {
    "Use anyway"
}

pub fn first_time() -> &'static str {
    "This is the first time you're connecting to this server. Select \"Trust and connect\" only if the fingerprint below matches the one from its administrator."
}

pub fn key_type() -> &'static str {
    "Key type"
}

pub fn fingerprint() -> &'static str {
    "Fingerprint"
}

pub fn known_hosts() -> &'static str {
    "Your known_hosts already has the same key."
}

pub fn trust_host_title() -> &'static str {
    "Trust this server?"
}

pub fn trust_connect() -> &'static str {
    "Trust and connect"
}

pub fn untrusted_cert(reason: impl std::fmt::Display) -> String {
    format!("Windows doesn't trust this certificate: {reason}")
}

pub fn self_signed_note() -> &'static str {
    "This is common for a NAS you set up yourself. Select \"Trust and connect\" only if the fingerprint matches the one shown on the server."
}

pub fn issued_to() -> &'static str {
    "Issued to"
}

pub fn issued_by() -> &'static str {
    "Issued by"
}

pub fn valid_period() -> &'static str {
    "Valid"
}

pub fn date_range(from: impl std::fmt::Display, to: impl std::fmt::Display) -> String {
    format!("{from} to {to}")
}

pub fn trust_cert_title() -> &'static str {
    "Trust this certificate?"
}

pub fn cancel() -> &'static str {
    "Cancel"
}

pub fn identity_changed_title() -> &'static str {
    "The server's identity changed, so the connection was stopped"
}

pub fn identity_changed_body(name: impl std::fmt::Display) -> String {
    format!(
        "The identity of \"{name}\" differs from the one saved last time. The server may have been reinstalled, or someone may be impersonating it."
    )
}

pub fn new_fingerprint() -> &'static str {
    "New fingerprint"
}

pub fn identity_advice() -> &'static str {
    "Check with the administrator first. If it's fine, go to Connection settings > Advanced, forget the saved host identity, and connect again."
}

pub fn open_settings() -> &'static str {
    "Open connection settings"
}

pub fn close() -> &'static str {
    "Close"
}

pub fn unfinished_title() -> &'static str {
    "Transfers are still running"
}

pub fn keep_open() -> &'static str {
    "Keep open"
}

pub fn stop_close() -> &'static str {
    "Stop and close"
}

pub fn path_message(path: impl std::fmt::Display, message: impl std::fmt::Display) -> String {
    format!("{path}: {message}")
}

pub fn and_more(count: usize) -> String {
    format!("…and {count} more")
}

pub fn includes_folders(folders: usize) -> String {
    let what = if folders == 1 {
        "is a folder"
    } else {
        "are folders"
    };
    format!("{folders} of them {what}; everything inside is deleted too.")
}

pub fn delete_title(count: usize) -> String {
    let count_0 = if count == 1 { "" } else { "s" };
    format!("Permanently delete {count} item{count_0}?")
}

pub fn no_recycle_gone() -> &'static str {
    "The server has no Recycle Bin, so deleted items can't be restored."
}

pub fn no_recycle() -> &'static str {
    "The server has no Recycle Bin."
}

pub fn delete_forever() -> &'static str {
    "Delete permanently"
}

pub fn check_first() -> &'static str {
    "Check before continuing"
}

pub fn ask_continue() -> &'static str {
    "Continue?"
}

pub fn others_continue(count: usize) -> String {
    format!("Continue with the other {count}?")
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

pub fn replace_upload() -> &'static str {
    "Replace: the original on the server is lost and can't be restored."
}

pub fn replace_download() -> &'static str {
    "Replace: the original on this PC goes to the Recycle Bin."
}

pub fn same_names(count: usize) -> String {
    let count_0 = if count == 1 { "" } else { "s" };
    format!("{count} item{count_0} with the same name")
}

pub fn ok() -> &'static str {
    "OK"
}

pub fn quoted_size(name: impl std::fmt::Display, size: impl std::fmt::Display) -> String {
    format!("\"{name}\"{size}")
}

pub fn in_parentheses(size: impl std::fmt::Display) -> String {
    format!(" ({size})")
}

pub fn ask_download() -> &'static str {
    "Download?"
}

pub fn download_to_folder(folder: impl std::fmt::Display) -> String {
    format!("Download to {folder}")
}

pub fn no_auto_open() -> &'static str {
    "It won't open automatically when done."
}

pub fn waiting_you() -> &'static str {
    "Waiting for you"
}

pub fn name_text(name: impl std::fmt::Display, text: impl std::fmt::Display) -> String {
    format!("{name}: {text}")
}

pub fn edit_ask(name: impl std::fmt::Display) -> String {
    format!("“{name}” was changed. Upload it back?")
}

pub fn edit_carried(
    name: impl std::fmt::Display,
    site: impl std::fmt::Display,
    path: impl std::fmt::Display,
) -> String {
    format!("Changes to “{name}” haven't been uploaded (from {site}: {path})")
}

pub fn edit_upload() -> &'static str {
    "Upload"
}

pub fn edit_not_now() -> &'static str {
    "Not now"
}

pub fn edit_keep() -> &'static str {
    "Save a copy"
}

pub fn edit_discard() -> &'static str {
    "Discard"
}

pub fn edit_changed_title() -> &'static str {
    "The file on the server has changed"
}

pub fn edit_changed(name: impl std::fmt::Display) -> String {
    format!("“{name}” on the server is different from the copy you downloaded.")
}

pub fn edit_gone(name: impl std::fmt::Display) -> String {
    format!("“{name}” is no longer on the server.")
}

pub fn edit_overwrite() -> &'static str {
    "Overwrite"
}

pub fn edit_new_name() -> &'static str {
    "Use a new name"
}

pub fn edit_uploaded(name: impl std::fmt::Display) -> String {
    format!("Uploaded “{name}”")
}

pub fn edit_saved(path: impl std::fmt::Display) -> String {
    format!("Saved a copy to {path}")
}

pub fn edit_discarded() -> &'static str {
    "The changed copy was moved to the Recycle Bin"
}

pub fn edit_name() -> &'static str {
    "This PC can't keep that file name as it is, so the file can't be edited."
}

pub fn edit_no_folder(why: impl std::fmt::Display) -> String {
    format!("Can't keep a copy for editing: {why}")
}

pub fn edit_not_saved(why: impl std::fmt::Display) -> String {
    format!("Didn't work: {why}")
}

pub fn edit_fetching(name: impl std::fmt::Display) -> String {
    format!("Downloading “{name}” to edit")
}

pub fn edit_no_site(name: impl std::fmt::Display) -> String {
    format!("“{name}” was changed, but its connection has been deleted.")
}

pub fn copy_to(what: impl std::fmt::Display, into: impl std::fmt::Display) -> String {
    format!("Copy {what} to {into}")
}

pub fn done_copied(n: u32) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("Copied {n} item{s}")
}

pub fn via_this_pc() -> &'static str {
    "through this PC"
}

pub fn links_skipped_tail(n: usize) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!(", skipped {n} link{s} or unknown item{s}")
}
