//! `MLSD` 與 `LIST`（Unix、Windows IIS）的解析。吃原始位元組，檔名原封不動交出去。
//! 看不懂的行回 `Unknown`，不猜。

use fm_core::net::RemoteKind as Kind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: Vec<u8>,
    pub kind: Kind,
    pub size: Option<u64>,
    /// UTC 秒。
    pub modified: Option<i64>,
    pub approximate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Item(Item),
    /// `total`、`.`、`..` 這類不是項目的行。
    Skip,
    Unknown(Vec<u8>),
}

/// 1970-01-01 起的天數（Howard Hinnant 的 days_from_civil）。
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn year_of(secs: i64) -> i64 {
    let mut y = 1970 + secs.div_euclid(31_556_952);
    while days(y, 1, 1) * 86_400 > secs {
        y -= 1;
    }
    while days(y + 1, 1, 1) * 86_400 <= secs {
        y += 1;
    }
    y
}

pub fn stamp(y: i64, mo: i64, d: i64, h: i64, mi: i64, s: i64) -> Option<i64> {
    let ok = (1601..=9999).contains(&y)
        && (1..=12).contains(&mo)
        && (1..=31).contains(&d)
        && h < 24
        && mi < 60
        && s < 61;
    ok.then(|| days(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s)
}

/// `YYYYMMDDHHMMSS[.sss]`（`MLSD` 的 modify、`MDTM` 的回覆），UTC。
pub fn parse_time_val(text: &[u8]) -> Option<i64> {
    let main = text.split(|&b| b == b'.').next()?;
    if main.len() != 14 || !main.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| number(&main[r]).map(|v| v as i64);
    stamp(
        n(0..4)?,
        n(4..6)?,
        n(6..8)?,
        n(8..10)?,
        n(10..12)?,
        n(12..14)?,
    )
}

/// UTC 秒數轉成 `YYYYMMDDHHMMSS`（`MFMT` 用）。
pub fn time_val(seconds: i64) -> Option<String> {
    let year = year_of(seconds);
    if !(1601..=9999).contains(&year) {
        return None;
    }
    let mut day = seconds.div_euclid(86_400) - days(year, 1, 1);
    let mut month = 1;
    while month < 12 && days(year, month + 1, 1) - days(year, month, 1) <= day {
        day -= days(year, month + 1, 1) - days(year, month, 1);
        month += 1;
    }
    let left = seconds.rem_euclid(86_400);
    Some(format!(
        "{year:04}{month:02}{:02}{:02}{:02}{:02}",
        day + 1,
        left / 3600,
        left / 60 % 60,
        left % 60
    ))
}

fn number(text: &[u8]) -> Option<u64> {
    if text.is_empty() || !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

fn dot(name: &[u8]) -> bool {
    name == b"." || name == b".."
}

/// `fact=value;…; name`
pub fn mlsd(line: &[u8]) -> Line {
    facts(line, false)
}

/// `MLST` 回的那一行：問的就是這一筆，`cdir`／`pdir`／`.` 都算資料夾。
pub fn mlst(line: &[u8]) -> Line {
    facts(line, true)
}

fn facts(line: &[u8], single: bool) -> Line {
    let unknown = || Line::Unknown(line.to_vec());
    let Some(space) = line.iter().position(|&b| b == b' ') else {
        return unknown();
    };
    let (facts, name) = (&line[..space], &line[space + 1..]);
    if name.is_empty() || (!facts.is_empty() && !facts.ends_with(b";")) {
        return unknown();
    }
    let (mut kind, mut size, mut modified) = (None, None, None);
    for fact in facts.split(|&b| b == b';').filter(|f| !f.is_empty()) {
        let Some(eq) = fact.iter().position(|&b| b == b'=') else {
            return unknown();
        };
        let key = fact[..eq].to_ascii_lowercase();
        let value = &fact[eq + 1..];
        match key.as_slice() {
            b"type" => {
                let v = value.to_ascii_lowercase();
                kind = Some(match v.as_slice() {
                    b"file" => Kind::File,
                    b"dir" => Kind::Folder,
                    b"cdir" | b"pdir" if single => Kind::Folder,
                    b"cdir" | b"pdir" => return Line::Skip,
                    v if v.starts_with(b"os.unix=symlink") || v.starts_with(b"os.unix=slink") => {
                        Kind::Link
                    }
                    _ => Kind::Other,
                });
            }
            b"size" => size = number(value),
            b"modify" => modified = parse_time_val(value),
            _ => {}
        }
    }
    let Some(kind) = kind else { return unknown() };
    if dot(name) && !single {
        return Line::Skip;
    }
    let size = if kind == Kind::File { size } else { None };
    Line::Item(Item {
        name: name.to_vec(),
        kind,
        size,
        modified,
        approximate: false,
    })
}

/// 空白分隔的欄位與各自的起訖位置。
fn tokens(line: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, &b) in line.iter().enumerate() {
        match (b == b' ' || b == b'\t', start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                out.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, line.len()));
    }
    out
}

fn month(text: &[u8]) -> Option<i64> {
    const M: [&[u8]; 12] = [
        b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov",
        b"dec",
    ];
    let t = text.to_ascii_lowercase();
    M.iter()
        .position(|m| *m == t.as_slice())
        .map(|i| i as i64 + 1)
}

fn perms(text: &[u8]) -> Option<Kind> {
    // 十個字元，後面可能多一個 ACL／擴充屬性記號
    if !(10..=11).contains(&text.len()) || !text[1..10].iter().all(|c| b"rwxsStTlL-".contains(c)) {
        return None;
    }
    Some(match text[0] {
        b'-' => Kind::File,
        b'd' => Kind::Folder,
        b'l' => Kind::Link,
        b'b' | b'c' | b'p' | b's' | b'D' => Kind::Other,
        _ => return None,
    })
}

/// `perms links owner group size Mon dd (HH:MM|yyyy) name`；owner、group 欄可以少。
fn unix(line: &[u8], now: i64) -> Option<Line> {
    let t = tokens(line);
    let word = |i: usize| &line[t[i].0..t[i].1];
    let kind = perms(word(0))?;
    for i in 2..t.len().saturating_sub(3) {
        let Some(mo) = month(word(i)) else { continue };
        let Some(day) = number(word(i + 1)).filter(|d| (1..=31).contains(d)) else {
            continue;
        };
        let Some(size) = number(word(i - 1)) else {
            continue;
        };
        let when = word(i + 2);
        let day = day as i64;
        let modified = if let Some(colon) = when.iter().position(|&b| b == b':') {
            let (h, m) = (
                number(&when[..colon])? as i64,
                number(&when[colon + 1..])? as i64,
            );
            // 沒有年份：取不超過現在（寬限一天給時區）的最近一次
            let year = year_of(now);
            match stamp(year, mo, day, h, m, 0) {
                Some(v) if v <= now + 2 * 86_400 => Some(v),
                _ => stamp(year - 1, mo, day, h, m, 0),
            }
        } else if when.len() == 4 {
            stamp(number(when)? as i64, mo, day, 0, 0, 0)
        } else {
            continue;
        };
        // 日期欄後面剛好一個分隔字元，其餘（含開頭空格）都是檔名
        let mut name = line.get(t[i + 2].1 + 1..)?;
        if kind == Kind::Link
            && let Some(at) = name.windows(4).position(|w| w == b" -> ")
        {
            name = &name[..at];
        }
        if name.is_empty() {
            return None;
        }
        if dot(name) {
            return Some(Line::Skip);
        }
        let size = (kind == Kind::File).then_some(size);
        return Some(Line::Item(Item {
            name: name.to_vec(),
            kind,
            size,
            modified,
            approximate: true,
        }));
    }
    None
}

/// IIS：`MM-DD-YY  HH:MMAM       <DIR>          name`
fn dos(line: &[u8]) -> Option<Line> {
    let t = tokens(line);
    if t.len() < 4 {
        return None;
    }
    let word = |i: usize| &line[t[i].0..t[i].1];
    let date: Vec<&[u8]> = word(0).split(|&b| b == b'-' || b == b'/').collect();
    let [mo, d, y] = date.as_slice() else {
        return None;
    };
    let (mo, d) = (number(mo)? as i64, number(d)? as i64);
    let y = match (y.len(), number(y)? as i64) {
        (2, v) if v < 70 => 2000 + v,
        (2, v) => 1900 + v,
        (4, v) => v,
        _ => return None,
    };
    let time = word(1);
    let colon = time.iter().position(|&b| b == b':')?;
    let mut h = number(&time[..colon])? as i64;
    let rest = &time[colon + 1..];
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    let mi = number(&rest[..digits])? as i64;
    match rest[digits..].to_ascii_uppercase().as_slice() {
        b"AM" => h %= 12,
        b"PM" => h = h % 12 + 12,
        b"" => {}
        _ => return None,
    }
    let modified = Some(stamp(y, mo, d, h, mi, 0)?);
    let (kind, size, name) = if word(2) == b"<DIR>" {
        // IIS 在 <DIR> 後面固定補 10 個空格
        let after = &line[t[2].1..];
        let pad = after.iter().take_while(|&&b| b == b' ').count();
        (Kind::Folder, None, &after[pad.min(10)..])
    } else {
        (Kind::File, Some(number(word(2))?), line.get(t[2].1 + 1..)?)
    };
    if name.is_empty() {
        return None;
    }
    if dot(name) {
        return Some(Line::Skip);
    }
    Some(Line::Item(Item {
        name: name.to_vec(),
        kind,
        size,
        modified,
        approximate: true,
    }))
}

pub fn list(line: &[u8], now: i64) -> Line {
    if line.is_empty() {
        return Line::Skip;
    }
    let t = tokens(line);
    if t.len() == 2 && &line[t[0].0..t[0].1] == b"total" && number(&line[t[1].0..t[1].1]).is_some()
    {
        return Line::Skip;
    }
    unix(line, now)
        .or_else(|| dos(line))
        .unwrap_or_else(|| Line::Unknown(line.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-27 12:00:00 UTC
    fn now() -> i64 {
        stamp(2026, 12, 27, 12, 0, 0).unwrap()
    }

    fn item(line: &str) -> Item {
        match list(line.as_bytes(), now()) {
            Line::Item(i) => i,
            other => panic!("{line:?} → {other:?}"),
        }
    }

    fn check(line: &str, name: &str, kind: Kind, size: Option<u64>, modified: Option<i64>) {
        let i = item(line);
        assert_eq!(
            (i.name.as_slice(), i.kind, i.size, i.modified, i.approximate),
            (name.as_bytes(), kind, size, modified, true),
            "{line:?}"
        );
    }

    #[test]
    fn unix_from_vsftpd_proftpd_and_synology() {
        check(
            "-rw-------    1 1000     1000       300000 Dec 26 18:35 a-1",
            "a-1",
            Kind::File,
            Some(300_000),
            stamp(2026, 12, 26, 18, 35, 0),
        );
        check(
            "drwxr-xr-x   2 fmuser   fmuser       4096 Jan  5  2024 old dir",
            "old dir",
            Kind::Folder,
            None,
            stamp(2024, 1, 5, 0, 0, 0),
        );
        check(
            "drwxrwxrwx    1 user     users          4096 Jan 01 12:00 photo",
            "photo",
            Kind::Folder,
            None,
            stamp(2026, 1, 1, 12, 0, 0),
        );
        check(
            "-rwxr-xr-x+   1 admin    users             5 Feb 29  2024 acl",
            "acl",
            Kind::File,
            Some(5),
            stamp(2024, 2, 29, 0, 0, 0),
        );
        check(
            "lrwxrwxrwx    1 0        0                 7 Mar  3 09:00 link -> /etc/x",
            "link",
            Kind::Link,
            None,
            stamp(2026, 3, 3, 9, 0, 0),
        );
    }

    #[test]
    fn a_time_later_than_now_belongs_to_last_year() {
        check(
            "-rw-r--r-- 1 a b 1 Dec 31 23:00 x",
            "x",
            Kind::File,
            Some(1),
            stamp(2025, 12, 31, 23, 0, 0),
        );
    }

    #[test]
    fn leading_and_trailing_spaces_in_names_survive() {
        check(
            "-rw-r--r-- 1 a b 1 Jan  1  2025  leading",
            " leading",
            Kind::File,
            Some(1),
            stamp(2025, 1, 1, 0, 0, 0),
        );
        check(
            "-rw-r--r-- 1 a b 1 Jan 10 10:00 trailing  ",
            "trailing  ",
            Kind::File,
            Some(1),
            stamp(2026, 1, 10, 10, 0, 0),
        );
    }

    #[test]
    fn missing_owner_group_or_permissions() {
        check(
            "-rw-r--r-- 1 1000 12 Jan 10 10:00 no-group",
            "no-group",
            Kind::File,
            Some(12),
            stamp(2026, 1, 10, 10, 0, 0),
        );
        check(
            "---------- 1 owner group 9 Jan 10 10:00 no-perm",
            "no-perm",
            Kind::File,
            Some(9),
            stamp(2026, 1, 10, 10, 0, 0),
        );
        check(
            "-rw-r--r-- 1 May 5 12 Jan 10 10:00 odd-owner",
            "odd-owner",
            Kind::File,
            Some(12),
            stamp(2026, 1, 10, 10, 0, 0),
        );
    }

    #[test]
    fn iis() {
        check(
            "12-27-26  10:15PM       <DIR>          My Folder",
            "My Folder",
            Kind::Folder,
            None,
            stamp(2026, 12, 27, 22, 15, 0),
        );
        check(
            "01-02-2025  12:05AM                 1234  lead.txt",
            " lead.txt",
            Kind::File,
            Some(1234),
            stamp(2025, 1, 2, 0, 5, 0),
        );
        check(
            "02-03-99  13:00               7 end ",
            "end ",
            Kind::File,
            Some(7),
            stamp(1999, 2, 3, 13, 0, 0),
        );
    }

    #[test]
    fn noise_is_skipped_and_the_rest_is_not_guessed() {
        for skip in [
            "total 12",
            "drwxr-xr-x 2 a b 4096 Jan 1 10:00 .",
            "drwxr-xr-x 2 a b 4096 Jan 1 10:00 ..",
        ] {
            assert_eq!(list(skip.as_bytes(), now()), Line::Skip, "{skip:?}");
        }
        for bad in [
            "hello",
            "-rw-r--r-- 1 a b 1 一月 10 10:00 x",
            "-rw-r--r-- 1 a b 1 2026-01-10 10:00 x",
            "99-99-26  10:15PM <DIR> x",
            "-rw-r--r-- 1 a b 1 Jan 10 10:00 ",
        ] {
            assert!(
                matches!(list(bad.as_bytes(), now()), Line::Unknown(_)),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn mlsd_facts() {
        let line =
            b"modify=20261226183500;perm=adfrw;size=12;type=file;unique=1U2;UNIX.mode=0644; a b ";
        let Line::Item(i) = mlsd(line) else { panic!() };
        assert_eq!(
            (i.name.as_slice(), i.kind, i.size, i.approximate),
            (&b"a b "[..], Kind::File, Some(12), false)
        );
        assert_eq!(i.modified, stamp(2026, 12, 26, 18, 35, 0));
        let Line::Item(i) = mlsd(b"Type=OS.unix=slink:/x;modify=20260101000000.123; l") else {
            panic!()
        };
        assert_eq!(i.kind, Kind::Link);
        assert_eq!(mlsd(b"type=cdir; /home"), Line::Skip);
        assert_eq!(mlsd(b"type=pdir; .."), Line::Skip);
        for bad in [&b"nofacts"[..], b"size=1; x", b"type=file x", b"type; x"] {
            assert!(matches!(mlsd(bad), Line::Unknown(_)), "{bad:?}");
        }
    }

    #[test]
    fn times_go_back_to_text() {
        for text in ["19700101000000", "20240229235959", "20261231120001"] {
            let seconds = parse_time_val(text.as_bytes()).unwrap();
            assert_eq!(time_val(seconds).as_deref(), Some(text));
        }
    }

    #[test]
    fn calendar() {
        assert_eq!(stamp(1970, 1, 1, 0, 0, 0), Some(0));
        assert_eq!(stamp(2000, 3, 1, 0, 0, 0), Some(951_868_800));
        assert_eq!(year_of(stamp(2027, 1, 1, 0, 0, 0).unwrap() - 1), 2026);
    }
}
