//! Excel 的儲存格格式。
//!
//! 日期與時間（含民國年、中文星期、上午／下午）自己做；數字交給 `ssf-rs`
//! （SheetJS SSF 的移植）。兩邊都認不得就回 `None` 或照一般數字寫，寧可樸素，
//! 不可以顯示成錯的值。

use std::panic::{AssertUnwindSafe, catch_unwind};

use calamine::{ExcelDateTime, ExcelDateTimeType};

/// 中文版 Excel 內建的格式編號。14（系統短日期）與 22 照原本的方式顯示。
pub(crate) fn builtin(id: u16) -> Option<&'static str> {
    Some(match id {
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 | 6 => r##""$"#,##0;-"$"#,##0"##,
        7 | 8 => r##""$"#,##0.00;-"$"#,##0.00"##,
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        27 | 36 | 50 | 57 => "[$-404]e/m/d",
        // i18n-ok: 試算表自己指定的中文日期格式，照檔案顯示
        28 | 29 | 51 | 54 | 58 => r#"[$-404]e"年"m"月"d"日""#,
        30 => "m/d/yy",
        // i18n-ok: 試算表的中文格式
        31 => r#"yyyy"年"m"月"d"日""#,
        // i18n-ok: 試算表的中文格式
        32 => r#"hh"時"mm"分""#,
        // i18n-ok: 試算表的中文格式
        33 => r#"hh"時"mm"分"ss"秒""#,
        // i18n-ok: 試算表的中文格式
        34 | 52 | 55 => r#"上午/下午hh"時"mm"分""#,
        // i18n-ok: 試算表的中文格式
        35 | 53 | 56 => r#"上午/下午hh"時"mm"分"ss"秒""#,
        37 | 38 => "#,##0;(#,##0)",
        39 | 40 => "#,##0.00;(#,##0.00)",
        41 => r##"_(* #,##0_);_(* (#,##0);_(* "-"_)"##,
        42 => r##"_("$"* #,##0_);_("$"* (#,##0);_("$"* "-"_)"##,
        43 => r##"_(* #,##0.00_);_(* (#,##0.00);_(* "-"??_)"##,
        44 => r##"_("$"* #,##0.00_);_("$"* (#,##0.00);_("$"* "-"??_)"##,
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        48 => "##0.0E+0",
        _ => return None,
    })
}

#[derive(Debug, PartialEq)]
enum Token {
    Text(String),
    /// `0`、`#`、`?`。
    Digit(char),
    Point,
    Comma,
    Percent,
    Slash,
    /// 日期的字母與連續幾個。
    Date(char, usize),
    /// `[h]`、`[mm]`：經過的時間。
    Elapsed(char, usize),
    /// 上午下午；`true` 寫中文。`bool` 第二個表示只寫一個字母（A/P）。
    Half(bool, bool),
}

struct Section {
    tokens: Vec<Token>,
    /// `[$-404]` 這類的地區碼。
    locale: Option<u32>,
}

/// 照 `;` 分段（引號與跳脫裡的不算）。
fn sections(code: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut start, mut quoted, mut escaped) = (0, false, false);
    for (at, c) in code.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '"' => quoted = !quoted,
            _ if quoted => {}
            '\\' | '_' | '*' => escaped = true,
            ';' => {
                found.push(&code[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    found.push(&code[start..]);
    found
}

fn parse(section: &str) -> Option<Section> {
    let chars: Vec<char> = section.chars().collect();
    let mut tokens = Vec::new();
    let mut locale = None;
    let mut at = 0;
    let starts = |at: usize, word: &str| {
        let mut rest = chars[at..].iter();
        word.chars()
            .all(|w| rest.next().is_some_and(|c| c.eq_ignore_ascii_case(&w)))
    };
    let text = |t: &str| Token::Text(t.to_owned());
    'next: while at < chars.len() {
        for (word, chinese, short) in [
            // i18n-ok: 試算表的中文格式代碼
            ("上午/下午", true, false),
            ("AM/PM", false, false),
            ("A/P", false, true),
        ] {
            if starts(at, word) {
                tokens.push(Token::Half(chinese, short));
                at += word.chars().count();
                continue 'next;
            }
        }
        if starts(at, "General") {
            return None;
        }
        let c = chars[at];
        at += 1;
        match c {
            '"' => {
                let end = at + chars[at..].iter().position(|&c| c == '"')?;
                tokens.push(Token::Text(chars[at..end].iter().collect()));
                at = end + 1;
            }
            '\\' | '!' => {
                tokens.push(text(&chars.get(at)?.to_string()));
                at += 1;
            }
            // 留一個字的空白；`*` 是用後面那個字填滿欄寬，這裡不需要。
            '_' => {
                tokens.push(text(" "));
                at += 1;
            }
            '*' => {
                if chars.get(at) == Some(&' ') {
                    tokens.push(text(" "));
                }
                at += 1;
            }
            '[' => {
                let end = at + chars[at..].iter().position(|&c| c == ']')?;
                let inside: String = chars[at..end].iter().collect();
                at = end + 1;
                let lower = inside.to_ascii_lowercase();
                if let Some(rest) = inside.strip_prefix('$') {
                    let (symbol, id) = rest.split_once('-').unwrap_or((rest, ""));
                    if !symbol.is_empty() {
                        tokens.push(text(symbol));
                    }
                    if !id.is_empty() {
                        // 大多是十六進位的代碼，也有寫 `zh-TW` 這種名稱的。
                        locale = u32::from_str_radix(id, 16).ok().or_else(|| {
                            [("zh-tw", 0x404), ("zh-cn", 0x804), ("zh-hk", 0xC04)]
                                .into_iter()
                                .find(|(name, _)| id.eq_ignore_ascii_case(name))
                                .map(|(_, code)| code)
                        });
                    }
                } else if inside.starts_with(['<', '>', '=']) {
                    // 條件在挑段落時看過了。
                } else if let Some(unit) = ['h', 'm', 's']
                    .into_iter()
                    .find(|&u| !lower.is_empty() && lower.chars().all(|c| c == u))
                {
                    tokens.push(Token::Elapsed(unit, lower.len()));
                } else {
                    let color = [
                        "black", "blue", "cyan", "green", "magenta", "red", "white", "yellow",
                    ];
                    if !(color.contains(&lower.as_str()) || lower.starts_with("color")) {
                        return None;
                    }
                }
            }
            '0' | '#' | '?' => tokens.push(Token::Digit(c)),
            '.' => tokens.push(Token::Point),
            ',' => tokens.push(Token::Comma),
            '%' => tokens.push(Token::Percent),
            '/' => tokens.push(Token::Slash),
            'E' | 'e' if matches!(chars.get(at), Some('+' | '-')) => return None,
            _ if "ymdhsega".contains(c.to_ascii_lowercase()) => {
                let letter = c.to_ascii_lowercase();
                let mut count = 1;
                while chars
                    .get(at)
                    .is_some_and(|c| c.to_ascii_lowercase() == letter)
                {
                    at += 1;
                    count += 1;
                }
                // 單獨的 a 不是星期。
                if letter == 'a' && count < 3 {
                    return None;
                }
                tokens.push(Token::Date(letter, count));
            }
            c if c.is_ascii_alphabetic() || c == '@' => return None,
            c => tokens.push(text(&c.to_string())),
        }
    }
    Some(Section { tokens, locale })
}

/// `[>=1000]` 這類條件：`None` 是這一段沒有條件。
fn condition(section: &str) -> Option<(&str, f64)> {
    let mut quoted = false;
    for (at, c) in section.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '[' if !quoted => {
                let inside = section[at + 1..].split(']').next()?;
                let number = inside.trim_start_matches(['<', '>', '=']);
                let test = &inside[..inside.len() - number.len()];
                if !test.is_empty() {
                    // 數字看不懂的當成永遠不成立。
                    return Some((test, number.parse().unwrap_or(f64::NAN)));
                }
            }
            _ => {}
        }
    }
    None
}

fn holds((test, limit): (&str, f64), value: f64) -> bool {
    match test {
        "<" => value < limit,
        "<=" => value <= limit,
        ">" => value > limit,
        ">=" => value >= limit,
        "=" => value == limit,
        "<>" => !limit.is_nan() && value != limit,
        _ => false,
    }
}

/// 有條件的格式要用哪一段、要不要自己補負號。拿不準的回 `None`。
fn by_condition(all: &[&str], value: f64) -> Option<(usize, bool)> {
    // 三段而中間那段沒條件時，Excel 的挑法不直覺，不猜。
    if all.len() > 2 && condition(all[1]).is_none() && !all[2].contains('@') {
        return None;
    }
    for (index, section) in all.iter().take(3).enumerate() {
        match condition(section) {
            // 條件挑中的負數要不要寫負號，各種條件不一樣：照一般數字顯示。
            Some(test) if holds(test, value) => return (value >= 0.).then_some((index, false)),
            Some(_) => {}
            // 「其他情形」那一段。
            None if index > 0 => return Some((index, value < 0.)),
            None => return None,
        }
    }
    None
}

/// 這個數字用哪一段、交給那一段的是不是要先去掉負號（`Signed`）。拿不準的回 `None`。
fn pick(all: &[&str], value: f64) -> Option<(usize, Signed)> {
    if all.iter().any(|s| condition(s).is_some()) {
        let (index, minus) = by_condition(all, value)?;
        return Some((index, if minus { Signed::Minus } else { Signed::Bare }));
    }
    if all.len() > 4 {
        return None;
    }
    // 第四段、或最後那段有 `@` 的是給文字用的。
    let text_last = all.len() < 4 && all.last().is_some_and(|s| bare(s).contains('@'));
    Some(
        match all.len().min(3) - usize::from(text_last && all.len() < 4) {
            // 只有一段時負號照原本的寫。
            0 | 1 => (0, Signed::Keep),
            _ if value < 0. => (1, Signed::Bare),
            count if value == 0. && count == 3 => (2, Signed::Bare),
            _ => (0, Signed::Bare),
        },
    )
}

#[derive(Clone, Copy)]
enum Signed {
    /// 原樣交給這一段。
    Keep,
    /// 這一段自己寫好了正負（或本來就不是負的）：給絕對值。
    Bare,
    /// 給絕對值，前面自己補負號。
    Minus,
}

/// `value` 是儲存格的數字，`late` 是日期從 1904 年起算。`None` 是認不得這個格式。
pub(crate) fn format(value: f64, late: bool, code: &str) -> Option<String> {
    // 系統的長日期與時間：Excel 存成這兩個代號，後面的格式只是參考。
    let upper = code.to_ascii_uppercase();
    let code = if upper.starts_with("[$-F800]") {
        // i18n-ok: 試算表的中文格式
        r#"yyyy"年"m"月"d"日""#
    } else if upper.starts_with("[$-F400]") {
        "h:mm:ss"
    } else {
        code
    };
    // 先挑好段落：日期判斷、縮放、套件都只看這一段。
    let all = sections(code);
    let Some((index, signed)) = pick(&all, value) else {
        return Some(general(value));
    };
    let section = all[index];
    if let Some(date) = dated(section) {
        // 負的（時間相減）與畫不出來的日期顯示原來的數字，不可以變成某一天。
        let moment = (value >= 0.).then(|| moment(&date, value, late)).flatten();
        return Some(moment.unwrap_or_else(|| general(value)));
    }
    // 認不得但有數字位置的（`EUR #,##0.00` 這類）照數字寫，不可以變成日期。
    number(value, section, signed).or_else(|| has_places(section).then(|| general(value)))
}

/// 這一段是不是日期或時間的格式。數字位置只能是秒的小數。
fn dated(section: &str) -> Option<Section> {
    let section = parse(section)?;
    let tokens = &section.tokens;
    let dated = tokens
        .iter()
        .any(|t| matches!(t, Token::Date(..) | Token::Elapsed(..) | Token::Half(..)));
    let fractions_only = tokens.iter().enumerate().all(|(at, t)| match t {
        Token::Percent => false,
        Token::Digit(c) => {
            let before = tokens[..at]
                .iter()
                .rev()
                .find(|t| !matches!(t, Token::Digit(_)));
            *c == '0' && before == Some(&Token::Point)
        }
        _ => true,
    });
    (dated && fractions_only).then_some(section)
}

/// Excel 的「通用格式」。跟 Excel 不同的一點：15 位以內的整數完整寫出來
/// （商品條碼不可以變成 `4.71E+12`，預覽看不到儲存格原本的內容）。
pub(crate) fn general(value: f64) -> String {
    if value.fract() == 0. && value.abs() < 1e15 {
        return (value as i64).to_string();
    }
    render("General", value).unwrap_or_else(|| value.to_string())
}

/// 套件遇到沒想到的寫法可能中斷，當成認不得。
fn render(code: &str, value: f64) -> Option<String> {
    catch_unwind(AssertUnwindSafe(|| ssf_rs::format_str(code, value).ok()))
        .ok()
        .flatten()
}

/// 照挑好的那一段寫數字。
fn number(value: f64, code: &str, signed: Signed) -> Option<String> {
    // 段落自己挑過了：套件只拿到一段，會替負數再加負號。
    // 寫 `General` 的段落保留原本的負號（跟對照表一樣）。
    let general_part = bare(code).to_ascii_lowercase().contains("general");
    let (value, minus) = match signed {
        Signed::Keep => (value, false),
        Signed::Bare if general_part => (value, false),
        Signed::Bare => (value.abs(), false),
        Signed::Minus => (value.abs(), true),
    };
    // 沒有指定寫法的兩種：跟沒設格式一樣。
    if code.eq_ignore_ascii_case("general") || code == "@" {
        let text = general(value);
        return Some(if minus { format!("-{text}") } else { text });
    }
    let (mut code, small_e) = prepared(code);
    if ssf_rs::is_date(&code) || !plain_scientific(&code) {
        return None;
    }
    // `#,##0,.0`：小數點前面緊接的逗號每個除以一千，套件只認最後面的。
    let mut value = value;
    if let Some((shorter, commas)) = thousands_before_point(&code) {
        value /= 1000f64.powi(commas);
        code = shorter;
    }
    // `General"元"`：套件看到開頭是 General 就不管後面的字。
    let starts_general = code
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("general"));
    if starts_general && code.len() > 7 {
        code.insert_str(0, "\"\"");
    }
    // 整段是固定的字（例如零寫成 `-`）時，空的段落套件也寫得出來。
    if code.is_empty() {
        code = "\"\"".into();
    }
    let scientific = bare(&code).contains("E+") || bare(&code).contains("E-");
    let mut text = render(&code, value)?;
    if scientific && !same_magnitude(&text, value) {
        return None;
    }
    if small_e {
        text = text.replace("E+", "e+").replace("E-", "e-");
    }
    let text = text.trim();
    Some(if minus {
        format!("-{text}")
    } else {
        text.to_owned()
    })
}

/// 把套件跟 Excel 不一樣的寫法先換掉。第二個值：科學記號用小寫的 `e`。
fn prepared(code: &str) -> (String, bool) {
    let mut out = String::new();
    let mut small_e = false;
    let mut chars = code.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                for c in chars.by_ref() {
                    out.push(c);
                    if c == '"' {
                        break;
                    }
                }
            }
            '\\' | '_' | '!' => {
                out.push(if c == '!' { '\\' } else { c });
                out.extend(chars.next());
            }
            // 填滿欄寬用的字不寫；填空白的留一個空格。
            '*' => {
                if chars.next() == Some(' ') {
                    out.push_str("\" \"");
                }
            }
            '[' => {
                let inside: String = chars.by_ref().take_while(|&c| c != ']').collect();
                if let Some(currency) = inside.strip_prefix('$') {
                    // 只有地區碼的（`[$-404]`）套件會多寫一個 `$`。
                    let symbol = currency.split('-').next().unwrap_or_default();
                    if !symbol.is_empty() {
                        out.push_str(&format!("\"{symbol}\""));
                    }
                } else if !inside.starts_with(['<', '>', '=']) {
                    out.push_str(&format!("[{inside}]"));
                }
            }
            'e' if matches!(chars.peek(), Some('+' | '-')) => {
                small_e = true;
                out.push('E');
            }
            // 沒加引號的中文、全形符號照字面寫。
            c if !c.is_ascii() => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    (out, small_e)
}

/// 引號與跳脫以外的字換成空白，位置（位元組）不變。
fn bare(code: &str) -> String {
    let (mut quoted, mut skip) = (false, false);
    code.chars()
        .flat_map(|c| {
            let hidden = match c {
                _ if skip => {
                    skip = false;
                    true
                }
                '"' => {
                    quoted = !quoted;
                    true
                }
                _ if quoted => true,
                '\\' | '_' => {
                    skip = true;
                    true
                }
                _ => false,
            };
            let width = if hidden { c.len_utf8() } else { 1 };
            std::iter::repeat_n(if hidden { ' ' } else { c }, width)
        })
        .collect()
}

/// 科學記號只接受 `0.00E+00` 這種連在一起的寫法，別的算不準。
fn plain_scientific(code: &str) -> bool {
    let bare = bare(code);
    ["E+", "E-"].into_iter().all(|mark| {
        bare.match_indices(mark).all(|(at, _)| {
            let after = &bare[at + 2..];
            let rest = after.trim_start_matches(['0', '#', '?']);
            bare[..at].ends_with(['0', '#', '?', '.'])
                && rest.len() < after.len()
                && !rest.starts_with([',', '%'])
        })
    })
}

/// 畫出來的 `1.2E+3` 要跟原來的值是同一個數量級（套件對少見的位數寫法會算錯指數）。
fn same_magnitude(text: &str, value: f64) -> bool {
    let Some((mantissa, exponent)) = text.rsplit_once(['E', 'e']) else {
        return false;
    };
    let digits = |c: char| c.is_ascii_digit() || c == '.';
    let start = mantissa.trim_end_matches(digits).len();
    let end = 1 + exponent.get(1..).map_or(0, |e| {
        e.len() - e.trim_start_matches(|c: char| c.is_ascii_digit()).len()
    });
    let parsed = mantissa[start..]
        .parse::<f64>()
        .ok()
        .zip(exponent.get(..end).and_then(|e| e.parse::<i32>().ok()));
    parsed
        .is_some_and(|(m, e)| value == 0. || (0.5..2.).contains(&(m * 10f64.powi(e) / value.abs())))
}

fn thousands_before_point(code: &str) -> Option<(String, i32)> {
    let bare = bare(code);
    let point = bare.find(",.")? + 1;
    let start = bare[..point].trim_end_matches(',').len();
    bare[..start].ends_with(['0', '#', '?']).then(|| {
        let shorter = format!("{}{}", &code[..start], &code[point..]);
        (shorter, (point - start) as i32)
    })
}

/// 有沒有 `0`、`#` 這種放數字的位置。
fn has_places(code: &str) -> bool {
    let (code, _) = prepared(code);
    let (mut quoted, mut skip, mut bracket) = (false, false, false);
    code.chars().any(|c| {
        match c {
            _ if skip => skip = false,
            '"' => quoted = !quoted,
            _ if quoted => {}
            '\\' | '_' => skip = true,
            '[' => bracket = true,
            ']' => bracket = false,
            '0' | '#' => return !bracket,
            _ => {}
        }
        false
    })
}

/// 西元年月日的星期，0 是星期日。
fn weekday(year: i64, month: usize, day: i64) -> usize {
    let offset = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let year = if month < 3 { year - 1 } else { year };
    let sum = year + year / 4 - year / 100 + year / 400 + offset[month - 1] + day;
    sum.rem_euclid(7) as usize
}

fn moment(section: &Section, value: f64, late: bool) -> Option<String> {
    const CHINESE: [&str; 12] = [
        // i18n-ok: 試算表指定中文格式時的月份
        "一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "十一", "十二",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let tokens = &section.tokens;
    // 照畫面上最小的單位（秒，或秒的小數）進位，各欄位再從進位後的值取。
    let places = tokens
        .iter()
        .filter(|t| matches!(t, Token::Digit(_)))
        .count()
        .min(3);
    let scale = 10f64.powi(places as i32);
    let ticks = (value * 86_400. * scale).round();
    // 只寫日期的格式不進位：23:59:59.7 還是當天。
    let timed = tokens.iter().any(|t| {
        matches!(
            t,
            Token::Date('h' | 's', _) | Token::Elapsed(..) | Token::Half(..)
        )
    });
    let serial = if timed {
        ticks / scale / 86_400.
    } else {
        value
    };
    let date = ExcelDateTime::new(serial, ExcelDateTimeType::DateTime, late);
    let (year, month, day, hour, minute, second, milli) = date.to_ymd_hms_milli();
    let month = usize::from(month);
    if !(1..=12).contains(&month) || serial >= 2_958_466. {
        return None;
    }
    let locale = section.locale.map(|l| l & 0xFFFF);
    let taiwan = locale == Some(0x404);
    let chinese = matches!(locale, Some(0x404 | 0x804 | 0xC04 | 0x1004 | 0x1404));
    let roc = i64::from(year) - 1911;
    let halves = tokens.iter().any(|t| matches!(t, Token::Half(..)));
    let total = (ticks / scale) as u64;
    let week = weekday(i64::from(year), month, i64::from(day));
    // i18n-ok: 試算表指定中文格式時的星期
    let short_day = ["日", "一", "二", "三", "四", "五", "六"][week];

    let mut out = String::new();
    // 上一個日期欄位：緊跟在時後面的 m 是分。
    let mut before = ' ';
    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::Text(t) => out.push_str(t),
            Token::Slash => out.push('/'),
            Token::Comma => out.push(','),
            // 秒後面的小數。
            Token::Point => out.push('.'),
            Token::Digit('0') => {
                let place = tokens[..at]
                    .iter()
                    .rev()
                    .take_while(|t| matches!(t, Token::Digit(_)))
                    .count();
                let digits = format!("{milli:03}");
                out.push(digits.chars().nth(place).unwrap_or('0'));
            }
            Token::Digit(_) | Token::Percent => return None,
            Token::Half(wants_chinese, short) => {
                let pm = hour >= 12;
                out.push_str(match (*wants_chinese || chinese, *short, pm) {
                    // i18n-ok: 試算表指定中文格式時的上下午
                    (true, _, false) => "上午",
                    // i18n-ok: 試算表指定中文格式時的上下午
                    (true, _, true) => "下午",
                    (false, false, false) => "AM",
                    (false, false, true) => "PM",
                    (false, true, false) => "A",
                    (false, true, true) => "P",
                });
            }
            Token::Elapsed(unit, width) => {
                let amount = match unit {
                    'h' => total / 3600,
                    'm' => total / 60,
                    _ => total,
                };
                out.push_str(&format!("{amount:0width$}"));
                before = *unit;
            }
            &Token::Date(letter, count) => {
                let two = |v: u8| {
                    if count > 1 {
                        format!("{v:02}")
                    } else {
                        v.to_string()
                    }
                };
                let text = match letter {
                    'y' if count <= 2 => format!("{:02}", year % 100),
                    'y' => year.to_string(),
                    'e' | 'g' if taiwan && roc < 1 => return None,
                    'e' if taiwan => format!("{roc:0count$}"),
                    'e' => year.to_string(),
                    // i18n-ok: 試算表的民國紀年
                    'g' if taiwan && count >= 3 => "中華民國".into(),
                    // i18n-ok: 試算表的民國紀年
                    'g' if taiwan => "民國".into(),
                    'd' if count <= 2 => two(day),
                    'd' | 'a' if chinese || letter == 'a' => {
                        // i18n-ok: 試算表指定中文格式時的星期
                        let lead = if count >= 4 { "星期" } else { "週" };
                        format!("{lead}{short_day}")
                    }
                    'd' if count == 3 => DAYS[week][..3].into(),
                    'd' => DAYS[week].into(),
                    'h' if halves => two(match hour % 12 {
                        0 => 12,
                        h => h,
                    }),
                    'h' => two(hour),
                    's' => two(second),
                    'm' => {
                        let seconds_next = tokens[at + 1..]
                            .iter()
                            .find_map(|t| match t {
                                Token::Date(l, _) | Token::Elapsed(l, _) => Some(*l == 's'),
                                _ => None,
                            })
                            .unwrap_or(false);
                        if count <= 2 && (before == 'h' || seconds_next) {
                            two(minute)
                        } else if count <= 2 {
                            two(month as u8)
                        } else if chinese && count == 3 {
                            // i18n-ok: 試算表指定中文格式時的月份
                            format!("{month}月")
                        } else if chinese {
                            // i18n-ok: 試算表指定中文格式時的月份
                            format!("{}月", CHINESE[month - 1])
                        } else if count == 3 {
                            MONTHS[month - 1][..3].into()
                        } else if count == 4 {
                            MONTHS[month - 1].into()
                        } else {
                            MONTHS[month - 1][..1].into()
                        }
                    }
                    _ => return None,
                };
                out.push_str(&text);
                before = letter;
            }
        }
    }
    Some(out.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(value: f64, code: &str) -> Option<String> {
        format(value, false, code)
    }

    #[test]
    fn dates_and_times() {
        // 46385 是 2026/12/29（星期二）。
        let day = 46385.;
        for (code, wanted) in [
            ("[$-404]e/m/d", "115/12/29"),
            (r#"[$-404]e"年"m"月"d"日""#, "115年12月29日"),
            (r#"[$-404]gge"年""#, "民國115年"),
            (r#"m"月"d"日""#, "12月29日"),
            ("aaaa", "星期二"),
            ("[$-404]aaa", "週二"),
            (r"yyyy\-mm\-dd", "2026-12-29"),
            ("d-mmm-yy", "29-Dec-26"),
            ("[$-409]dddd, mmmm d", "Tuesday, December 29"),
            (r"[$-F800]dddd\,\ mmmm\ dd\,\ yyyy", "2026年12月29日"),
            ("yyyy/m/d;@", "2026/12/29"),
        ] {
            assert_eq!(shown(day, code).as_deref(), Some(wanted), "{code}");
        }
        // 下午 2:05:09。
        let time = 50_709. / 86_400.;
        for (code, wanted) in [
            ("h:mm", "14:05"),
            ("hh:mm:ss", "14:05:09"),
            ("h:mm AM/PM", "2:05 PM"),
            (r#"上午/下午hh"時"mm"分""#, "下午02時05分"),
            ("mm:ss.0", "05:09.0"),
        ] {
            assert_eq!(shown(time, code).as_deref(), Some(wanted), "{code}");
        }
        assert_eq!(shown(1.5, "[h]:mm:ss").as_deref(), Some("36:00:00"));
    }

    #[test]
    fn numbers() {
        for (value, code, wanted) in [
            (1234567., "#,##0", "1,234,567"),
            (1234.5, "#,##0.00", "1,234.50"),
            (-1234.5, "#,##0.00", "-1,234.50"),
            (0., "#,##0", "0"),
            (1234., r##""NT$"#,##0"##, "NT$1,234"),
            (-1234., r##"$#,##0;[Red]($#,##0)"##, "($1,234)"),
            (1234., "[$NT$-404]#,##0.00", "NT$1,234.00"),
            (1234., r##"_-"$"* #,##0_-;\-"$"* #,##0_-"##, "$ 1,234"),
            (
                0.,
                r##"_("$"* #,##0.00_);_("$"* (#,##0.00);_("$"* "-"??_)"##,
                "$ -",
            ),
            (42., "00000", "00042"),
            (912345678., "0000-000-000", "0912-345-678"),
            (0.256, "0.0%", "25.6%"),
            (0.125, "0%", "13%"),
            (2.5, "0", "3"),
            (1.5, "0.0#", "1.5"),
            (1234567., "#,##0,\"千\"", "1,235千"),
            (12., r#"0"元""#, "12元"),
        ] {
            assert_eq!(shown(value, code).as_deref(), Some(wanted), "{code}");
        }
        for (code, wanted) in [
            ("General", "1.5"),
            ("0.00E+00", "1.50E+00"),
            ("# ?/?", "1 1/2"),
            ("[>=100]0", "1.5"),
            ("@", "1.5"),
            (r#"General"元""#, "1.5元"),
            ("0元", "2元"),
            ("[$-409]#,##0.0", "1.5"),
            ("[$€-x-euro2] #,##0.00", "€ 1.50"),
            // 沒加引號的字母不可以讓數字變成日期。
            ("EUR #,##0.00", "1.5"),
            ("0 kg", "1.5"),
            // 套件會把指數算錯的寫法照一般數字。
            ("#e-#,", "1.5"),
        ] {
            assert_eq!(shown(1.5, code).as_deref(), Some(wanted), "{code}");
        }
    }

    #[test]
    fn time_rounds_to_the_smallest_unit_shown() {
        let seconds = |s: f64| s / 86_400.;
        for (value, code, wanted) in [
            (seconds(3599.7), "[h]:mm:ss", "1:00:00"),
            (seconds(59.7), "[m]:ss", "1:00"),
            (seconds(50_709.6), "h:mm:ss", "14:05:10"),
            (seconds(9.96), "ss.0", "10.0"),
            (seconds(9.94), "ss.0", "09.9"),
            (seconds(50_759.), "h:mm", "14:05"),
            (
                46385. + seconds(86_399.7),
                "yyyy/m/d h:mm:ss",
                "2026/12/30 0:00:00",
            ),
            (46385., "[$-zh-TW]e/m/d", "115/12/29"),
            (46385. + seconds(86_399.7), "yyyy/m/d", "2026/12/29"),
        ] {
            assert_eq!(shown(value, code).as_deref(), Some(wanted), "{code}");
        }
    }

    #[test]
    fn places_missing_before_the_point_and_thousands_before_it() {
        for (value, code, wanted) in [
            (12.5, ".00", "12.50"),
            (0.5, ".00", ".50"),
            (-12.5, ".00", "-12.50"),
            (0.256, ".0%", "25.6%"),
            (1234567., "#,##0,.0", "1,234.6"),
            (1234567., "0.0,,", "1.2"),
            (1234567., "#,##0,", "1,235"),
        ] {
            assert_eq!(shown(value, code).as_deref(), Some(wanted), "{code}");
        }
    }

    /// 先挑段落，日期與縮放都只看挑到的那一段。
    #[test]
    fn the_section_is_chosen_before_anything_else() {
        for (value, code, wanted) in [
            (0.5, "[<1]h:mm;yyyy/m/d", "12:00"),
            (46385., "[<1]h:mm;yyyy/m/d", "2026/12/29"),
            (46385., r#"[>=40000]yyyy/m/d;#,##0"#, "2026/12/29"),
            (1234., r#"[>=40000]yyyy/m/d;#,##0"#, "1,234"),
            (0., r#"yyyy/m/d;-0;"無""#, "無"),
            (1234567., r#"#,##0;#,##0,.0"#, "1,234,567"),
            (-1234567., r#"#,##0;(#,##0,.0)"#, "(1,234.6)"),
            (5., r#"#,##0,.0;0"#, "0.0"),
            // 拿不準條件：照一般數字，不猜成日期。
            (46385., "[<1]h:mm;[<2]yyyy/m/d", "46385"),
        ] {
            assert_eq!(
                shown(value, code).as_deref(),
                Some(wanted),
                "{value} {code}"
            );
        }
    }

    #[test]
    fn negative_dates_and_times_stay_numbers() {
        for (value, code) in [
            (-0.25, "h:mm"),
            (-0.25, "[h]:mm:ss"),
            (-1., "yyyy/m/d"),
            (-0.5, "[<1]h:mm;yyyy/m/d"),
            (-0.25, "h:mm;h:mm"),
        ] {
            let wanted = general(value);
            assert_eq!(shown(value, code), Some(wanted), "{value} {code}");
        }
    }

    #[test]
    fn whole_numbers_up_to_fifteen_digits_are_written_out() {
        for code in ["General", "@", "#e-#,"] {
            let text = shown(4_710_000_000_000., code);
            let text = text.unwrap_or_else(|| general(4_710_000_000_000.));
            assert_eq!(text, "4710000000000", "{code}");
        }
        assert_eq!(general(-999_999_999_999_999.), "-999999999999999");
        assert_eq!(general(-0.), "0");
        assert_eq!(general(1e15), "1E+15");
        assert_eq!(general(123_456_789_012.5), "1.23457E+11");
    }

    /// 看不懂的照一般數字寫，不可以是錯的值。
    #[test]
    fn sections_by_sign_and_by_condition() {
        for (code, positive, negative, zero) in [
            ("0;(0)", Some("50"), Some("(50)"), Some("0")),
            (r#"0;-0;"-""#, Some("50"), Some("-50"), Some("-")),
            (r#"[>=1000]0,"K";0"#, Some("50"), Some("-50"), Some("0")),
            (r#"[<0]"欠"0;0"#, Some("50"), Some("-50"), Some("0")),
            (
                r#"[>=100]"大"0;[<=-100]"小"0;0"#,
                Some("50"),
                Some("-50"),
                Some("0"),
            ),
            (
                r#"[=0]"無";[>0]"+"0;0"#,
                Some("+50"),
                Some("-50"),
                Some("無"),
            ),
            ("[>100]0;[<-100]0", Some("50"), Some("-50"), Some("0")),
            (r#"[>100]0;"x";0"#, Some("50"), Some("-50"), Some("0")),
            ("0;@", Some("50"), Some("-50"), Some("0")),
            ("0;-0;;@", Some("50"), Some("-50"), Some("")),
        ] {
            for (value, wanted) in [(50., positive), (-50., negative), (0., zero)] {
                assert_eq!(shown(value, code).as_deref(), wanted, "{code} {value}");
            }
        }
        assert_eq!(shown(2000., r#"[>=1000]0,"K";0"#).as_deref(), Some("2K"));
    }
}

#[cfg(test)]
#[path = "numfmt_tables.rs"]
mod tables;
