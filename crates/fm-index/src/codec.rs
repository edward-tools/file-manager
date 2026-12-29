//! 快照格式：`FMIDX`、版本、每棵樹（根路徑、項目），最後是 CRC32。
//!
//! 項目照「父先於子、同層照排序」寫，讀回來依序接上就好，不用再排序。

use crate::tree::{Meta, NodeId, ROOT, SKIPPED, Tree};

const MAGIC: &[u8; 5] = b"FMIDX";
const VERSION: u32 = 1;
const CHECK: usize = 4;

const FOLDER: u8 = 1;
const LINK: u8 = 2;

pub fn encode(trees: &[&Tree]) -> Vec<u8> {
    let items: usize = trees.iter().map(|t| t.len()).sum();
    let mut out = Vec::with_capacity(items * 56);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&(trees.len() as u32).to_le_bytes());
    for tree in trees {
        encode_tree(tree, &mut out);
    }
    let check = crc32fast::hash(&out);
    out.extend_from_slice(&check.to_le_bytes());
    out
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn encode_tree(tree: &Tree, out: &mut Vec<u8>) {
    put_bytes(out, tree.root());
    out.extend_from_slice(&(tree.len() as u32).to_le_bytes());
    out.push(u8::from(tree.is_skipped(ROOT)));
    // 廣度優先；`queue` 的位置就是讀回來之後的編號。
    let mut queue = vec![ROOT];
    let mut next = 0;
    while next < queue.len() {
        for &child in tree.children(queue[next]) {
            let meta = tree.meta(child);
            let flags = u8::from(meta.folder) * FOLDER
                + u8::from(meta.link) * LINK
                + u8::from(tree.is_skipped(child)) * SKIPPED;
            out.extend_from_slice(&(next as u32).to_le_bytes());
            out.push(flags);
            out.extend_from_slice(&meta.attributes.to_le_bytes());
            out.extend_from_slice(&meta.size.to_le_bytes());
            out.extend_from_slice(&meta.modified.to_le_bytes());
            put_bytes(out, tree.name(child));
            queue.push(child);
        }
        next += 1;
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(count)?;
        self.0 = tail;
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.array().map(|[b]| b)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let length = u16::from_le_bytes(self.array()?);
        self.take(length as usize)
    }
}

/// 版本不同、檢查碼不符、內容不合理都回 `None`（丟掉重建）。
pub fn decode(data: &[u8]) -> Option<Vec<Tree>> {
    let (body, check) = data.split_at_checked(data.len().checked_sub(CHECK)?)?;
    if crc32fast::hash(body).to_le_bytes() != check {
        return None;
    }
    let mut reader = Reader(body);
    if reader.take(MAGIC.len())? != MAGIC || reader.u32()? != VERSION {
        return None;
    }
    let count = reader.u32()?;
    let trees: Option<Vec<Tree>> = (0..count).map(|_| decode_tree(&mut reader)).collect();
    trees.filter(|_| reader.0.is_empty())
}

fn decode_tree(reader: &mut Reader<'_>) -> Option<Tree> {
    let mut tree = Tree::new(reader.bytes()?);
    let count = reader.u32()?;
    let root_skipped = reader.u8()? != 0;
    tree.set_skipped(ROOT, root_skipped);
    for _ in 0..count {
        let parent: NodeId = reader.u32()?;
        let flags = reader.u8()?;
        let meta = Meta {
            folder: flags & FOLDER != 0,
            link: flags & LINK != 0,
            attributes: reader.u32()?,
            size: reader.u64()?,
            modified: reader.u64()?,
        };
        // 新的樹沒有空位，編號就是寫出時的順序。
        let id = tree.append(parent, reader.bytes()?, meta)?;
        tree.set_skipped(id, flags & SKIPPED != 0);
    }
    Some(tree)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Tree {
        let mut tree = Tree::new(b"C:\\");
        let folder = Meta {
            folder: true,
            ..Meta::default()
        };
        let (b, _) = tree.upsert(ROOT, b"B", folder);
        let (a, _) = tree.upsert(ROOT, "資料".as_bytes(), folder);
        let file = Meta {
            size: 7,
            modified: 9,
            attributes: 32,
            ..Meta::default()
        };
        let (gone, _) = tree.upsert(a, b"gone", file);
        tree.upsert(b, b"x.txt", file);
        tree.upsert(a, b"\xED\xA0\x80.bin", file);
        tree.remove(gone);
        tree.set_skipped(b, true);
        tree
    }

    fn listing(tree: &Tree) -> Vec<(Vec<u8>, Meta, bool)> {
        let mut out = Vec::new();
        let mut stack = vec![ROOT];
        while let Some(id) = stack.pop() {
            for &child in tree.children(id) {
                out.push((tree.path(child), tree.meta(child), tree.is_skipped(child)));
                stack.push(child);
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    #[test]
    fn roundtrip() {
        let tree = sample();
        let empty = Tree::new(b"D:\\");
        let trees = decode(&encode(&[&tree, &empty])).unwrap();
        assert_eq!(trees.len(), 2);
        assert_eq!(listing(&trees[0]), listing(&tree));
        assert_eq!((trees[0].len(), trees[0].skipped()), (tree.len(), 1));
        assert_eq!(trees[1].root(), b"D:\\");
    }

    #[test]
    fn any_damage_is_rejected() {
        let good = encode(&[&sample()]);
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 0x10;
            assert!(decode(&bad).is_none(), "{at}");
            assert!(decode(&good[..at]).is_none(), "{at}");
        }
        // 版本不同但檢查碼正確。
        let mut newer = good[..good.len() - CHECK].to_vec();
        newer[MAGIC.len()] += 1;
        let check = crc32fast::hash(&newer);
        newer.extend_from_slice(&check.to_le_bytes());
        assert!(decode(&newer).is_none());
    }
}
