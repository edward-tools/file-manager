//! 預覽的真實路徑：`WindowsBackend` 啟動正式的 `fm.exe --preview-worker` 解析示範檔。

mod preview_samples;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use fm_core::api::{Backend, Bitmap, Document, DocumentBody, DocumentRequest, ErrorKind, Preview};
use fm_core::markdown::{Block, Mark};
use fm_win::WindowsBackend;
use preview_samples as samples;

/// 暫存資料夾建在 `target/`，每個測試自己一個。
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("preview-{name}"));
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn backend(data: &Path) -> WindowsBackend {
    WindowsBackend::new()
        .preview_program(PathBuf::from(env!("CARGO_BIN_EXE_fm")))
        .preview_data(Some(data.to_owned()))
}

fn ask(backend: &WindowsBackend, file: &Path, page: u32) -> Result<Document, String> {
    let request = DocumentRequest {
        page,
        width: 600,
        scale: 1.,
        load_large: false,
        web: false,
    };
    let started = Instant::now();
    let result = backend
        .document(file, request)
        .recv_blocking()
        .expect("一定要有回覆")
        .map_err(|e| e.message);
    println!(
        "{} 第 {page} 頁：{:?}",
        file.file_name().unwrap().to_string_lossy(),
        started.elapsed()
    );
    result
}

fn open(name: &str, data: Vec<u8>, page: u32) -> Result<Document, String> {
    let folder = folder("files");
    let file = folder.join(name);
    std::fs::write(&file, data).unwrap();
    ask(&backend(&folder), &file, page)
}

fn picture(document: &Document) -> &Bitmap {
    assert!(matches!(document.body, DocumentBody::Picture));
    &document.pictures[0]
}

/// (紅, 綠, 藍)。
fn pixel(bitmap: &Bitmap, x: u32, y: u32) -> (u8, u8, u8) {
    let at = ((y * bitmap.width + x) * 4) as usize;
    (bitmap.bgra[at + 2], bitmap.bgra[at + 1], bitmap.bgra[at])
}

fn count(bitmap: &Bitmap, wanted: impl Fn(u8, u8, u8) -> bool) -> usize {
    bitmap
        .bgra
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| wanted(p[2], p[1], p[0]))
        .count()
}

/// 給測試比對的文字：粗斜體拆出來看。
fn blocks(document: &Document) -> &[Block] {
    match &document.body {
        DocumentBody::Blocks(blocks) => blocks,
        other => panic!("應該是區塊：{other:?}"),
    }
}

#[test]
fn pdf_pages_password_and_damage() {
    let first = open("三頁.pdf", samples::pdf(), 0).unwrap();
    assert_eq!((first.page, first.pages), (0, 3));
    let bitmap = picture(&first);
    assert_eq!(bitmap.width, 600);
    assert!(bitmap.height > bitmap.width);
    // 沒內嵌字型的中文要畫得出來：標題那一帶有黑色的筆畫。
    let title = (30..90)
        .flat_map(|y| (60..300).map(move |x| (x, y)))
        .filter(|&(x, y)| pixel(bitmap, x, y).0 < 100)
        .count();
    assert!(title > 300, "標題只有 {title} 個深色點");
    let second = open("三頁.pdf", samples::pdf(), 1).unwrap();
    let landscape = picture(&second);
    assert!(landscape.width > landscape.height);
    // 超過最後一頁就停在最後一頁。
    assert_eq!(open("三頁.pdf", samples::pdf(), 9).unwrap().page, 2);

    let locked = open("密碼.pdf", samples::locked_pdf(), 0).unwrap_err();
    assert_eq!(locked, "這個 PDF 有密碼");
    let broken = open("壞掉.pdf", b"%PDF-1.7\nnot really".to_vec(), 0).unwrap_err();
    assert!(broken.contains("壞了"), "{broken}");
}

#[test]
fn word_keeps_structure_bold_lists_tables_and_pictures() {
    let document = open("紀錄.docx", samples::docx(), 0).unwrap();
    let mark = |text: &str, word: &str, bold, italic| {
        let start = text.find(word).unwrap();
        Mark {
            start,
            end: start + word.len(),
            bold,
            italic,
        }
    };
    let text = "這一段有粗體、斜體與 <符號> & 中文。";
    let styled = "清單裡的粗體與斜體";
    let item = |marker: &str, t: &str| Block::Item(0, marker.into(), t.into());
    let row = |a: &str, b: &str, header| Block::Row(vec![a.into(), b.into()], header);
    assert_eq!(
        blocks(&document),
        [
            Block::Heading(1, "示範會議紀錄".into()),
            Block::Styled(
                Box::new(Block::Paragraph(text.into())),
                vec![
                    mark(text, "粗體", true, false),
                    mark(text, "斜體", false, true)
                ],
            ),
            item("•", "先看預算"),
            item("•", "再排時程"),
            Block::Styled(
                Box::new(item("•", styled)),
                vec![
                    mark(styled, "粗體", true, false),
                    mark(styled, "斜體", false, true)
                ],
            ),
            item("1.", "第一件事"),
            item("2.", "第二件事"),
            item("3.", "第三件事"),
            row("項目", "負責人", true),
            row("場地", "王小明", false),
            Block::Image(0),
            Block::Paragraph("以上。".into()),
        ]
    );
    let image = &document.pictures[0];
    assert_eq!((image.width, image.height), (240, 120));
    assert_eq!(pixel(image, 120, 60), (250, 200, 60));

    let locked = open("密碼.docx", samples::locked_office(), 0).unwrap_err();
    assert_eq!(locked, "這個檔案有密碼");
    let broken = open("壞掉.docx", b"PK nothing".to_vec(), 0).unwrap_err();
    assert!(broken.contains("壞了"), "{broken}");
}

#[test]
fn every_excel_format_shows_the_same_values() {
    let expected = vec![
        vec!["品項", "日期", "達成率", "金額"],
        vec!["蘋果", "2026/12/29", "25.6%", "1234.5"],
    ];
    for (name, data) in [
        ("表.xlsx", samples::xlsx()),
        ("表.xlsm", samples::xlsx()),
        ("表.xls", samples::xls()),
        ("表.xlsb", samples::xlsb()),
    ] {
        let first = open(name, data.clone(), 0).expect(name);
        assert_eq!(first.sheets, ["銷售", "庫存"], "{name}");
        let DocumentBody::Table(rows) = &first.body else {
            panic!("{name} 應該是表格");
        };
        assert_eq!(rows, &expected, "{name}");
        let second = open(name, data, 1).expect(name);
        let DocumentBody::Table(rows) = &second.body else {
            panic!("{name} 應該是表格");
        };
        assert_eq!(rows, &vec![vec!["倉庫甲"]], "{name}");
    }
}

#[test]
fn slides_show_title_first_then_text_pictures_and_tables() {
    let first = open("簡報.pptx", samples::pptx(), 0).unwrap();
    assert_eq!((first.page, first.pages), (0, 2));
    let item = |t: &str| Block::Item(0, "•".into(), t.into());
    assert_eq!(
        blocks(&first),
        [
            Block::Heading(2, "示範簡報".into()),
            item("目標一：完成示範"),
            item("目標二：收集意見"),
            Block::Styled(
                Box::new(item("清單裡的粗體與斜體")),
                vec![
                    Mark {
                        start: 12,
                        end: 18,
                        bold: true,
                        italic: false
                    },
                    Mark {
                        start: 21,
                        end: 27,
                        bold: false,
                        italic: true
                    },
                ],
            ),
            Block::Image(0),
        ]
    );
    let second = open("簡報.pptx", samples::pptx(), 1).unwrap();
    assert_eq!(
        blocks(&second)[1..],
        [
            Block::Row(vec!["階段".into(), "月份".into()], true),
            Block::Row(vec!["試做".into(), "一月".into()], false),
        ]
    );
}

/// 本機的測試伺服器：只數連進來幾次。
fn server() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            counted.fetch_add(1, Ordering::SeqCst);
            let mut stream = stream;
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let _ = stream.read(&mut [0; 1024]);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        }
    });
    (port, hits)
}

#[test]
fn a_web_page_shows_local_files_and_nothing_leaves_the_machine() {
    let folder = folder("web");
    let outside = folder.parent().unwrap().join("preview-web-outside.png");
    std::fs::write(&outside, samples::png()).unwrap();
    let (port, hits) = server();
    let at = format!("127.0.0.1:{port}");
    let outside_url = outside.to_string_lossy().replace('\\', "/");
    // 用名稱的寫法：`localhost` 解得到這台的測試伺服器，另一個是沒人有的名稱。
    // 有沒有查名稱由 `preview_dns.rs` 看。
    let name = "fm-preview-none.test";
    // 每一種會連出去、讀別的資料夾或執行指令碼的寫法。
    let hostile = format!(
        r#"<link rel="stylesheet" href="http://{at}/a.css">
<link rel="preconnect" href="http://{at}/"><link rel="dns-prefetch" href="//{at}/">
<link rel="prefetch" href="http://{at}/p"><link rel="preload" as="image" href="http://{at}/q">
<img src="http://{at}/a.png"><img src="https://{at}/b.png"><img src="//{at}/c.png">
<img src="\\{at}\share\d.png"><img src="\\127.0.0.1\share\e.png">
<img src="file://127.0.0.1/share/f.png"><img width="200" height="100" src="../preview-web-outside.png">
<img width="200" height="100" src="file:///{outside_url}">
<style>@import url("http://{at}/i.css");div.x{{background:url(http://{at}/bg.png)}}
@font-face{{font-family:r;src:url(http://{at}/f.woff)}}span.f{{font-family:r}}</style>
<div class="x">背景</div><span class="f">字型</span>
<script>document.body.style.background="rgb(0,0,255)"</script>
<script src="http://{at}/s.js"></script>
<body onload="document.body.style.background='rgb(0,0,255)'">
<iframe src="http://{at}/frame"></iframe>
<video src="http://{at}/v.mp4" poster="http://{at}/v.png" autoplay></video>
<object data="http://{at}/o"></object><embed src="http://{at}/e">
<link rel="dns-prefetch" href="//{name}"><link rel="preconnect" href="http://{name}">
<a href="http://{name}/" ping="http://{name}/ping">名稱</a><img src="http://{name}/n.png">
<link rel="preconnect" href="http://localhost:{port}"><img src="http://localhost:{port}/l.png">
<meta http-equiv="refresh" content="0;url=http://{at}/refresh">"#
    );
    let file = folder.join("網頁.html");
    samples::write_html(
        &folder,
        "網頁.html",
        samples::html("utf-8", &hostile).as_bytes(),
    );

    let document = ask(&backend(&folder), &file, 0).unwrap();
    // 多等一下：預先連線這類的可能晚一點才發生。
    thread::sleep(Duration::from_secs(1));
    assert_eq!(hits.load(Ordering::SeqCst), 0, "網頁連出去了");
    let bitmap = picture(&document);
    assert_eq!(bitmap.width, 600);
    // 樣式表有載入（綠底）、指令碼沒跑（沒有變藍底）。
    assert!(count(bitmap, |r, g, b| (r, g, b) == (10, 200, 30)) > 10_000);
    assert_eq!(count(bitmap, |r, g, b| (r, g, b) == (0, 0, 255)), 0);
    // 同資料夾的圖片看得到（黃色圓），而且只有那一張。
    let yellow = count(bitmap, |r, g, b| (r, g, b) == (250, 200, 60));
    assert!((5_000..10_000).contains(&yellow), "黃色點數 {yellow}");

    // 對照組：同一個伺服器用一般方式連得到。
    let mut direct = TcpStream::connect(&at).unwrap();
    direct.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    let mut reply = String::new();
    let _ = direct.read_to_string(&mut reply);
    assert!(reply.starts_with("HTTP/1.1 200"));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

/// 舊版 Office 的副檔名、內容是別的：照內容看，不說檔案壞了。
#[test]
fn old_office_names_are_read_by_their_contents() {
    use fm_core::preview::{Actual, TextLayout};
    let folder = folder("disguised");
    let backend = backend(&folder);
    let disguised = |name: &str, data: &[u8]| {
        std::fs::write(folder.join(name), data).unwrap();
        match ask(&backend, &folder.join(name), 0).unwrap().body {
            DocumentBody::Disguised(actual) => actual,
            _ => panic!("{name} 應該認得出來"),
        }
    };
    for (name, data, layout) in [
        ("圖.dot", "digraph { a -> b }", TextLayout::Plain),
        ("字.pot", "msgid \"\"", TextLayout::Plain),
        ("表.xls", "甲\t乙\r\n1\t2", TextLayout::Tsv),
    ] {
        assert_eq!(disguised(name, data.as_bytes()), Actual::Text(layout));
        // 文字預覽也讀得到（`.xls` 本來不給當文字看）。
        let reply = backend.preview(&folder.join(name), 100).recv_blocking();
        assert!(matches!(reply, Ok(Ok(Preview::Text { .. }))), "{name}");
    }

    // 網頁：跟 .html 一樣的隔離。
    let (port, hits) = server();
    let remote = format!(r#"<img src="http://127.0.0.1:{port}/a.png">"#);
    let html = samples::html("utf-8", &remote);
    assert_eq!(disguised("報表.xls", html.as_bytes()), Actual::Web);
    samples::write_html(&folder, "報表.xls", html.as_bytes());
    let request = DocumentRequest {
        page: 0,
        width: 600,
        scale: 1.,
        load_large: false,
        web: true,
    };
    let reply = backend.document(&folder.join("報表.xls"), request);
    let document = reply.recv_blocking().unwrap().unwrap();
    let green = count(picture(&document), |r, g, b| (r, g, b) == (10, 200, 30));
    assert!(green > 10_000, "樣式沒有套上：{green}");
    let reply = backend
        .preview(&folder.join("報表.xls"), 100)
        .recv_blocking();
    assert!(
        matches!(reply, Ok(Ok(Preview::Text { .. }))),
        "原始碼讀不到"
    );
    thread::sleep(Duration::from_secs(1));
    assert_eq!(hits.load(Ordering::SeqCst), 0, "網頁連出去了");

    // 名字是舊的、內容是新版的。
    for (name, data) in [("新.xls", samples::xlsx()), ("新二.xls", samples::xlsb())] {
        let document = open(name, data, 0).expect(name);
        assert_eq!(document.sheets, ["銷售", "庫存"], "{name}");
    }
    let document = open("新.doc", samples::docx(), 0).unwrap();
    assert!(matches!(document.body, DocumentBody::Blocks(_)));
}

#[test]
fn utf8_and_big5_pages_look_the_same() {
    let folder = folder("big5");
    let plain = samples::html("utf-8", "");
    samples::write_html(&folder, "utf8.html", plain.as_bytes());
    let text = samples::html("big5", "");
    let (big5, _, lossy) = encoding_rs::BIG5.encode(&text);
    assert!(!lossy);
    samples::write_html(&folder, "big5.html", &big5);
    // 沒有寫編碼的舊網頁：跟文字預覽一樣猜得出 Big5。
    let unlabelled = text.replace(r#"<meta charset="big5">"#, "");
    let (unlabelled, _, _) = encoding_rs::BIG5.encode(&unlabelled);
    samples::write_html(&folder, "舊網頁.htm", &unlabelled);

    let mentions = text.replace(r#"<meta charset="big5">"#, "<!-- charset -->");
    let (mentions, _, _) = encoding_rs::BIG5.encode(&mentions);
    samples::write_html(&folder, "提到.html", &mentions);

    let backend = backend(&folder);
    let shot = |name: &str| ask(&backend, &folder.join(name), 0).unwrap();
    let expected = shot("utf8.html");
    for name in ["big5.html", "舊網頁.htm", "提到.html"] {
        let other = shot(name);
        assert_eq!(picture(&other).bgra, picture(&expected).bgra, "{name}");
    }
}

#[test]
fn text_like_files_are_all_readable() {
    let folder = folder("text");
    let backend = backend(&folder);
    for extension in [
        "txt", "md", "csv", "tsv", "log", "json", "xml", "yaml", "ini", "sql", "ps1", "bat", "py",
    ] {
        let file = folder.join(format!("中文.{extension}"));
        let text = "第一行,中文\r\n第二行,abc\r\n";
        std::fs::write(&file, text).unwrap();
        match backend.preview(&file, 100).recv_blocking().unwrap() {
            Ok(Preview::Text { text: got, .. }) => assert_eq!(got, text, "{extension}"),
            other => panic!("{extension}：{other:?}"),
        }
    }
}

#[test]
fn damaged_and_extreme_files_only_fail_that_preview() {
    // 解開後有 100 MB 的部件（壓縮炸彈）。
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    out.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    let block = vec![b' '; 1 << 20];
    for _ in 0..100 {
        out.write_all(&block).unwrap();
    }
    let bomb = out.finish().unwrap().into_inner();
    let failure = open("炸彈.docx", bomb, 0).unwrap_err();
    assert!(failure.contains("太大"), "{failure}");
    // 巢狀十萬層。
    let deep = "<w:p>".repeat(100_000);
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    out.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    out.write_all(deep.as_bytes()).unwrap();
    let deep = out.finish().unwrap().into_inner();
    let failure = open("很深.docx", deep, 0).unwrap_err();
    assert!(failure.contains("太深"), "{failure}");
    for (name, data) in [
        ("亂.xlsx", vec![0x50, 0x4B, 3, 4, 9, 9, 9, 9]),
        ("亂.xls", samples::locked_office()),
        ("亂.pptx", b"nothing".to_vec()),
        ("空.pdf", Vec::new()),
    ] {
        assert!(open(name, data, 0).is_err(), "{name}");
    }
}

#[test]
fn a_web_page_follows_the_asked_scale_not_the_monitor() {
    let folder = folder("scale");
    let file = folder.join("網頁.html");
    samples::write_html(&folder, "網頁.html", samples::html("utf-8", "").as_bytes());
    let backend = backend(&folder);
    for scale in [1.0f32, 1.25, 1.5, 2.0] {
        let request = DocumentRequest {
            page: 0,
            width: (440. * scale) as u32,
            scale,
            load_large: false,
            web: false,
        };
        let document = backend
            .document(&file, request)
            .recv_blocking()
            .unwrap()
            .unwrap();
        let bitmap = picture(&document);
        assert_eq!(bitmap.width, request.width, "{scale}");
        // 示意圖在網頁裡是 240 寬：找藍底最寬的那一列。
        let blue = (0..bitmap.height)
            .map(|y| {
                (0..bitmap.width)
                    .filter(|&x| pixel(bitmap, x, y) == (40, 120, 200))
                    .count()
            })
            .max()
            .unwrap();
        let wanted = 240. * scale;
        assert!(
            (blue as f32 - wanted).abs() <= 3.,
            "{scale}：圖寬 {blue}，應該是 {wanted}"
        );
    }
}

#[test]
fn excel_keeps_columns_in_place_and_finds_late_data() {
    let text = |at: &str, t: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{t}</t></is></c>"#);
    let table = |name: &str, data: Vec<u8>| match open(name, data, 0).unwrap().body {
        DocumentBody::Table(rows) => rows,
        other => panic!("應該是表格：{other:?}"),
    };
    // A1:C1 合併；被蓋住的格子只有格式。
    let rows = format!(
        r#"<row r="1">{}<c r="B1" s="0"/><c r="C1" s="0"/>{}</row><row r="2">{}{}{}{}</row>"#,
        text("A1", "合併"),
        text("D1", "右邊"),
        text("A2", "甲"),
        text("B2", "乙"),
        text("C2", "丙"),
        text("D2", "丁"),
    );
    let merged = r#"<mergeCells><mergeCell ref="A1:C1"/></mergeCells>"#;
    assert_eq!(
        table("合併.xlsx", samples::sheet_of(&rows, merged)),
        [["合併", "", "", "右邊"], ["甲", "乙", "丙", "丁"]]
    );
    // 前面三千列只有格式，資料在後面。
    let mut rows: String = (1..=3000)
        .map(|r| format!(r#"<row r="{r}"><c r="A{r}" s="0"/></row>"#))
        .collect();
    rows += &format!(r#"<row r="3001">{}</row>"#, text("A3001", "後面的資料"));
    assert_eq!(
        table("空列.xlsx", samples::sheet_of(&rows, "")),
        [["後面的資料"]]
    );
}

#[test]
fn a_spreadsheet_bomb_is_refused_before_reading() {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    out.start_file(
        "xl/worksheets/sheet1.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    let block = vec![b' '; 1 << 20];
    for _ in 0..100 {
        out.write_all(&block).unwrap();
    }
    let bomb = out.finish().unwrap().into_inner();
    for name in ["炸彈.xlsx", "炸彈.xlsb"] {
        let failure = open(name, bomb.clone(), 0).unwrap_err();
        assert!(failure.contains("太大"), "{name}：{failure}");
    }
}

#[test]
fn slides_follow_the_presentation_order_not_file_names() {
    let title = |page| blocks(&open("倒序.pptx", samples::deck(true), page).unwrap())[0].clone();
    assert_eq!(title(0), Block::Heading(2, "第二張：時程".into()));
    assert_eq!(title(1), Block::Heading(2, "示範簡報".into()));
}

#[test]
fn a_cloud_only_picture_is_not_read_for_the_page() {
    let folder = folder("cloud");
    let file = folder.join("網頁.html");
    let attrib = |flag: &str| {
        let status = std::process::Command::new("attrib")
            .arg(flag)
            .arg(folder.join("pic.png"))
            .status()
            .unwrap();
        assert!(status.success());
    };
    if folder.join("pic.png").exists() {
        attrib("-O");
    }
    samples::write_html(&folder, "網頁.html", samples::html("utf-8", "").as_bytes());
    let yellow = || {
        let document = ask(&backend(&folder), &file, 0).unwrap();
        count(picture(&document), |r, g, b| (r, g, b) == (250, 200, 60))
    };
    assert!(yellow() > 0);
    attrib("+O");
    assert_eq!(yellow(), 0);
    attrib("-O");
}

#[test]
fn files_can_be_renamed_and_deleted_while_being_previewed() {
    let folder = folder("share");
    let file = folder.join("網頁.html");
    samples::write_html(&folder, "網頁.html", samples::html("utf-8", "").as_bytes());
    let pdf = folder.join("三頁.pdf");
    std::fs::write(&pdf, samples::pdf()).unwrap();
    let backend = backend(&folder);
    let request = DocumentRequest {
        page: 0,
        width: 600,
        scale: 1.,
        load_large: false,
        web: false,
    };
    let page = backend.document(&file, request);
    let paper = backend.document(&pdf, request);
    // 邊做邊改名、刪除：任何時候都不可以被擋。
    let started = Instant::now();
    let moved = folder.join("改名.tmp");
    while page.is_empty() && !page.is_closed() && started.elapsed() < Duration::from_secs(12) {
        for name in ["網頁.html", "三頁.pdf", "style.css", "pic.png"] {
            std::fs::rename(folder.join(name), &moved).expect(name);
            std::fs::rename(&moved, folder.join(name)).expect(name);
        }
        thread::sleep(Duration::from_millis(5));
    }
    for name in ["網頁.html", "三頁.pdf", "style.css", "pic.png"] {
        std::fs::remove_file(folder.join(name)).expect(name);
    }
    drop((page, paper));
}

fn table_of(document: &Document) -> &[Vec<String>] {
    match &document.body {
        DocumentBody::Table(rows) => rows,
        other => panic!("應該是表格：{other:?}"),
    }
}

#[test]
fn excel_shows_cells_as_formatted_and_skips_hidden_sheets() {
    // 46385 是 2026/12/29。
    let cells = [
        ("[$-404]e/m/d", 46385.),
        ("#28", 46385.),
        (r#"m"月"d"日""#, 46385.),
        ("aaaa", 46385.),
        ("h:mm", 0.5625),
        ("#,##0", 1234567.),
        (r##""NT$"#,##0.00"##, 1234.5),
        ("00000", 42.),
        ("#10", 0.125),
        ("#14", 46385.),
        ("# ?/?", 1.5),
    ];
    let document = open("格式.xlsx", samples::formatted(&cells), 0).unwrap();
    assert_eq!(document.sheets, ["表"]);
    assert_eq!((document.page, document.pages), (0, 1));
    let shown: Vec<&str> = table_of(&document).iter().map(|r| r[0].as_str()).collect();
    assert_eq!(
        shown,
        [
            "115/12/29",
            "115年12月29日",
            "12月29日",
            "星期二",
            "13:30",
            "1,234,567",
            "NT$1,234.50",
            "00042",
            "12.50%",
            "2026/12/29",
            "1 1/2",
        ]
    );
    // 舊格式與二進位格式：自訂格式一樣照著顯示，藏起來的那張不列。
    for (name, data) in [
        ("格式.xls", samples::xls_with("0.000", false)),
        ("格式.xlsb", samples::xlsb_with("0.000", false)),
    ] {
        let document = open(name, data, 0).expect(name);
        assert_eq!(table_of(&document)[1][2], "0.256", "{name}");
    }
    for (name, data) in [
        ("藏.xls", samples::xls_with("0.0%", true)),
        ("藏.xlsb", samples::xlsb_with("0.0%", true)),
    ] {
        let document = open(name, data, 0).expect(name);
        assert_eq!(document.sheets, ["庫存"], "{name}");
        assert_eq!(table_of(&document), [["倉庫甲"]], "{name}");
    }
}

#[test]
fn word_merged_cells_line_up_and_second_level_lists_indent() {
    let document = open("跨欄.docx", samples::merged_docx(), 0).unwrap();
    let row = |cells: [&str; 3], header| Block::Row(cells.map(str::to_owned).to_vec(), header);
    assert_eq!(
        blocks(&document),
        [
            Block::Item(0, "•".into(), "第一層".into()),
            Block::Item(1, "•".into(), "第二層".into()),
            row(["跨兩欄", "", "右"], true),
            row(["甲", "乙", "丙"], false),
            row(["", "", "丁"], false),
        ]
    );
}

#[test]
fn a_web_page_cannot_frame_or_download_other_files() {
    let folder = folder("frames");
    const MARK: &str = "rgb(255,0,255)";
    let secret = format!(r#"<body style="margin:0;background:{MARK}">秘密</body>"#);
    std::fs::write(folder.join("secret.html"), &secret).unwrap();
    std::fs::write(folder.join("secret.txt"), "秘密").unwrap();
    std::fs::write(
        folder.join("style.txt"),
        format!("body{{background:{MARK}}}"),
    )
    .unwrap();
    let download = format!("fm-preview-test-{}.zip", std::process::id());
    std::fs::write(folder.join(&download), b"PK\x05\x06").unwrap();
    let size = r#"width="200" height="80""#;
    let extra = format!(
        r#"<iframe {size} src="secret.html"></iframe><iframe {size} src="secret.txt"></iframe>
<iframe {size} srcdoc="<body style='background:{MARK}'>"></iframe>
<iframe {size} src="data:text/html,<body style='background:{MARK}'>"></iframe>
<object {size} data="secret.html" type="text/html"></object><embed {size} src="secret.html">
<link rel="stylesheet" href="style.txt">
<iframe src="{download}"></iframe><object data="{download}"></object><embed src="{download}">
<meta http-equiv="refresh" content="0;url={download}">"#
    );
    let file = folder.join("網頁.html");
    samples::write_html(
        &folder,
        "網頁.html",
        samples::html("utf-8", &extra).as_bytes(),
    );
    let document = ask(&backend(&folder), &file, 0).unwrap();
    let bitmap = picture(&document);
    assert_eq!(count(bitmap, |r, g, b| (r, g, b) == (255, 0, 255)), 0);
    assert!(count(bitmap, |r, g, b| (r, g, b) == (250, 200, 60)) > 1_000);
    thread::sleep(Duration::from_secs(1));
    let downloads = PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).join("Downloads");
    let stem = download.trim_end_matches(".zip");
    let left = std::fs::read_dir(downloads)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with(stem));
    assert!(!left, "下載資料夾裡留下了東西");
}

fn draw(folder: &Path, name: &str, body: &str, width: u32, scale: f32) -> Document {
    let html = format!(r#"<!doctype html><meta charset="utf-8"><body style="margin:0">{body}"#);
    std::fs::write(folder.join(name), html).unwrap();
    let request = DocumentRequest {
        page: 0,
        width,
        scale,
        load_large: false,
        web: false,
    };
    let reply = backend(folder).document(&folder.join(name), request);
    reply.recv_blocking().unwrap().unwrap()
}

#[test]
fn the_right_edge_of_a_web_page_is_not_cut() {
    let folder = folder("edge");
    let magenta = (255, 0, 255);
    let mark = |style: &str| {
        format!(r#"<div style="{style};height:20px;background:rgb(255,0,255)"></div>"#)
    };
    let at_right = mark("margin-left:auto;width:20px");
    // 窗格最窄與最寬時能畫的寬度。
    for inner in [276.0f32, 536.] {
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let wanted = (inner * scale).round() as u32;
            let document = draw(&folder, "右緣.html", &at_right, wanted, scale);
            let bitmap = picture(&document);
            let case = format!("{inner} × {scale}");
            assert_eq!(bitmap.width, wanted, "{case}");
            assert!(!document.truncated, "{case}");
            let y = (10. * scale) as u32;
            assert_eq!(pixel(bitmap, wanted - 2, y), magenta, "{case}");
            assert_ne!(
                pixel(bitmap, wanted - (26. * scale) as u32, y),
                magenta,
                "{case}"
            );

            // 比窗格寬的網頁：整頁都畫，最右邊的東西也在。
            let wide = mark("margin-left:1480px;width:20px");
            let document = draw(&folder, "寬.html", &wide, wanted, scale);
            let bitmap = picture(&document);
            assert_eq!(bitmap.width, (1500. * scale) as u32, "{case}");
            assert_eq!(pixel(bitmap, bitmap.width - 2, y), magenta, "{case}");
            assert!(!document.truncated, "{case}");
        }
    }
    let huge = mark("width:9000px");
    assert!(draw(&folder, "太寬.html", &huge, 600, 1.).truncated);
}

#[test]
fn a_big_file_on_the_network_waits_for_the_button_and_is_read_once() {
    let folder = folder("network");
    let file = folder.join("大.xlsx");
    std::fs::write(&file, samples::big_xlsx()).unwrap();
    let request = |page, load_large| DocumentRequest {
        page,
        width: 600,
        scale: 1.,
        load_large,
        web: false,
    };
    let backend = backend(&folder).pretend_network_preview();
    let get = |page, large| {
        let reply = backend.document(&file, request(page, large));
        reply.recv_blocking().unwrap()
    };
    let refused = get(0, false).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::TooLarge);
    assert_eq!(refused.message, "檔案在網路上，比較大");
    assert_eq!(get(0, true).unwrap().sheets, ["銷售", "庫存"]);
    // 誰都打不開它了（屬性還查得到）：換工作表照樣出得來，表示沒有重讀。
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    assert_eq!(table_of(&get(1, true).unwrap()), [["倉庫甲"]]);
    // 對照組：關掉預覽後要重讀，就被擋住了。
    backend.close_document();
    assert!(get(1, true).is_err());
    drop(held);
    // 不在網路上的同一個檔案直接看得到。
    assert!(ask(&self::backend(&folder), &file, 0).is_ok());
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn closing_removes_the_web_view_folder() {
    let folder = folder("close");
    // 只用自己的資料夾：上次沒清到的下次啟動時清掉。
    let left = folder.join("webview2").join("6");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("殘留"), "x").unwrap();
    let backend = backend(&folder);
    let started = Instant::now();
    while left.exists() && started.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!left.exists(), "啟動時沒有清掉");
    let file = folder.join("網頁.html");
    samples::write_html(&folder, "網頁.html", samples::html("utf-8", "").as_bytes());
    ask(&backend, &file, 0).unwrap();
    assert!(folder.join("webview2").exists());
    backend.shutdown();
    assert!(!folder.join("webview2").exists(), "結束時沒有清掉");
}

#[test]
fn old_word_and_powerpoint_go_through_the_worker() {
    let doc = include_bytes!("../../fm-preview/tests/data/sample.doc");
    let ppt = include_bytes!("../../fm-preview/tests/data/sample.ppt");
    let document = open("舊版.doc", doc.to_vec(), 0).unwrap();
    assert!(blocks(&document).contains(&Block::Heading(1, "示範會議紀錄".into())));
    let slides = open("舊版.ppt", ppt.to_vec(), 0).unwrap();
    assert_eq!(slides.pages, 3);
    assert!(blocks(&slides).contains(&Block::Heading(2, "示範簡報".into())));
    // 截斷的檔只讓那一次失敗，之後照常。
    for length in [100, 600, 5000] {
        let _ = open("截斷.doc", doc[..length].to_vec(), 0);
        let _ = open("截斷.ppt", ppt[..length].to_vec(), 0);
    }
    assert!(open("舊版.doc", doc.to_vec(), 0).is_ok());
}

#[test]
fn a_1904_workbook_shows_the_same_dates() {
    // 1904 起算的 44923 就是 2026/12/29。
    let late = 46385. - 1462.;
    let cells = [
        ("[$-404]e/m/d", late),
        ("#28", late),
        ("#31", late),
        ("aaaa", late),
        ("yyyy/m/d", late),
    ];
    let book = samples::formatted_in(&cells, true);
    let document = open("1904.xlsx", book, 0).unwrap();
    let shown: Vec<&str> = table_of(&document).iter().map(|r| r[0].as_str()).collect();
    assert_eq!(
        shown,
        [
            "115/12/29",
            "115年12月29日",
            "2026年12月29日",
            "星期二",
            "2026/12/29",
        ]
    );
    let code = "[$-404]e/m/d";
    for (name, data) in [
        (
            "1904.xls",
            samples::xls_book(code, late, false, true, false),
        ),
        ("1904.xlsb", samples::xlsb_book(code, late, false, true)),
    ] {
        let document = open(name, data, 0).expect(name);
        assert_eq!(table_of(&document)[1][2], "115/12/29", "{name}");
        // 內建日期格式那一格的序列值沒改，在 1904 起算的檔裡就是四年後。
        assert_eq!(table_of(&document)[1][1], "2030/12/30", "{name}");
    }
}

#[test]
fn excel_95_custom_formats_are_read() {
    for (code, value, wanted) in [
        ("0.0%", 0.256, "25.6%"),
        ("yyyy/m/d", 46385., "2026/12/29"),
        (r#"m"月"d"日""#, 46385., "12月29日"),
    ] {
        let data = samples::xls_book(code, value, false, false, true);
        let document = open("95.xls", data, 0).unwrap();
        assert_eq!(document.sheets, ["銷售", "庫存"]);
        assert_eq!(table_of(&document)[1][2], wanted, "{code}");
        assert_eq!(table_of(&document)[1][0], "蘋果");
    }
}

#[test]
fn a_very_long_cell_keeps_two_thousand_characters_and_says_it_was_cut() {
    let cell = |at: &str, length: usize| {
        let text = "長".repeat(length);
        format!(r#"<c r="{at}" t="inlineStr"><is><t>{text}</t></is></c>"#)
    };
    let row = format!(
        r#"<row r="1">{}{}</row>"#,
        cell("A1", 2000),
        cell("B1", 2001)
    );
    let document = open("長格.xlsx", samples::sheet_of(&row, ""), 0).unwrap();
    let cells = &table_of(&document)[0];
    assert_eq!(cells[0], "長".repeat(2000));
    assert_eq!(cells[1], "長".repeat(2000) + "…");
}

#[test]
fn utf16_text_files_are_readable() {
    let folder = folder("utf16");
    let text = "繁體中文 UTF-16\r\n第二行";
    for (name, mark, big) in [
        ("le.txt", [0xFF, 0xFE], false),
        ("be.csv", [0xFE, 0xFF], true),
    ] {
        let mut data = mark.to_vec();
        for unit in text.encode_utf16() {
            data.extend(if big {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            });
        }
        let file = folder.join(name);
        std::fs::write(&file, data).unwrap();
        match backend(&folder)
            .preview(&file, 100)
            .recv_blocking()
            .unwrap()
        {
            Ok(Preview::Text { text: got, .. }) => assert_eq!(got, text, "{name}"),
            other => panic!("{name}：{other:?}"),
        }
    }
}
