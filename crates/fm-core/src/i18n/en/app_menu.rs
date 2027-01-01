//! fm-app 的右鍵選單與下拉（A）。

pub mod menu {
    pub fn extract_to() -> &'static str {
        "Extract to"
    }

    pub fn compress_menu() -> &'static str {
        "Compress to"
    }

    pub fn tools() -> &'static str {
        "Tools"
    }

    pub fn custom() -> &'static str {
        "Custom commands"
    }

    pub fn send_to() -> &'static str {
        "Send to"
    }

    pub fn copy_path_menu() -> &'static str {
        "Copy path"
    }

    pub fn sort_by() -> &'static str {
        "Sort by"
    }

    pub fn group_by() -> &'static str {
        "Group by"
    }

    pub fn new() -> &'static str {
        "New"
    }

    pub fn more_options() -> &'static str {
        "Show more options"
    }

    pub fn archive_name() -> &'static str {
        "Archive"
    }

    pub fn manual() -> &'static str {
        "User guide"
    }

    pub fn whats_new() -> &'static str {
        "What's new"
    }

    pub fn about() -> &'static str {
        "About"
    }

    pub fn duplicate_tab() -> &'static str {
        "Duplicate tab"
    }

    pub fn close_tab() -> &'static str {
        "Close tab"
    }

    pub fn close_other_tabs() -> &'static str {
        "Close other tabs"
    }

    pub fn close_tabs_right() -> &'static str {
        "Close tabs to the right"
    }

    pub fn expand_to_current() -> &'static str {
        "Expand to current folder"
    }

    pub fn edit() -> &'static str {
        "Edit"
    }

    pub fn open() -> &'static str {
        "Open"
    }

    pub fn open_new_tab() -> &'static str {
        "Open in new tab"
    }

    pub fn empty_bin() -> &'static str {
        "Empty Recycle Bin"
    }

    pub fn disconnect() -> &'static str {
        "Disconnect"
    }

    pub fn eject() -> &'static str {
        "Eject"
    }

    pub fn view_everywhere() -> &'static str {
        "Apply view to all folders"
    }

    pub fn restore() -> &'static str {
        "Restore"
    }

    pub fn cut() -> &'static str {
        "Cut"
    }

    pub fn copy() -> &'static str {
        "Copy"
    }

    pub fn rename() -> &'static str {
        "Rename"
    }

    pub fn delete_forever() -> &'static str {
        "Delete permanently"
    }

    /// 選單上排那一格（窄）用的。
    pub fn quick_delete_forever() -> &'static str {
        "Delete"
    }

    pub fn open_location() -> &'static str {
        "Open file location"
    }

    pub fn copy_path() -> &'static str {
        "Copy path"
    }

    pub fn paste() -> &'static str {
        "Paste"
    }

    pub fn download_other() -> &'static str {
        "Download to other pane"
    }

    pub fn download_downloads() -> &'static str {
        "Download to Downloads"
    }

    pub fn new_folder() -> &'static str {
        "New folder"
    }

    pub fn terminal() -> &'static str {
        "Open in Terminal"
    }

    pub fn properties() -> &'static str {
        "Properties"
    }

    pub fn extract() -> &'static str {
        "Extract"
    }

    pub fn extract_each() -> &'static str {
        "Extract each"
    }

    pub fn unpack_iso(name: &str) -> String {
        format!("Extract to “{name}” folder")
    }

    pub fn open_disc() -> &'static str {
        "Open disc"
    }

    pub fn mount() -> &'static str {
        "Mount"
    }

    pub fn unpin_sidebar() -> &'static str {
        "Unpin from Quick access"
    }

    pub fn pin_sidebar() -> &'static str {
        "Pin to Quick access"
    }

    pub fn open_with() -> &'static str {
        "Open with"
    }

    pub fn run_as_admin() -> &'static str {
        "Run as administrator"
    }

    pub fn new_window() -> &'static str {
        "Open in new window"
    }

    pub fn upload_other() -> &'static str {
        "Upload to other pane"
    }

    pub fn copy_other() -> &'static str {
        "Copy to other pane"
    }

    pub fn move_other() -> &'static str {
        "Move to other pane"
    }

    pub fn recycle() -> &'static str {
        "Delete"
    }

    pub fn compress_named(name: &str) -> String {
        format!("Compress to “{name}.zip”")
    }

    pub fn compress_ask() -> &'static str {
        "Compress…"
    }

    pub fn name() -> &'static str {
        "Name"
    }

    pub fn size() -> &'static str {
        "Size"
    }

    pub fn ascending() -> &'static str {
        "Ascending"
    }

    pub fn descending() -> &'static str {
        "Descending"
    }

    pub fn deleted_date() -> &'static str {
        "Date deleted"
    }

    pub fn opened_time() -> &'static str {
        "Date opened"
    }

    pub fn modified_date() -> &'static str {
        "Date modified"
    }

    pub fn original_location() -> &'static str {
        "Original location"
    }

    pub fn location() -> &'static str {
        "Location"
    }

    pub fn kind() -> &'static str {
        "Type"
    }

    pub fn no_group() -> &'static str {
        "(None)"
    }

    pub fn collapse_here() -> &'static str {
        "Collapse this group"
    }

    pub fn collapse_all() -> &'static str {
        "Collapse all groups"
    }

    pub fn expand_all() -> &'static str {
        "Expand all groups"
    }

    pub fn expand(title: &str) -> String {
        format!("Expand “{title}”")
    }

    pub fn to_named(name: &str) -> String {
        format!("To “{name}” folder")
    }

    pub fn extract_here() -> &'static str {
        "Here"
    }

    pub fn extract_other() -> &'static str {
        "To other pane"
    }

    pub fn choose_location() -> &'static str {
        "Choose location…"
    }

    pub fn browse() -> &'static str {
        "View contents"
    }

    pub fn calc_size() -> &'static str {
        "Calculate size"
    }

    pub fn calc_all_sizes() -> &'static str {
        "Calculate folder sizes"
    }

    pub fn stop_sizes() -> &'static str {
        "Stop calculating sizes"
    }

    pub fn compare_files() -> &'static str {
        "Compare these two files"
    }

    pub fn compare_folders() -> &'static str {
        "Compare both folders"
    }

    pub fn duplicates() -> &'static str {
        "Find duplicate files"
    }

    pub fn holders() -> &'static str {
        "What's using this file"
    }

    pub fn images() -> &'static str {
        "Resize or convert images…"
    }

    pub fn wallpaper() -> &'static str {
        "Set as wallpaper"
    }

    pub fn encoding() -> &'static str {
        "Convert text encoding…"
    }

    pub fn split() -> &'static str {
        "Split…"
    }

    pub fn join() -> &'static str {
        "Join…"
    }

    pub fn shortcut() -> &'static str {
        "Create shortcut"
    }

    pub fn new_folder_item() -> &'static str {
        "Folder"
    }

    pub fn new_text_document() -> &'static str {
        "Text Document"
    }

    pub fn full_path() -> &'static str {
        "Full path"
    }

    pub fn file_name() -> &'static str {
        "File name"
    }

    pub fn file_stem() -> &'static str {
        "Name without extension"
    }

    pub fn loading() -> &'static str {
        "Loading…"
    }

    pub fn send_to_empty() -> &'static str {
        "Nothing in Send to"
    }

    pub fn unreadable(why: &str) -> String {
        format!("Couldn't read: {why}")
    }

    pub fn quick_delete() -> &'static str {
        "Delete"
    }
}

pub mod others {
    pub fn timeout() -> &'static str {
        "Another app didn't respond"
    }

    pub fn crashed() -> &'static str {
        "An app's context menu add-on crashed"
    }

    pub fn changed() -> &'static str {
        "The files changed. Open the menu again"
    }

    pub fn loading() -> &'static str {
        "Loading…"
    }

    pub fn retry() -> &'static str {
        "Retry"
    }

    pub fn nothing_more() -> &'static str {
        "No other options"
    }

    pub fn not_run(why: &str) -> String {
        format!("Didn't run: {why}")
    }
}

pub mod popup {
    pub fn no_remote_complete() -> &'static str {
        "Autocomplete isn't available for remote (SFTP, FTP) folders"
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

    pub fn scope_content() -> &'static str {
        "File contents"
    }

    pub fn reading() -> &'static str {
        "Loading…"
    }

    pub fn waiting() -> &'static str {
        "Waiting for a response…"
    }

    pub fn unreadable(why: &str) -> String {
        format!("Couldn't read: {why}")
    }
}
