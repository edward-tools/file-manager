//! 產生 `crates/fm-archive/src/data/common.txt`：判斷舊檔名編碼用的常用字。
//!
//! 來源（都是公開資料，授權見 `crates/fm-archive/src/data/NOTICE.md`）：
//! - 字頻：jieba 的 `dict.txt`（MIT，詞頻表；這裡把詞頻累加到每個字）。
//! - 簡轉繁：OpenCC 的字表（Apache-2.0），取自 crate `opencc-jieba-rs` 0.9.1 的
//!   `src/dictionary_lib/dicts/dictionary.json.zst`。
//!
//! 用法：`cargo run --manifest-path tools/mkfreq/Cargo.toml -- <dict.txt> <dictionary.json.zst>`，
//! 結果寫到標準輸出。

use std::collections::HashMap;
use std::io::Write;

use encoding_rs::{BIG5, GBK};

/// 每一份取前幾名。
const KEPT: usize = 1500;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dict, tables] = args.as_slice() else {
        return Err("要給 dict.txt 與 dictionary.json.zst".into());
    };

    let mut simplified: HashMap<char, u64> = HashMap::new();
    for line in std::fs::read_to_string(dict)?.lines() {
        let mut fields = line.split(' ');
        let (Some(word), Some(count)) = (fields.next(), fields.next()) else {
            continue;
        };
        let count: u64 = count.parse()?;
        for c in word.chars().filter(|c| ('\u{4e00}'..='\u{9fff}').contains(c)) {
            *simplified.entry(c).or_default() += count;
        }
    }

    let raw = zstd::decode_all(std::fs::File::open(tables)?)?;
    let json: serde_json::Value = serde_json::from_slice(&raw)?;
    let table = |name: &str| -> HashMap<char, char> {
        json[name]["map"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(from, to)| {
                Some((from.chars().next()?, to.as_str()?.chars().next()?))
            })
            .collect()
    };
    let (to_traditional, to_taiwan) = (table("st_characters"), table("tw_variants"));
    if to_traditional.len() < 1000 {
        return Err("讀不到簡轉繁字表".into());
    }
    let mut traditional: HashMap<char, u64> = HashMap::new();
    for (&c, &count) in &simplified {
        let t = *to_traditional.get(&c).unwrap_or(&c);
        let t = *to_taiwan.get(&t).unwrap_or(&t);
        *traditional.entry(t).or_default() += count;
    }

    let out = std::io::stdout();
    let mut out = out.lock();
    for (counts, usable) in [
        (&traditional, is_big5 as fn(char) -> bool),
        (&simplified, is_gb2312),
    ] {
        let mut ranked: Vec<(char, u64)> = counts
            .iter()
            .map(|(&c, &n)| (c, n))
            .filter(|&(c, _)| usable(c))
            .collect();
        ranked.sort_by_key(|&(c, n)| (std::cmp::Reverse(n), c));
        let line: String = ranked.iter().take(KEPT).map(|&(c, _)| c).collect();
        writeln!(out, "{line}")?;
    }
    Ok(())
}

fn is_big5(c: char) -> bool {
    !BIG5.encode(c.encode_utf8(&mut [0; 4])).2
}

/// GB2312 的漢字區（GBK 裡首位元組 B0～F7、次位元組 A1 以上）。
fn is_gb2312(c: char) -> bool {
    let mut buffer = [0; 4];
    let (bytes, _, bad) = GBK.encode(c.encode_utf8(&mut buffer));
    !bad && matches!(*bytes, [0xB0..=0xF7, 0xA1..=0xFE])
}
