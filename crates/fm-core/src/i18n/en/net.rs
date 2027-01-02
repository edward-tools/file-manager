//! fm-net（B）。

pub fn no_sftp_used_ftp() -> &'static str {
    "This server doesn't offer SFTP, so unencrypted FTP is used"
}

pub fn no_sftp_used_ftps() -> &'static str {
    "This server doesn't offer SFTP, so FTPS is used"
}

pub fn cred_save_failed(code: i32) -> String {
    format!("Couldn't save the password to Windows Credential Manager (0x{code:08X}).")
}

pub fn cred_delete_failed(code: i32) -> String {
    format!("Couldn't delete the password from Credential Manager (0x{code:08X}).")
}

pub fn heard_ssh() -> &'static str {
    "is SSH"
}

pub fn heard_ftp() -> &'static str {
    "is FTP"
}

pub fn heard_silent() -> &'static str {
    "connects but doesn't respond"
}

pub fn heard_unreachable() -> &'static str {
    "can't be reached"
}

pub fn heard_dropped() -> &'static str {
    "disconnects right away"
}

pub fn heard_code(other: impl std::fmt::Display) -> String {
    format!("replied with code {other}")
}

pub fn heard_garbled() -> &'static str {
    "replied with something unreadable"
}

pub fn line_dropped() -> &'static str {
    "disconnected"
}

pub fn dropped_or_garbled() -> &'static str {
    "disconnected or replied with something unreadable"
}

pub fn no_answer() -> &'static str {
    "took too long to respond"
}

pub fn ssh_only_login(port: impl std::fmt::Display) -> String {
    format!(
        "Keys and the SSH agent only work with SFTP, but port {port} on this server is FTP. Sign in with a password, or turn on SFTP on the server."
    )
}

pub fn auth_tls_failed(why: impl std::fmt::Display) -> String {
    format!(
        "When encryption (AUTH TLS) was requested, the server {why}, so it can't be confirmed that the connection is encrypted and it was stopped. It won't switch to an unencrypted connection."
    )
}

pub fn port_heard(port: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("port {port} {why}")
}

pub fn detect_failed(tried: impl std::fmt::Display) -> String {
    format!(
        "Couldn't find a usable service automatically. Tried: {tried}. You can choose the type and port in the connection settings."
    )
}

pub fn tried_gap() -> &'static str {
    "; "
}

pub fn no_encrypted_answer() -> &'static str {
    "didn't respond to an encrypted connection"
}

pub fn no_settings() -> &'static str {
    "The settings for this connection weren't found."
}

pub fn internal_error() -> &'static str {
    "The connection program had an internal error."
}

pub fn check_expired() -> &'static str {
    "The check results are out of date. Run it again."
}

pub fn bad_start_folder() -> &'static str {
    "The start folder in the connection settings isn't valid."
}

pub fn too_many() -> &'static str {
    "The server says there are too many connections."
}

pub fn not_bytes() -> &'static str {
    "Not a byte string"
}

pub fn connection_dropped() -> &'static str {
    "The connection was lost."
}

pub fn server_silent() -> &'static str {
    "The server took too long to respond."
}

pub fn connection_dropped_kind(kind: impl std::fmt::Display) -> String {
    format!("The connection was lost ({kind}).")
}

pub fn data_tls_failed(why: impl std::fmt::Display) -> String {
    format!("Couldn't encrypt the data connection ({why}).")
}

pub fn server_closed(text: impl std::fmt::Display) -> String {
    format!("The server closed the connection ({text}).")
}

pub fn data_failed(text: impl std::fmt::Display) -> String {
    format!("The data connection failed ({text}).")
}

pub fn data_refused(text: impl std::fmt::Display) -> String {
    format!("The server refused this data connection ({text}).")
}

pub fn login_refused_530() -> &'static str {
    "The server refused the sign-in (code 530)."
}

pub fn server_full(text: impl std::fmt::Display) -> String {
    format!("The server is out of space ({text}).")
}

pub fn not_supported_text(text: impl std::fmt::Display) -> String {
    format!("The server doesn't support this ({text}).")
}

pub fn server_refused(text: impl std::fmt::Display) -> String {
    format!("The server refused ({text}).")
}

pub fn server_error(text: impl std::fmt::Display) -> String {
    format!("The server returned an error ({text}).")
}

pub fn ftp_garbled() -> &'static str {
    "The server's reply couldn't be understood."
}

pub fn ftp_error(other: impl std::fmt::Display) -> String {
    format!("FTP error: {other}")
}

pub fn cant_connect(
    host: impl std::fmt::Display,
    port: impl std::fmt::Display,
    why: impl std::fmt::Display,
) -> String {
    format!("Can't connect to {host}:{port} ({why}).")
}

pub fn timed_out() -> &'static str {
    "timed out"
}

pub fn tls_failed(why: impl std::fmt::Display) -> String {
    format!("Couldn't set up encryption ({why}). It won't switch to an unencrypted connection.")
}

pub fn login_refused(code: impl std::fmt::Display) -> String {
    format!("The server refused the sign-in (code {code}).")
}

pub fn cert_changed() -> &'static str {
    "The server's certificate is different from a moment ago, so the connection was stopped."
}

pub fn name_not_encodable() -> &'static str {
    "The name has characters that this connection's encoding can't represent."
}

pub fn name_unsendable() -> &'static str {
    "The name has characters that can't be sent."
}

pub fn listing_unreadable() -> &'static str {
    "This folder's listing format can't be understood, so it can't be checked whether the file exists."
}

pub fn info_unreadable() -> &'static str {
    "The file information from the server couldn't be understood."
}

pub fn unlisted_unsure() -> &'static str {
    "The server has a file with this name but doesn't list it, so it can't be checked whether it's a link. Nothing was changed."
}

pub fn parent_unlisted_unsure() -> &'static str {
    "The parent folder's listing doesn't include it, so it can't be checked whether it's a link. Nothing was changed."
}

pub fn denied_530() -> &'static str {
    "Permission denied (server code 530)."
}

pub fn no_atomic_replace() -> &'static str {
    "FTP has no one-step replace command."
}

pub fn resume_out_of_range() -> &'static str {
    "The resume position is out of range."
}

pub fn half_size_mismatch() -> &'static str {
    "The partial file on the server isn't the expected size, so it can't be resumed."
}

pub fn upload_dropped() -> &'static str {
    "The upload was interrupted."
}

pub fn upload_dropped_kind(kind: impl std::fmt::Display) -> String {
    format!("The upload was interrupted ({kind}).")
}

pub fn connection_closed() -> &'static str {
    "The connection is closed."
}

pub fn cert_revoked(shown: impl std::fmt::Display) -> String {
    format!("The server's certificate has been revoked, so the connection was stopped ({shown}).")
}

pub fn cert_mismatch(shown: impl std::fmt::Display) -> String {
    format!(
        "The server's certificate is different from the one confirmed before, so the connection was stopped (now {shown})."
    )
}

pub fn password_word() -> &'static str {
    "Password"
}

pub fn bad_login_reason() -> &'static str {
    "Wrong user name or password"
}

pub fn plain_not_accepted() -> &'static str {
    "Plain FTP isn't encrypted. Confirm it in the connection settings first."
}

pub fn ftp_password_only() -> &'static str {
    "FTP and FTPS only support password sign-in."
}

pub fn user_unsendable() -> &'static str {
    "The user name has characters that can't be sent."
}

pub fn cert_unreadable() -> &'static str {
    "(unreadable)"
}

pub fn why_unknown_issuer() -> &'static str {
    "The issuer isn't trusted by Windows (for example, a NAS self-signed certificate)"
}

pub fn why_expired() -> &'static str {
    "The certificate has expired"
}

pub fn why_not_yet() -> &'static str {
    "The certificate isn't valid yet"
}

pub fn why_name() -> &'static str {
    "The name on the certificate doesn't match the server"
}

pub fn why_revoked() -> &'static str {
    "The certificate has been revoked"
}

pub fn why_other_debug(other: impl std::fmt::Debug) -> String {
    format!("The certificate didn't pass verification ({other:?})")
}

pub fn why_other(other: impl std::fmt::Display) -> String {
    format!("The certificate didn't pass verification ({other})")
}

pub fn why_self_signed() -> &'static str {
    "Self-signed certificate"
}

pub fn why_gap() -> &'static str {
    "; "
}

pub fn cert_store_failed(e: impl std::fmt::Display) -> String {
    format!("Couldn't read the Windows certificate store ({e}).")
}

pub fn why_not_confirmed() -> &'static str {
    "The certificate differs from the one confirmed"
}

pub fn tls_setup_failed(e: impl std::fmt::Display) -> String {
    format!("Couldn't set up encryption ({e}).")
}

pub fn unknown_command() -> &'static str {
    "Unrecognized command. Make sure fm.exe and fm-net.exe are the same version."
}

pub fn internal_error_at(at: impl std::fmt::Display) -> String {
    format!("The connection program had an internal error ({at}).")
}

pub fn remote_start_failed(error: impl std::fmt::Display) -> String {
    format!("Couldn't start remote connections: {error}")
}

pub fn bin_check_silent() -> &'static str {
    "Checking the Recycle Bin didn't respond."
}

pub fn not_recycled() -> &'static str {
    "It wasn't moved to the Recycle Bin."
}

pub fn recycle_silent() -> &'static str {
    "Moving to the Recycle Bin didn't respond."
}

pub fn local_disk_full() -> &'static str {
    "There isn't enough space on this PC. Free up some space and try again to continue."
}

pub fn local_denied() -> &'static str {
    "You don't have permission to write or read on this PC."
}

pub fn local_in_use() -> &'static str {
    "Another program is using the file. Close it and try again."
}

pub fn local_not_found() -> &'static str {
    "This file or folder wasn't found on this PC."
}

pub fn local_exists() -> &'static str {
    "An item with the same name already exists on this PC."
}

pub fn local_io_failed(error: impl std::fmt::Display) -> String {
    format!("Couldn't read or write the local file ({error}).")
}

pub fn changed_since_listed() -> &'static str {
    "This item changed after it was listed. Refresh and try again."
}

pub fn target_not_folder() -> &'static str {
    "The destination isn't a folder."
}

pub fn target_gone() -> &'static str {
    "The destination folder is gone."
}

pub fn already_gone() -> &'static str {
    "This item is no longer on the server."
}

pub fn server_has_link() -> &'static str {
    "The item with this name on the server is a link, which isn't followed; a folder can't be replaced."
}

pub fn folder_over_file() -> &'static str {
    "One is a folder and one is a file; a folder can't be replaced."
}

pub fn folder_not_replaced() -> &'static str {
    "A folder can't be replaced."
}

pub fn file_over_folder() -> &'static str {
    "One is a file and one is a folder; a folder can't be replaced."
}

pub fn not_regular_replace() -> &'static str {
    "That isn't a regular file, so it can't be replaced."
}

pub fn link_not_replaced() -> &'static str {
    "That's a link or special file, so it isn't replaced."
}

pub fn bin_check_failed() -> &'static str {
    "Couldn't check the Recycle Bin."
}

pub fn no_new_name() -> &'static str {
    "Couldn't find a new name to use."
}

pub fn read_folder_failed() -> &'static str {
    "Couldn't read the folder on this PC."
}

pub fn dup_first_only() -> &'static str {
    "Two items with the same name are selected; only the first can be transferred."
}

pub fn name_not_on_server() -> &'static str {
    "This name can't be used on the server."
}

pub fn too_deep_stop() -> &'static str {
    "Too many folder levels, so it stopped."
}

pub fn bad_name_skipped() -> &'static str {
    "The file name can't be decoded or isn't safe, so it isn't downloaded."
}

pub fn link_skipped() -> &'static str {
    "It's a link, so it isn't followed."
}

pub fn not_regular_skipped() -> &'static str {
    "It isn't a regular file, so it isn't downloaded."
}

pub fn local_target_gone() -> &'static str {
    "The destination folder on this PC is gone."
}

pub fn link_no_download() -> &'static str {
    "It's a link, so it isn't downloaded."
}

pub fn renamed_example(old: impl std::fmt::Display, new: impl std::fmt::Display) -> String {
    format!("\"{old}\" becomes \"{new}\"")
}

pub fn renamed_warning(count: usize, examples: impl std::fmt::Display) -> String {
    let names = if count == 1 {
        "it gets a different name"
    } else {
        "they get different names"
    };
    let count_0 = if count == 1 { "" } else { "s" };
    format!(
        "{count} file name{count_0} can't be used on Windows (or would collide), so {names}, for example: {examples}."
    )
}

pub fn list_gap() -> &'static str {
    ", "
}

pub fn cant_move() -> &'static str {
    "This item can't be moved."
}

pub fn move_into_self() -> &'static str {
    "It can't be moved into itself."
}

pub fn already_there() -> &'static str {
    "It's already in this folder."
}

pub fn dup_move_first() -> &'static str {
    "Two items with the same name are selected; only the first can be moved."
}

pub fn too_deep() -> &'static str {
    "Too many folder levels."
}

pub fn unworkable_name() -> &'static str {
    "It contains a file name that can't be worked with."
}

pub fn no_delete_root() -> &'static str {
    "The top-level folder can't be deleted."
}

pub fn incomplete_listing(message: impl std::fmt::Display) -> String {
    format!("Its contents couldn't be fully listed, so nothing is deleted. {message}")
}

pub fn delete_warning(files: usize, folders: usize) -> String {
    let files_0 = if files == 1 { "" } else { "s" };
    let folders_1 = if folders == 1 { "" } else { "s" };
    format!(
        "{files} file{files_0} and {folders} folder{folders_1} will be permanently deleted and can't be restored."
    )
}

pub fn bad_new_name() -> &'static str {
    "The name can't be blank, \".\" or \"..\", and can't contain \"/\"."
}

pub fn name_taken() -> &'static str {
    "An item with the same name already exists."
}

pub fn link_not_followed() -> &'static str {
    "It's a link, so it isn't followed."
}

pub fn name_not_sendable() -> &'static str {
    "This name can't be sent to the server."
}

pub fn no_rename_root() -> &'static str {
    "The top-level folder can't be renamed."
}

pub fn lost_after_request() -> &'static str {
    "The connection was lost after the request was sent, so it's not known whether it finished. Refresh to check; it wasn't sent again."
}

pub fn was_cancelled() -> &'static str {
    "Canceled."
}

pub fn lost_sentence() -> &'static str {
    "The connection was lost."
}

pub fn denied_sentence() -> &'static str {
    "Permission denied."
}

pub fn not_transferred() -> &'static str {
    "Not completely transferred."
}

pub fn target_not_replaceable() -> &'static str {
    "The item to replace is now a folder or special file, so nothing was replaced."
}

pub fn target_changed() -> &'static str {
    "The file to replace changed after you were asked, so nothing was replaced."
}

pub fn appeared_not_overwritten() -> &'static str {
    "An item with the same name appeared at the destination, so nothing was overwritten."
}

pub fn replace_timeout_new(secs: impl std::fmt::Display) -> String {
    format!(
        "Replacing didn't finish within {secs} seconds, so it's not known whether the new file is in place."
    )
}

pub fn no_backup_name() -> &'static str {
    "Couldn't find a temporary name for the old file, so nothing was replaced."
}

pub fn replace_timeout_old(secs: impl std::fmt::Display, kept: impl std::fmt::Display) -> String {
    format!(
        "Replacing didn't finish within {secs} seconds; the old file might now be called {kept}."
    )
}

pub fn lost_old_maybe_renamed(kept: impl std::fmt::Display) -> String {
    format!("The connection was lost; the old file may have been renamed to {kept}.")
}

pub fn lost_new_unsure(kept: impl std::fmt::Display) -> String {
    format!(
        "The connection was lost, so it's not known whether the new file is in place. The old file is at {kept}."
    )
}

pub fn replace_failed_rename_back(kept: impl std::fmt::Display) -> String {
    format!("Replacing failed. The old file is now called {kept}; rename it back yourself.")
}

pub fn name_unusable() -> &'static str {
    "This name can't be used."
}

pub fn moved_backup_stays(moved: impl std::fmt::Display, kept: impl std::fmt::Display) -> String {
    format!("{moved}The old file's backup couldn't be deleted and is still on the server: {kept}")
}

pub fn listing_unsure_not_deleted() -> &'static str {
    "This folder's listing can't be understood, so it can't be checked. Nothing was deleted."
}

pub fn partly_deleted(message: impl std::fmt::Display, removed: usize) -> String {
    let have = if removed == 1 { "has" } else { "have" };
    let removed_0 = if removed == 1 { "" } else { "s" };
    format!(
        "{message} {removed} item{removed_0} inside {have} been deleted and the folder remains. List it again to check what's left."
    )
}

pub fn partly_deleted_unsure(message: impl std::fmt::Display, removed: usize) -> String {
    let have = if removed == 1 { "has" } else { "have" };
    let removed_0 = if removed == 1 { "" } else { "s" };
    format!(
        "{message} {removed} item{removed_0} inside {have} definitely been deleted; the folder might remain. List it again to check."
    )
}

pub fn cancelled_partly_deleted() -> &'static str {
    "Canceled; only part was deleted."
}

pub fn not_all_deleted(message: impl std::fmt::Display) -> String {
    format!("Not everything was deleted. {message}")
}

pub fn was_cancelled_short() -> &'static str {
    "Canceled."
}

pub fn no_sftp() -> &'static str {
    "This server has SSH but not SFTP. Turn on SFTP on the server, or switch to FTPS in the connection settings."
}

pub fn sftp_lost() -> &'static str {
    "The connection to the server was lost. Check the network and try again."
}

pub fn sftp_not_found() -> &'static str {
    "This item wasn't found on the server."
}

pub fn sftp_denied() -> &'static str {
    "Permission denied. Make sure this account can read and write this location."
}

pub fn sftp_unsupported() -> &'static str {
    "This server doesn't support this action."
}

pub fn sftp_failure(message: impl std::fmt::Display) -> String {
    format!(
        "The server reported a failure ({message}). Common causes: the disk is full or over quota, an item with the same name exists, or the folder isn't empty."
    )
}

pub fn sftp_timeout() -> &'static str {
    "The server took too long to respond. Check the network and try again."
}

pub fn sftp_limited() -> &'static str {
    "This exceeds a limit of the server (for example, too many open files)."
}

pub fn sftp_transfer_failed(message: impl std::fmt::Display) -> String {
    format!(
        "The transfer failed; the server reported \"{message}\". Common causes: the disk is full, over quota, or you don't have permission."
    )
}

pub fn old_crypto_only() -> &'static str {
    "This server only offers old, insecure encryption, so it can't be connected. Update SSH on the server."
}

pub fn refused_connect() -> &'static str {
    "The server refused the connection. Check the port and that SFTP is turned on."
}

pub fn sftp_lost_or_not() -> &'static str {
    "The connection was lost, or the other end isn't an SFTP server."
}

pub fn unreachable_30s() -> &'static str {
    "Can't reach the server (waited 30 seconds). Check the host name, port, and network."
}

pub fn unreachable() -> &'static str {
    "Can't reach the server. Check the host name, port, and network."
}

pub fn host_key_changed(fingerprint: impl std::fmt::Display) -> String {
    format!(
        "This server's identity is different from last time, so it stopped without sending your user name or password. The server may have been reinstalled, or someone may be impersonating it. If you're sure it's fine, forget the old fingerprint in the connection settings and connect again (now {fingerprint})."
    )
}

pub fn host_key_changed_again() -> &'static str {
    "The server's identity changed again while you were confirming the fingerprint, so it stopped without sending your user name or password."
}

pub fn auth_retry() -> &'static str {
    "Sign-in didn't pass. Try again."
}

pub fn password_refused() -> &'static str {
    "This server doesn't accept password sign-in. Use a key file or ssh-agent."
}

pub fn second_step_failed() -> &'static str {
    "The second verification step didn't pass."
}

pub fn stored_password_wrong() -> &'static str {
    "The saved password is wrong. Enter it again."
}

pub fn wrong_password() -> &'static str {
    "Wrong password."
}

pub fn wrong_login() -> &'static str {
    "Wrong user name or password."
}

pub fn key_then_failed() -> &'static str {
    "The key was accepted, but the next step the server required didn't pass."
}

pub fn key_unreadable(shown: impl std::fmt::Display) -> String {
    format!("Can't read the key file \"{shown}\". Make sure it exists and you have permission.")
}

pub fn key_not_text(shown: impl std::fmt::Display) -> String {
    format!("\"{shown}\" isn't a text key file.")
}

pub fn key_format() -> &'static str {
    "Can't understand this key file. OpenSSH, PEM, and PuTTY (PPK) ed25519, ECDSA, and RSA keys are supported."
}

pub fn key_passphrase() -> &'static str {
    "Key passphrase"
}

pub fn wrong_passphrase() -> &'static str {
    "Wrong passphrase."
}

pub fn wrong_key_passphrase() -> &'static str {
    "Wrong key passphrase."
}

pub fn key_rejected() -> &'static str {
    "The server doesn't accept this key. Make sure the public key is on the server and the user name is correct."
}

pub fn no_agent() -> &'static str {
    "Can't connect to the Windows ssh-agent. Make sure the \"OpenSSH Authentication Agent\" service is running and a key has been added with ssh-add."
}

pub fn agent_rejected() -> &'static str {
    "The server accepts none of the keys in ssh-agent (or the agent has no keys)."
}

pub fn no_more_channels() -> &'static str {
    "The server won't open another connection."
}

pub fn unencodable_name() -> &'static str {
    "This name has characters that the connection's file name encoding can't write."
}

pub fn start_unreadable() -> &'static str {
    "The start location from the server can't be understood. Enter a start folder in the connection settings."
}

pub fn no_direct_replace() -> &'static str {
    "This server doesn't support replacing directly."
}

pub fn again() -> &'static str {
    "This server can't rename files. To overwrite the original directly, upload again."
}

pub fn again_one() -> &'static str {
    "The server doesn't allow this file to be replaced by renaming; the original wasn't changed. To overwrite it directly, upload again."
}

pub fn failed_with_notices(
    failed: usize,
    first: impl std::fmt::Display,
    notices: impl std::fmt::Display,
) -> String {
    let failed_0 = if failed == 1 { "" } else { "s" };
    let first = first.to_string();
    let stop = if first.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    format!("{failed} item{failed_0} didn't succeed. First reason: {first}{stop} Also: {notices}")
}

pub fn cancelled_partly() -> &'static str {
    "Canceled; only part was finished."
}

pub fn and_more(count: usize, rest: impl std::fmt::Display) -> String {
    format!(" {count} more: {rest}")
}

pub fn failed_with_message(
    failed: usize,
    first: impl std::fmt::Display,
    message: impl std::fmt::Display,
) -> String {
    let failed_0 = if failed == 1 { "" } else { "s" };
    let first = first.to_string();
    let stop = if first.ends_with(['.', '!', '?']) {
        ""
    } else {
        "."
    };
    format!("{failed} item{failed_0} didn't succeed. First reason: {first}{stop} Also: {message}")
}

pub fn failed_first(failed: usize, first: impl std::fmt::Display) -> String {
    let failed_0 = if failed == 1 { "" } else { "s" };
    format!("{failed} item{failed_0} didn't succeed. First reason: {first}")
}

pub fn temp_is_folder() -> &'static str {
    "A folder is using the temporary file's name."
}

pub fn temp_in_use() -> &'static str {
    "Another window or program is writing this file's temporary file, so it was left alone."
}

pub fn dest_busy() -> &'static str {
    "Another transfer is writing to this destination. Wait for it to finish, then select Resume."
}

pub fn source_not_file() -> &'static str {
    "The source on this PC is no longer a regular file."
}

pub fn sent_not_renamed(why: impl std::fmt::Display, part: impl std::fmt::Display) -> String {
    format!("The file was transferred, but {why}, so it wasn't renamed to its final name: {part}")
}

pub fn source_changed_not_replaced() -> &'static str {
    "The local file changed during the upload, so the file on the server wasn't replaced."
}

pub fn backup_stays(uploaded: impl std::fmt::Display, kept: impl std::fmt::Display) -> String {
    format!(
        "{uploaded}The old file's backup couldn't be deleted and is still on the server: {kept}"
    )
}

pub fn temp_may_remain(at: impl std::fmt::Display) -> String {
    format!("A temporary file may still be on the server: {at}")
}

pub fn part_or_other(part: impl std::fmt::Display, other: impl std::fmt::Display) -> String {
    format!("{part} or {other}")
}

pub fn temp_stays(part: impl std::fmt::Display) -> String {
    format!("The temporary file couldn't be deleted and is still on the server: {part}")
}

pub fn uploaded_left(uploaded: impl std::fmt::Display, left: impl std::fmt::Display) -> String {
    format!("{uploaded}{left}")
}

pub fn why_temp_stays(why: impl std::fmt::Display, part: impl std::fmt::Display) -> String {
    format!("{why} The temporary file couldn't be deleted and is still on the server: {part}")
}

pub fn link_no_replace() -> &'static str {
    "The item to replace is a link and this server can't rename, so nothing was replaced."
}

pub fn unconfirmed() -> &'static str {
    "The file was transferred, but the server didn't confirm it and it hasn't been verified yet"
}

pub fn size_mismatch() -> &'static str {
    "The size on the server doesn't match the local file."
}

pub fn source_changed() -> &'static str {
    "The local file changed during the upload."
}

pub fn source_unreadable(why: impl std::fmt::Display) -> String {
    format!(
        "The file was transferred, but the local source can't be read, so it couldn't be verified ({why})"
    )
}

pub fn missing_on_server() -> &'static str {
    "The file was transferred, but it can't be seen on the server; it may have been collected already"
}

pub fn no_size_reply() -> &'static str {
    "The file was transferred, but the server didn't report its size, so it couldn't be verified"
}

pub fn cancelled_unverified() -> &'static str {
    "The file was transferred but not verified yet (canceled)"
}

pub fn server_unverifiable(why: impl std::fmt::Display) -> String {
    format!("The file was transferred, but it couldn't be verified on the server ({why})")
}

pub fn why_check_server(
    why: impl std::fmt::Display,
    check_server: impl std::fmt::Display,
    dest: impl std::fmt::Display,
) -> String {
    let why = why.to_string();
    let why = why.trim_end_matches('.');
    format!("{why}. {check_server}{dest}")
}

pub fn unsure_emptied() -> &'static str {
    "Not sure whether the original on the server was emptied. "
}

pub fn unsure_created() -> &'static str {
    "Not sure whether this file was created on the server, so nothing was deleted. "
}

pub fn unsure_cleared(
    check_server: impl std::fmt::Display,
    dest: impl std::fmt::Display,
    original: impl std::fmt::Display,
) -> String {
    format!("Not sure whether it was cleared. {check_server}{dest}{original}")
}

pub fn temp_invisible() -> &'static str {
    "the temporary file can't be seen on the server"
}

pub fn temp_unverifiable(why: impl std::fmt::Display) -> String {
    format!("the temporary file couldn't be verified on the server ({why})")
}

pub fn size_mismatch_kept() -> &'static str {
    "The size on the server doesn't match the local file, so the original wasn't replaced."
}

pub fn server_source_gone() -> &'static str {
    "The source on the server is gone or is no longer a regular file."
}

pub fn source_changed_redownload() -> &'static str {
    "The source changed during the download. Download it again."
}

pub fn temp_touched() -> &'static str {
    "Another program changed the temporary file, so the original wasn't replaced."
}

pub fn not_recycled_not_replaced(why: impl std::fmt::Display) -> String {
    format!("The old file couldn't be moved to the Recycle Bin, so it wasn't replaced. {why}")
}

pub fn rename_internal() -> &'static str {
    "An internal error occurred while renaming."
}

pub fn wrong_direction() -> &'static str {
    "Wrong transfer direction."
}

pub fn reconnecting() -> &'static str {
    "The connection was lost. Reconnecting…"
}

pub fn name_not_local() -> &'static str {
    "This name can't be used on this PC."
}

pub fn preview_needs_login() -> &'static str {
    "The connection was closed after being idle. Press F5 to reconnect."
}

pub fn copy_into_self() -> &'static str {
    "A folder can't be copied into itself."
}

pub fn copy_one_connection() -> &'static str {
    "This server allows only one connection, so it can't copy on the server."
}

pub fn copy_same_file() -> &'static str {
    "The source and the destination are the same file, so nothing was replaced."
}

pub fn copy_no_rename() -> &'static str {
    "This server doesn't allow renaming, so this file wasn't copied. The existing file is unchanged."
}

pub fn copy_source_changed() -> &'static str {
    "The source changed while it was being copied, so nothing was written."
}

pub fn copy_into_source() -> &'static str {
    "This file is also part of what you're copying, so it can't be replaced."
}

pub fn copy_size_mismatch() -> &'static str {
    "The temporary file on the server doesn't match the source size, so the original file wasn't replaced."
}

pub fn copy_not_renamed() -> &'static str {
    "The connection dropped while renaming. After reconnecting: the rename didn't happen and the existing file is unchanged."
}

pub fn copy_temp_left(part: impl std::fmt::Display) -> String {
    format!("A temporary file may remain on the server: {part}")
}

pub fn copy_backup_stays(kept: impl std::fmt::Display) -> String {
    format!(
        "The file was copied, but the backup of the old file couldn't be deleted and is still on the server: {kept}"
    )
}
