//! 預覽測試用的示範檔：全部由程式產生，內容都是虛構的。
// 每個測試檔只用得到其中一部分。
#![allow(dead_code)]

use std::io::{Cursor, Write};
use std::path::Path;

use md5::{Digest as _, Md5};

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        out.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(data).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// 藍底黃圓的 PNG。
pub fn png() -> Vec<u8> {
    let picture = image::RgbImage::from_fn(240, 120, |x, y| {
        let (dx, dy) = (x as i32 - 120, y as i32 - 60);
        if dx * dx + dy * dy < 50 * 50 {
            image::Rgb([250, 200, 60])
        } else {
            image::Rgb([40, 120, 200])
        }
    });
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

// ---- PDF ----

fn pdf_file(objects: &[Vec<u8>], trailer: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        writeln!(out, "{} 0 obj", index + 1).unwrap();
        out.extend(body);
        out.extend(b"\nendobj\n");
    }
    let table = out.len();
    let count = objects.len() + 1;
    write!(out, "xref\n0 {count}\n0000000000 65535 f \n").unwrap();
    for offset in offsets {
        writeln!(out, "{offset:010} 00000 n ").unwrap();
    }
    write!(
        out,
        "trailer\n<< /Size {count} /Root 1 0 R {trailer}>>\nstartxref\n{table}\n%%EOF\n"
    )
    .unwrap();
    out
}

fn stream(data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend(data);
    out.extend(b"\nendstream");
    out
}

/// 一行字；中文字型用 UTF-16 編號。
fn words(font: &str, size: u32, x: u32, y: u32, text: &str) -> String {
    let hex: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
    format!("BT /{font} {size} Tf {x} {y} Td <{hex}> Tj ET\n")
}

/// 三頁：直式（表格、直排）、橫式、直式。字型都沒有內嵌。
pub fn pdf() -> Vec<u8> {
    let mut first = words("F1", 24, 60, 770, "示範季報（虛構資料）");
    first += &words("F1", 13, 60, 740, "這一頁有表格與直排文字，字型沒有內嵌。");
    for row in 0..5 {
        let y = 700 - row * 28;
        first += &format!("60 {y} m 420 {y} l S\n");
    }
    for x in [60, 180, 300, 420] {
        first += &format!("{x} 588 m {x} 700 l S\n");
    }
    let rows = [
        ["品項", "數量", "金額"],
        ["蘋果", "十二", "三百元"],
        ["香蕉", "三", "九十元"],
        ["合計", "十五", "三百九十元"],
    ];
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            first += &words("F1", 13, 70 + c as u32 * 120, 681 - r as u32 * 28, cell);
        }
    }
    first += &words("F2", 18, 510, 700, "直排文字由上往下寫，");
    first += &words("F2", 18, 478, 700, "第二行在左邊。");
    first += "0.2 0.5 0.85 rg 60 300 360 200 re f\n";
    let second =
        words("F1", 24, 60, 520, "第二頁：橫式頁面") + "0.9 0.45 0.2 rg 60 120 700 300 re f\n";
    let third = words("F1", 24, 60, 770, "第三頁：回到直式");

    let font = |encoding: &str| {
        format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /MingLiU /Encoding /{encoding} \
             /DescendantFonts [5 0 R] >>"
        )
        .into_bytes()
    };
    let page = |size: &str, content: u32| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {size}] \
             /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content} 0 R >>"
        )
        .into_bytes()
    };
    pdf_file(
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [7 0 R 8 0 R 9 0 R] /Count 3 >>".to_vec(),
            font("UniCNS-UTF16-H"),
            font("UniCNS-UTF16-V"),
            b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /MingLiU /CIDSystemInfo \
              << /Registry (Adobe) /Ordering (CNS1) /Supplement 0 >> /FontDescriptor 6 0 R \
              /DW 1000 >>"
                .to_vec(),
            b"<< /Type /FontDescriptor /FontName /MingLiU /Flags 6 /FontBBox [0 -200 1000 900] \
              /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 >>"
                .to_vec(),
            page("595 842", 10),
            page("842 595", 11),
            page("595 842", 12),
            stream(first.as_bytes()),
            stream(second.as_bytes()),
            stream(third.as_bytes()),
        ],
        "",
    )
}

fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut state: Vec<u8> = (0..=255).collect();
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
        state.swap(i, usize::from(j));
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|byte| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(state[usize::from(i)]);
            state.swap(usize::from(i), usize::from(j));
            let at = state[usize::from(i)].wrapping_add(state[usize::from(j)]);
            byte ^ state[usize::from(at)]
        })
        .collect()
}

/// 要密碼才打得開的 PDF（密碼是 `secret`）。
pub fn locked_pdf() -> Vec<u8> {
    const PAD: [u8; 32] = [
        0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01,
        0x08, 0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53,
        0x69, 0x7A,
    ];
    let padded = |text: &[u8]| -> Vec<u8> { [text, &PAD].concat()[..32].to_vec() };
    let password = padded(b"secret");
    let owner = rc4(&Md5::digest(padded(b"owner"))[..5], &password);
    let id = b"0123456789abcdef";
    let permissions = -4i32;
    let seed = [&password[..], &owner, &permissions.to_le_bytes(), id].concat();
    let user = rc4(&Md5::digest(seed)[..5], &PAD);
    let hex = |b: &[u8]| b.iter().map(|v| format!("{v:02x}")).collect::<String>();
    pdf_file(
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_vec(),
            format!(
                "<< /Filter /Standard /V 1 /R 2 /O <{}> /U <{}> /P {permissions} >>",
                hex(&owner),
                hex(&user)
            )
            .into_bytes(),
        ],
        &format!("/Encrypt 4 0 R /ID [<{0}><{0}>] ", hex(id)),
    )
}

// ---- Word ----

pub fn docx() -> Vec<u8> {
    let run = |text: &str, style: &str| {
        format!(r#"<w:r><w:rPr>{style}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let para =
        |properties: &str, runs: &str| format!("<w:p><w:pPr>{properties}</w:pPr>{runs}</w:p>");
    let list = |id: u32, text: &str| {
        para(
            &format!(r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{id}"/></w:numPr>"#),
            &run(text, ""),
        )
    };
    let cell = |text: &str| format!("<w:tc><w:p>{}</w:p></w:tc>", run(text, ""));
    let row = |a: &str, b: &str| format!("<w:tr>{}{}</w:tr>", cell(a), cell(b));
    let body = [
        para(r#"<w:pStyle w:val="1"/>"#, &run("示範會議紀錄", "")),
        para(
            "",
            &[
                run("這一段有", ""),
                run("粗體", "<w:b/>"),
                run("、", ""),
                run("斜體", "<w:i/>"),
                run("與 &lt;符號&gt; &amp; 中文。", ""),
                r#"<w:del><w:r><w:delText>刪掉的字</w:delText></w:r></w:del>"#.to_owned(),
            ]
            .concat(),
        ),
        list(1, "先看預算"),
        list(1, "再排時程"),
        para(
            r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
            &[
                run("清單裡的", ""),
                run("粗體", "<w:b/>"),
                run("與", ""),
                run("斜體", "<w:i/>"),
            ]
            .concat(),
        ),
        list(2, "第一件事"),
        list(2, "第二件事"),
        // 編號寫在樣式裡，段落只寫層級。
        para(
            r#"<w:pStyle w:val="N"/><w:numPr><w:ilvl w:val="0"/></w:numPr>"#,
            &run("第三件事", ""),
        ),
        format!(
            "<w:tbl>{}{}</w:tbl>",
            row("項目", "負責人"),
            row("場地", "王小明")
        ),
        para(
            "",
            r#"<w:r><w:drawing><a:blip r:embed="rId1"/></w:drawing></w:r>"#,
        ),
        para("", &run("以上。", "")),
    ]
    .concat();
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="w" xmlns:r="r" xmlns:a="a"><w:body>{body}</w:body></w:document>"#
    );
    let styles = r#"<w:styles xmlns:w="w"><w:style w:styleId="1"><w:name w:val="heading 1"/></w:style><w:style w:styleId="N"><w:name w:val="List Number"/><w:pPr><w:numPr><w:numId w:val="2"/></w:numPr></w:pPr></w:style></w:styles>"#;
    let level = |id: u32, format: &str| {
        format!(
            r#"<w:abstractNum w:abstractNumId="{id}"><w:lvl w:ilvl="0"><w:numFmt w:val="{format}"/></w:lvl></w:abstractNum><w:num w:numId="{id}"><w:abstractNumId w:val="{id}"/></w:num>"#
        )
    };
    let numbering = format!(
        r#"<w:numbering xmlns:w="w">{}{}</w:numbering>"#,
        level(1, "bullet"),
        level(2, "decimal")
    );
    let rels = r#"<Relationships><Relationship Id="rId1" Target="media/a.png"/></Relationships>"#;
    zip(&[
        ("word/document.xml", document.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/numbering.xml", numbering.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/media/a.png", &png()),
    ])
}

// ---- PowerPoint ----

pub fn pptx() -> Vec<u8> {
    deck(false)
}

/// `reversed`：放映順序跟檔名順序相反。
pub fn deck(reversed: bool) -> Vec<u8> {
    let text = |kind: &str, lines: &[&str]| {
        let lines: String = lines
            .iter()
            .map(|l| format!("<a:p><a:r><a:t>{l}</a:t></a:r></a:p>"))
            .collect();
        format!(
            r#"<p:sp><p:nvSpPr><p:nvPr><p:ph {kind}/></p:nvPr></p:nvSpPr><p:txBody>{lines}</p:txBody></p:sp>"#
        )
    };
    let slide = |shapes: String| {
        format!(
            r#"<p:sld xmlns:p="p" xmlns:a="a" xmlns:r="r"><p:cSld><p:spTree>{shapes}</p:spTree></p:cSld></p:sld>"#
        )
    };
    let picture = r#"<p:pic><p:blipFill><a:blip r:embed="rId1"/></p:blipFill></p:pic>"#;
    let styled = r#"<a:p><a:r><a:t>清單裡的</a:t></a:r><a:r><a:rPr b="1"/><a:t>粗體</a:t></a:r><a:r><a:t>與</a:t></a:r><a:r><a:rPr i="1"/><a:t>斜體</a:t></a:r></a:p></p:txBody>"#;
    // 內文框寫在前面：標題要排到最上面。
    let first = slide(
        text(r#"idx="1""#, &["目標一：完成示範", "目標二：收集意見"])
            .replace("</p:txBody>", styled)
            + &text(r#"type="title""#, &["示範簡報"])
            + picture,
    );
    let cell =
        |t: &str| format!("<a:tc><a:txBody><a:p><a:r><a:t>{t}</a:t></a:r></a:p></a:txBody></a:tc>");
    let second = slide(
        text(r#"type="title""#, &["第二張：時程"])
            + &format!(
                "<p:graphicFrame><a:tbl><a:tr>{}{}</a:tr><a:tr>{}{}</a:tr></a:tbl></p:graphicFrame>",
                cell("階段"),
                cell("月份"),
                cell("試做"),
                cell("一月")
            ),
    );
    let ids = if reversed {
        ["rId3", "rId2"]
    } else {
        ["rId2", "rId3"]
    };
    let presentation = format!(
        r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldIdLst><p:sldId id="256" r:id="{}"/><p:sldId id="257" r:id="{}"/></p:sldIdLst></p:presentation>"#,
        ids[0], ids[1]
    );
    let rels = r#"<Relationships><Relationship Id="rId2" Target="slides/slide1.xml"/><Relationship Id="rId3" Target="/ppt/slides/slide2.xml"/></Relationships>"#;
    let slide_rels =
        r#"<Relationships><Relationship Id="rId1" Target="../media/a.png"/></Relationships>"#;
    zip(&[
        ("ppt/presentation.xml", presentation.as_bytes()),
        ("ppt/_rels/presentation.xml.rels", rels.as_bytes()),
        ("ppt/slides/slide1.xml", first.as_bytes()),
        ("ppt/slides/slide2.xml", second.as_bytes()),
        ("ppt/slides/_rels/slide1.xml.rels", slide_rels.as_bytes()),
        ("ppt/media/a.png", &png()),
    ])
}

// ---- Excel ----
//
// 兩張工作表「銷售」「庫存」。第一張：標題列、日期 2026/12/29、百分比 25.6%、整數、小數。

const HEADINGS: [&str; 4] = ["品項", "日期", "達成率", "金額"];
/// 2026-12-29 的序列值。
const DAY: f64 = 46385.;

fn root_rels(book: &str) -> String {
    format!(
        r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/{book}"/></Relationships>"#
    )
}

pub fn xlsx() -> Vec<u8> {
    let text = |at: &str, t: &str| format!(r#"<c r="{at}" t="inlineStr"><is><t>{t}</t></is></c>"#);
    let number =
        |at: &str, style: u32, v: f64| format!(r#"<c r="{at}" s="{style}"><v>{v}</v></c>"#);
    let heading: String = ["A1", "B1", "C1", "D1"]
        .iter()
        .zip(HEADINGS)
        .map(|(at, t)| text(at, t))
        .collect();
    let row = text("A2", "蘋果")
        + &number("B2", 1, DAY)
        + &number("C2", 2, 0.256)
        + &number("D2", 0, 1234.5);
    let sheet = |rows: String| {
        format!(r#"<worksheet><dimension ref="A1:D2"/><sheetData>{rows}</sheetData></worksheet>"#)
    };
    let first = sheet(format!(
        r#"<row r="1">{heading}</row><row r="2">{row}</row>"#
    ));
    let second = sheet(format!(r#"<row r="1">{}</row>"#, text("A1", "倉庫甲")));
    let workbook = r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="銷售" sheetId="1" r:id="rId1"/><sheet name="庫存" sheetId="2" r:id="rId2"/></sheets></workbook>"#;
    let kind = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let rels = format!(
        r#"<Relationships><Relationship Id="rId1" Type="{kind}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="{kind}/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="{kind}/styles" Target="styles.xml"/></Relationships>"#
    );
    let styles = r#"<styleSheet><numFmts count="1"><numFmt numFmtId="164" formatCode="0.0%"/></numFmts><cellXfs count="3"><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="164"/></cellXfs></styleSheet>"#;
    zip(&[
        ("_rels/.rels", root_rels("workbook.xml").as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
        ("xl/worksheets/sheet1.xml", first.as_bytes()),
        ("xl/worksheets/sheet2.xml", second.as_bytes()),
    ])
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// 舊版 Excel（BIFF8 包在複合文件裡）。
pub fn xls() -> Vec<u8> {
    xls_with("0.0%", false)
}

/// `code`：達成率那一格的自訂格式（英數字）；`hidden`：第一張工作表藏起來。
pub fn xls_with(code: &str, hidden: bool) -> Vec<u8> {
    xls_book(code, 0.256, hidden, false, false)
}

/// `value`：套自訂格式的那一格；`late`：日期從 1904 年起算；`old`：Excel 5／95
/// （BIFF5，字用 Big5）。
pub fn xls_book(code: &str, value: f64, hidden: bool, late: bool, old: bool) -> Vec<u8> {
    let encode = |text: &str| -> Vec<u8> { encoding_rs::BIG5.encode(text).0.into_owned() };
    fn record(out: &mut Vec<u8>, kind: u16, body: &[u8]) {
        out.extend(kind.to_le_bytes());
        out.extend((body.len() as u16).to_le_bytes());
        out.extend(body);
    }
    let start = |out: &mut Vec<u8>, kind: u16| {
        let mut body = vec![0x00, if old { 0x05 } else { 0x06 }];
        body.extend(kind.to_le_bytes());
        body.extend([0; 12]);
        record(out, 0x0809, &body);
    };
    let label = |out: &mut Vec<u8>, row: u16, column: u16, text: &str| {
        let mut body: Vec<u8> = [row, column, 0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        if old {
            body.extend((encode(text).len() as u16).to_le_bytes());
            body.extend(encode(text));
        } else {
            body.extend((text.encode_utf16().count() as u16).to_le_bytes());
            body.push(1);
            body.extend(utf16(text));
        }
        record(out, 0x0204, &body);
    };
    let number = |out: &mut Vec<u8>, row: u16, column: u16, style: u16, value: f64| {
        let mut body: Vec<u8> = [row, column, style]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        body.extend(value.to_le_bytes());
        record(out, 0x0203, &body);
    };
    let mut first = Vec::new();
    start(&mut first, 0x10);
    for (column, heading) in HEADINGS.iter().enumerate() {
        label(&mut first, 0, column as u16, heading);
    }
    label(&mut first, 1, 0, "蘋果");
    number(&mut first, 1, 1, 1, DAY);
    number(&mut first, 1, 2, 2, value);
    number(&mut first, 1, 3, 0, 1234.5);
    record(&mut first, 0x000A, &[]);
    let mut second = Vec::new();
    start(&mut second, 0x10);
    label(&mut second, 0, 0, "倉庫甲");
    record(&mut second, 0x000A, &[]);

    // 全域段的長度固定後，才知道兩張工作表的位置。
    let globals = |at: [u32; 2]| {
        let mut out = Vec::new();
        start(&mut out, 0x05);
        let page: u16 = if old { 950 } else { 1200 };
        record(&mut out, 0x0042, &page.to_le_bytes());
        record(&mut out, 0x0022, &u16::from(late).to_le_bytes());
        let mut format = 164u16.to_le_bytes().to_vec();
        if old {
            format.push(encode(code).len() as u8);
            format.extend(encode(code));
        } else {
            format.extend((code.len() as u16).to_le_bytes());
            format.push(0);
            format.extend(code.as_bytes());
        }
        record(&mut out, 0x041E, &format);
        for id in [0u16, 14, 164] {
            let mut xf = vec![0; 20];
            xf[2..4].copy_from_slice(&id.to_le_bytes());
            record(&mut out, 0x00E0, &xf);
        }
        for (position, name) in at.iter().zip(["銷售", "庫存"]) {
            let mut body = position.to_le_bytes().to_vec();
            let state = u8::from(hidden && name == "銷售");
            if old {
                body.extend([state, 0, encode(name).len() as u8]);
                body.extend(encode(name));
            } else {
                body.extend([state, 0, name.encode_utf16().count() as u8, 1]);
                body.extend(utf16(name));
            }
            record(&mut out, 0x0085, &body);
        }
        record(&mut out, 0x000A, &[]);
        out
    };
    let length = globals([0, 0]).len() as u32;
    let mut book = globals([length, length + first.len() as u32]);
    book.extend(first);
    book.extend(second);

    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    file.create_stream(if old { "/Book" } else { "/Workbook" })
        .unwrap()
        .write_all(&book)
        .unwrap();
    file.flush().unwrap();
    file.into_inner().into_inner()
}

pub fn xlsb() -> Vec<u8> {
    xlsb_with("0.0%", false)
}

pub fn xlsb_with(code: &str, hidden: bool) -> Vec<u8> {
    xlsb_book(code, 0.256, hidden, false)
}

pub fn xlsb_book(code: &str, value: f64, hidden: bool, late: bool) -> Vec<u8> {
    fn record(out: &mut Vec<u8>, kind: u32, body: &[u8]) {
        if kind < 0x80 {
            out.push(kind as u8);
        } else {
            out.extend([(kind & 0x7F) as u8 | 0x80, (kind >> 7) as u8]);
        }
        let mut length = body.len();
        loop {
            let low = (length & 0x7F) as u8;
            length >>= 7;
            out.push(if length > 0 { low | 0x80 } else { low });
            if length == 0 {
                break;
            }
        }
        out.extend(body);
    }
    let wide = |text: &str| {
        let mut out = (text.encode_utf16().count() as u32).to_le_bytes().to_vec();
        out.extend(utf16(text));
        out
    };
    let numbers =
        |values: &[u32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };

    let mut book = Vec::new();
    record(&mut book, 153, &numbers(&[u32::from(late), 0, 0]));
    for (index, name) in ["銷售", "庫存"].iter().enumerate() {
        let state = u32::from(hidden && index == 0);
        let mut body = numbers(&[state, index as u32 + 1]);
        body.extend(wide(&format!("rId{}", index + 1)));
        body.extend(wide(name));
        record(&mut book, 156, &body);
    }
    record(&mut book, 144, &[]);
    record(&mut book, 132, &[]);

    let mut styles = Vec::new();
    record(&mut styles, 615, &numbers(&[1]));
    let mut format = 164u16.to_le_bytes().to_vec();
    format.extend(wide(code));
    record(&mut styles, 44, &format);
    record(&mut styles, 616, &[]);
    record(&mut styles, 617, &numbers(&[3]));
    for id in [0u16, 14, 164] {
        let mut xf = vec![0; 16];
        xf[2..4].copy_from_slice(&id.to_le_bytes());
        record(&mut styles, 47, &xf);
    }
    record(&mut styles, 618, &[]);

    let sheet = |cells: &dyn Fn(&mut Vec<u8>)| {
        let mut out = Vec::new();
        record(&mut out, 129, &[]);
        record(&mut out, 148, &numbers(&[0, 1, 0, 3]));
        record(&mut out, 145, &[]);
        cells(&mut out);
        record(&mut out, 146, &[]);
        record(&mut out, 130, &[]);
        out
    };
    let text = |out: &mut Vec<u8>, column: u32, value: &str| {
        let mut body = numbers(&[column, 0]);
        body.extend(wide(value));
        record(out, 6, &body);
    };
    let number = |out: &mut Vec<u8>, column: u32, style: u32, value: f64| {
        let mut body = numbers(&[column, style]);
        body.extend(value.to_le_bytes());
        body.extend([0; 2]);
        record(out, 5, &body);
    };
    let row = |out: &mut Vec<u8>, index: u32| record(out, 0, &numbers(&[index, 0, 0, 0]));
    let first = sheet(&|out| {
        row(out, 0);
        for (column, heading) in HEADINGS.iter().enumerate() {
            text(out, column as u32, heading);
        }
        row(out, 1);
        text(out, 0, "蘋果");
        number(out, 1, 1, DAY);
        number(out, 2, 2, value);
        number(out, 3, 0, 1234.5);
    });
    let second = sheet(&|out| {
        row(out, 0);
        text(out, 0, "倉庫甲");
    });
    let rels = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.bin"/><Relationship Id="rId2" Target="worksheets/sheet2.bin"/></Relationships>"#;
    zip(&[
        ("_rels/.rels", root_rels("workbook.bin").as_bytes()),
        ("xl/workbook.bin", &book),
        ("xl/_rels/workbook.bin.rels", rels.as_bytes()),
        ("xl/styles.bin", &styles),
        ("xl/worksheets/sheet1.bin", &first),
        ("xl/worksheets/sheet2.bin", &second),
    ])
}

/// 只有一張工作表、內容自訂的 xlsx。
pub fn sheet_of(rows: &str, after: &str) -> Vec<u8> {
    let workbook = r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="表" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
    let rels = r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let sheet = format!(r#"<worksheet><sheetData>{rows}</sheetData>{after}</worksheet>"#);
    zip(&[
        ("_rels/.rels", root_rels("workbook.xml").as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ])
}

/// 三張工作表：藏起來的、看得到的、「極度隱藏」的。看得到的那張每列一個
/// (格式代碼, 值)；格式寫 `#14` 這樣的是內建編號。
pub fn formatted(cells: &[(&str, f64)]) -> Vec<u8> {
    formatted_in(cells, false)
}

/// `late`：日期從 1904 年起算。
pub fn formatted_in(cells: &[(&str, f64)], late: bool) -> Vec<u8> {
    let escape = |t: &str| t.replace('&', "&amp;").replace('"', "&quot;");
    let (mut formats, mut styles, mut rows) = (String::new(), String::from("<xf/>"), String::new());
    for (index, (code, value)) in cells.iter().enumerate() {
        let id = match code.strip_prefix('#').and_then(|id| id.parse::<u32>().ok()) {
            Some(id) => id,
            None => {
                let id = 164 + index as u32;
                let code = escape(code);
                formats += &format!(r#"<numFmt numFmtId="{id}" formatCode="{code}"/>"#);
                id
            }
        };
        styles += &format!(r#"<xf numFmtId="{id}"/>"#);
        let (row, style) = (index + 1, index + 1);
        rows += &format!(r#"<row r="{row}"><c r="A{row}" s="{style}"><v>{value}</v></c></row>"#);
    }
    let styles =
        format!("<styleSheet><numFmts>{formats}</numFmts><cellXfs>{styles}</cellXfs></styleSheet>");
    let other = r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>藏起來的內容</t></is></c></row></sheetData></worksheet>"#;
    let shown = format!("<worksheet><sheetData>{rows}</sheetData></worksheet>");
    let workbook = r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="設定" sheetId="1" state="hidden" r:id="rId1"/><sheet name="表" sheetId="2" r:id="rId2"/><sheet name="深藏" sheetId="3" state="veryHidden" r:id="rId3"/></sheets></workbook>"#;
    let workbook = if late {
        workbook.replace("<sheets>", r#"<workbookPr date1904="1"/><sheets>"#)
    } else {
        workbook.to_owned()
    };
    let kind = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let sheet = |n: u32| {
        format!(
            r#"<Relationship Id="rId{n}" Type="{kind}/worksheet" Target="worksheets/sheet{n}.xml"/>"#
        )
    };
    let rels = format!(
        r#"<Relationships>{}{}{}<Relationship Id="rId4" Type="{kind}/styles" Target="styles.xml"/></Relationships>"#,
        sheet(1),
        sheet(2),
        sheet(3)
    );
    zip(&[
        ("_rels/.rels", root_rels("workbook.xml").as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
        ("xl/worksheets/sheet1.xml", other.as_bytes()),
        ("xl/worksheets/sheet2.xml", shown.as_bytes()),
        ("xl/worksheets/sheet3.xml", other.as_bytes()),
    ])
}

/// 跨欄的表格與「項目符號 2」樣式的 docx。
pub fn merged_docx() -> Vec<u8> {
    let run = |t: &str| format!("<w:r><w:t>{t}</w:t></w:r>");
    let cell = |span: u32, t: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:gridSpan w:val="{span}"/></w:tcPr><w:p>{}</w:p></w:tc>"#,
            run(t)
        )
    };
    let item = |style: &str, t: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>{}</w:p>"#,
            run(t)
        )
    };
    let body = [
        item("L1", "第一層"),
        item("L2", "第二層"),
        format!(
            "<w:tbl><w:tr>{}{}</w:tr><w:tr>{}{}{}</w:tr><w:tr><w:trPr><w:gridBefore w:val=\"2\"/></w:trPr>{}</w:tr></w:tbl>",
            cell(2, "跨兩欄"),
            cell(1, "右"),
            cell(1, "甲"),
            cell(1, "乙"),
            cell(1, "丙"),
            cell(1, "丁"),
        ),
    ]
    .concat();
    let document = format!(r#"<w:document xmlns:w="w"><w:body>{body}</w:body></w:document>"#);
    let style = |id: &str, name: &str, list: u32| {
        format!(
            r#"<w:style w:styleId="{id}"><w:name w:val="{name}"/><w:pPr><w:numPr><w:numId w:val="{list}"/></w:numPr></w:pPr></w:style>"#
        )
    };
    let styles = format!(
        r#"<w:styles xmlns:w="w">{}{}</w:styles>"#,
        style("L1", "List Bullet", 1),
        style("L2", "List Bullet 2", 2)
    );
    zip(&[
        ("word/document.xml", document.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
    ])
}

/// 超過 50 MB 的 xlsx（多塞一個沒人用的部件，不壓縮）。
pub fn big_xlsx() -> Vec<u8> {
    let mut book = zip::ZipWriter::new_append(Cursor::new(xlsx())).unwrap();
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    book.start_file("xl/filler.bin", stored).unwrap();
    let block = vec![7u8; 1 << 20];
    for _ in 0..51 {
        book.write_all(&block).unwrap();
    }
    book.finish().unwrap().into_inner()
}

/// 有密碼的 Office 檔案外面是複合文件。
pub fn locked_office() -> Vec<u8> {
    let mut data = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    data.resize(1536, 0);
    data
}

// ---- 網頁 ----

/// 網頁的樣式。`body` 的底色是測試認得的綠色。
pub const CSS: &str = r#"body{font-family:"Microsoft JhengHei",sans-serif;margin:0;background:rgb(10,200,30);color:#222}
header{background:linear-gradient(90deg,#1d3557,#457b9d);color:#fff;padding:18px 24px}
header h1{margin:0;font-size:22px}
main{margin:14px;padding:12px 16px;background:#fff;border-radius:10px}
table{border-collapse:collapse;width:100%}th,td{border:1px solid #bbb;padding:5px 8px;text-align:left}
th{background:#e9ecef}img{max-width:100%}
"#;

/// `extra` 放在最後面（測試塞外部連結與指令碼用）。
pub fn html(charset: &str, extra: &str) -> String {
    format!(
        r#"<!doctype html><html lang="zh-Hant"><head><meta charset="{charset}"><title>示範網頁</title>
<link rel="stylesheet" href="style.css"></head><body>
<header><h1>示範週報（虛構資料）</h1><div>第 52 週</div></header>
<main><p>這一段有<b>粗體</b>、<i>斜體</i>，中文斷行與標點都要正常。</p>
<img src="pic.png" alt="示意圖">
<table><tr><th>品項</th><th>數量</th></tr><tr><td>蘋果</td><td>12</td></tr><tr><td>香蕉</td><td>3</td></tr></table>
<p><a href="https://example.invalid/">外部連結（只顯示）</a></p></main>
{extra}</body></html>"#
    )
}

/// 網頁與它要的樣式、圖片寫進 `folder`。
pub fn write_html(folder: &Path, name: &str, data: &[u8]) {
    std::fs::write(folder.join("style.css"), CSS).unwrap();
    std::fs::write(folder.join("pic.png"), png()).unwrap();
    std::fs::write(folder.join(name), data).unwrap();
}

// ---- 搜尋內容用的 PDF ----

/// 每一段是一頁，一行一行由上往下。中文字型不內嵌（UTF-16 編號），西文用內建的 Helvetica。
pub fn text_pdf(pages: &[&str], chinese: bool) -> Vec<u8> {
    let font = if chinese {
        "<< /Type /Font /Subtype /Type0 /BaseFont /MingLiU /Encoding /UniCNS-UTF16-H \
         /DescendantFonts [4 0 R] >>"
    } else {
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
    };
    let kids: String = (0..pages.len())
        .map(|n| format!("{} 0 R ", 5 + n * 2))
        .collect();
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()).into_bytes(),
        font.as_bytes().to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /MingLiU /CIDSystemInfo \
          << /Registry (Adobe) /Ordering (CNS1) /Supplement 0 >> /DW 1000 >>"
            .to_vec(),
    ];
    for (n, page) in pages.iter().enumerate() {
        let content: String = page
            .lines()
            .enumerate()
            .map(|(row, line)| {
                let y = 760 - row * 24;
                match chinese {
                    true => words("F1", 14, 60, y as u32, line),
                    false => format!("BT /F1 14 Tf 60 {y} Td ({line}) Tj ET\n"),
                }
            })
            .collect();
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] \
                 /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
                6 + n * 2
            )
            .into_bytes(),
        );
        objects.push(stream(content.as_bytes()));
    }
    pdf_file(&objects, "")
}

/// 只有一張圖、沒有任何文字（掃描檔）。
pub fn scanned_pdf() -> Vec<u8> {
    let pixels = [0u8, 255, 255, 0];
    let mut image =
        b"<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray \
        /BitsPerComponent 8 /Length 4 >>\nstream\n"
            .to_vec();
    image.extend(pixels);
    image.extend(b"\nendstream");
    pdf_file(
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] \
              /Resources << /XObject << /Im 4 0 R >> >> /Contents 5 0 R >>"
                .to_vec(),
            image,
            stream(b"q 500 0 0 700 40 60 cm /Im Do Q"),
        ],
        "",
    )
}
