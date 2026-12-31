//! 示範資料的兩種語言。劇本用中文寫；英文時只換名字與句子，中文原樣。

use fm_core::i18n::{Lang, lang};

/// 一句話的兩種寫法。
pub(super) fn d(zh: &'static str, en: &'static str) -> &'static str {
    match lang() {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// 檔名、資料夾名：（中文, 英文）。兩邊各自不重複，才能換回去比對。
const NAMES: &[(&str, &str)] = &[
    ("專案", "Projects"),
    ("網站", "Storefront"),
    ("大量資料", "Large data"),
    ("相片", "Photos"),
    ("空資料夾", "Empty folder"),
    ("沒有權限", "No access"),
    ("讀到一半失敗", "Fails halfway"),
    ("一萬個檔案", "Ten thousand files"),
    ("動作測試", "Action tests"),
    ("壓縮示範", "Archive demo"),
    ("工具示範", "Tools demo"),
    ("預覽示範", "Preview demo"),
    ("安全示範", "Safety demo"),
    ("發票.pdf.exe", "Invoice.pdf.exe"),
    ("照片.jpg          .scr", "Photo.jpg          .scr"),
    ("報告.doc.lnk", "Report.doc.lnk"),
    ("合約\u{202e}fdp.exe", "Contract\u{202e}fdp.exe"),
    ("可疑捷徑.lnk", "Odd shortcut.lnk"),
    ("公司共用.lnk", "Team share.lnk"),
    ("連結到下載", "Link to Downloads"),
    ("安裝程式", "Installer"),
    ("待辦.txt", "To do.txt"),
    ("捷徑.lnk", "Shortcut.lnk"),
    ("專案捷徑.lnk", "Project shortcut.lnk"),
    ("舊照片捷徑.lnk", "Old photos shortcut.lnk"),
    ("已經搬走的照片", "Moved photos"),
    ("報告", "Reports"),
    ("會議紀錄", "Meeting notes"),
    ("預算 2027.xlsx", "Budget 2027.xlsx"),
    ("履歷.docx", "Resume.docx"),
    ("旅遊照片.zip", "Vacation photos.zip"),
    ("簡報 (1).pdf", "Slides (1).pdf"),
    ("簡報 (2).pdf", "Slides (2).pdf"),
    ("簡報 (10).pdf", "Slides (10).pdf"),
    ("網頁.html", "Web page.html"),
    ("壞網頁.html", "Broken web page.html"),
    ("新版網頁.html", "New web page.html"),
    ("網路大檔.pdf", "Large network file.pdf"),
    ("舊版.doc", "Old version.doc"),
    ("表格.xlsx", "Table.xlsx"),
    ("報告.docx", "Report.docx"),
    ("說明書.pdf", "Manual.pdf"),
    ("密碼.pdf", "Password.pdf"),
    ("簡報.pptx", "Slides.pptx"),
    ("照片資料", "Photo set"),
    ("旅行照片.zip", "Trip photos.zip"),
    ("單一資料夾.7z", "Single folder.7z"),
    ("加密文件.zip", "Protected files.zip"),
    ("加密清單.7z", "Protected list.7z"),
    ("超大.zip", "Huge.zip"),
    ("邊解邊問.zip", "Asks while extracting.zip"),
    ("邊解邊問", "Asks while extracting"),
    ("部分損壞.zip", "Partly damaged.zip"),
    ("截斷.zip", "Truncated.zip"),
    ("截斷", "Truncated"),
    ("壞掉.zip", "Broken.zip"),
    ("舊編碼.zip", "Old encoding.zip"),
    ("大量項目.zip", "Many items.zip"),
    ("空的.zip", "Empty.zip"),
    ("安裝光碟.iso", "Install disc.iso"),
    ("使用中光碟.iso", "Disc in use.iso"),
    ("壞掉.iso", "Broken.iso"),
    ("會議紀錄.txt", "Meeting notes.txt"),
    ("使用中的帳本.xlsx", "Ledger in use.xlsx"),
    ("左邊", "Left"),
    ("右邊", "Right"),
    ("照片 (1).jpg", "Photo (1).jpg"),
    ("照片 (2).jpg", "Photo (2).jpg"),
    ("照片的備份.jpg", "Photo backup.jpg"),
    ("月報.pdf", "Monthly report.pdf"),
    ("月報 - 複製.pdf", "Monthly report - Copy.pdf"),
    ("舊版.txt", "Old version.txt"),
    ("新版.txt", "New version.txt"),
    ("舊系統匯出-big5.txt", "Legacy export-big5.txt"),
    ("直拍照片.jpg", "Portrait photo.jpg"),
    ("大影片.mp4", "Large video.mp4"),
    ("備份.iso.001", "Backup.iso.001"),
    ("備份.iso.002", "Backup.iso.002"),
    ("備份.iso.003", "Backup.iso.003"),
    ("備份.iso.sha256", "Backup.iso.sha256"),
    ("缺片.bin.001", "Missing parts.bin.001"),
    ("缺片.bin.003", "Missing parts.bin.003"),
    ("只有左邊有", "Left only"),
    ("共同", "Shared"),
    ("一樣.txt", "Same.txt"),
    ("改過.txt", "Changed.txt"),
    ("只在左.log", "Left only.log"),
    ("只在右.csv", "Right only.csv"),
    ("筆記.md", "Notes.md"),
    ("草稿.txt", "Draft.txt"),
    ("海邊.jpg", "Beach.jpg"),
    ("山上.jpg", "Mountain.jpg"),
    ("子資料夾", "Subfolder"),
    ("目的地", "Destination"),
    ("會取代的.txt", "Will be replaced.txt"),
    ("慢速大檔.bin", "Slow large file.bin"),
    ("沒有回應.bin", "Not responding.bin"),
    ("使用中.docx", "In use.docx"),
    ("不確定.dat", "Uncertain.dat"),
    ("超大影片.mp4", "Huge video.mp4"),
    ("大型備份.zip", "Large backup.zip"),
    ("裡面的檔案.txt", "File inside.txt"),
    ("報價單.csv", "Quote.csv"),
    ("架構圖.png", "Architecture diagram.png"),
    ("封面照片.jpg", "Cover photo.jpg"),
    ("安裝檔.zip", "Setup package.zip"),
    ("錄影.mp4", "Recording.mp4"),
    (
        "這是一個非常非常非常非常非常非常非常非常非常長的檔案名稱用來測試欄位裁切是否正常-final-v2-修正版.docx",
        "This is a very very very very very very very very long file name used to test column trimming-final-v2-revised.docx",
    ),
    ("🎉 慶祝 🎂.txt", "🎉 Party 🎂.txt"),
    ("結尾有點.", "Ends with a dot."),
    ("雲端文件.docx", "Cloud document.docx"),
    ("M1-唯讀版規格.md", "M1 read-only spec.md"),
    ("公用", "Shared files"),
    ("終於列出來了.txt", "Finally listed.txt"),
    ("只讀到這個.txt", "Only this one was read.txt"),
    ("還有這個.txt", "And this one.txt"),
    ("工作", "Work"),
    ("草稿", "Drafts"),
    ("舊版簡報.pptx", "Old slides.pptx"),
    ("會議記錄.txt", "Minutes.txt"),
    ("截圖 (3).png", "Screenshot (3).png"),
    // 遠端主機上的。
    ("文件", "Paperwork"),
    ("照片", "Snapshots"),
    ("備份", "Backup"),
    ("報告.pdf", "Report.pdf"),
    ("旅行影片.mp4", "Trip video.mp4"),
    ("網站備份-20260901.tar.gz", "Site backup-20260901.tar.gz"),
    ("最新", "Latest"),
    ("合約.docx", "Contract.docx"),
    ("清單.csv", "List.csv"),
    ("舊資料.zip", "Old data.zip"),
];

/// 一個名字在目前語言的寫法。
pub(super) fn name(zh: &str) -> String {
    match lang() {
        Lang::Zh => zh,
        Lang::En => NAMES.iter().find(|n| n.0 == zh).map_or(zh, |n| n.1),
    }
    .to_owned()
}

/// 換回劇本裡的寫法（整條路徑或一個名字）。
pub(super) fn zh(shown: &str) -> String {
    match lang() {
        Lang::Zh => shown.to_owned(),
        Lang::En => each(shown, |part| {
            NAMES.iter().find(|n| n.1 == part).map_or(part, |n| n.0)
        }),
    }
}

/// 整條路徑（`\` 或 `/`）逐段換。
pub(super) fn path(zh: &str) -> String {
    each(zh, |part| match lang() {
        Lang::Zh => part,
        Lang::En => NAMES.iter().find(|n| n.0 == part).map_or(part, |n| n.1),
    })
}

fn each<'a>(path: &'a str, map: impl Fn(&'a str) -> &'a str) -> String {
    path.split_inclusive(['\\', '/'])
        .map(|piece| {
            let part = piece.trim_end_matches(['\\', '/']);
            format!("{}{}", map(part), &piece[part.len()..])
        })
        .collect()
}
