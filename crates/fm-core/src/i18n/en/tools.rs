//! fm-tools（D）。

pub fn comparing_folders() -> &'static str {
    "Comparing"
}

pub fn cant_read(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!(r#"Can't read "{name}": {why}"#)
}

pub fn link_not_followed() -> &'static str {
    "A link, not followed"
}

pub fn cloud_only() -> &'static str {
    "Online-only, not downloaded to compare"
}

pub fn with_reason(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!("{name}: {why}")
}

pub fn diffing() -> &'static str {
    "Comparing"
}

pub fn over_mb(mb: impl std::fmt::Display) -> String {
    format!("over {mb} MB")
}

pub fn over_lines(lines: impl std::fmt::Display) -> String {
    format!("over {lines} lines")
}

pub fn matching_ends() -> &'static str {
    "Comparing start and end"
}

pub fn matching_full() -> &'static str {
    "Comparing full contents"
}

pub fn finding() -> &'static str {
    "Finding files"
}

pub fn link_skipped() -> &'static str {
    "A link, not followed"
}

pub fn git_failed(why: impl std::fmt::Display) -> String {
    format!("Can't read Git status: {why}")
}

pub fn image_too_big() -> &'static str {
    "The picture is too large to fit in memory."
}

pub fn image_unsupported() -> &'static str {
    "This kind of picture isn't supported."
}

pub fn image_damaged() -> &'static str {
    "The picture is damaged or incomplete."
}

pub fn side_limit(
    kind: impl std::fmt::Display,
    limit: impl std::fmt::Display,
    width: impl std::fmt::Display,
    height: impl std::fmt::Display,
) -> String {
    format!(
        "{kind} allows at most {limit}×{limit}. This one is {width}×{height}, so also choose a smaller size."
    )
}

pub fn resize_memory(width: impl std::fmt::Display, height: impl std::fmt::Display) -> String {
    format!("Not enough memory for the resized size {width}×{height}.")
}

pub fn animation_first_frame(name: impl std::fmt::Display) -> String {
    format!(r#""{name}" is animated. Only the first frame was converted."#)
}

pub fn cant_write_out(why: impl std::fmt::Display) -> String {
    format!("Can't write the file: {why}")
}

pub fn cant_write(why: impl std::fmt::Display) -> String {
    format!("Can't write: {why}")
}

pub fn converting() -> &'static str {
    "Converting"
}

pub fn unreadable_in_source(count: u64) -> String {
    let count_word0 = if count == 1 { "place" } else { "places" };
    format!("The original has {count} {count_word0} that couldn't be read.")
}

pub fn unmappable_replaced(count: u64) -> String {
    let count_word0 = if count == 1 {
        "character"
    } else {
        "characters"
    };
    format!(r#"{count} {count_word0} couldn't be written and became "?"."#)
}

pub fn leftovers(count: usize, names: impl std::fmt::Display) -> String {
    let count_word0 = if count == 1 { "file" } else { "files" };
    let them = if count == 1 { "it" } else { "them" };
    format!(
        "Couldn't remove {count} {count_word0}, still in the original's folder. You can delete {them} yourself: {names}"
    )
}

pub fn no_need_to_split(name: impl std::fmt::Display) -> String {
    format!(r#""{name}" isn't larger than one part, so it doesn't need splitting."#)
}

pub fn too_many_parts(parts: impl std::fmt::Display) -> String {
    format!("That would make {parts} parts, more than can be numbered. Choose a larger part size.")
}

pub fn splitting() -> &'static str {
    "Splitting"
}

pub fn got_shorter(name: impl std::fmt::Display) -> String {
    format!(r#""{name}" got shorter while it was being read."#)
}

pub fn cant_rename(name: impl std::fmt::Display, why: impl std::fmt::Display) -> String {
    format!(r#"Can't rename "{name}": {why}"#)
}

pub fn not_a_part(name: impl std::fmt::Display) -> String {
    format!(r#""{name}" isn't a split part."#)
}

pub fn missing_parts(names: impl std::fmt::Display) -> String {
    format!("Missing parts: {names}")
}

pub fn joining() -> &'static str {
    "Joining"
}

pub fn hash_mismatch(name: impl std::fmt::Display) -> String {
    format!(
        r#"The joined file doesn't match "{name}.sha256", so it wasn't kept. Get the parts again."#
    )
}

pub fn not_verified(name: impl std::fmt::Display) -> String {
    format!(
        r#"Not verified: there's no usable "{name}.sha256" next to the parts, so missing end parts or wrong contents can't be detected."#
    )
}

pub fn reading() -> &'static str {
    "Reading"
}

pub fn not_found() -> &'static str {
    "Not found"
}

pub fn no_permission() -> &'static str {
    "Access is denied"
}

pub fn in_use() -> &'static str {
    "In use by another program"
}

pub fn disk_full() -> &'static str {
    "Not enough disk space"
}

pub fn read_only_disk() -> &'static str {
    "The disk is write-protected"
}

/// 原本的原因後面再接一句。
pub fn error_then(why: impl std::fmt::Display, more: impl std::fmt::Display) -> String {
    format!("{why}. {more}")
}

pub fn not_text() -> &'static str {
    "This isn't a text file."
}
