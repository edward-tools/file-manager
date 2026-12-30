//! 遠端連線的畫面：側欄那一區、各個視窗、傳輸清單。

use std::ops::Range;

use fm_core::ai_job::JobStatus;
use fm_core::format::size_text;
use fm_core::net::{Login, NameEncoding, Protocol, Question, TlsVersion, WorkProgress};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::activity::{band, row};
use super::chrome::side_label;
use super::dialogs::{check, field, note, segments};
use super::overlay::{ConflictAt, button, buttons, card, conflict_row};
use super::{icon, icon_button, line, progress_bar, side_header, side_row, text_button};
use crate::main_view::ai_jobs::PREFIX;
use crate::main_view::ai_net::{AiConfirm, AiTransfer};
use crate::main_view::drag::zone;
use crate::main_view::net::remote_site;
use crate::main_view::net_forms::{self, AskForm, SiteForm};
use crate::main_view::net_work::{Fetch, NameForm, NetDialog, Stage, Transfer};
use crate::main_view::tree::SideRow;
use crate::main_view::{Dialog, DisconnectAsk, Main, Side, local_time_text};
use crate::theme::{self, Palette, SMALL};

/// 名稱清單最多先列幾個。
const SHOWN: usize = 6;

fn scrolling(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .min_h_0()
        .max_h(px(360.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(8.))
}

/// 引擎的說明裡帶的新指紋（視窗已經用自己的話講了原因，只留這個）。
fn fingerprint_in(message: &str) -> Option<String> {
    let from = &message[message.find("SHA256:")?..];
    let end = from
        .find(|c: char| !(c.is_ascii_alphanumeric() || "+/=:".contains(c)))
        .unwrap_or(from.len());
    Some(from[..end].to_owned())
}

/// 一段會換行的字。
fn text(content: impl Into<SharedString>) -> Div {
    div().flex_shrink_0().child(content.into())
}

/// 標籤加一段字（指紋、主機名稱）。
fn fact(label: &'static str, value: impl Into<SharedString>, colors: Palette) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .gap(px(8.))
        .child(
            div()
                .w(px(72.))
                .flex_shrink_0()
                .text_color(colors.muted)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(broken(&value.into())))
}

fn option(id: &'static str, label: &'static str, picked: bool, colors: Palette) -> Stateful<Div> {
    text_button(id, label, picked, colors)
        .h(px(24.))
        .px(px(10.))
}

fn labelled(label: &'static str) -> Div {
    segments()
        .flex_wrap()
        .child(div().w(px(88.)).flex_shrink_0().child(label))
}

fn date(seconds: i64) -> String {
    local_time_text(fm_core::site::time(seconds))
        .split(' ')
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn remaining(progress: &WorkProgress) -> Option<String> {
    let left = progress.bytes_total.checked_sub(progress.bytes_done)?;
    let seconds = left.checked_div(progress.bytes_per_second)?;
    (progress.bytes_total > 0).then(|| match seconds {
        0..60 => format!("剩 {} 秒", seconds.max(1)),
        60..3600 => format!("剩 {} 分 {} 秒", seconds / 60, seconds % 60),
        _ => format!("剩 {} 小時 {} 分", seconds / 3600, seconds % 3600 / 60),
    })
}

/// 一件遠端工作現在的狀況。
pub fn transfer_status(job: &Transfer) -> String {
    status_text(job.cancelling, job.stage == Stage::Running, &job.progress)
}

fn status_text(cancelling: bool, running: bool, p: &WorkProgress) -> String {
    if cancelling {
        return "正在停止…".into();
    }
    if !running {
        return "正在檢查".into();
    }
    if let Some(note) = &p.note {
        return note.clone();
    }
    let mut parts = Vec::new();
    if p.bytes_total > 0 {
        parts.push(format!(
            "{}／{}",
            size_text(p.bytes_done),
            size_text(p.bytes_total)
        ));
    } else if p.bytes_done > 0 {
        parts.push(size_text(p.bytes_done));
    }
    if p.items_total > 1 {
        parts.push(format!("第 {}／{} 個", p.items_done, p.items_total));
    }
    if p.bytes_per_second > 0 {
        parts.push(format!("{}/秒", size_text(p.bytes_per_second)));
    }
    parts.extend(remaining(p));
    if parts.is_empty() {
        "進行中".into()
    } else {
        parts.join("　")
    }
}

impl Main {
    /// 側欄的「遠端連線」。沒有這個服務時整區不出現。
    pub(super) fn site_rows(
        &self,
        room: f32,
        colors: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<(Option<SideRow>, Stateful<Div>)> {
        if !self.can_connect() {
            return Vec::new();
        }
        let current = remote_site(&self.ws.pane().location).map(str::to_owned);
        let header = div().id("sites-header").flex_shrink_0();
        let header = header.child(side_header("遠端連線", colors));
        let mut rows = vec![(None, header)];
        for (index, found) in self.settings.sites.iter().enumerate() {
            let id = found.id.clone();
            let live = self.net.live.contains(&id);
            let selected = current.as_deref() == Some(id.as_str());
            let group: SharedString = format!("site-{index}").into();
            let tool = |name: &'static str, symbol: IconName, tip: &'static str| {
                icon_button((name, index), symbol, tip, true, false, colors)
                    .size(px(20.))
                    .test_support()
            };
            let (edit, copy, delete, stop) = (id.clone(), id.clone(), id.clone(), id.clone());
            let tools = div()
                .flex()
                .absolute()
                .right(px(2.))
                .top(px(6.))
                .rounded(px(6.))
                .bg(colors.card_solid)
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .when(live, |this| {
                    this.child(
                        tool("site-disconnect", IconName::Unplug, "中斷連線").on_click(
                            cx.listener(move |m, _, _, cx| {
                                cx.stop_propagation();
                                m.disconnect(&stop, cx);
                            }),
                        ),
                    )
                })
                .child(
                    tool("site-edit", IconName::Pencil, "編輯").on_click(cx.listener(
                        move |m, _, w, cx| {
                            cx.stop_propagation();
                            m.edit_site(&edit, w, cx);
                        },
                    )),
                )
                .child(
                    tool("site-copy", IconName::Copy, "複製").on_click(cx.listener(
                        move |m, _, w, cx| {
                            cx.stop_propagation();
                            m.copy_site(&copy, w, cx);
                        },
                    )),
                )
                .child(
                    tool("site-delete", IconName::Trash, "刪除").on_click(cx.listener(
                        move |m, _, w, cx| {
                            cx.stop_propagation();
                            m.ask_remove_site(&delete, w, cx);
                        },
                    )),
                );
            let drop = self
                .dragging()
                .then(|| zone(&self.drop_zones, self.remote_place(&id, None, None)));
            let (open, tab, menu) = (id.clone(), id.clone(), id);
            let row = side_row(group.clone(), selected, colors);
            let label = found.name.clone().into();
            let (row, name) = side_label(row, label, room, selected, group.clone(), window);
            rows.push((
                Some(SideRow::Site(open.clone())),
                row.on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .group(group)
                    .children(drop)
                    .on_click(cx.listener(move |m, _, w, cx| m.open_site(&open, w, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |m, event: &MouseDownEvent, w, cx| {
                            w.prevent_default();
                            m.open_side_menu(event.position, Side::Site(menu.clone()), w, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |m, _, _, cx| m.open_site_in_tab(&tab, cx)),
                    )
                    .child(icon(
                        IconName::Server,
                        16.,
                        if live { colors.accent } else { colors.text },
                    ))
                    .child(name)
                    .child(tools),
            ));
        }
        rows.push((
            None,
            side_row("site-add", false, colors)
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(cx.listener(|m, _, w, cx| m.add_site(w, cx)))
                .child(icon(IconName::Plus, 16., colors.text))
                .child(line("新增連線")),
        ));
        rows
    }

    pub(super) fn site_card(
        &self,
        form: &SiteForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let site = &form.base;
        let protocols = labelled("類型").children(
            [
                (Protocol::Auto, "type-auto", "自動"),
                (Protocol::Sftp, "type-sftp", "SFTP"),
                (Protocol::FtpsExplicit, "type-ftps", "FTPS"),
                (Protocol::FtpsImplicit, "type-ftps-implicit", "FTPS（990）"),
                (Protocol::Ftp, "type-ftp", "FTP"),
            ]
            .map(|(value, id, label)| {
                option(id, label, site.protocol == value, colors)
                    .on_click(cx.listener(move |m, _, w, cx| m.set_protocol(value, w, cx)))
                    .test_support()
            }),
        );
        let mut body = scrolling("site-body")
            .child(field("名稱", &form.inputs[net_forms::NAME]))
            .child(protocols)
            .child(field("主機", &form.inputs[net_forms::HOST]))
            .child(field("埠", &form.inputs[net_forms::PORT]))
            .child(field("帳號", &form.inputs[net_forms::USER]));
        if matches!(site.protocol, Protocol::Sftp | Protocol::Auto) {
            let kind = match site.login {
                Login::Password => 0,
                Login::Key(_) => 1,
                Login::Agent => 2,
            };
            body = body.child(
                labelled("登入方式").children(
                    [
                        (0, "login-password", "密碼", Login::Password),
                        (1, "login-key", "金鑰檔", Login::Key(Default::default())),
                        (2, "login-agent", "Windows 的 SSH 代理程式", Login::Agent),
                    ]
                    .map(|(index, id, label, login)| {
                        option(id, label, kind == index, colors)
                            .on_click(
                                cx.listener(move |m, _, _, cx| m.set_login(login.clone(), cx)),
                            )
                            .test_support()
                    }),
                ),
            );
            if kind == 1 {
                body = body.child(field("金鑰檔", &form.inputs[net_forms::KEY]));
            }
        }
        body = body.child(field("開啟位置", &form.inputs[net_forms::START]));
        if self.can_connect_ai() {
            body = body.child(
                check("site-ai", "AI 可以用", site.ai.allowed, colors)
                    .on_click(cx.listener(|m, _, _, cx| m.toggle_site_ai(cx)))
                    .test_support(),
            );
            if site.ai.allowed {
                body = body
                    .child(
                        div()
                            .flex_shrink_0()
                            .child("AI 只能用這個資料夾底下（留空＝不限）"),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(Input::new(&form.inputs[net_forms::AI_ROOT]).small()),
                    );
            }
        }
        if site.remember && !form.adding {
            body = body.child(
                div().flex().flex_shrink_0().child(
                    text_button("password-clear", "清除記住的密碼", false, colors)
                        .h(px(24.))
                        .on_click(cx.listener(|m, _, _, cx| m.forget_password(cx)))
                        .test_support(),
                ),
            );
        }
        if site.protocol == Protocol::Ftp {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .p(px(8.))
                    .rounded(px(theme::ITEM_RADIUS))
                    .border_1()
                    .border_color(colors.warning)
                    .child(
                        "FTP 沒有加密：密碼和檔案內容在路上都看得到。\
                         能用 SFTP 或 FTPS 就不要用它。",
                    )
                    .child(
                        check("plain-ok", "我知道，還是要用", site.plain_accepted, colors)
                            .on_click(cx.listener(|m, _, _, cx| m.toggle_plain(cx)))
                            .test_support(),
                    ),
            );
        }
        body = body.child(
            div()
                .id("site-advanced")
                .test_support()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(4.))
                .text_color(colors.muted)
                .on_click(cx.listener(|m, _, _, cx| m.toggle_advanced(cx)))
                .child(icon(
                    if form.advanced {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    14.,
                    colors.muted,
                ))
                .child("進階"),
        );
        if form.advanced {
            body = body.child(
                labelled("檔名編碼").children(
                    [
                        (NameEncoding::Utf8, "enc-utf8", "UTF-8"),
                        (NameEncoding::Big5, "enc-big5", "Big5"),
                        (NameEncoding::Gbk, "enc-gbk", "GBK"),
                    ]
                    .map(|(value, id, label)| {
                        option(id, label, site.encoding == value, colors)
                            .on_click(cx.listener(move |m, _, _, cx| m.set_encoding(value, cx)))
                            .test_support()
                    }),
                ),
            );
            if matches!(
                site.protocol,
                Protocol::FtpsExplicit | Protocol::FtpsImplicit
            ) {
                body = body.child(
                    labelled("TLS 版本").children(
                        [
                            (TlsVersion::Auto, "tls-auto", "自動"),
                            (TlsVersion::Only12, "tls-12", "只用 1.2"),
                        ]
                        .map(|(value, id, label)| {
                            option(id, label, site.tls == value, colors)
                                .on_click(cx.listener(move |m, _, _, cx| m.set_tls(value, cx)))
                                .test_support()
                        }),
                    ),
                );
                if site.tls == TlsVersion::Only12 {
                    body = body.child(
                        div()
                            .id("tls-note")
                            .child(note(
                                "連線時伺服器需要 1.2 會自動改成這樣；選「自動」可以改回。",
                                colors,
                            ))
                            .test_support(),
                    );
                }
            }
            body = body.child(
                check(
                    "site-direct",
                    "直接用正式名稱上傳（伺服器不准改名或刪除時用）",
                    site.direct,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.toggle_direct(cx)))
                .test_support(),
            );
            if !matches!(site.protocol, Protocol::Ftp | Protocol::Auto) {
                body = body.child(match &site.trusted {
                    Some(fingerprint) => div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .gap(px(4.))
                        .child(fact("主機身分", fingerprint.clone(), colors))
                        .child(
                            div().flex().child(
                                text_button("identity-clear", "清除記住的主機身分", false, colors)
                                    .h(px(24.))
                                    .on_click(cx.listener(|m, _, _, cx| m.forget_identity(cx)))
                                    .test_support(),
                            ),
                        ),
                    None => note("沒有記住的主機身分，下次連線時會再確認。", colors),
                });
            }
        }
        let title = if form.adding {
            "新增連線"
        } else {
            "連線設定"
        };
        card(title, colors)
            .child(body)
            .child(note("密碼不在這裡填，連線時才會問。", colors))
            .when_some(form.error.clone(), |this, error| {
                this.child(
                    div()
                        .id("site-error")
                        .flex_shrink_0()
                        .text_color(colors.danger)
                        .child(error)
                        .test_support(),
                )
            })
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button("site-save", "儲存", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.save_site(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn remove_site_card(
        &self,
        id: &str,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        card("刪除這個連線？", colors)
            .child(text(format!("「{}」", self.site_name(id))))
            .child(text("存的密碼會一起刪掉。遠端主機上的檔案不會動。"))
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button("site-remove-ok", "刪除", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_remove_site(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn disconnect_card(
        &self,
        ask: &DisconnectAsk,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let (id, label) = match ask.open_files {
            true => ("disconnect-force", "強制中斷"),
            false => ("disconnect-ok", "中斷"),
        };
        card("中斷連線", colors)
            .child(text(format!("「{}」", self.place_name(&ask.root))))
            .children(ask.warnings().into_iter().map(text))
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button(id, label, true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_disconnect(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn ask_card(&self, form: &AskForm, colors: Palette, cx: &mut Context<Self>) -> Div {
        let found = self.site(&form.site);
        let name = self.site_name(&form.site);
        let host = found.map_or_else(String::new, |s| format!("{}:{}", s.host, s.port));
        let account = found.map_or_else(String::new, |s| s.user.clone());
        let ai = form.ai;
        let ask_body = move || {
            scrolling("ask-body").when(ai, |this| {
                this.child(
                    div()
                        .id("ask-ai")
                        .flex_shrink_0()
                        .child("AI 要求連線")
                        .test_support(),
                )
            })
        };
        match &form.question {
            Question::Secrets {
                prompts,
                reason,
                can_remember,
            } => {
                let mut body = ask_body()
                    .child(fact("主機", host, colors))
                    .child(fact("帳號", account, colors));
                if let Some(reason) = reason {
                    body = body.child(
                        div()
                            .id("ask-reason")
                            .flex_shrink_0()
                            .text_color(colors.danger)
                            .child(reason.clone())
                            .test_support(),
                    );
                }
                for (prompt, input) in prompts.iter().zip(&form.inputs) {
                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_shrink_0()
                            .gap(px(3.))
                            .child(prompt.text.clone())
                            .child(Input::new(input).small()),
                    );
                }
                if *can_remember {
                    let label = if prompts.iter().any(|p| p.text.contains("通行碼")) {
                        "記住通行碼"
                    } else {
                        "記住密碼"
                    };
                    body = body.child(
                        check("ask-remember", label, form.remember, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.toggle_remember(w, cx)))
                            .test_support(),
                    );
                }
                card(format!("連到「{name}」"), colors)
                    // 點空白處不要把打字框的焦點搶走。
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .child(body)
                    .child(
                        buttons().child(self.cancel_button(colors, cx)).child(
                            button("ask-ok", "連線", true, colors)
                                .on_click(cx.listener(|m, _, w, cx| m.answer_secrets(w, cx)))
                                .test_support(),
                        ),
                    )
            }
            Question::PlainOnly { port } => {
                let host = found.map_or_else(String::new, |s| format!("{}:{port}", s.host));
                // 有填埠就只試過那一個，別的埠有沒有加密不知道。
                let (title, why) = if found.is_some_and(|s| s.protocol == Protocol::Ftp) {
                    ("這個連線用沒有加密的 FTP", "密碼和檔案內容在路上都看得到。")
                } else if found.is_some_and(|s| s.port != 0) {
                    (
                        "這個埠只有沒有加密的 FTP",
                        "只試了你填的埠；把埠清空會連其他埠一起找。用一般 FTP，密碼和檔案內容在路上都看得到。",
                    )
                } else {
                    (
                        "這台只有沒有加密的 FTP",
                        "這台沒有 SFTP 或 FTPS。用一般 FTP，密碼和檔案內容在路上都看得到。",
                    )
                };
                let body = ask_body()
                    .child(text(why))
                    .child(fact("主機", host, colors));
                self.trust_card(title, "還是要用", body, colors, cx)
            }
            Question::HostKey {
                algorithm,
                fingerprint,
                known,
            } => {
                let body = ask_body()
                    .child(text(
                        "這是第一次連到這台主機。下面的指紋和管理者給你的一樣，才按「信任並連線」。",
                    ))
                    .child(fact("主機", host, colors))
                    .child(fact("金鑰類型", algorithm.clone(), colors))
                    .child(fact("指紋", fingerprint.clone(), colors))
                    .when(*known, |this| {
                        this.child(text("你的 known_hosts 裡已經有同一把金鑰。"))
                    });
                self.trust_card("要信任這台主機嗎？", "信任並連線", body, colors, cx)
            }
            Question::Certificate {
                fingerprint,
                subject,
                issuer,
                not_before,
                not_after,
                reason,
            } => {
                let body = ask_body()
                    .child(text(format!("Windows 不信任這張憑證：{reason}")))
                    .child(text(
                        "自己架的 NAS 常是這樣。指紋和主機上看到的一樣，才按「信任並連線」。",
                    ))
                    .child(fact("主機", host, colors))
                    .child(fact("發給", subject.clone(), colors))
                    .child(fact("發行者", issuer.clone(), colors))
                    .child(fact(
                        "有效期間",
                        format!("{} 到 {}", date(*not_before), date(*not_after)),
                        colors,
                    ))
                    .child(fact("指紋", fingerprint.clone(), colors));
                self.trust_card("要信任這張憑證嗎？", "信任並連線", body, colors, cx)
            }
        }
    }

    fn trust_card(
        &self,
        title: &'static str,
        accept: &'static str,
        body: Stateful<Div>,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        card(title, colors).child(body).child(
            buttons()
                .child(
                    button("ask-trust", accept, false, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.trust_identity(w, cx)))
                        .test_support(),
                )
                // 預設是取消。
                .child(
                    button("dialog-cancel", "取消", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                ),
        )
    }

    pub(super) fn identity_card(
        &self,
        id: &str,
        message: &str,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        card("主機的身分變了，已經停下來", colors)
            .child(text(format!(
                "「{}」的身分和上次記下的不一樣。可能是主機重裝過，也可能有人冒充它。",
                self.site_name(id)
            )))
            .when_some(fingerprint_in(message), |this, found| {
                this.child(fact("新的指紋", found, colors))
            })
            .child(text(
                "先向管理者確認。確定沒問題，到「連線設定 → 進階」清除記住的主機身分，再連一次。",
            ))
            .child(
                buttons()
                    .child(
                        button("identity-settings", "開啟連線設定", false, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.open_identity_settings(w, cx)))
                            .test_support(),
                    )
                    .child(
                        button("dialog-cancel", "關閉", true, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                            .test_support(),
                    ),
            )
    }

    pub(super) fn closing_remote_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        card("還有傳輸沒做完", colors)
            .child(text(self.closing_remote_text()))
            .child(
                buttons()
                    .child(
                        button("dialog-cancel", "不關了", true, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                            .test_support(),
                    )
                    .child(
                        button("close-transfers", "停止並關閉", false, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.close_stopping_transfers(w, cx)))
                            .test_support(),
                    ),
            )
    }

    /// AI 要改名、刪除、搬移、覆蓋：預設是「取消」。
    pub(super) fn ai_confirm_card(
        &self,
        form: &AiConfirm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let list = div()
            .id("ai-confirm-list")
            .min_h_0()
            .max_h(px(260.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(form.lines.iter().map(|l| text(l.clone()).flex_shrink_0()));
        card(form.title.clone(), colors)
            .child(list.test_support())
            .children(
                form.warnings
                    .iter()
                    .map(|w| text(w.clone()).text_color(colors.danger)),
            )
            .child(
                buttons()
                    .child(
                        button("dialog-cancel", "取消", true, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                            .test_support(),
                    )
                    .child(
                        button("ai-confirm-ok", form.button, false, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.confirm_ai(true, w, cx)))
                            .test_support(),
                    ),
            )
    }

    fn net_confirm_buttons(
        &self,
        label: &'static str,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        buttons().child(self.cancel_button(colors, cx)).child(
            button("dialog-continue", label, true, colors)
                .on_click(cx.listener(|m, _, w, cx| m.confirm_net(w, cx)))
                .test_support(),
        )
    }

    pub(super) fn net_card(
        &self,
        dialog: &NetDialog,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let refused_list = |refused: &[fm_core::net::Refused], warnings: &[String]| {
            let mut body = scrolling("net-list");
            for item in refused {
                body = body.child(text(format!("{}：{}", item.path, item.message)));
            }
            for warning in warnings {
                body = body.child(text(warning.clone()).text_color(colors.warning));
            }
            body
        };
        match dialog {
            NetDialog::Delete {
                names,
                folders,
                refused,
                warnings,
                ..
            } => {
                let count = names.len();
                let mut listed: Vec<String> = names.iter().take(SHOWN).cloned().collect();
                if count > SHOWN {
                    listed.push(format!("…還有 {} 個", count - SHOWN));
                }
                // 標題已經有總數；只有含資料夾時才需要多說一句。
                let summary = (*folders > 0)
                    .then(|| text(format!("其中 {folders} 個是資料夾，裡面的東西也會一起刪。")));
                card(format!("永久刪除 {count} 個項目？"), colors)
                    .children(summary)
                    .child(
                        div()
                            .id("delete-names")
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .text_color(colors.muted)
                            .children(listed.into_iter().map(|name| line(name).flex_shrink_0())),
                    )
                    .child(refused_list(refused, warnings))
                    // 上面的警告已經說了「不能復原」。
                    .child(
                        text(if warnings.is_empty() {
                            "遠端沒有資源回收筒，刪掉就不能復原。"
                        } else {
                            "遠端沒有資源回收筒。"
                        })
                        .text_color(colors.danger),
                    )
                    .child(self.net_confirm_buttons("永久刪除", colors, cx))
            }
            NetDialog::Confirm {
                ready,
                refused,
                warnings,
                clashes,
                ..
            } => card("先看一下", colors)
                .child(refused_list(refused, warnings))
                .child(text(if refused.is_empty() {
                    "要繼續嗎？".to_owned()
                } else {
                    format!("其他 {} 個要繼續嗎？", (*ready).max(clashes.len()))
                }))
                .child(self.net_confirm_buttons("繼續", colors, cx)),
            NetDialog::Conflicts {
                upload, conflicts, ..
            } => {
                let count = conflicts.len();
                let at = if *upload {
                    ConflictAt::Upload
                } else {
                    ConflictAt::Download
                };
                let all = [
                    ("all-skip", "略過", fm_core::ops::Choice::Skip),
                    ("all-keep", "兩個都留", fm_core::ops::Choice::KeepBoth),
                    ("all-replace", "取代", fm_core::ops::Choice::Replace),
                ];
                let apply_all = segments()
                    .text_size(px(SMALL))
                    .child("全部套用：")
                    .children(all.map(|(id, label, choice)| {
                        text_button(id, label, false, colors)
                            .h(px(22.))
                            .on_click(cx.listener(move |m, _, _, cx| {
                                m.choose_net_conflict(None, choice, cx)
                            }))
                            .test_support()
                    }));
                let list = uniform_list(
                    "net-conflicts",
                    count,
                    cx.processor(move |main, range: Range<usize>, _, cx| {
                        main.net_conflict_rows(range, at, colors, cx)
                    }),
                )
                .h(px(super::overlay::CONFLICT_ROW * count.min(3) as f32))
                .min_h_0();
                let warning = if *upload {
                    "取代：遠端原本的檔案會消失，不能復原。"
                } else {
                    "取代：電腦裡原本的檔案會進資源回收筒。"
                };
                card(format!("有 {count} 個同名的項目"), colors)
                    .child(note(warning, colors))
                    .child(apply_all)
                    .child(list)
                    .child(self.net_confirm_buttons("繼續", colors, cx))
            }
        }
    }

    fn net_conflict_rows(
        &mut self,
        range: Range<usize>,
        at: ConflictAt,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(Dialog::Net(dialog)) = &self.files.dialog else {
            return Vec::new();
        };
        let NetDialog::Conflicts {
            conflicts, choices, ..
        } = &**dialog
        else {
            return Vec::new();
        };
        range
            .filter_map(|index| {
                let conflict = conflicts.get(index)?;
                let picked = choices.get(index).copied().unwrap_or_default();
                Some(conflict_row(index, conflict, picked, at, colors, cx))
            })
            .collect()
    }

    pub(super) fn name_card(
        &self,
        form: &NameForm,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let title = if form.is_rename() {
            "改名"
        } else {
            "新增資料夾"
        };
        card(title, colors)
            // Enter 只在這裡接：整個主檔名選著的時候，打字框不一定送得出 `PressEnter`。
            .on_key_down(cx.listener(|m, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "enter" {
                    cx.stop_propagation();
                    m.confirm_name(w, cx);
                }
            }))
            .child(field("名稱", &form.input))
            .when_some(form.error.clone(), |this, error| {
                this.child(text(error).text_color(colors.danger))
            })
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button("name-ok", "確定", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_name(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn fetch_card(&self, fetch: &Fetch, colors: Palette, cx: &mut Context<Self>) -> Div {
        let what = match &fetch.items[..] {
            [one] => format!(
                "「{}」{}",
                one.path.name().unwrap_or("/"),
                one.size
                    .map_or_else(String::new, |s| format!("（{}）", size_text(s)))
            ),
            items => format!("{} 個項目", items.len()),
        };
        card("要下載嗎？", colors)
            .child(text(what))
            .child(text(format!("下載到 {}", fetch.into.to_string_lossy())))
            .child(note("下載好不會自動開啟。", colors))
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button("fetch-ok", "下載", true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_fetch(w, cx)))
                        .test_support(),
                ),
            )
    }

    /// 傳輸中的清單與沒成功的原因。
    pub(super) fn transfers(&self, colors: Palette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        let shown: Vec<&Transfer> = self
            .net
            .jobs
            .iter()
            .filter(|j| j.stage != Stage::Asking)
            .collect();
        let ai: Vec<&AiTransfer> = self.net.ai.iter().filter(|j| j.shown()).collect();
        if !shown.is_empty() || !ai.is_empty() {
            let mut list = band(colors)
                .id("transfers")
                .max_h(px(132.))
                .overflow_y_scroll();
            for job in shown {
                let id = job.id;
                let p = &job.progress;
                let fraction = (p.bytes_total > 0)
                    .then(|| p.bytes_done.min(p.bytes_total) as f32 / p.bytes_total as f32);
                let current = p.current.rsplit(['/', '\\']).next().unwrap_or_default();
                list = list.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .child(
                            row()
                                .child(line(job.title.clone()).flex_1())
                                .when_some(fraction, |this, fraction| {
                                    this.child(progress_bar(90., Some(fraction), colors))
                                })
                                .child(
                                    text_button(
                                        ("cancel-transfer", id as usize),
                                        "取消",
                                        false,
                                        colors,
                                    )
                                    .on_click(
                                        cx.listener(move |m, _, _, cx| m.cancel_transfer(id, cx)),
                                    )
                                    .test_support(),
                                ),
                        )
                        .child(
                            row()
                                .pt_0()
                                .text_color(colors.muted)
                                .child(line(transfer_status(job)))
                                .child(line(current.to_owned()).flex_1()),
                        ),
                );
            }
            for job in ai {
                let id = job.ticket.id;
                let p = &job.progress;
                let fraction = (p.bytes_total > 0)
                    .then(|| p.bytes_done.min(p.bytes_total) as f32 / p.bytes_total as f32);
                let current = p.current.rsplit(['/', '\\']).next().unwrap_or_default();
                let status = if job.ticket.status() == JobStatus::WaitingUser {
                    "等你回答".to_owned()
                } else {
                    status_text(job.ticket.cancelled(), job.running(), p)
                };
                list = list.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .child(
                            row()
                                .child(line(format!("{PREFIX}{}", job.title)).flex_1())
                                .when_some(fraction, |this, fraction| {
                                    this.child(progress_bar(90., Some(fraction), colors))
                                })
                                .child(
                                    text_button(
                                        ("cancel-ai-transfer", id as usize),
                                        "取消",
                                        false,
                                        colors,
                                    )
                                    .on_click(
                                        cx.listener(move |m, _, _, cx| m.cancel_ai_job(id, cx)),
                                    )
                                    .test_support(),
                                ),
                        )
                        .child(
                            row()
                                .pt_0()
                                .text_color(colors.muted)
                                .child(line(status))
                                .child(line(current.to_owned()).flex_1()),
                        ),
                );
            }
            parts.push(list.test_support().into_any_element());
        }
        for (index, found) in self.net.reports.iter().enumerate() {
            let mut lines = div()
                .id(("net-report-lines", index))
                .max_h(px(90.))
                .overflow_y_scroll()
                .px(px(30.))
                .pb(px(4.));
            for item in &found.report.lines {
                let name = item.path.to_string_lossy();
                let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
                let content = if name.is_empty() {
                    item.text.clone()
                } else {
                    format!("{name}：{}", item.text)
                };
                lines = lines.child(
                    div()
                        .flex_shrink_0()
                        .py(px(1.))
                        .when(item.uncertain, |this| this.text_color(colors.warning))
                        .child(content),
                );
            }
            parts.push(
                band(colors)
                    .id(("net-report", index))
                    .border_color(colors.warning)
                    .child(
                        row()
                            .child(icon(IconName::TriangleAlert, 14., colors.warning))
                            .child(div().flex_1().min_w_0().child(found.report.title.clone()))
                            .when(found.again.is_some(), |this| {
                                this.child(
                                    text_button(("resume", index), "繼續", false, colors)
                                        .on_click(cx.listener(move |m, _, _, cx| {
                                            m.resume_report(index, cx)
                                        }))
                                        .test_support(),
                                )
                            })
                            .child(
                                text_button(("net-report-close", index), "關閉", false, colors)
                                    .on_click(
                                        cx.listener(move |m, _, _, cx| {
                                            m.close_net_report(index, cx)
                                        }),
                                    )
                                    .test_support(),
                            ),
                    )
                    .child(lines)
                    .test_support()
                    .into_any_element(),
            );
        }
        parts
    }
}

/// 指紋這種沒有空白的長字串自己斷行，不然會擠出視窗。優先斷在冒號後面。
fn broken(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    let mut run = 0;
    let mut rest = value.chars().peekable();
    while let Some(c) = rest.next() {
        out.push(c);
        run = if c.is_whitespace() { 0 } else { run + 1 };
        if (run >= 32 || run >= 24 && c == ':') && rest.peek().is_some() {
            out.push('\n');
            run = 0;
        }
    }
    out
}

#[cfg(test)]
mod wrapping {
    use super::broken;

    #[test]
    fn long_fingerprints_are_folded_and_short_text_is_left_alone() {
        let certificate = ["AB"; 32].join(":");
        let folded = broken(&certificate);
        assert!(folded.lines().all(|l| l.len() <= 32), "{folded}");
        assert_eq!(folded.replace('\n', ""), certificate);
        assert!(folded.lines().next().unwrap().ends_with(':'));
        assert_eq!(broken("nas.local（示範 主機）"), "nas.local（示範 主機）");
    }
}
