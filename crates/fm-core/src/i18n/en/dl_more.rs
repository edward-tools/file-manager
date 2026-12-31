//! Newer download engine messages (1.5).

pub fn not_same_file() -> &'static str {
    "The new address has a different file from the part already downloaded. Download again?"
}

pub fn cant_tell() -> &'static str {
    "Can't verify that the new address has the same file (a content sample matches)."
}

pub fn need_login() -> &'static str {
    "File Manager FM was closed and sign-in data isn't kept. Paste it again."
}

pub fn missed_schedule() -> &'static str {
    "Missed the scheduled time (File Manager FM wasn't open). Press Resume to start now."
}

pub fn sort_folder(error: impl std::fmt::Display) -> String {
    format!("Couldn't create the folder for this file type: {error}")
}
