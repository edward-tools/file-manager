//! 拿現成的對照表比數字格式。表的來源與授權見 `tests/data/numfmt/來源.md`。

use std::collections::BTreeSet;

use serde_json::Value;

use super::*;

struct Case {
    table: &'static str,
    code: String,
    value: f64,
    wanted: String,
}

fn cases() -> Vec<Case> {
    let mut all = Vec::new();
    let mut add = |table, code: &str, value: f64, wanted: &str| {
        all.push(Case {
            table,
            code: code.to_owned(),
            value,
            wanted: wanted.to_owned(),
        });
    };
    let code_of = |v: &Value| match v {
        Value::Number(id) => ssf_rs::tables::resolve_id(id.as_u64().unwrap() as u16),
        other => other.as_str().unwrap().to_owned(),
    };
    let list = |text: &str| -> Vec<Value> { serde_json::from_str(text).unwrap() };

    for row in list(include_str!("../tests/data/numfmt/general.json")) {
        if let (Some(value), Some(wanted)) = (row[0].as_f64(), row[2].as_str()) {
            add("general", &code_of(&row[1]), value, wanted);
        }
    }
    for row in list(include_str!("../tests/data/numfmt/fraction.json")) {
        if let (Some(value), Some(wanted)) = (row[0].as_f64(), row[2].as_str()) {
            add("fraction", &code_of(&row[1]), value, wanted);
        }
    }
    for row in list(include_str!("../tests/data/numfmt/implied.json")) {
        let Some(value) = row[0].as_f64() else {
            continue;
        };
        for pair in row[1].as_array().into_iter().flatten() {
            if let (2, Some(wanted)) = (
                pair.as_array().unwrap().len(),
                pair.get(1).and_then(Value::as_str),
            ) {
                add("implied", &code_of(&pair[0]), value, wanted);
            }
        }
    }
    for row in list(include_str!("../tests/data/numfmt/oddities.json")) {
        let code = code_of(&row[0]);
        for pair in row.as_array().unwrap().iter().skip(1) {
            let pair = pair.as_array().unwrap();
            if let (2, Some(value), Some(wanted)) = (
                pair.len(),
                pair[0].as_f64(),
                pair.get(1).and_then(Value::as_str),
            ) {
                add("oddities", &code, value, wanted);
            }
        }
    }
    for (table, text) in [
        ("comma", include_str!("../tests/data/numfmt/comma.tsv")),
        ("exp", include_str!("../tests/data/numfmt/exp.tsv")),
    ] {
        let mut lines = text.lines();
        let codes: Vec<&str> = lines.next().unwrap().split('\t').collect();
        for line in lines {
            let mut cells = line.split('\t');
            let Some(Ok(value)) = cells.next().map(str::parse) else {
                continue;
            };
            for (code, wanted) in codes[1..].iter().zip(cells) {
                add(table, code, value, wanted);
            }
        }
    }
    // Excel 自己算出的答案。
    let poi = include_str!("../tests/data/numfmt/poi_number_format_approx.rs");
    for line in poi.lines().filter(|l| l.starts_with("    (r\"")) {
        let (code, rest) = line["    (r\"".len()..].split_once("\", ").unwrap();
        let (value, wanted) = rest.split_once(", r\"").unwrap();
        let number = |t: &str| t.replace('_', "").parse::<f64>().unwrap();
        let value = match value.split_once(" / ") {
            Some((a, b)) => number(a) / number(b),
            None => number(value),
        };
        // 表裡用 `|` 框住結果看空白；Excel 把它當字面的字，這裡加引號寫明。
        let code = code.replace('|', "\"|\"");
        add("poi", &code, value, wanted.strip_suffix("\"),").unwrap());
    }
    all
}

/// 對不上的每一筆都要在 `exclusions.tsv` 裡寫了理由；清單裡已經對上的要拿掉。
#[test]
fn formats_match_the_reference_tables() {
    let excluded: BTreeSet<String> = include_str!("../tests/data/numfmt/exclusions.tsv")
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.rsplit_once('\t').unwrap().0.to_owned())
        .collect();
    let all = cases();
    // i18n-ok: 只在測試裡
    assert!(all.len() > 2000, "只讀到 {} 筆", all.len());
    let mut failed = BTreeSet::new();
    let mut shown = Vec::new();
    for case in &all {
        let ours = format(case.value, false, &case.code).unwrap_or_else(|| general(case.value));
        if ours.trim() != case.wanted.trim() {
            let key = format!("{}\t{}\t{}", case.table, case.code, case.value);
            if !excluded.contains(&key) {
                // i18n-ok: 只在測試裡
                shown.push(format!("{key}\t顯示 |{ours}|，應該是 |{}|", case.wanted));
            }
            failed.insert(key);
        }
    }
    // i18n-ok: 只在測試裡
    assert!(shown.is_empty(), "對不上：\n{}", shown.join("\n"));
    let stale: Vec<_> = excluded.difference(&failed).collect();
    // i18n-ok: 只在測試裡
    assert!(stale.is_empty(), "清單裡多的：{stale:?}");
}
