//! 顏色、字型、圓角與間距。深淺色各一組；元件不寫死顏色。

use fm_core::pane::ViewMode;
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::*;

pub const UI_FONT: &str = "Microsoft JhengHei UI";
pub const MONO_FONT: &str = "Consolas";

/// 詳細檢視的列高。
pub const ROW_HEIGHT: f32 = 34.;
/// 精簡檢視的列高。
pub const COMPACT_ROW_HEIGHT: f32 = 24.;

/// 清單一列多高（縮圖檢視不用這個）。
pub fn row_height(view: ViewMode) -> f32 {
    match view {
        ViewMode::Compact | ViewMode::List => COMPACT_ROW_HEIGHT,
        ViewMode::Details | ViewMode::Thumbnails => ROW_HEIGHT,
    }
}
pub const TEXT: f32 = 13.;
pub const SMALL: f32 = 12.;

/// 圓角。
pub const CARD_RADIUS: f32 = 10.;
pub const ITEM_RADIUS: f32 = 8.;
pub const ROW_RADIUS: f32 = 7.;
pub const MENU_RADIUS: f32 = 12.;
pub const DIALOG_RADIUS: f32 = 12.;

/// 內容卡片跟視窗邊留的距離。
pub const CARD_GAP: f32 = 10.;
pub const TITLE_HEIGHT: f32 = 44.;
pub const TOOLBAR_HEIGHT: f32 = 50.;
pub const STATUS_HEIGHT: f32 = 34.;
/// 清單選取列左右留的距離。
pub const ROW_INSET: f32 = 8.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

/// 會決定底色能不能半透明的系統狀態。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    /// Windows 的「透明效果」開著。
    pub transparency: bool,
    pub high_contrast: bool,
    /// Windows 組建編號；Mica 要 22621 以上。
    pub build: u32,
}

impl Effects {
    pub const MICA_BUILD: u32 = 22621;

    pub fn allows_mica(self) -> bool {
        self.transparency && !self.high_contrast && self.build >= Self::MICA_BUILD
    }
}

#[derive(Clone, Copy, Default)]
struct Look {
    effects: Effects,
    /// 視窗底現在是不是半透明的 Mica。
    mica: bool,
}

impl Global for Look {}

fn look(cx: &App) -> Look {
    cx.try_global::<Look>().copied().unwrap_or_default()
}

/// 系統的透明效果、高對比改了。沒有呼叫過（例如測試）就一直用不透明的底色。
pub fn set_effects(effects: Effects, cx: &mut App) {
    let mut now = look(cx);
    now.effects = effects;
    cx.set_global(now);
}

pub fn apply(choice: ThemeChoice, window: &mut Window, cx: &mut App) {
    match choice {
        ThemeChoice::System => Theme::sync_system_appearance(Some(window), cx),
        ThemeChoice::Light => {
            Theme::change(gpui_kit::component::ThemeMode::Light, Some(window), cx)
        }
        ThemeChoice::Dark => Theme::change(gpui_kit::component::ThemeMode::Dark, Some(window), cx),
    }
    let dark = cx.theme().mode.is_dark();
    let system_dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let mut now = look(cx);
    // Mica 的深淺跟著系統走；程式指定了另一邊就用不透明底，字才不會糊在灰底上。
    now.mica = now.effects.allows_mica() && dark == system_dark;
    cx.set_global(now);
    let colors = palette(cx);
    Theme::update(cx, |theme| {
        theme.font_family = UI_FONT.into();
        theme.font_size = px(TEXT + 1.);
        theme.radius = px(ITEM_RADIUS);
        // 元件自己畫的東西（打字框、提示、捲軸）跟著同一組顏色。
        theme.colors.background = colors.card_solid;
        theme.colors.foreground = colors.text;
        theme.colors.muted_foreground = colors.muted;
        theme.colors.border = colors.border;
        theme.colors.input = colors.border;
        theme.colors.popover = colors.menu;
        theme.colors.popover_foreground = colors.text;
        theme.colors.ring = colors.accent;
        theme.colors.caret = colors.text;
        theme.colors.selection = colors.accent.opacity(0.3);
        theme.colors.scrollbar = transparent_black();
        theme.colors.scrollbar_thumb = colors.muted.opacity(0.35);
        theme.colors.scrollbar_thumb_hover = colors.muted.opacity(0.6);
    });
    backdrop(window, cx);
}

/// 視窗底：Mica 時讓系統的底透出來，否則塗不透明的顏色。視窗開好之後要再叫一次。
pub fn backdrop(window: &mut Window, cx: &mut App) {
    let now = look(cx);
    window.set_background_appearance(if now.mica {
        WindowBackgroundAppearance::MicaBackdrop
    } else {
        WindowBackgroundAppearance::Opaque
    });
    // 根元件預設塗滿卡片色；Mica 時拿掉，底色只由主畫面塗一層半透明的。
    let clear = now.mica.then(|| transparent_black().into());
    if let Some(Some(root)) = window.root::<gpui_kit::base::Root>() {
        root.update(cx, |root, cx| {
            root.style().background = clear;
            cx.notify();
        });
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    /// 內容卡片（不透明版本）：清單、預覽的底。
    pub list: Hsla,
    /// 卡片裡稍微深一點的區塊：表頭、程式碼、浮在內容上的小牌子。
    pub chrome: Hsla,
    pub chrome_strong: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub selected: Hsla,
    /// 非作用欄的選取。
    pub selected_idle: Hsla,
    pub folder: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
    /// 視窗底（標題列、側欄直接放在上面）。Mica 時是半透明的。
    pub window: Hsla,
    /// 內容卡片實際塗的顏色。Mica 時略透。
    pub card: Hsla,
    pub card_solid: Hsla,
    /// 作用中的分頁、側欄項目。
    pub pill: Hsla,
    /// 網址列、搜尋框這類凹下去的欄位。
    pub field: Hsla,
    pub menu: Hsla,
    /// 磁碟快滿了。
    pub full: Hsla,
    /// 停用的圖示鈕與選單項目：不透明，比次要文字淡、但看得清楚。
    pub disabled: Hsla,
    /// 按鈕、切換鈕、網址列與搜尋框的外框；只有高對比看得到。
    pub outline: Hsla,
    /// 按下中（作用中）的外框；只有高對比看得到。
    pub outline_on: Hsla,
    pub high_contrast: bool,
}

fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

fn hex_a(value: u32, alpha: f32) -> Hsla {
    hex(value).opacity(alpha)
}

pub fn palette(cx: &App) -> Palette {
    let now = look(cx);
    let mut colors = colors_for(cx.theme().mode.is_dark(), now.mica);
    if now.effects.high_contrast {
        colors = contrasted(colors);
    }
    colors
}

/// Windows 開著高對比：次要文字用正文色，框線加深。
fn contrasted(mut colors: Palette) -> Palette {
    colors.muted = colors.text;
    colors.border = colors.text.opacity(0.45);
    colors.outline = colors.text.opacity(0.6);
    colors.outline_on = colors.accent;
    colors.high_contrast = true;
    colors
}

fn colors_for(dark: bool, mica: bool) -> Palette {
    if dark {
        let card = hex(0x171a22);
        Palette {
            list: card,
            chrome: hex(0x1f232d),
            chrome_strong: hex(0x1c2029),
            border: hex_a(0xffffff, 0.085),
            text: hex(0xe8ecf3),
            muted: hex(0xa4aec0),
            accent: hex(0x6aa7ff),
            accent_text: hex(0x0b1220),
            hover: hex_a(0xffffff, 0.055),
            pressed: hex_a(0xffffff, 0.10),
            selected: hex(0x213f6d),
            selected_idle: hex(0x2c313c),
            folder: hex(0xffca4a),
            danger: hex(0xf07178),
            warning: hex(0xe3b341),
            window: if mica {
                hex_a(0x1c2029, 0.55)
            } else {
                hex(0x1b1f2a)
            },
            card: if mica { card.opacity(0.88) } else { card },
            card_solid: card,
            pill: hex_a(0xffffff, 0.10),
            field: hex_a(0xffffff, 0.055),
            menu: hex(0x252933),
            full: hex(0xe8843a),
            disabled: hex(0x848d9f),
            outline: transparent_black(),
            outline_on: transparent_black(),
            high_contrast: false,
        }
    } else {
        let card = hex(0xfdfeff);
        Palette {
            list: card,
            chrome: hex(0xf3f6fa),
            chrome_strong: hex(0xe9eef8),
            border: hex_a(0x14233c, 0.10),
            text: hex(0x1b2430),
            muted: hex(0x56627a),
            accent: hex(0x1f66d8),
            accent_text: hex(0xffffff),
            hover: hex_a(0x142850, 0.055),
            pressed: hex_a(0x142850, 0.11),
            selected: hex(0xdbe9ff),
            selected_idle: hex(0xe8ebf1),
            folder: hex(0xe89c1c),
            danger: hex(0xb42a32),
            warning: hex(0x8a5a00),
            window: if mica {
                hex_a(0xeef3fb, 0.55)
            } else {
                hex(0xe6eefa)
            },
            card: if mica { card.opacity(0.90) } else { card },
            card_solid: card,
            pill: hex_a(0xffffff, 0.95),
            field: hex_a(0x142850, 0.05),
            menu: hex(0xfcfdff),
            full: hex(0xd9691c),
            disabled: hex(0x767f92),
            outline: transparent_black(),
            outline_on: transparent_black(),
            high_contrast: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Effects, colors_for, contrasted};
    use gpui_kit::{Hsla, Rgba, rgb};

    /// 把半透明色疊在不透明色上。
    fn over(top: Hsla, under: Rgba) -> Rgba {
        let top: Rgba = top.into();
        let mix = |a: f32, b: f32| a * top.a + b * (1. - top.a);
        Rgba {
            r: mix(top.r, under.r),
            g: mix(top.g, under.g),
            b: mix(top.b, under.b),
            a: 1.,
        }
    }

    fn luminance(color: Rgba) -> f32 {
        let linear = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// 內文與次要文字對背景（含選取列、色塊上）4.5:1 以上。
    #[test]
    fn text_is_readable_on_every_surface() {
        for dark in [false, true] {
            for mica in [false, true] {
                let c = colors_for(dark, mica);
                // Mica 底下是系統的淺灰或深灰（加一點桌布色）。
                let system = rgb(if dark { 0x202020 } else { 0xf3f3f3 });
                let window = over(c.window, system);
                let card = over(c.card, window);
                let menu = over(c.menu, card);
                let surfaces = [
                    ("window", window),
                    ("card", card),
                    ("menu", menu),
                    ("chrome", over(c.chrome, card)),
                    ("selected", over(c.selected, card)),
                    ("selected_idle", over(c.selected_idle, card)),
                    ("hover", over(c.hover, card)),
                    ("field", over(c.field, card)),
                    ("window hover", over(c.hover, window)),
                    ("pill", over(c.pill, window)),
                    ("menu selected", over(c.selected, menu)),
                ];
                for (name, under) in surfaces {
                    for (what, color) in [("text", c.text), ("muted", c.muted)] {
                        let ratio = contrast(over(color, under), under);
                        assert!(
                            ratio >= 4.5,
                            "dark={dark} mica={mica} {what} on {name}: {ratio:.2}"
                        );
                    }
                }
                let on_accent = contrast(c.accent_text.into(), c.accent.into());
                assert!(on_accent >= 4.5, "dark={dark} accent_text: {on_accent:.2}");
            }
        }
    }

    /// 停用項：對底色 3:1 以上，而且跟能按的正文、次要文字分得出來。
    #[test]
    fn disabled_items_are_readable_and_still_look_disabled() {
        for dark in [false, true] {
            for high in [false, true] {
                let mut c = colors_for(dark, false);
                if high {
                    c = contrasted(c);
                }
                let window: Rgba = c.window.into();
                let card = over(c.card, window);
                let menu = over(c.menu, card);
                let surfaces = [
                    ("window", window),
                    ("card", card),
                    ("menu", menu),
                    ("menu selected", over(c.selected, menu)),
                    ("disabled primary", over(c.accent.opacity(0.16), menu)),
                ];
                for (name, under) in surfaces {
                    let ratio = contrast(over(c.disabled, under), under);
                    assert!(ratio >= 3., "dark={dark} high={high} on {name}: {ratio:.2}");
                }
                let shown = over(c.disabled, menu);
                let from_text = contrast(shown, over(c.text, menu));
                assert!(from_text >= 2., "dark={dark} high={high}: {from_text:.2}");
                if !high {
                    let from_muted = contrast(shown, over(c.muted, menu));
                    assert!(from_muted >= 1.3, "dark={dark}: {from_muted:.2}");
                }
            }
        }
    }

    /// 高對比：按鈕與輸入框的外框看得到，作用中的另一個顏色；一般外觀不畫框。
    #[test]
    fn high_contrast_draws_outlines_and_normal_looks_do_not() {
        for dark in [false, true] {
            let normal = colors_for(dark, false);
            assert_eq!((normal.outline.a, normal.outline_on.a), (0., 0.));
            assert!(!normal.high_contrast);
            let c = contrasted(normal);
            assert!(c.high_contrast);
            let window: Rgba = c.window.into();
            let card = over(c.card, window);
            for (name, under) in [
                ("window", window),
                ("card", card),
                ("field", over(c.field, card)),
                ("selected", over(c.selected, card)),
            ] {
                for (what, color) in [("outline", c.outline), ("outline_on", c.outline_on)] {
                    let ratio = contrast(over(color, under), under);
                    assert!(ratio >= 3., "dark={dark} {what} on {name}: {ratio:.2}");
                }
            }
            assert_ne!(c.outline, c.outline_on);
        }
    }

    #[test]
    fn mica_needs_windows_11_transparency_and_normal_contrast() {
        let ok = Effects {
            transparency: true,
            high_contrast: false,
            build: Effects::MICA_BUILD,
        };
        assert!(ok.allows_mica());
        for not in [
            Effects {
                transparency: false,
                ..ok
            },
            Effects {
                high_contrast: true,
                ..ok
            },
            Effects { build: 19045, ..ok },
        ] {
            assert!(!not.allows_mica(), "{not:?}");
        }
    }
}
