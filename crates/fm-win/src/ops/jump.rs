//! 用檔案關聯開啟本機網頁會把 `#段落` 弄丟：寫一個只負責跳過去的小網頁再開它。

use std::io;
use std::path::{Path, PathBuf};

const NAME: &str = "fm-whats-new.html";

/// `file:///…`，中文與空白照網址的寫法。
fn file_url(path: &Path) -> String {
    let mut url = String::from("file:///");
    for byte in path.to_string_lossy().replace('\\', "/").bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/:".contains(&byte) {
            url.push(byte as char);
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}

/// 在 `folder`（暫存資料夾）寫出跳轉頁，回傳它的路徑。內容固定是自己的，重複用同一個檔名。
pub(crate) fn jump_page(folder: &Path, page: &Path, section: &str) -> io::Result<PathBuf> {
    let jump = folder.join(NAME);
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0;url={}#{section}\">",
        file_url(page)
    );
    std::fs::write(&jump, html)?;
    Ok(jump)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_jump_page_points_at_the_section_with_an_encoded_address() {
        assert_eq!(
            file_url(Path::new(r"C:\a b\說.html")),
            "file:///C:/a%20b/%E8%AA%AA.html"
        );
        let folder = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), r"\..\..\target"));
        let jump = jump_page(folder, Path::new(r"C:\x\m.html"), "new").unwrap();
        let written = std::fs::read_to_string(jump).unwrap();
        assert!(
            written.contains("url=file:///C:/x/m.html#new\""),
            "{written}"
        );
    }
}
