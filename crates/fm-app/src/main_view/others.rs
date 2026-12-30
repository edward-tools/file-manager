//! 「顯示其他選項」：其他程式的右鍵項目。清單由工作行程給，這裡轉成選單的列。
//!
//! 滑到才問；按下去交回同一份選單（`token`）的編號。

use std::collections::HashMap;
use std::sync::Arc;

use fm_core::api::Bitmap;
use fm_core::shell_menu::{MenuFailure, MenuImage, MenuQuery, ShellEntries, ShellItem};
use gpui_kit::*;

use super::menu::{Groups, MenuNav, SubMenu};
use super::{Main, Menu, MenuCommand, MenuRow};
use crate::images::render_image;

/// 轉好的圖：同樣的內容共用。太多就整批重來。
pub(crate) type Pictures = HashMap<(u32, u32, Vec<u8>), Arc<RenderImage>>;
const PICTURES: usize = 512;

/// 畫在列上的東西。
#[derive(Clone, Debug)]
pub struct Art {
    pub icon: Option<Arc<RenderImage>>,
    /// 勾選（`radio` 是圓點）。
    pub checked: bool,
    pub radio: bool,
    /// 外掛自己畫的整列與它的大小。
    pub drawn: Option<(Arc<RenderImage>, f32, f32)>,
}

pub struct Node {
    /// 交回去執行的編號。
    id: u32,
    text: SharedString,
    art: Art,
    pub enabled: bool,
    separator: bool,
    children: Option<Vec<usize>>,
}

pub enum Others {
    Loading,
    Ready {
        token: u64,
        nodes: Vec<Node>,
        top: Vec<usize>,
    },
    /// 可以再試一次。
    Failed(SharedString),
}

/// 第三層以下打開著的一層。
#[derive(Default)]
pub struct Level {
    /// 開它的那一項。
    pub node: usize,
    /// 反白停在哪一列。
    pub cursor: Option<SharedString>,
    /// 用鍵盤打開的。
    pub(crate) keys: bool,
    pub scroll: ScrollHandle,
}

impl MenuNav {
    pub(crate) fn others_item(&self, index: usize) -> Option<&Node> {
        match &self.others {
            Some(Others::Ready { nodes, .. }) => nodes.get(index),
            _ => None,
        }
    }

    pub(crate) fn others_command(&self, index: usize) -> Option<(u64, u32)> {
        match &self.others {
            Some(Others::Ready { token, nodes, .. }) => nodes.get(index).map(|n| (*token, n.id)),
            _ => None,
        }
    }
}

fn failure_text(failure: &MenuFailure) -> SharedString {
    match failure {
        MenuFailure::Timeout => fm_core::t!(app_menu::others::timeout).into(),
        MenuFailure::Crashed => fm_core::t!(app_menu::others::crashed).into(),
        MenuFailure::Changed => fm_core::t!(app_menu::others::changed).into(),
        MenuFailure::Failed(why) => why.clone().into(),
    }
}

fn picture(cache: &mut Pictures, image: MenuImage) -> Option<Arc<RenderImage>> {
    let key = (image.width, image.height, image.bgra);
    if let Some(found) = cache.get(&key) {
        return Some(found.clone());
    }
    let made = render_image(Bitmap {
        width: key.0,
        height: key.1,
        bgra: key.2.clone().into(),
    })?;
    if cache.len() >= PICTURES {
        cache.clear();
    }
    cache.insert(key, made.clone());
    Some(made)
}

fn add(cache: &mut Pictures, nodes: &mut Vec<Node>, item: ShellItem) -> usize {
    let children = item
        .children
        .map(|list| list.into_iter().map(|c| add(cache, nodes, c)).collect());
    let drawn = item.drawn.and_then(|image| {
        let (width, height) = (image.width as f32, image.height as f32);
        picture(cache, image).map(|p| (p, width, height))
    });
    nodes.push(Node {
        id: item.id,
        text: item.text.into(),
        art: Art {
            icon: item.icon.and_then(|i| picture(cache, i)),
            checked: item.checked,
            radio: item.radio,
            drawn,
        },
        enabled: item.enabled,
        separator: item.separator,
        children,
    });
    nodes.len() - 1
}

/// 子選單裡的說明列。
fn note(id: &'static str, text: SharedString) -> MenuRow {
    MenuRow {
        id: id.into(),
        label: text,
        keys: "",
        command: None,
        sub: None,
        enabled: false,
        art: None,
    }
}

impl Main {
    /// 這個選單有沒有「顯示其他選項」。
    pub(crate) fn can_ask_others(&self, menu: &Menu) -> bool {
        self.shell_menu.is_some()
            && !menu.results
            && menu.remote.is_none()
            && (!menu.items.is_empty() || menu.folder.is_some())
    }

    /// 「顯示其他選項」這一層，或它下面某一項的子選單。
    pub(crate) fn others_groups(&self, menu: &Menu, parent: Option<usize>) -> Groups {
        let (nodes, list) = match &menu.nav.others {
            None | Some(Others::Loading) => {
                return vec![vec![note(
                    "others-note",
                    fm_core::t!(app_menu::others::loading).into(),
                )]];
            }
            Some(Others::Failed(why)) => {
                let retry = MenuRow {
                    id: "others-retry".into(),
                    label: fm_core::t!(app_menu::others::retry).into(),
                    keys: "",
                    command: Some(MenuCommand::RetryOthers),
                    sub: None,
                    enabled: true,
                    art: None,
                };
                return vec![vec![note("others-note", why.clone()), retry]];
            }
            Some(Others::Ready { nodes, top, .. }) => {
                let list = match parent {
                    Some(at) => nodes.get(at).and_then(|n| n.children.as_ref()),
                    None => Some(top),
                };
                (nodes, list)
            }
        };
        let mut groups: Groups = vec![Vec::new()];
        for &index in list.into_iter().flatten() {
            let Some(node) = nodes.get(index) else {
                continue;
            };
            if node.separator {
                groups.push(Vec::new());
                continue;
            }
            let row = MenuRow {
                id: format!("other-{index}").into(),
                label: crate::ui::fit_middle(&node.text, 190.).into(),
                keys: "",
                command: node.children.is_none().then_some(MenuCommand::Other(index)),
                sub: node.children.is_some().then_some(SubMenu::Nested(index)),
                enabled: node.enabled,
                art: Some(node.art.clone()),
            };
            if let Some(group) = groups.last_mut() {
                group.push(row);
            }
        }
        groups.retain(|g| !g.is_empty());
        if groups.is_empty() {
            groups.push(vec![note(
                "others-note",
                fm_core::t!(app_menu::others::nothing_more).into(),
            )]);
        }
        groups
    }

    /// 子選單打開時才問。
    pub(crate) fn load_others(&mut self, cx: &mut Context<Self>) {
        let Some(provider) = self.shell_menu.clone() else {
            return;
        };
        let Some(menu) = &mut self.files.menu else {
            return;
        };
        if menu.nav.others.is_some() {
            return;
        }
        menu.nav.others = Some(Others::Loading);
        let receiver = provider.query(MenuQuery {
            folder: menu.folder.clone(),
            items: menu.items.iter().map(|(path, _)| path.clone()).collect(),
            extended: menu.extended,
        });
        menu.nav.others_task = Some(cx.spawn(async move |this, cx| {
            let result = receiver.recv().await.unwrap_or(Err(MenuFailure::Crashed));
            let _ = this.update(cx, |main, cx| main.others_arrived(result, cx));
        }));
    }

    fn others_arrived(
        &mut self,
        result: Result<ShellEntries, MenuFailure>,
        cx: &mut Context<Self>,
    ) {
        let state = match result {
            Ok(entries) => {
                let mut nodes = Vec::new();
                let top = entries
                    .items
                    .into_iter()
                    .map(|item| add(&mut self.shell_images, &mut nodes, item))
                    .collect();
                Others::Ready {
                    token: entries.token,
                    nodes,
                    top,
                }
            }
            Err(failure) => Others::Failed(failure_text(&failure)),
        };
        let Some(menu) = &mut self.files.menu else {
            return;
        };
        menu.nav.others = Some(state);
        let waiting = menu.nav.sub == Some(SubMenu::Others)
            && menu.nav.sub_keys
            && menu.nav.sub_cursor.is_none();
        if waiting {
            self.focus_first_in_submenu();
        }
        cx.notify();
    }

    pub(crate) fn retry_others(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.files.menu else {
            return;
        };
        menu.nav.others = None;
        menu.nav.sub_cursor = None;
        menu.nav.deeper.clear();
        self.load_others(cx);
        cx.notify();
    }

    /// 執行其他程式的一項。做完重新列目前看得到的資料夾。
    pub(crate) fn run_other(&mut self, token: u64, id: u32, cx: &mut Context<Self>) {
        let Some(provider) = self.shell_menu.clone() else {
            return;
        };
        let receiver = provider.invoke(token, id);
        cx.spawn(async move |this, cx| {
            let result = receiver.recv().await.unwrap_or(Err(MenuFailure::Crashed));
            let _ = this.update(cx, |main, cx| {
                if let Err(failure) = result {
                    main.say(
                        fm_core::t!(app_menu::others::not_run(&failure_text(&failure))),
                        cx,
                    );
                }
                let folders: Vec<u64> = main
                    .ws
                    .tab()
                    .visible()
                    .iter()
                    .filter(|p| fm_core::path::folder(&p.location).is_some())
                    .map(|p| p.id)
                    .collect();
                for pane in folders {
                    main.reload(pane, cx);
                }
            });
        })
        .detach();
    }
}
