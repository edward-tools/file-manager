//! 檔案本身是連結時不讀內容。建立真的符號連結需要權限，這裡用自訂的
//! 「名稱代理」重新剖析點（一般使用者就能設），系統判斷連結看的就是這個位元。

mod common;

use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use common::{TestDir, bmp, reply};
use fm_core::api::{Backend, ErrorKind};
use fm_win::WindowsBackend;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::IO::DeviceIoControl;

const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
/// 非 Microsoft、帶名稱代理位元的標籤。
const SURROGATE_TAG: u32 = 0x2000_0BAD;

fn make_link(path: &Path) {
    let file = OpenOptions::new()
        .write(true)
        .custom_flags(0x0020_0000)
        .open(path)
        .unwrap();
    // REPARSE_GUID_DATA_BUFFER：標籤、資料長度、保留、GUID、資料。
    let mut buffer = SURROGATE_TAG.to_le_bytes().to_vec();
    buffer.extend_from_slice(&4u16.to_le_bytes());
    buffer.extend_from_slice(&[0, 0]);
    buffer.extend_from_slice(&[7; 16]);
    buffer.extend_from_slice(b"test");
    // SAFETY: handle 由 file 持有；輸入緩衝區與長度一致。
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_SET_REPARSE_POINT,
            Some(buffer.as_ptr().cast()),
            buffer.len() as u32,
            None,
            0,
            None,
            None,
        )
    }
    .unwrap();
}

#[test]
fn linked_files_get_no_preview_or_thumbnail() {
    let dir = TestDir::new("links");
    let backend = WindowsBackend::new();
    for (name, content) in [("a.txt", b"text".to_vec()), ("b.bmp", bmp(32, 32))] {
        let file = dir.path().join(name);
        fs::write(&file, content).unwrap();
        make_link(&file);
        let preview = reply(backend.preview(&file, 100)).unwrap_err();
        let thumbnail = reply(backend.thumbnail(&file, 96)).unwrap_err();
        for failure in [preview, thumbnail] {
            assert_eq!(failure.kind, ErrorKind::Unsupported, "{name} {failure:?}");
            assert_eq!(failure.message, "這是連結，不提供預覽。");
        }
    }
}

/// 取完縮圖後不留 handle，別人照樣能改名、刪除。
#[test]
fn thumbnail_releases_the_file() {
    let dir = TestDir::new("released");
    let file = dir.path().join("a.bmp");
    fs::write(&file, bmp(32, 32)).unwrap();
    reply(WindowsBackend::new().thumbnail(&file, 96)).unwrap();
    fs::rename(&file, dir.path().join("b.bmp")).unwrap();
    fs::remove_file(dir.path().join("b.bmp")).unwrap();
}
