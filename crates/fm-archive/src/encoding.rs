//! 舊壓縮檔（沒有標明編碼）的檔名。`chardetng` 對 GBK、Shift-JIS 全部猜錯（小實驗第 5 節），
//! 所以整包一起評分：（分區分 ＋ 2 × 常用字比例）÷ 3，繁中優先。
//!
//! 常用字來自公開的字頻表，見 `data/NOTICE.md`。

use std::collections::HashSet;
use std::sync::OnceLock;

use encoding_rs::{BIG5, Encoding, GBK, SHIFT_JIS};
use fm_core::archive::NameEncoding;

/// 第一行繁體、第二行簡體。
const COMMON: &str = include_str!("data/common.txt");

struct Tables {
    traditional: HashSet<char>,
    simplified: HashSet<char>,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut lines = COMMON.lines();
        let mut next = || lines.next().unwrap_or_default().chars().collect();
        Tables {
            traditional: next(),
            simplified: next(),
        }
    })
}

/// CP437 的 0x80～0xFF（`encoding_rs` 沒有 CP437）。
const CP437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

/// 照指定的編碼解。`Auto` 當成 UTF-8（呼叫端要先用 [`detect`]）。
pub fn decode(bytes: &[u8], encoding: NameEncoding) -> String {
    let with = |e: &'static Encoding| e.decode_without_bom_handling(bytes).0.into_owned();
    match encoding {
        NameEncoding::Auto | NameEncoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        NameEncoding::Big5 => with(BIG5),
        NameEncoding::Gbk => with(GBK),
        NameEncoding::ShiftJis => with(SHIFT_JIS),
        NameEncoding::Cp437 => {
            let high: Vec<char> = CP437.chars().collect();
            bytes
                .iter()
                .map(|&b| match b.checked_sub(0x80) {
                    Some(at) => high[usize::from(at)],
                    None => char::from(b),
                })
                .collect()
        }
    }
}

/// 整包舊式檔名用哪個編碼。
pub fn detect<'a>(names: impl IntoIterator<Item = &'a [u8]>) -> NameEncoding {
    let mut all = Vec::new();
    for name in names {
        all.extend_from_slice(name);
        all.push(b'\n');
    }
    if std::str::from_utf8(&all).is_ok() {
        return NameEncoding::Utf8;
    }
    if half_width_katakana(&all) {
        return NameEncoding::ShiftJis;
    }
    if [BIG5, GBK, SHIFT_JIS]
        .into_iter()
        .all(|e| score(&all, e) < 0.0)
    {
        return mostly_readable(&all);
    }
    // 繁中優先：其他的要高出這個差距才換。
    let mut best = (NameEncoding::Big5, score(&all, BIG5) + 0.10);
    for (name, encoding) in [
        (NameEncoding::Gbk, GBK),
        (NameEncoding::ShiftJis, SHIFT_JIS),
    ] {
        let found = score(&all, encoding);
        if found > best.1 {
            best = (name, found);
        }
    }
    // 沒有任何連續兩個高位元組、最高分又低：當西歐。
    let isolated = !all.windows(2).any(|w| w[0] >= 0x80 && w[1] >= 0x80);
    let raw = match best.0 {
        NameEncoding::Big5 => best.1 - 0.10,
        _ => best.1,
    };
    if isolated && raw < 0.34 {
        return NameEncoding::Cp437;
    }
    best.0
}

fn strict<'a>(bytes: &'a [u8], encoding: &'static Encoding) -> Option<std::borrow::Cow<'a, str>> {
    encoding.decode_without_bom_handling_and_without_replacement(bytes)
}

/// 整包都是半形片假名的 Shift-JIS。它的位元組跟中文重疊，所以只有當
/// Big5、GBK 解出來都不像中文（常用字很少）時才算。
fn half_width_katakana(all: &[u8]) -> bool {
    let Some(text) = strict(all, SHIFT_JIS) else {
        return false;
    };
    let mut kana = 0;
    for c in text.chars().filter(|c| !c.is_ascii()) {
        // i18n-ok: 判斷編碼用的字元範圍
        if !('\u{ff61}'..='\u{ff9f}').contains(&c) {
            return false;
        }
        kana += 1;
    }
    kana >= 4
        && [BIG5, GBK]
            .into_iter()
            .all(|e| strict(all, e).is_none_or(|text| common(&text, e) < 0.35))
}

/// 整包沒有一種解得開：多半名稱解得開的（其中一兩個壞掉）還是用它，不然當西歐。
fn mostly_readable(all: &[u8]) -> NameEncoding {
    let names: Vec<&[u8]> = all
        .split(|&b| b == b'\n')
        .filter(|n| !n.is_ascii())
        .collect();
    [
        (NameEncoding::Big5, BIG5),
        (NameEncoding::Gbk, GBK),
        (NameEncoding::ShiftJis, SHIFT_JIS),
    ]
    .into_iter()
    .find(|(_, encoding)| {
        let readable = names
            .iter()
            .filter(|n| strict(n, encoding).is_some())
            .count();
        readable * 5 >= names.len() * 4
    })
    .map_or(NameEncoding::Cp437, |(name, _)| name)
}

/// 解碼有錯是 -1。
fn score(all: &[u8], encoding: &'static Encoding) -> f32 {
    let Some(text) = encoding.decode_without_bom_handling_and_without_replacement(all) else {
        return -1.0;
    };
    (zone(all, encoding) + 2.0 * common(&text, encoding)) / 3.0
}

/// 雙位元組字有多少落在該編碼的日常區。
fn zone(all: &[u8], encoding: &'static Encoding) -> f32 {
    let (mut at, mut total, mut good) = (0, 0.0f32, 0.0f32);
    while at < all.len() {
        let lead = all[at];
        if lead < 0x80 {
            at += 1;
            continue;
        }
        total += 1.0;
        // 半形假名是單一位元組。
        if encoding == SHIFT_JIS && (0xA1..=0xDF).contains(&lead) {
            at += 1;
            continue;
        }
        let trail = all.get(at + 1).copied().unwrap_or(0);
        good += if encoding == BIG5 {
            match lead {
                0xA4..=0xC5 => 1.0,
                0xC6 if trail < 0x7F => 1.0,
                0xA1..=0xA3 => 0.8,
                _ => 0.0,
            }
        } else if encoding == GBK {
            match lead {
                0xB0..=0xD7 if trail >= 0xA1 => 1.0,
                0xA1..=0xA9 if trail >= 0xA1 => 0.8,
                _ => 0.0,
            }
        } else {
            match lead {
                0x82 | 0x83 => 1.0,
                0x81 => 0.8,
                0x88..=0x98 => 0.9,
                _ => 0.0,
            }
        };
        at += 2;
    }
    if total == 0.0 { 0.0 } else { good / total }
}

/// 非 ASCII 字裡常用字的比例。
fn common(text: &str, encoding: &'static Encoding) -> f32 {
    let tables = tables();
    let (mut total, mut good) = (0.0f32, 0.0f32);
    for c in text.chars().filter(|c| !c.is_ascii()) {
        total += 1.0;
        let hit = if encoding == BIG5 {
            tables.traditional.contains(&c)
        } else if encoding == GBK {
            tables.simplified.contains(&c)
        } else {
            // 日文：假名，或漢字常用字（日文漢字繁簡字形都有用到）。
            // i18n-ok: 判斷編碼用的字元範圍
            ('\u{3040}'..='\u{30ff}').contains(&c)
                || tables.traditional.contains(&c)
                || tables.simplified.contains(&c)
        };
        if hit {
            good += 1.0;
        }
    }
    if total == 0.0 { 0.0 } else { good / total }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect_as(encoding: &'static Encoding, names: &[&str]) -> NameEncoding {
        let encoded: Vec<Vec<u8>> = names
            .iter()
            .map(|n| encoding.encode(n).0.into_owned())
            .collect();
        detect(encoded.iter().map(Vec::as_slice))
    }

    #[test]
    fn western_names_that_no_east_asian_encoding_can_read() {
        // CP437 的 `Bär Öl.txt`、`schön ß.doc`：高位元組後面接空白或結尾。
        let names: [&[u8]; 3] = [
            b"B\x84r \x99l\x81\x81.txt",
            b"\x81 \x84 \x94.doc",
            b"caf\x82 \x8a.txt",
        ];
        assert_eq!(detect(names), NameEncoding::Cp437);
    }

    #[test]
    fn one_unreadable_name_does_not_turn_a_chinese_archive_western() {
        let mut names: Vec<Vec<u8>> = [
            "會議記錄.txt",
            "預算表.xlsx",
            "全家福.jpg",
            "公司年度報告.doc",
        ]
        .iter()
        .map(|n| BIG5.encode(n).0.into_owned())
        .collect();
        // 截斷的名稱：最後少半個字。
        names.push(vec![0xB7, 0x7C, 0xC4]);
        assert_eq!(detect(names.iter().map(Vec::as_slice)), NameEncoding::Big5);
    }

    #[test]
    fn half_width_katakana_is_japanese() {
        for names in [
            &["ﾃｽﾄ.txt", "ﾃﾞｰﾀ.txt"][..],
            &["ｼｬｼﾝ.jpg", "ﾌｫﾙﾀﾞ/ﾒﾓ.txt"][..],
            &["ﾊﾞｯｸｱｯﾌﾟ.zip"][..],
        ] {
            assert_eq!(
                detect_as(SHIFT_JIS, names),
                NameEncoding::ShiftJis,
                "{names:?}"
            );
        }
    }

    /// 半形假名的判斷不可以把中文搶走（兩者的位元組範圍重疊）。
    #[test]
    fn short_chinese_names_are_not_taken_for_katakana() {
        for name in ["中文.txt", "文件.txt", "照片.jpg", "我的.doc", "新建文件夾"] {
            assert_eq!(detect_as(GBK, &[name]), NameEncoding::Gbk, "{name}");
        }
        for name in ["中文.txt", "文件.txt", "照片.jpg", "我的.doc", "新增資料夾"] {
            assert_eq!(detect_as(BIG5, &[name]), NameEncoding::Big5, "{name}");
        }
    }

    #[test]
    fn the_tables_are_loaded() {
        assert_eq!(tables().traditional.len(), 1500);
        assert_eq!(tables().simplified.len(), 1500);
        assert_eq!(CP437.chars().count(), 128);
        assert_eq!(decode(&[0x80, 0x41, 0xE1], NameEncoding::Cp437), "ÇAß");
    }
}
