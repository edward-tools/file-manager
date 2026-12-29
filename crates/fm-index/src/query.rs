//! 查詢與排序。全部在記憶體裡掃一遍，分給多條執行緒。

use std::thread;

use memchr::memmem::Finder;

use crate::tree::{NodeId, ROOT, Tree, fold, fold_into};

/// 每看這麼多項目問一次「還要不要」。
const CHECK_EVERY: usize = 16 * 1024;
/// 項目少的時候不值得開執行緒。
const PER_THREAD: usize = 50_000;

/// 一次查詢的條件。
pub struct Search<'a> {
    pub text: &'a str,
    /// `None` 是全部；`Some` 只找這些（第幾棵樹、哪個資料夾）底下的，空的就什麼都沒有。
    pub under: Option<&'a [(usize, NodeId)]>,
    pub limit: usize,
    pub threads: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub tree: usize,
    pub id: NodeId,
}

/// 小的排前面：等級、檔名長度、新的先。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    rank: u8,
    length: u16,
    age: u64,
    tree: u32,
    id: NodeId,
}

enum Term {
    /// 檔名包含。
    Word(Finder<'static>),
    /// 萬用字元比對整個檔名。
    Pattern(Vec<u8>),
    /// 完整路徑包含。
    PathWord(Finder<'static>),
    PathPattern(Vec<u8>),
}

const EXACT: u8 = 0;
const PREFIX: u8 = 1;
const WORD_START: u8 = 2;
const INSIDE: u8 = 3;

impl Term {
    fn parse(word: &str) -> Term {
        let folded = fold(word.replace('/', "\\").as_bytes()).into_owned();
        let path = folded.contains(&b'\\');
        let pattern = folded.iter().any(|&c| c == b'*' || c == b'?');
        match (path, pattern) {
            (false, false) => Term::Word(Finder::new(&folded).into_owned()),
            (false, true) => Term::Pattern(folded),
            (true, false) => Term::PathWord(Finder::new(&folded).into_owned()),
            // 路徑樣式從哪一段開始都算，結尾要對齊。
            (true, true) => Term::PathPattern([&b"*"[..], &folded].concat()),
        }
    }

    fn needs_path(&self) -> bool {
        matches!(self, Term::PathWord(_) | Term::PathPattern(_))
    }

    /// 符合就回等級。
    fn rank(&self, name: &[u8], path: &[u8]) -> Option<u8> {
        match self {
            Term::Word(finder) => word_rank(finder, name),
            Term::Pattern(pattern) => glob(pattern, name).then_some(INSIDE),
            Term::PathWord(finder) => finder.find(path).map(|_| INSIDE),
            Term::PathPattern(pattern) => glob(pattern, path).then_some(INSIDE),
        }
    }
}

fn word_rank(finder: &Finder<'_>, name: &[u8]) -> Option<u8> {
    let first = finder.find(name)?;
    if first == 0 {
        let whole = finder.needle().len() == name.len();
        return Some(if whole { EXACT } else { PREFIX });
    }
    let starts = finder.find_iter(name).any(|at| starts_word(name, at));
    Some(if starts { WORD_START } else { INSIDE })
}

/// 前一個字不是字母數字，或從英數換到中文之類的地方。
fn starts_word(name: &[u8], at: usize) -> bool {
    let before = name[at - 1];
    let here = name[at];
    if before.is_ascii() {
        !before.is_ascii_alphanumeric() || !here.is_ascii()
    } else {
        false
    }
}

/// `*` 任意長度、`?` 一個字，比對整段。
fn glob(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(b'?') => {
                p += 1;
                t += char_length(text, t);
            }
            Some(&c) if c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => {
                let Some((at, from)) = star else {
                    return false;
                };
                let next = from + char_length(text, from);
                star = Some((at, next));
                (p, t) = (at + 1, next);
            }
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

fn char_length(text: &[u8], at: usize) -> usize {
    let continuation = text[at + 1..].iter().take_while(|&&c| c & 0xC0 == 0x80);
    1 + continuation.count()
}

fn chars(name: &[u8]) -> u16 {
    let count = name.iter().filter(|&&c| c & 0xC0 != 0x80).count();
    count.min(u16::MAX as usize) as u16
}

struct Scan<'a> {
    trees: &'a [&'a Tree],
    terms: &'a [Term],
    under: Option<&'a [(usize, NodeId)]>,
}

impl Scan<'_> {
    /// `name`、`path` 是重複使用的緩衝區，裝小寫的檔名與完整路徑。
    fn key(&self, tree: usize, id: NodeId, name: &mut Vec<u8>, path: &mut Vec<u8>) -> Option<Key> {
        let source = self.trees[tree];
        if !source.alive(id) {
            return None;
        }
        name.clear();
        fold_into(name, source.name(id));
        let mut rank = INSIDE;
        // 先比只看檔名的詞，大部分項目在這裡就出局，不用組路徑。
        for term in self.terms.iter().filter(|t| !t.needs_path()) {
            rank = rank.min(term.rank(name, b"")?);
        }
        if self.terms.iter().any(Term::needs_path) {
            path.clear();
            fold_into(path, &source.path(id));
            for term in self.terms.iter().filter(|t| t.needs_path()) {
                term.rank(name, path)?;
            }
        }
        if let Some(under) = self.under
            && !under
                .iter()
                .any(|&(t, folder)| t == tree && source.is_under(id, folder))
        {
            return None;
        }
        Some(Key {
            rank,
            length: chars(source.name(id)),
            age: !source.nodes[id as usize].modified,
            tree: tree as u32,
            id,
        })
    }

    /// 第 `part` 份（共 `parts` 份）。回 `None` 表示取消了。
    fn run(&self, part: usize, parts: usize, cancelled: &dyn Fn() -> bool) -> Option<Vec<Key>> {
        let mut found = Vec::new();
        let (mut name, mut path) = (Vec::new(), Vec::new());
        for (tree, source) in self.trees.iter().enumerate() {
            let total = source.nodes.len();
            let (from, to) = (total * part / parts, total * (part + 1) / parts);
            for id in from.max(ROOT as usize + 1)..to {
                if id % CHECK_EVERY == 0 && cancelled() {
                    return None;
                }
                found.extend(self.key(tree, id as NodeId, &mut name, &mut path));
            }
        }
        Some(found)
    }
}

/// 回傳排好的前 `limit` 筆與符合總數；中途取消回 `None`。
pub fn search(
    trees: &[&Tree],
    query: &Search<'_>,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Option<(Vec<Hit>, usize)> {
    let terms: Vec<Term> = query.text.split_whitespace().map(Term::parse).collect();
    if terms.is_empty() || query.under.is_some_and(<[_]>::is_empty) {
        return Some((Vec::new(), 0));
    }
    let scan = Scan {
        trees,
        terms: &terms,
        under: query.under,
    };
    let items: usize = trees.iter().map(|t| t.nodes.len()).sum();
    let parts = query.threads.min(items / PER_THREAD).max(1);
    let results: Vec<Option<Vec<Key>>> = thread::scope(|scope| {
        let others: Vec<_> = (1..parts)
            .map(|part| {
                let scan = &scan;
                scope.spawn(move || scan.run(part, parts, &cancelled))
            })
            .collect();
        let mut results = vec![scan.run(0, parts, &cancelled)];
        // 執行緒只會回傳值，不會 panic；萬一 panic 就當取消。
        results.extend(others.into_iter().map(|t| t.join().ok().flatten()));
        results
    });
    let mut all = Vec::new();
    for result in results {
        all.append(&mut result?);
    }
    let total = all.len();
    if total > query.limit {
        all.select_nth_unstable(query.limit);
        all.truncate(query.limit);
    }
    all.sort_unstable();
    let hits = all
        .iter()
        .map(|k| Hit {
            tree: k.tree as usize,
            id: k.id,
        })
        .collect();
    Some((hits, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Meta;

    fn tree(paths: &[&str]) -> Tree {
        let mut tree = Tree::new(b"C:\\");
        for (age, path) in paths.iter().enumerate() {
            let mut at = ROOT;
            let mut parts = path.split('\\').peekable();
            while let Some(part) = parts.next() {
                let meta = Meta {
                    folder: parts.peek().is_some(),
                    modified: age as u64,
                    ..Meta::default()
                };
                at = match tree.child(at, part.as_bytes()) {
                    Some(id) => id,
                    None => tree.upsert(at, part.as_bytes(), meta).0,
                };
            }
        }
        tree
    }

    fn find(tree: &Tree, text: &str, under: Option<&[(usize, NodeId)]>) -> Vec<String> {
        let query = Search {
            text,
            under,
            limit: 100,
            threads: 4,
        };
        let (hits, total) = search(&[tree], &query, &|| false).unwrap();
        assert_eq!(total, hits.len());
        hits.iter()
            .map(|h| String::from_utf8_lossy(tree.name(h.id)).into_owned())
            .collect()
    }

    #[test]
    fn ranks_exact_prefix_word_inside_then_short_then_new() {
        let tree = tree(&[
            "xxreport",
            "my report",
            "report-2024",
            "report",
            "report-1",
            "report-2",
        ]);
        assert_eq!(
            find(&tree, "REPORT", None),
            [
                "report",
                "report-2",
                "report-1",
                "report-2024",
                "my report",
                "xxreport"
            ]
        );
    }

    #[test]
    fn every_word_must_match_and_case_is_ignored() {
        let tree = tree(&["年度報告 Final.PDF", "年度.pdf", "報告.txt", "Éte.doc"]);
        assert_eq!(find(&tree, "報告 final", None), ["年度報告 Final.PDF"]);
        assert_eq!(
            find(&tree, "*.pdf", None),
            ["年度.pdf", "年度報告 Final.PDF"]
        );
        assert_eq!(find(&tree, "??.pdf", None), ["年度.pdf"]);
        assert_eq!(find(&tree, "éTE", None), ["Éte.doc"]);
        assert!(find(&tree, "  ", None).is_empty());
        assert!(find(&tree, "nothing", None).is_empty());
    }

    #[test]
    fn backslash_words_look_at_the_full_path() {
        let tree = tree(&["Users\\me\\Docs\\a.txt", "Other\\a.txt"]);
        assert_eq!(find(&tree, "docs\\a", None), ["a.txt"]);
        assert_eq!(find(&tree, "c:\\other", None), ["Other", "a.txt"]);
        assert_eq!(find(&tree, "users/me a.txt", None), ["a.txt"]);
        assert_eq!(find(&tree, "c:\\*\\docs\\*.txt", None), ["a.txt"]);
        assert_eq!(find(&tree, "docs\\*.txt", None), ["a.txt"]);
    }

    #[test]
    fn scope_means_inside_the_folder_and_empty_means_nothing() {
        let tree = tree(&["A\\x.txt", "A\\B\\x.txt", "AB\\x.txt"]);
        let a = tree.resolve(b"A").unwrap();
        assert_eq!(find(&tree, "x", Some(&[(0, a)])).len(), 2);
        assert_eq!(find(&tree, "x", Some(&[])).len(), 0);
        assert_eq!(find(&tree, "x", None).len(), 3);
        // 資料夾自己不算「底下的」。
        assert!(find(&tree, "a", Some(&[(0, a)])).is_empty());
    }

    #[test]
    fn limit_keeps_the_best_and_counts_all_across_threads() {
        let mut tree = Tree::new(b"C:\\");
        for i in 0..(PER_THREAD * 3) {
            tree.append(ROOT, format!("file-{i:07}").as_bytes(), Meta::default());
        }
        tree.append(ROOT, b"file", Meta::default());
        let query = Search {
            text: "file",
            under: None,
            limit: 10,
            threads: 8,
        };
        let (hits, total) = search(&[&tree], &query, &|| false).unwrap();
        assert_eq!((hits.len(), total), (10, PER_THREAD * 3 + 1));
        assert_eq!(tree.name(hits[0].id), b"file");
        assert!(search(&[&tree], &query, &|| true).is_none());
    }

    #[test]
    fn glob_cases() {
        assert!(glob(b"a*b*c", b"axxbyyc"));
        assert!(!glob(b"a*b", b"acx"));
        assert!(glob(b"*", b""));
        assert!(glob("?文".as_bytes(), "中文".as_bytes()));
        assert!(!glob(b"?", b""));
    }
}
