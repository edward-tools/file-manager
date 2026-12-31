//! 整個計畫用的假想磁碟：在記憶體裡照順序走每一步，看得出每一步之後哪裡有什麼。
//!
//! 只有問到的位置才去看真的磁碟（[`Look`]）；之後的搬走、改名、做出東西都只記在這裡。
//! 資料夾搬走時裡面的跟著走：節點換了上一層，自己不變。

use std::collections::HashMap;
use std::path::{Component, Path};

/// 真的磁碟上某個位置有什麼。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub folder: bool,
    /// 捷徑（符號連結、連接點）：不併進去、也不取代。
    pub link: bool,
}

/// 某個完整路徑現在有什麼；沒有是 `None`。
pub type Look<'a> = &'a dyn Fn(&str) -> Option<Seen>;

/// 現在的真磁碟。只看，不動。
pub fn on_disk(path: &str) -> Option<Seen> {
    let found = std::fs::symlink_metadata(path).ok()?;
    let link = found.file_type().is_symlink();
    #[cfg(windows)]
    let folder = {
        use std::os::windows::fs::MetadataExt;
        found.file_attributes() & 0x10 != 0
    };
    #[cfg(not(windows))]
    let folder = found.is_dir();
    Some(Seen { folder, link })
}

/// 哪一步放的。壓縮是整步一起做出一個檔（`item` 是 `None`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct By {
    pub step: usize,
    pub item: Option<usize>,
}

/// 計畫做出來的東西是哪一步的哪一項；`inner` 是它裡面的哪一個（解壓：放到目的地的位置）。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Mark {
    pub step: usize,
    pub item: usize,
    pub inner: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub name: String,
    pub parent: Option<usize>,
    /// 還不知道的是 `None`（下載的、看不到內容的壓縮檔裡面的）。
    pub folder: Option<bool>,
    pub link: bool,
    /// 真磁碟上的位置：裡面還沒問過的到這裡看。
    pub base: Option<String>,
    pub made: Option<Mark>,
    /// 裡面有什麼還不知道。
    pub guess: bool,
    /// 最後一個把它放到這裡的步驟。
    pub placed: Option<By>,
    /// 最後一個把它拿走的步驟。
    pub taken: Option<By>,
    /// `None`：原本有，被拿走了。
    kids: HashMap<String, Option<usize>>,
}

pub(crate) struct World<'a> {
    look: Look<'a>,
    pub nodes: Vec<Node>,
    roots: HashMap<String, usize>,
}

/// 名稱比對用的寫法。
pub(crate) fn fold(name: &str) -> String {
    name.to_lowercase()
}

/// 路徑比對用的寫法。
pub(crate) fn key(path: &str) -> String {
    path.to_lowercase()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_owned()
}

/// `path` 在 `outer` 裡面（或就是它）時，剩下的那一段。兩個都是 [`key`]。
pub(crate) fn rest<'p>(path: &'p str, outer: &str) -> Option<&'p str> {
    let left = path.strip_prefix(outer)?;
    match left.strip_prefix('\\') {
        Some(left) => Some(left),
        None => left.is_empty().then_some(left),
    }
}

pub(crate) fn join(folder: &str, name: &str) -> String {
    match folder.ends_with(['\\', '/']) {
        true => format!("{folder}{name}"),
        false => format!("{folder}\\{name}"),
    }
}

/// 路徑的最後一段。
pub(crate) fn leaf(path: &str) -> &str {
    let path = path.trim_end_matches(['\\', '/']);
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// 上一層；根目錄沒有。
pub(crate) fn parent(path: &str) -> Option<String> {
    let up = Path::new(path).parent()?;
    Some(up.to_string_lossy().into_owned())
}

/// 根目錄與底下的每一段。
fn split(path: &str) -> (String, Vec<String>) {
    let mut root = String::new();
    let mut parts = Vec::new();
    for part in Path::new(path).components() {
        match part {
            Component::Prefix(prefix) => root.push_str(&prefix.as_os_str().to_string_lossy()),
            Component::RootDir => root.push('\\'),
            other => parts.push(other.as_os_str().to_string_lossy().into_owned()),
        }
    }
    (root, parts)
}

/// 「名稱 (2).副檔名」；資料夾整個名稱後面加，`.tar.gz` 整個當副檔名。太長就縮短主檔名。
pub(crate) fn numbered(name: &str, folder: bool, n: u32) -> String {
    const LONGEST: usize = 255;
    let lower = name.to_ascii_lowercase();
    let at = match folder {
        true => name.len(),
        false if lower.ends_with(".tar.gz") && name.len() > ".tar.gz".len() => {
            name.len() - ".tar.gz".len()
        }
        false => name.rfind('.').filter(|&at| at > 0).unwrap_or(name.len()),
    };
    let (mut stem, mut extension) = name.split_at(at);
    let tail = format!(" ({n})");
    if tail.len() + extension.encode_utf16().count() >= LONGEST {
        (stem, extension) = (name, "");
    }
    let mut left = LONGEST - tail.len() - extension.encode_utf16().count();
    let kept: String = stem
        .chars()
        .take_while(|c| {
            let fits = c.len_utf16() <= left;
            left = left.saturating_sub(c.len_utf16());
            fits
        })
        .collect();
    format!("{kept}{tail}{extension}")
}

impl<'a> World<'a> {
    pub fn new(look: Look<'a>) -> Self {
        Self {
            look,
            nodes: Vec::new(),
            roots: HashMap::new(),
        }
    }

    fn add(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    fn root(&mut self, root: &str) -> usize {
        if let Some(&found) = self.roots.get(&key(root)) {
            return found;
        }
        let node = self.add(Node {
            name: root.to_owned(),
            parent: None,
            folder: Some(true),
            link: false,
            base: Some(root.to_owned()),
            made: None,
            guess: false,
            placed: None,
            taken: None,
            kids: HashMap::new(),
        });
        self.roots.insert(key(root), node);
        node
    }

    /// `at` 裡面現在叫 `name` 的那一個。
    pub fn child(&mut self, at: usize, name: &str) -> Option<usize> {
        let folded = fold(name);
        if let Some(known) = self.nodes[at].kids.get(&folded) {
            return *known;
        }
        let base = join(self.nodes[at].base.as_deref()?, name);
        let seen = (self.look)(&base)?;
        let node = self.add(Node {
            name: name.to_owned(),
            parent: Some(at),
            folder: Some(seen.folder),
            link: seen.link,
            base: Some(base),
            made: None,
            guess: false,
            placed: None,
            taken: None,
            kids: HashMap::new(),
        });
        self.nodes[at].kids.insert(folded, Some(node));
        Some(node)
    }

    /// 內容還不知道的資料夾裡，當作有 `name` 這一個。
    fn presume(&mut self, at: usize, name: &str) -> Option<usize> {
        if let Some(found) = self.child(at, name) {
            return Some(found);
        }
        let node = &self.nodes[at];
        if !node.guess || node.kids.contains_key(&fold(name)) {
            return None;
        }
        let made = node.made.as_ref().map(|mark| Mark {
            step: mark.step,
            item: mark.item,
            inner: match mark.inner.is_empty() {
                true => name.to_owned(),
                false => format!("{}\\{name}", mark.inner),
            },
        });
        Some(self.make(at, name, None, made, None, true))
    }

    /// 從 `at` 往下走 `path`（相對路徑）。
    pub fn descend(&mut self, at: usize, path: &str, presume: bool) -> Option<usize> {
        let mut here = at;
        for part in path.split(['\\', '/']).filter(|p| !p.is_empty()) {
            here = match presume {
                true => self.presume(here, part)?,
                false => self.child(here, part)?,
            };
        }
        Some(here)
    }

    /// 這個完整路徑現在是哪一個。
    pub fn find(&mut self, path: &str) -> Option<usize> {
        let (root, parts) = split(path);
        let mut here = self.root(&root);
        for part in parts {
            here = self.presume(here, &part)?;
        }
        Some(here)
    }

    /// 現在的完整路徑。
    pub fn path(&self, node: usize) -> String {
        let mut names = Vec::new();
        let mut at = Some(node);
        while let Some(here) = at {
            names.push(self.nodes[here].name.as_str());
            at = self.nodes[here].parent;
        }
        let mut path = names.pop().unwrap_or_default().to_owned();
        while let Some(name) = names.pop() {
            path = join(&path, name);
        }
        path
    }

    /// 還在假想磁碟上（沒被丟掉、取代掉，上層也沒有）。
    pub fn there(&self, node: usize) -> bool {
        let mut at = node;
        while let Some(up) = self.nodes[at].parent {
            at = up;
        }
        self.roots.values().any(|&root| root == at)
    }

    /// `node` 就是 `outer`，或在它裡面。
    pub fn inside(&self, node: usize, outer: usize) -> bool {
        let mut at = Some(node);
        while let Some(here) = at {
            if here == outer {
                return true;
            }
            at = self.nodes[here].parent;
        }
        false
    }

    pub fn detach(&mut self, node: usize, by: By) {
        if let Some(up) = self.nodes[node].parent.take() {
            let folded = fold(&self.nodes[node].name);
            self.nodes[up].kids.insert(folded, None);
        }
        self.nodes[node].taken = Some(by);
    }

    pub fn attach(&mut self, node: usize, into: usize, name: &str) {
        self.nodes[node].parent = Some(into);
        self.nodes[node].name = name.to_owned();
        self.nodes[into].kids.insert(fold(name), Some(node));
    }

    pub fn make(
        &mut self,
        into: usize,
        name: &str,
        folder: Option<bool>,
        made: Option<Mark>,
        placed: Option<By>,
        guess: bool,
    ) -> usize {
        let node = self.add(Node {
            name: name.to_owned(),
            parent: Some(into),
            folder,
            link: false,
            base: None,
            made,
            guess,
            placed,
            taken: None,
            kids: HashMap::new(),
        });
        self.nodes[into].kids.insert(fold(name), Some(node));
        node
    }

    /// `into` 裡第一個沒人用的「名稱 (2)」。
    pub fn free_name(&mut self, into: usize, name: &str, folder: bool) -> String {
        let mut n = 2;
        loop {
            let other = numbered(name, folder, n);
            if self.child(into, &other).is_none() {
                return other;
            }
            n += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_before_the_extension() {
        assert_eq!(numbered("a.txt", false, 2), "a (2).txt");
        assert_eq!(numbered("x (2).txt", false, 2), "x (2) (2).txt");
        assert_eq!(numbered("v1.2", true, 3), "v1.2 (3)");
        assert_eq!(numbered(".env", false, 2), ".env (2)");
        assert_eq!(numbered("x.tar.gz", false, 2), "x (2).tar.gz");
        assert_eq!(numbered("x.tar.gz", true, 2), "x.tar.gz (2)");
        let long = numbered(&format!("{}.txt", "長".repeat(251)), false, 10);
        assert_eq!(long.encode_utf16().count(), 255);
        assert!(long.ends_with(" (10).txt"));
    }

    #[test]
    fn a_folder_takes_its_contents_along() {
        let look = |path: &str| {
            let folder = match key(path).as_str() {
                r"d:\w" | r"d:\w\dir" | r"d:\w\into" => true,
                r"d:\w\dir\a.txt" => false,
                _ => return None,
            };
            Some(Seen {
                folder,
                link: false,
            })
        };
        let mut world = World::new(&look);
        let dir = world.find(r"D:\w\dir").unwrap();
        let into = world.find(r"D:\w\into").unwrap();
        let by = By {
            step: 0,
            item: Some(0),
        };
        world.detach(dir, by);
        assert!(!world.there(dir));
        world.attach(dir, into, "dir");
        let file = world.find(r"d:\W\into\DIR\A.txt").unwrap();
        assert_eq!(world.nodes[file].base.as_deref(), Some(r"D:\w\dir\A.txt"));
        assert!(world.inside(file, into));
        assert!(world.find(r"D:\w\dir\a.txt").is_none(), "原處沒有了");
    }

    #[test]
    fn names_under_a_share_are_split_from_the_share() {
        assert_eq!(
            split(r"\\nas\x\a\b"),
            (r"\\nas\x\".to_owned(), vec!["a".to_owned(), "b".to_owned()])
        );
        assert_eq!(leaf(r"D:\a\b"), "b");
        assert_eq!(join(r"D:\", "a"), r"D:\a");
    }
}
