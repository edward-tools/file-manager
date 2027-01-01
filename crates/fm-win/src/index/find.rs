//! 一次查詢：在清單裡找，替要回傳的那些組 `Entry`。

use std::thread;

use fm_core::search::{Found, Query, Scope};
use fm_index::{Hit, NodeId, Tree};

use super::engine::Shared;
use super::volumes;
use crate::list;
use crate::meta::TypeNames;
use crate::reply::Once;
use crate::walk::os_string;

const MAX_THREADS: usize = 16;

pub(super) fn run(shared: &Shared, types: &TypeNames, query: &Query, reply: &Once<Found>) {
    // 類型說明要問 Shell。
    let _com = crate::com::init_sta();
    shared.wait_loaded();
    if reply.finished() {
        return;
    }
    let trees = shared.read();
    let under = match &query.scope {
        Scope::Everything => None,
        Scope::Under(folders) => Some(
            folders
                .iter()
                .filter_map(|f| volumes::node(&trees, f))
                .collect::<Vec<(usize, NodeId)>>(),
        ),
    };
    let search = fm_index::Search {
        text: &query.text,
        under: under.as_deref(),
        limit: query.limit,
        threads: thread::available_parallelism().map_or(1, |n| n.get().min(MAX_THREADS)),
    };
    let borrowed: Vec<&Tree> = trees.iter().collect();
    let Some((hits, total)) = fm_index::search(&borrowed, &search, &|| reply.finished()) else {
        return;
    };
    let entries = hits
        .iter()
        .filter_map(|&hit| entry(&trees, hit, types))
        .collect();
    reply.send(Ok(Found {
        entries,
        total,
        partial: shared.partial(),
    }));
}

fn entry(trees: &[Tree], hit: Hit, types: &TypeNames) -> Option<fm_core::api::Entry> {
    let tree = &trees[hit.tree];
    let meta = tree.meta(hit.id);
    let parent = tree.parent(hit.id)?;
    let base = std::path::PathBuf::from(os_string(&tree.path(parent)));
    let found = list::Found {
        name: os_string(tree.name(hit.id)),
        attributes: meta.attributes,
        reparse_tag: if meta.link { 0x2000_0000 } else { 0 },
        size: meta.size,
        ticks: meta.modified,
        created: 0,
        id: None,
    };
    list::entry(found, &base, types)
}
