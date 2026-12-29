//! 要收哪些磁碟，以及路徑與清單之間的換算。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use fm_index::{NodeId, Tree, fold};
use windows::Win32::Storage::FileSystem::{GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows::core::PCWSTR;

use crate::path::{self, from_wide, wide};
use crate::walk::os_string;

/// 本機固定磁碟中的 NTFS、ReFS。NAS、USB、光碟都不收。
pub(super) fn fixed_drives() -> Vec<PathBuf> {
    // SAFETY: 沒有參數。
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| b'A' + i)
        .filter(|&letter| path::drive_type(letter) == DRIVE_FIXED && supported(letter))
        .map(|letter| PathBuf::from(format!(r"{}:\", letter as char)))
        .collect()
}

fn supported(letter: u8) -> bool {
    let root = wide(format!(r"{}:\", letter as char));
    let mut system = [0u16; 32];
    // SAFETY: root 以 0 結尾；system 在呼叫期間有效。
    let read = unsafe {
        GetVolumeInformationW(
            PCWSTR(root.as_ptr()),
            None,
            None,
            None,
            None,
            Some(&mut system),
        )
    };
    let system = from_wide(&system);
    read.is_ok() && (system == "NTFS" || system == "ReFS")
}

/// 只在根底下這一層略過。
pub(super) fn skipped_at_root(name: &[u8]) -> bool {
    [&b"$recycle.bin"[..], b"system volume information"]
        .iter()
        .any(|skip| name.eq_ignore_ascii_case(skip))
}

/// 給檔案 API 用的完整路徑（`\\?\` 形式）。`root` 已經是那個形式。
pub(super) fn join(root: &Path, relative: &[u8]) -> PathBuf {
    let mut out = root.as_os_str().to_os_string();
    if !relative.is_empty() {
        if !out.as_encoded_bytes().ends_with(b"\\") {
            out.push("\\");
        }
        out.push(os_string(relative));
    }
    PathBuf::from(out)
}

/// `path` 在哪一顆、哪個相對位置（小寫比對根）。
pub(super) fn locate(roots: &[&[u8]], path: &Path) -> Option<(usize, Vec<u8>)> {
    let plain: OsString = path::absolute(path)?.plain().into_os_string();
    let bytes = plain.into_encoded_bytes();
    roots.iter().enumerate().find_map(|(index, root)| {
        let root = root.strip_suffix(b"\\").unwrap_or(root);
        let (head, rest) = bytes.split_at_checked(root.len())?;
        if fold(head) != fold(root) {
            return None;
        }
        match rest {
            [] => Some((index, Vec::new())),
            [b'\\', rest @ ..] => Some((index, rest.to_vec())),
            _ => None,
        }
    })
}

/// 路徑對應的節點；不在清單裡回 `None`。
pub(super) fn node(trees: &[Tree], path: &Path) -> Option<(usize, NodeId)> {
    let roots: Vec<&[u8]> = trees.iter().map(Tree::root).collect();
    let (index, relative) = locate(&roots, path)?;
    trees[index].resolve(&relative).map(|id| (index, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_located_by_root_on_a_folder_boundary() {
        let roots: [&[u8]; 2] = [br"C:\", br"D:\data"];
        let find = |p: &str| locate(&roots, Path::new(p));
        assert_eq!(find(r"c:\Users\x"), Some((0, b"Users\\x".to_vec())));
        assert_eq!(find(r"C:\"), Some((0, Vec::new())));
        assert_eq!(find(r"d:\DATA\a"), Some((1, b"a".to_vec())));
        assert_eq!(find(r"D:\data2\a"), None);
        assert_eq!(
            join(Path::new(r"\\?\C:\"), b"a\\b"),
            Path::new(r"\\?\C:\a\b")
        );
    }
}
