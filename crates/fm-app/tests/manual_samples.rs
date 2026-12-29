//! 使用說明截圖用的虛構示範檔（預覽要看真的內容，示範模式的預覽是假的）。
//! 平常不跑；`tools/manual-shots.ps1` 需要時才呼叫。

// 只用到樣本模組的一部分。
mod preview_samples;

use preview_samples as samples;

#[test]
#[ignore = "只在重拍使用說明截圖時跑"]
fn write_manual_samples() {
    let app = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let folder = app.join(r"..\..\target\manual-samples\示範文件");
    std::fs::create_dir_all(&folder).unwrap();
    let put = |name: &str, data: &[u8]| std::fs::write(folder.join(name), data).unwrap();
    let old = |name: &str| std::fs::read(app.join(r"..\fm-preview\tests\data").join(name)).unwrap();
    put("季報.pdf", &samples::pdf());
    put("有密碼.pdf", &samples::locked_pdf());
    put("會議紀錄.docx", &samples::docx());
    put("舊版文件.doc", &old("sample.doc"));
    put("銷售表.xlsx", &samples::xlsx());
    put("舊版銷售表.xls", &samples::xls());
    put("簡報.pptx", &samples::pptx());
    put("舊版簡報.ppt", &old("sample.ppt"));
    let page = samples::html("utf-8", "");
    samples::write_html(&folder, "週報.html", page.as_bytes());
    // 副檔名是試算表、內容是網頁：舊系統的匯出檔常這樣。
    put("匯出資料.xls", page.as_bytes());
    put(
        "說明.md",
        "# 示範專案\n\n這是**虛構**的說明文件。\n\n## 工作項目\n\n- 整理資料\n- 產出報表\n  - 每週一次\n\n> 預覽不會改動檔案。\n\n| 項目 | 狀態 |\n|---|---|\n| 資料 | 完成 |\n| 報表 | 進行中 |\n"
            .as_bytes(),
    );
    put(
        "清單.csv",
        "品名,數量,單價,備註\n\"蘋果, 富士\",12,35,\n香蕉,6,18,熟度剛好\n牛奶,2,95,冷藏\n雞蛋,1,88,\n"
            .as_bytes(),
    );
    put(
        "備忘.txt",
        "示範備忘錄\r\n1. 週三交初稿\r\n2. 週五開會\r\n".as_bytes(),
    );
}
