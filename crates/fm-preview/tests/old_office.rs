//! 舊版 Word 與 PowerPoint。
//!
//! `data/sample.doc`、`data/sample.ppt` 是自己寫的 ODF 用 LibreOffice 24.2 轉成
//! 97-2003 格式的（內容全是虛構的）。Word 95 的中文檔 LibreOffice 存不出來，
//! 這裡照格式自己組。

use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;

use fm_core::api::{Document, DocumentBody, DocumentRequest};
use fm_core::markdown::Block;
use fm_core::preview::rich_kind;

const DOC: &[u8] = include_bytes!("data/sample.doc");
const PPT: &[u8] = include_bytes!("data/sample.ppt");

fn open(name: &str, data: Vec<u8>, page: u32) -> Result<Document, String> {
    let path = Path::new(name);
    let request = DocumentRequest {
        page,
        width: 600,
        scale: 1.,
        load_large: false,
        web: false,
    };
    fm_preview::parse(path, rich_kind(path).unwrap(), data, request)
}

/// 去掉粗斜體的外包。
fn blocks(document: &Document) -> Vec<Block> {
    let DocumentBody::Blocks(blocks) = &document.body else {
        panic!("應該是內容區塊：{:?}", document.body);
    };
    blocks
        .iter()
        .map(|b| match b {
            Block::Styled(inner, _) => (**inner).clone(),
            other => other.clone(),
        })
        .collect()
}

fn row(cells: [&str; 2], header: bool) -> Block {
    Block::Row(cells.map(str::to_owned).to_vec(), header)
}

/// 改掉複合文件裡某個串流的幾個位元組。
fn patched(data: &[u8], stream: &str, at: u64, bytes: &[u8]) -> Vec<u8> {
    let mut file = cfb::CompoundFile::open(Cursor::new(data.to_vec())).unwrap();
    let mut open = file.open_stream(stream).unwrap();
    open.seek(SeekFrom::Start(at)).unwrap();
    open.write_all(bytes).unwrap();
    drop(open);
    file.flush().unwrap();
    file.into_inner().into_inner()
}

#[test]
fn word_97_shows_headings_lists_and_tables() {
    for name in ["紀錄.doc", "範本.DOT"] {
        let document = open(name, DOC.to_vec(), 0).unwrap();
        // 編號清單也寫圓點（見 `old::items`）。
        let item = |level, text: &str| Block::Item(level, "•".into(), text.into());
        assert_eq!(
            blocks(&document),
            [
                Block::Heading(1, "示範會議紀錄".into()),
                Block::Paragraph("這一段有粗體、斜體與 <符號> & 中文。".into()),
                Block::Heading(2, "待辦事項".into()),
                item(0, "先看預算"),
                item(1, "場地費用"),
                item(0, "再排時程"),
                Block::Paragraph("步驟如下：".into()),
                item(0, "第一件事"),
                item(0, "第二件事"),
                row(["項目", "負責人"], true),
                row(["場地", "王小明"], false),
                Block::Paragraph("以上。喆堃犇𠮷（少見字）。".into()),
            ]
        );
    }
}

#[test]
fn powerpoint_97_shows_one_slide_at_a_time() {
    for name in ["簡報.ppt", "放映.pps", "範本.pot"] {
        let first = open(name, PPT.to_vec(), 0).unwrap();
        assert_eq!((first.page, first.pages), (0, 3));
        assert_eq!(
            blocks(&first),
            [
                Block::Heading(2, "示範簡報".into()),
                Block::Item(0, "•".into(), "目標一：完成示範".into()),
                Block::Item(0, "•".into(), "目標二：收集意見".into()),
            ]
        );
    }
    let second = blocks(&open("簡報.ppt", PPT.to_vec(), 1).unwrap());
    // 第二張是 LibreOffice 當一般文字框存的，照檔案寫的顯示。
    assert_eq!(second[0], Block::Paragraph("第二張：時程".into()));
    assert_eq!(second[1], Block::Paragraph("試做排在一月 (January)".into()));
    // 超過最後一張就停在最後一張。
    let last = open("簡報.ppt", PPT.to_vec(), 9).unwrap();
    assert_eq!(last.page, 2);
    assert!(matches!(&blocks(&last)[..], [Block::Quote(_)]));
}

/// 只有正文的 Word 95 檔。`text` 已經照碼頁（或 UTF-16）編好，結尾含換段。
fn word95(language: u16, flags: u16, text: &[u8], characters: u32) -> Vec<u8> {
    let start = 0x200u32;
    let mut main = vec![0u8; start as usize];
    let mut put = |at: usize, bytes: &[u8]| main[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, &0xA5DCu16.to_le_bytes());
    put(2, &104u16.to_le_bytes());
    put(6, &language.to_le_bytes());
    put(0x0A, &flags.to_le_bytes());
    put(0x18, &start.to_le_bytes());
    put(0x1C, &(start + text.len() as u32).to_le_bytes());
    put(0x34, &characters.to_le_bytes());
    main.extend(text);
    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    file.create_stream("/WordDocument")
        .unwrap()
        .write_all(&main)
        .unwrap();
    file.flush().unwrap();
    file.into_inner().into_inner()
}

#[test]
fn word_95_chinese_follows_its_code_page() {
    let text = "繁體中文的舊文件\r第二段：預算與時程\r";
    let simple = "简体中文的旧文件\r";
    for (language, encoding, text) in [
        (0x0404, encoding_rs::BIG5, text),
        (0x0804, encoding_rs::GBK, simple),
    ] {
        let (bytes, _, lossy) = encoding.encode(text);
        assert!(!lossy);
        let data = word95(language, 0, &bytes, bytes.len() as u32);
        let shown = blocks(&open("舊.doc", data, 0).unwrap());
        let wanted: Vec<Block> = text
            .split_terminator('\r')
            .map(|t| Block::Paragraph(t.into()))
            .collect();
        assert_eq!(shown, wanted);
    }
    // 兩個位元組一個字的版本。
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let data = word95(0x0404, 0x1000, &wide, wide.len() as u32 / 2);
    let shown = blocks(&open("寬.doc", data, 0).unwrap());
    assert_eq!(shown[0], Block::Paragraph("繁體中文的舊文件".into()));
    // 語言寫英文、字其實是中文：寧可說看不了，不顯示亂碼。
    for encoding in [encoding_rs::BIG5, encoding_rs::GBK] {
        let (bytes, _, _) = encoding.encode("這是一份中文的文件內容\r");
        let data = word95(0x0409, 0, &bytes, bytes.len() as u32);
        let failure = open("亂.doc", data, 0).unwrap_err();
        assert!(failure.contains("文字編碼"), "{failure}");
        assert!(failure.contains("按 Enter"), "{failure}");
    }
}

#[test]
fn word_95_field_codes_are_hidden_and_table_cells_separated() {
    let text = b"A\x13 PAGE \x141\x15B\rx\x07y\x07\x07";
    let data = word95(0x0409, 0, text, text.len() as u32);
    let shown = blocks(&open("欄位.doc", data, 0).unwrap());
    let paragraph = |t: &str| Block::Paragraph(t.into());
    assert_eq!(shown, [paragraph("A1B"), paragraph("x\ty")]);
}

#[test]
fn locked_and_unsupported_files_say_why() {
    // FIB 的「有密碼」旗標。
    let mut flags = [0u8; 2];
    let mut file = cfb::CompoundFile::open(Cursor::new(DOC.to_vec())).unwrap();
    let mut main = file.open_stream("/WordDocument").unwrap();
    main.seek(SeekFrom::Start(0x0A)).unwrap();
    main.read_exact(&mut flags).unwrap();
    let flags = u16::from_le_bytes(flags) | 0x0100;
    let locked = patched(DOC, "/WordDocument", 0x0A, &flags.to_le_bytes());
    let failure = open("密碼.doc", locked, 0).unwrap_err();
    assert_eq!(failure, "這個檔案有密碼，按 Enter 用原本的程式開");

    let locked = patched(PPT, "/Current User", 12, &0xF3D1_C4DFu32.to_le_bytes());
    let failure = open("密碼.ppt", locked, 0).unwrap_err();
    assert_eq!(failure, "這個檔案有密碼，按 Enter 用原本的程式開");

    let old = patched(PPT, "/Current User", 22, &0x03F3u16.to_le_bytes());
    let failure = open("95.ppt", old, 0).unwrap_err();
    assert!(failure.contains("PowerPoint 95"), "{failure}");

    for (name, data) in [
        ("其實是.doc", b"{\\rtf1 hello}".to_vec()),
        ("空.doc", Vec::new()),
        ("亂.ppt", vec![0x5A; 4096]),
        // Word 檔改名成簡報。
        ("錯.ppt", DOC.to_vec()),
        ("錯.doc", PPT.to_vec()),
    ] {
        let failure = open(name, data, 0).unwrap_err();
        assert!(failure.contains("按 Enter"), "{name}：{failure}");
    }
}

/// 固定種子的亂數。
fn random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// 截斷與亂改位元組：讀得出來或說看不了都可以，不可以卡住。當掉在正式程式裡只賠
/// 工作行程那一次，這裡數出來並印出。
#[test]
fn damaged_files_fail_without_hanging() {
    let mut seed = 0x2026_1229;
    let mut panics = Vec::new();
    for (name, good) in [("壞.doc", DOC), ("壞.ppt", PPT)] {
        let mut cases: Vec<Vec<u8>> = (0..64)
            .map(|i| good[..good.len() * i / 64].to_vec())
            .collect();
        for _ in 0..300 {
            let mut data = good.to_vec();
            // 只改前面 16 KB：結構都在那裡（後面多半是縮圖）。
            let reach = data.len().min(16 << 10) as u64;
            for _ in 0..=random(&mut seed) % 8 {
                let at = (random(&mut seed) % reach) as usize;
                data[at] = random(&mut seed) as u8;
            }
            cases.push(data);
        }
        for (index, data) in cases.into_iter().enumerate() {
            let started = std::time::Instant::now();
            let result = std::panic::catch_unwind(|| open(name, data, 0).map(drop));
            if result.is_err() {
                panics.push((name, index));
            }
            assert!(started.elapsed().as_secs() < 10, "{name} 第 {index} 個太久");
        }
    }
    println!("當掉的案例：{panics:?}");
}
