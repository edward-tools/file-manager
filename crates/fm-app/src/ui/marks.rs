//! 名稱旁的安全小標：看起來像別的東西、名稱藏了左右反轉字元。只提示。

use fm_core::risky::{self, Disguise};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;

use crate::theme::{Palette, SMALL};

/// 一個名稱要標什麼。只看名稱，每畫一列算一次。
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct NameMarks {
    disguise: Option<Disguise>,
    hidden: bool,
}

impl NameMarks {
    /// 資料夾不判斷「看起來像別的」，但反轉字元一樣要標。
    pub(crate) fn of(name: &str, folder: bool) -> Self {
        Self {
            disguise: (!folder).then(|| risky::disguise(name)).flatten(),
            hidden: risky::has_bidi_control(name),
        }
    }

    /// 預覽標題只標藏了字元。
    pub(crate) fn hidden_only() -> Self {
        Self {
            disguise: None,
            hidden: true,
        }
    }

    pub(crate) fn any(self) -> bool {
        self.disguise.is_some() || self.hidden
    }

    /// （id 的字尾、小標上的字、停上去的說明、是不是要用琥珀色）
    fn list(self) -> impl Iterator<Item = (&'static str, &'static str, &'static str, bool)> {
        let disguise = self.disguise.map(|found| match found {
            Disguise::Program => (
                "program",
                fm_core::t!(app_list::marks::program),
                fm_core::t!(app_list::marks::program_tip),
                true,
            ),
            Disguise::Shortcut => (
                "shortcut",
                fm_core::t!(app_list::marks::shortcut),
                fm_core::t!(app_list::marks::shortcut_tip),
                false,
            ),
        });
        let hidden = self.hidden.then(|| {
            (
                "hidden",
                fm_core::t!(app_list::marks::hidden),
                fm_core::t!(app_list::marks::hidden_tip),
                true,
            )
        });
        disguise.into_iter().chain(hidden)
    }

    /// 小標（含前面的間隔）大約佔多寬，量欄寬用。
    pub(crate) fn width(self) -> f32 {
        self.list()
            .map(|(_, label, ..)| {
                let units: usize = label
                    .chars()
                    .map(|c| if c.is_ascii() { 1 } else { 2 })
                    .sum();
                units as f32 * SMALL / 2. + 18.
            })
            .sum()
    }

    /// 小標本身；`at` 分辨是哪一列。不會縮小，讓名稱去省略。
    pub(crate) fn tags(self, at: &str, colors: Palette) -> Vec<AnyElement> {
        self.list()
            .map(|(kind, label, tip, amber)| {
                let tint = if amber { colors.warning } else { colors.muted };
                div()
                    .id(SharedString::from(format!("mark-{kind}-{at}")))
                    .flex_shrink_0()
                    .px(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(tint)
                    .text_size(px(SMALL))
                    .text_color(tint)
                    .whitespace_nowrap()
                    .child(label)
                    .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                    .test_support()
                    .into_any_element()
            })
            .collect()
    }
}

/// 畫面上的名稱：左右反轉字元換成看得見的代號。
pub(crate) fn shown_name(name: &str) -> SharedString {
    risky::reveal_bidi(name).into_owned().into()
}
