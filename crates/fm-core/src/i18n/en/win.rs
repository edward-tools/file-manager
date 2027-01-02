//! fm-win 的其他部分（D）。

pub fn thumbnail_pixels() -> &'static str {
    "Can't read the thumbnail's pixels."
}

pub fn ssh_missing() -> &'static str {
    "This computer has no ssh. Add \"OpenSSH Client\" in Windows Optional features."
}
pub fn unsupported_path() -> &'static str {
    "This kind of path isn't supported."
}

pub fn trailing_space() -> &'static str {
    "The name ends with a space or a period."
}

pub fn changed_while_hashing() -> &'static str {
    "The file changed while it was being read"
}

pub fn type_file() -> &'static str {
    "File"
}

pub fn files_still_open(code: u32) -> String {
    format!("Files are still open (error {code})")
}

pub fn open_trailing_space() -> &'static str {
    "The name ends with a space or a period. Other programs would open a different file, so it isn't opened."
}

pub fn new_file_of(extension: impl std::fmt::Display) -> String {
    format!("{extension} file")
}

pub fn size_crashed() -> &'static str {
    "Calculating the size stopped unexpectedly."
}

pub mod device {
    pub fn not_ejectable() -> &'static str {
        "This device can't be ejected."
    }

    pub fn not_found() -> &'static str {
        "Device not found, so nothing was ejected."
    }

    pub fn dismount_failed() -> &'static str {
        "Couldn't dismount the volume."
    }

    pub fn not_ejected() -> &'static str {
        "The device wasn't ejected."
    }

    pub fn in_use() -> &'static str {
        "A program is still using this device. Close programs with files open on it and try again."
    }
}

pub mod error {
    pub fn batch_line_break() -> &'static str {
        "A batch file cannot receive an argument with a line break unchanged, so nothing was run."
    }

    pub fn command_too_long() -> &'static str {
        "The command is too long (8,191 characters for batch files, 32,767 otherwise), so nothing was run. Select fewer files."
    }

    pub fn with_code(text: impl std::fmt::Display, code: impl std::fmt::Display) -> String {
        format!("{text} (error {code})")
    }

    pub fn hresult(hresult: u32, message: impl std::fmt::Display) -> String {
        format!("Windows reported an error (0x{hresult:08X}): {message}")
    }

    pub fn read_failed(error: impl std::fmt::Display) -> String {
        format!("Couldn't read: {error}")
    }

    pub fn still_waiting() -> &'static str {
        "Too many requests are still waiting for this location, so this one wasn't sent. Try again later."
    }

    pub fn server_timeout() -> &'static str {
        "Can't connect: the server didn't respond in time."
    }

    pub fn program_missing(path: impl std::fmt::Display) -> String {
        format!("File not found: {path}")
    }

    pub fn file_not_found() -> &'static str {
        "File not found"
    }

    pub fn path_not_found() -> &'static str {
        "Path not found"
    }

    pub fn access_denied() -> &'static str {
        "You don't have permission to access this"
    }

    pub fn write_protected() -> &'static str {
        "The disk is write-protected"
    }

    pub fn not_ready() -> &'static str {
        "The device isn't ready (the drive may be empty)"
    }

    pub fn file_in_use() -> &'static str {
        "The file is in use by another program"
    }

    pub fn computer_silent() -> &'static str {
        "The computer on the network isn't responding"
    }

    pub fn network_path() -> &'static str {
        "Network path not found. The server may be off or the name is wrong"
    }

    pub fn resource_gone() -> &'static str {
        "The network resource is no longer available"
    }

    pub fn network_lost() -> &'static str {
        "The network connection was lost"
    }

    pub fn no_share() -> &'static str {
        "The server doesn't have this shared folder"
    }

    pub fn bad_login() -> &'static str {
        "Wrong user name or password, or you haven't signed in to this server"
    }

    pub fn network_timeout() -> &'static str {
        "The network operation timed out"
    }

    pub fn bad_name() -> &'static str {
        "The name or path format is invalid"
    }

    pub fn not_a_folder() -> &'static str {
        "This isn't a folder"
    }

    pub fn unknown_filesystem() -> &'static str {
        "The disk's file system isn't recognized"
    }

    pub fn no_program() -> &'static str {
        "No app can open this type of file"
    }

    pub fn not_connected() -> &'static str {
        "The device isn't connected"
    }

    pub fn unreachable() -> &'static str {
        "Can't reach this network location"
    }

    pub fn other_account() -> &'static str {
        "You're already connected to this server with a different account"
    }

    pub fn user_cancelled() -> &'static str {
        "Canceled by the user"
    }

    pub fn no_domain() -> &'static str {
        "Can't find a domain server to sign in to"
    }

    pub fn system_denied() -> &'static str {
        "The system can't access this file"
    }

    pub fn bad_link() -> &'static str {
        "The linked folder's contents can't be read"
    }

    pub fn windows() -> &'static str {
        "Windows reported an error"
    }

    pub fn at_path(path: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("{path}: {why}")
    }
}

pub mod icon {
    pub fn folder() -> &'static str {
        "Folder icons aren't taken from here."
    }

    pub fn cloud_only() -> &'static str {
        "The file is online-only and won't be downloaded for its icon."
    }

    pub fn none_in_file() -> &'static str {
        "This file has no icon."
    }

    pub fn target_cloud_only() -> &'static str {
        "The target is online-only."
    }

    pub fn no_own() -> &'static str {
        "No icon of its own."
    }

    pub fn unavailable() -> &'static str {
        "Couldn't get the icon."
    }
}

pub mod holders {
    pub fn folder() -> &'static str {
        "Only files can be checked, not folders."
    }

    pub fn path_too_long() -> &'static str {
        "The path is longer than 260 characters, so Windows can't tell which programs use it."
    }

    pub fn unsettled() -> &'static str {
        "The programs using it keep changing. Couldn't check this time."
    }
}

pub mod preview {
    pub fn web_failed() -> &'static str {
        "Couldn't draw the web page"
    }

    pub fn link() -> &'static str {
        "This is a link, so there's no preview."
    }

    pub fn cloud_only() -> &'static str {
        "The file is online-only and won't be downloaded for preview."
    }

    pub fn unsupported() -> &'static str {
        "No preview for this type of file."
    }

    pub fn bad_image(code: i32) -> String {
        format!("Can't decode this picture (0x{code:08X}).")
    }

    pub fn too_many_pixels() -> &'static str {
        "Pictures over 200 million pixels aren't previewed."
    }

    pub fn cloud_only_session() -> &'static str {
        "This file is online-only. Preview won't download it."
    }

    pub fn too_large() -> &'static str {
        "Files over 256 MB aren't previewed"
    }

    pub fn network_large() -> &'static str {
        "The file is on the network and is fairly large"
    }

    pub fn unreadable() -> &'static str {
        "Can't read this file"
    }

    pub fn cannot_start() -> &'static str {
        "Couldn't start the preview"
    }

    pub fn timed_out() -> &'static str {
        "Preview took too long (over 10 seconds) and was stopped"
    }

    pub fn cannot_show() -> &'static str {
        "This file can't be previewed"
    }

    pub fn stalled() -> &'static str {
        "The network file is taking too long. Select another file and come back to try again"
    }
}

pub mod search {
    pub fn no_disks() -> &'static str {
        "There are no local disks to search."
    }

    pub fn cannot_start() -> &'static str {
        "Couldn't start the search."
    }
}

pub mod list {
    pub fn no_remote() -> &'static str {
        "Remote folders can't be read here."
    }

    pub fn no_recent() -> &'static str {
        "There's no Recent list here."
    }

    pub fn crashed() -> &'static str {
        "Listing the folder stopped unexpectedly."
    }

    pub fn bad_server() -> &'static str {
        "The server name isn't valid."
    }
}

pub mod ops {
    pub fn template_too_large() -> &'static str {
        "The template is too large"
    }

    pub fn destination_exists() -> &'static str {
        "The destination already has an item with that name, so it was left alone."
    }

    pub fn would_delete() -> &'static str {
        "Windows says this item wouldn't go to the Recycle Bin, so it wasn't deleted."
    }

    pub fn bin_unconfirmed() -> &'static str {
        "The item is gone from its place, but it couldn't be confirmed in the Recycle Bin. Check the Recycle Bin."
    }

    pub fn no_free_name() -> &'static str {
        "Couldn't find a free name."
    }

    pub fn cannot_replace_each_other() -> &'static str {
        "Another item with the same name is also in this operation, so they can't replace each other."
    }

    pub fn parent_is_file() -> &'static str {
        "The original location's parent is now a file, so it can't be put back."
    }

    pub fn unknown_origin() -> &'static str {
        "Can't work out the original location."
    }

    pub fn and_more(count: usize) -> String {
        let count_word0 = if count == 1 { "item" } else { "items" };
        format!(", {count} {count_word0} in total")
    }

    pub fn partly_placed(at: impl std::fmt::Display) -> String {
        format!(
            "Not everything was put in place; the originals weren't touched. The partial copy is at {at}."
        )
    }

    pub fn originals_left(at: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!(
            "Placed at {at}, but the originals weren't fully deleted and are still there ({why})."
        )
    }

    pub fn originals_split(
        at: impl std::fmt::Display,
        binned: impl std::fmt::Display,
        kept: impl std::fmt::Display,
        why: impl std::fmt::Display,
    ) -> String {
        format!(
            "Placed at {at}. The originals weren't fully deleted: {binned} are now in the Recycle Bin; {kept} are still there ({why}). This can't be undone."
        )
    }

    pub fn unverified(at: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!(
            "Windows says it was placed at {at}, but it couldn't be verified ({why}). Check both places."
        )
    }

    pub fn lost_source() -> &'static str {
        "The source is gone from its place, but its new location can't be found. Check the destination."
    }

    pub fn cancelled() -> &'static str {
        "Canceled"
    }

    pub fn partly_done(
        reason: impl std::fmt::Display,
        files: impl std::fmt::Display,
        done: impl std::fmt::Display,
        at: impl std::fmt::Display,
    ) -> String {
        format!("{reason}: {done} of {files} files were completed, at {at}.")
    }

    pub fn maybe_incomplete(reason: impl std::fmt::Display, at: impl std::fmt::Display) -> String {
        format!("{reason}: {at} may be incomplete.")
    }

    pub fn rest_stays(at: impl std::fmt::Display) -> String {
        format!(" What wasn't moved stays in {at}.")
    }

    pub fn not_replaced(why: impl std::fmt::Display) -> String {
        format!("The old item couldn't be moved to the Recycle Bin, so it wasn't replaced. {why}")
    }

    pub fn old_restored() -> &'static str {
        "The old item was put back."
    }

    pub fn old_in_bin(original: impl std::fmt::Display) -> String {
        format!("The old item is now in the Recycle Bin (originally at {original}).")
    }

    pub fn cancelled_sentence() -> &'static str {
        "Canceled."
    }

    pub fn contains_link() -> &'static str {
        "Contains a link, so it wasn't added"
    }

    pub fn not_the_root() -> &'static str {
        "This can't be done to a disk or shared folder itself."
    }

    pub fn has_links(count: usize, first: impl std::fmt::Display) -> String {
        let count_word0 = if count == 1 { "link" } else { "links" };
        format!(
            "The folder has {count} {count_word0} (the first is {first}), so it can't be copied or moved to another disk."
        )
    }

    pub fn has_bad_names(count: usize) -> String {
        let count_word0 = if count == 1 { "item" } else { "items" };
        let (whose, them) = if count == 1 {
            ("name ends", "it")
        } else {
            ("names end", "them")
        };
        format!(
            "The folder has {count} {count_word0} whose {whose} with a space or a period. Windows would get {them} wrong, so nothing is done."
        )
    }

    pub fn into_itself() -> &'static str {
        "A folder can't be put inside itself."
    }

    pub fn long_path() -> &'static str {
        "The path is over 260 characters and Windows can't copy it (moving or renaming on the same disk works)."
    }

    pub fn trailing_space() -> &'static str {
        "The name ends with a space or a period. Windows would act on a different file, so nothing is done."
    }

    pub fn no_longer_same() -> &'static str {
        "This is no longer the item you were looking at, so it wasn't touched."
    }

    pub fn missing_parts(names: impl std::fmt::Display) -> String {
        format!("Missing parts: {names}")
    }

    pub fn not_for_folders() -> &'static str {
        "This can't be done with folders."
    }

    pub fn copy_suffix() -> &'static str {
        " - Copy"
    }

    pub fn copy_suffix_numbered(n: impl std::fmt::Display) -> String {
        format!(" - Copy ({n})")
    }

    pub fn not_handled_here() -> &'static str {
        "This action isn't handled here."
    }

    pub fn name_taken(name: impl std::fmt::Display) -> String {
        format!(r#"There's already an item named "{name}"."#)
    }

    pub fn count_mismatch() -> &'static str {
        "The number of new names doesn't match the number of items."
    }

    pub fn batch_blocked() -> &'static str {
        "An item in this batch can't be renamed, so nothing was changed."
    }

    pub fn batch_one_folder() -> &'static str {
        "Batch rename only works on items in one folder."
    }

    pub fn nothing_to_rename() -> &'static str {
        "There's nothing to rename."
    }

    pub fn bin_nearly_full() -> &'static str {
        "The Recycle Bin is almost full. After this, Windows will permanently delete its oldest items."
    }

    pub fn already_here() -> &'static str {
        "It's already in this folder."
    }

    pub fn no_network_move() -> &'static str {
        "Moving isn't supported for network locations. Copy instead."
    }

    pub fn no_link_across_disks() -> &'static str {
        "Links can't be copied or moved to another disk."
    }

    pub fn no_network_replace() -> &'static str {
        "Items on network locations can't be replaced."
    }

    pub fn replace_source() -> &'static str {
        "The item to replace is the source itself, or a folder containing it."
    }

    pub fn no_space(need: impl std::fmt::Display, free: impl std::fmt::Display) -> String {
        format!("Not enough space: {need} MB needed, {free} MB free.")
    }

    pub fn no_streams(count: usize) -> String {
        let count_word0 = if count == 1 { "file" } else { "files" };
        format!(
            "The destination disk doesn't support data streams. The extra data (besides the main content) of {count} {count_word0} won't be copied."
        )
    }

    pub fn not_touched() -> &'static str {
        "Not touched."
    }

    pub fn stopped(name: impl std::fmt::Display, done: usize) -> String {
        let done_word0 = if done == 1 { "item" } else { "items" };
        format!(
            r#""{name}" couldn't be renamed, so it stopped there ({done} {done_word0} renamed). This one wasn't touched."#
        )
    }

    pub fn not_started() -> &'static str {
        "The action never started."
    }

    pub fn target_refuses() -> &'static str {
        "This target doesn't accept the selected items."
    }

    pub fn check_cancelled() -> &'static str {
        "The check was canceled."
    }

    pub fn not_told() -> &'static str {
        "The Recycle Bin is almost full and Windows would permanently delete its oldest items. Do it again and you'll be asked first."
    }

    pub fn replace_purges() -> &'static str {
        "The Recycle Bin is almost full: if you choose Replace, Windows will permanently delete its oldest items."
    }

    pub fn not_a_folder() -> &'static str {
        "This isn't a folder."
    }
}

pub mod drop {
    pub fn bad_name() -> &'static str {
        "The name isn't valid."
    }

    pub fn no_files() -> &'static str {
        "There are no files."
    }

    pub fn unreadable(why: impl std::fmt::Display) -> String {
        format!("Couldn't get the dropped content: {why}")
    }

    pub fn bad_format() -> &'static str {
        "The data format is wrong."
    }

    pub fn no_memory() -> &'static str {
        "Couldn't read memory."
    }

    pub fn attachment() -> &'static str {
        "Attachment"
    }

    pub fn escaping_name() -> &'static str {
        "The name isn't valid (it would write into another folder)."
    }

    pub fn short_list() -> &'static str {
        "The list is incomplete."
    }

    pub fn empty() -> &'static str {
        "The content is empty."
    }

    pub fn incomplete() -> &'static str {
        "The content is incomplete."
    }

    pub fn too_big() -> &'static str {
        "The attachment is larger than the free space on the temporary disk, so it wasn't added."
    }

    pub fn changed_after(path: impl std::fmt::Display) -> String {
        format!("{path} changed after it was placed")
    }

    pub fn not_binned(path: impl std::fmt::Display) -> String {
        format!("{path} didn't go to the Recycle Bin")
    }
}

pub mod bin {
    pub fn network() -> &'static str {
        "Network locations have no Recycle Bin, so deleting would be permanent. Not deleted."
    }

    pub fn no_bin() -> &'static str {
        "This disk has no Recycle Bin, so deleting would be permanent. Not deleted."
    }

    pub fn set_to_delete() -> &'static str {
        "This disk's Recycle Bin is set to delete immediately, so deleting would be permanent. Not deleted."
    }

    pub fn path_too_long() -> &'static str {
        "The path is too long for the Recycle Bin, so it wasn't deleted."
    }

    pub fn unknown_limit() -> &'static str {
        "Couldn't read the Recycle Bin's size limit, so items over 1 GB aren't deleted."
    }

    pub fn over_limit() -> &'static str {
        "Larger than the Recycle Bin's limit, so it would be deleted permanently. Not deleted."
    }

    pub fn over_total() -> &'static str {
        "Together with the other items this exceeds the Recycle Bin's limit and would push out the first ones. Not deleted."
    }

    pub fn not_in_bin() -> &'static str {
        "This isn't an item in the Recycle Bin."
    }

    pub fn no_record() -> &'static str {
        "Can't read its deletion record."
    }

    pub fn unknown_origin() -> &'static str {
        "Can't work out its original location."
    }

    pub fn unreadable(drives: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
        format!("Can't read the Recycle Bin on {drives}: {why}.")
    }
}

pub mod clipboard {
    pub fn busy() -> &'static str {
        "Another program is using the clipboard. Try again."
    }

    pub fn not_written() -> &'static str {
        "The cut/copy didn't reach the clipboard, which still has the old content. Cut or copy again."
    }

    pub fn nothing() -> &'static str {
        "There's nothing to put on the clipboard."
    }
}

pub mod summary {
    pub fn done_at(path: impl std::fmt::Display) -> String {
        format!("Done: {path}")
    }

    pub fn done() -> &'static str {
        "Done"
    }

    pub fn skipped() -> &'static str {
        "Skipped"
    }

    pub fn failed(why: impl std::fmt::Display) -> String {
        format!("Not completed: {why}")
    }

    pub fn uncertain(why: impl std::fmt::Display) -> String {
        format!("Uncertain: {why}")
    }
}

pub mod undo {
    pub fn new_folder(count: usize) -> String {
        let word = if count == 1 { "folder" } else { "folders" };
        format!("Create {count} {word}")
    }

    pub fn new_file(count: usize) -> String {
        let word = if count == 1 { "file" } else { "files" };
        format!("Create {count} {word}")
    }

    pub fn rename(count: usize) -> String {
        let word = if count == 1 { "item" } else { "items" };
        format!("Rename {count} {word}")
    }

    pub fn recycle(count: usize) -> String {
        let word = if count == 1 { "item" } else { "items" };
        format!("Delete {count} {word}")
    }

    pub fn restore(count: usize) -> String {
        let word = if count == 1 { "item" } else { "items" };
        format!("Restore {count} {word}")
    }

    pub fn purge(count: usize) -> String {
        let word = if count == 1 { "item" } else { "items" };
        format!("Permanently delete {count} {word}")
    }

    pub fn moving(count: usize) -> String {
        let word = if count == 1 { "item" } else { "items" };
        format!("Move {count} {word}")
    }

    pub fn copying(count: usize) -> String {
        let word = if count == 1 { "item" } else { "items" };
        format!("Copy {count} {word}")
    }

    pub fn occupied() -> &'static str {
        "Something is already at the original location, so it was left alone."
    }

    pub fn copy_changed() -> &'static str {
        "The copy was changed afterwards, so it was left alone."
    }

    pub fn folder_gone() -> &'static str {
        "The original folder is gone, so it was left alone."
    }

    pub fn not_all_back(
        reason: impl std::fmt::Display,
        now: impl std::fmt::Display,
        at: impl std::fmt::Display,
    ) -> String {
        format!("Not everything was moved back ({reason}). Check {now} and {at}.")
    }

    pub fn to_bin_instead(name: impl std::fmt::Display) -> String {
        format!(
            "The original folder no longer exists, so {name} was moved to the Recycle Bin instead"
        )
    }

    pub fn folder_not_empty() -> &'static str {
        "The folder now has something in it, so it was left alone."
    }

    pub fn new_removed() -> &'static str {
        " The new item was removed; the old one is still in the Recycle Bin."
    }

    pub fn no_longer_binned() -> &'static str {
        "It's no longer in the Recycle Bin."
    }

    pub fn gone() -> &'static str {
        "This action can no longer be undone."
    }

    pub fn would_purge() -> &'static str {
        "The Recycle Bin is almost full: undo must move the new item there first, and Windows might delete the old file you want back. Nothing was changed."
    }

    pub fn purge_warning() -> &'static str {
        "The Recycle Bin is almost full. After undoing, Windows will permanently delete its oldest items."
    }
}

pub mod shell {
    pub fn no_reason() -> &'static str {
        "Windows didn't complete the action and gave no reason."
    }

    pub fn denied() -> &'static str {
        "You don't have permission"
    }

    pub fn read_only() -> &'static str {
        "Read-only: you don't have permission"
    }

    pub fn needs_admin() -> &'static str {
        "Administrator permission is required, and this app doesn't elevate"
    }

    pub fn in_use() -> &'static str {
        "Another program is using it"
    }

    pub fn no_space() -> &'static str {
        "Not enough disk space"
    }

    pub fn not_recyclable() -> &'static str {
        "It can't go to the Recycle Bin"
    }

    pub fn with_code(text: impl std::fmt::Display, code: i32) -> String {
        format!("{text} (0x{code:08X})")
    }

    pub fn target_busy() -> &'static str {
        "This Send to target is still being processed"
    }

    pub fn trailing_space() -> &'static str {
        "The name ends with a space or a period. Other programs would point to a different file, so nothing is done."
    }

    pub fn no_items() -> &'static str {
        "There are no items."
    }

    pub fn no_properties() -> &'static str {
        "Windows didn't open the Properties window."
    }

    pub fn still_checking() -> &'static str {
        "This file is still being checked. Try again later."
    }
}

pub mod shortcut {
    pub fn path_too_long() -> &'static str {
        "The path is longer than 260 characters, so Windows can't create a shortcut to it."
    }

    pub fn drive() -> &'static str {
        "A shortcut can't be created next to a drive."
    }

    pub fn too_many() -> &'static str {
        "There are too many shortcuts with that name."
    }

    /// 捷徑檔名後面接的字（跟檔案總管一樣照目前語言）。
    pub fn suffix() -> &'static str {
        " - Shortcut"
    }
}

pub mod places {
    pub fn network_drive() -> &'static str {
        "Network drive"
    }

    pub fn removable() -> &'static str {
        "Removable disk"
    }

    pub fn optical() -> &'static str {
        "CD drive"
    }

    pub fn local() -> &'static str {
        "Local disk"
    }

    pub fn desktop() -> &'static str {
        "Desktop"
    }

    pub fn downloads() -> &'static str {
        "Downloads"
    }

    pub fn documents() -> &'static str {
        "Documents"
    }

    pub fn pictures() -> &'static str {
        "Pictures"
    }

    pub fn music() -> &'static str {
        "Music"
    }

    pub fn videos() -> &'static str {
        "Videos"
    }
}

pub mod menu {
    pub fn refused(why: impl std::fmt::Display) -> String {
        format!("Windows didn't provide this menu ({why})")
    }

    pub fn no_folder() -> &'static str {
        "No folder"
    }

    pub fn no_item() -> &'static str {
        "No item"
    }

    pub fn no_worker(why: impl std::fmt::Display) -> String {
        format!("Couldn't start the helper process: {why}")
    }

    pub fn no_such_item() -> &'static str {
        "No such item"
    }

    pub fn no_selection() -> &'static str {
        "Nothing selected"
    }

    pub fn program_error(why: impl std::fmt::Display) -> String {
        format!("That program reported an error ({why})")
    }

    pub fn proxy_title() -> &'static str {
        "File Manager FM"
    }
}

pub mod thumbnail {
    pub fn shortcut() -> &'static str {
        "Shortcuts have no thumbnail."
    }

    pub fn folder() -> &'static str {
        "Folders have no thumbnail."
    }

    pub fn cloud_only() -> &'static str {
        "The file is online-only and won't be downloaded for a thumbnail."
    }

    pub fn network_large() -> &'static str {
        "Network files over 50 MB have no thumbnail."
    }

    pub fn trailing_space() -> &'static str {
        "The name ends with a space or a period, so Windows can't make a thumbnail."
    }

    pub fn none() -> &'static str {
        "This file has no thumbnail."
    }
}

pub mod journal {
    pub fn new_folder(name: &str) -> String {
        format!(r#"New folder "{name}""#)
    }

    pub fn new_file(name: &str) -> String {
        format!(r#"New "{name}""#)
    }

    pub fn rename(name: &str) -> String {
        format!(r#"Rename to "{name}""#)
    }

    pub fn rename_many(count: usize) -> String {
        let word = if count == 1 { "item" } else { "items" };
        format!("Batch rename {count} {word}")
    }

    pub fn transfer(moving: bool, count: usize, into: &str) -> String {
        let verb = if moving { "Move" } else { "Copy" };
        let word = if count == 1 { "item" } else { "items" };
        format!("{verb} {count} {word} to {into}")
    }

    pub fn undo(of: &str) -> String {
        format!("Undo: {of}")
    }

    pub fn replace_prepare(old: &str) -> String {
        format!("Replace: about to move the old {old} to the Recycle Bin")
    }

    pub fn replace_in_bin(old: &str, bin: &str) -> String {
        format!("Replace: the old {old} is now in the Recycle Bin ({bin})")
    }

    pub fn undo_replace_in_bin(old: &str, bin: &str) -> String {
        format!("Undo replace: the old {old} is still in the Recycle Bin ({bin})")
    }

    pub fn no_file_id() -> &'static str {
        "Can't verify the temporary item's file ID"
    }

    pub fn no_real_path() -> &'static str {
        "Can't find the temporary folder's real location"
    }

    pub fn cannot_write(cause: impl std::fmt::Display) -> String {
        format!("Can't write to the operation log, so nothing was changed: {cause}")
    }

    pub fn unknown_record() -> &'static str {
        "That operation record wasn't found."
    }

    pub fn temp_stuck(path: impl std::fmt::Display) -> String {
        format!("Couldn't remove the temporary file: {path}")
    }
}
