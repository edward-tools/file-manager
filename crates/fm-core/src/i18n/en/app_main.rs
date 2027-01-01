//! 1.5 main view additions: tabs, drag and drop, go to, largest files, shelf.

pub mod tabs {
    pub fn reopen() -> &'static str {
        "Reopen tab"
    }
}

pub mod quick {
    pub fn title() -> &'static str {
        "Go to"
    }
    pub fn hint() -> &'static str {
        "Type to find a folder, connection or drive"
    }
    pub fn none() -> &'static str {
        "Nothing matches"
    }
    pub fn keys() -> &'static str {
        "Enter to go · Ctrl+Enter for a new tab · Esc to cancel"
    }
    pub fn tab() -> &'static str {
        "Tab"
    }
    pub fn pinned() -> &'static str {
        "Pinned"
    }
    pub fn recent() -> &'static str {
        "Recent"
    }
    pub fn remote() -> &'static str {
        "Remote"
    }
    pub fn drive() -> &'static str {
        "Drive"
    }
}

pub mod palette {
    pub fn title() -> &'static str {
        "Commands"
    }
    pub fn hint() -> &'static str {
        "Type to find a command, pinned folder or tab"
    }
    pub fn keys() -> &'static str {
        "Enter to run · Ctrl+Enter opens a tab or folder in a new tab · Esc to cancel"
    }
    pub fn kind() -> &'static str {
        "Command"
    }
    pub fn under(menu: &str, item: &str) -> String {
        format!("{menu}: {item}")
    }
    pub fn back() -> &'static str {
        "Back"
    }
    pub fn forward() -> &'static str {
        "Forward"
    }
    pub fn up() -> &'static str {
        "Up one level"
    }
    pub fn refresh() -> &'static str {
        "Refresh"
    }
    pub fn new_tab() -> &'static str {
        "New tab"
    }
    pub fn dual() -> &'static str {
        "Dual pane"
    }
    pub fn new_window() -> &'static str {
        "New window"
    }
    pub fn quick_go() -> &'static str {
        "Quick go"
    }
    pub fn next_tab() -> &'static str {
        "Next tab"
    }
    pub fn previous_tab() -> &'static str {
        "Previous tab"
    }
    pub fn view() -> &'static str {
        "View"
    }
    pub fn thumb_size() -> &'static str {
        "Thumbnail size"
    }
    pub fn search_in() -> &'static str {
        "Search"
    }
    pub fn not_mounted(name: &str) -> String {
        format!("\"{name}\" is no longer mounted")
    }
    pub fn preview() -> &'static str {
        "Show or hide preview"
    }
    pub fn hidden() -> &'static str {
        "Show or hide hidden files"
    }
    pub fn address() -> &'static str {
        "Type a path"
    }
    pub fn filter() -> &'static str {
        "Filter this list"
    }
    pub fn search() -> &'static str {
        "Search this computer"
    }
    pub fn select_all() -> &'static str {
        "Select all"
    }
    pub fn undo() -> &'static str {
        "Undo"
    }
}

pub mod largest {
    pub fn menu() -> &'static str {
        "Find largest files"
    }

    pub fn title() -> &'static str {
        "Largest files"
    }

    pub fn found(scanned: u64, listed: usize) -> String {
        format!("Looked at {scanned} files; the largest {listed} are below.")
    }

    pub fn skipped(count: usize) -> String {
        format!("{count} items were not looked at (no access, links or online only).")
    }

    pub fn open() -> &'static str {
        "Open file location"
    }
}

pub mod shelf {
    pub fn title() -> &'static str {
        "Shelf"
    }

    pub fn add() -> &'static str {
        "Add to shelf"
    }

    pub fn count(count: usize) -> String {
        format!("Shelf ({count})")
    }

    pub fn copy() -> &'static str {
        "Copy all here"
    }

    pub fn move_here() -> &'static str {
        "Move here"
    }

    pub fn compress() -> &'static str {
        "Compress…"
    }

    pub fn clear() -> &'static str {
        "Empty shelf"
    }

    pub fn hint() -> &'static str {
        "Drop here to add to the shelf"
    }

    pub fn drop(count: usize) -> String {
        format!("Add {count} item(s) to the shelf")
    }

    pub fn missing(name: &str) -> String {
        format!("{name} (missing)")
    }

    pub fn skipped(missing: usize, unsupported: usize) -> String {
        match (missing, unsupported) {
            (0, n) => format!("Skipped {n} item(s) that cannot be used this way here."),
            (n, 0) => format!("Skipped {n} missing item(s)."),
            (m, n) => format!("Skipped {m} missing and {n} unsupported item(s)."),
        }
    }
}

/// Space records (AI access window).
pub mod space_records {
    pub fn kept(count: usize, size: &str) -> String {
        let scans = if count == 1 { "scan" } else { "scans" };
        format!("Space records: {count} {scans} ({size}), folder paths and sizes only")
    }
    pub fn clear() -> &'static str {
        "Clear records"
    }
}
