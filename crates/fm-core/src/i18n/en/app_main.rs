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
