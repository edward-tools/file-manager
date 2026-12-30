//! 畫面語言：開程式時決定，設定視窗可以隨時換。

use fm_core::i18n::{self, Lang, Language};
use gpui_kit::*;

use super::Main;
use super::files::Dialog;

/// 決定語言要看的東西（開程式時量好一次）。
#[derive(Clone, Copy, Debug, Default)]
pub struct LanguageContext {
    /// 安裝版安裝時選的。
    pub installer: Option<Lang>,
    /// Windows 的顯示語言。
    pub windows: Lang,
    /// `--lang`：只管這次，不存檔。
    pub forced: Option<Lang>,
    /// 第一次開啟要問一次（免安裝版）。
    pub ask: bool,
}

impl Global for LanguageContext {}

impl LanguageContext {
    /// 設定裡是 `chosen` 時實際用哪一個。
    pub fn effective(&self, chosen: Option<Language>) -> Lang {
        self.forced
            .unwrap_or_else(|| i18n::resolve(chosen, self.installer, self.windows))
    }

    /// 設定視窗該亮哪一格：沒選過就是目前實際生效的那一項。
    pub fn shown(&self, chosen: Option<Language>) -> Language {
        let fixed = |lang| match lang {
            Lang::Zh => Language::Zh,
            Lang::En => Language::En,
        };
        match self.forced {
            Some(lang) => fixed(lang),
            None => chosen.unwrap_or_else(|| self.installer.map_or(Language::System, fixed)),
        }
    }
}

pub(crate) fn context(cx: &App) -> LanguageContext {
    cx.try_global::<LanguageContext>()
        .copied()
        .unwrap_or_default()
}

/// 整個程式改用這個語言。
fn apply(lang: Lang) {
    i18n::set(lang);
    follow_components();
}

/// 元件自帶的字（輸入框右鍵選單的複製、貼上等）跟著目前的語言。
pub(crate) fn follow_components() {
    gpui_kit::component::set_locale(match i18n::screen() {
        Lang::Zh => "zh-TW",
        Lang::En => "en",
    });
}

impl Main {
    pub(crate) fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.dialog.is_none() {
            self.show_dialog(Dialog::Settings, window, cx);
        }
    }

    /// 使用者選了語言：存起來、立刻換。
    pub fn choose_language(
        &mut self,
        choice: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut context = context(cx);
        context.forced = None;
        context.ask = false;
        cx.set_global(context);
        if matches!(self.files.dialog, Some(Dialog::AskLanguage)) {
            self.end_dialog(window, cx);
        }
        self.settings.language = Some(choice);
        apply(context.effective(Some(choice)));
        self.relabel(window, cx);
        self.save_soon(cx);
    }

    /// 別的視窗改了語言：跟著換。
    pub(crate) fn follow_language(&mut self, chosen: Option<Language>, cx: &mut Context<Self>) {
        if self.settings.language == chosen {
            return;
        }
        self.settings.language = chosen;
        apply(context(cx).effective(chosen));
        let (window, this) = (self.window, cx.weak_entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |main, cx| main.relabel(window, cx));
            });
        });
    }

    /// 換了語言：畫的時候才取字的不用管；存起來的字在這裡重取。
    fn relabel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 舊語言組好的訊息與選單收掉。
        self.notice = None;
        self.files.menu = None;
        self.update_title(window);
        self.sync_filter_input(window, cx);
        if let Some(servers) = &self.net.backend {
            servers.language_changed();
        }
        if let Some(downloads) = &self.loads.backend {
            downloads.language_changed();
        }
        // 各區自己快取住的字。
        self.relabel_list(window, cx);
        self.relabel_remote(window, cx);
        self.relabel_ai(window, cx);
        self.relabel_tools(window, cx);
        cx.notify();
        cx.refresh_windows();
    }
}
