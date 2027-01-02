//! 遠端連線的畫面：側欄那一區、各個視窗、傳輸清單。

use std::ops::Range;

use fm_core::ai_job::JobStatus;
use fm_core::format::size_text;
use fm_core::net::{Login, NameEncoding, Protocol, Question, Site, TlsVersion, WorkProgress};
use gpui_kit::assets::IconName;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::activity::{band, row};
use super::chrome::{cut_off, mark, mark_width};
use super::dialogs::{check, field, note, segments};
use super::overlay::{ConflictAt, button, buttons, card, conflict_row};
use super::sidebar::side_label;
use super::{icon, icon_button, line, progress_bar, side_header, side_row, text_button};
use crate::main_view::ai_jobs::prefix;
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
        0..60 => fm_core::t!(app_remote::left_secs(seconds.max(1))),
        60..3600 => fm_core::t!(app_remote::left_mins(seconds / 60, seconds % 60)),
        _ => fm_core::t!(app_remote::left_hours(seconds / 3600, seconds % 3600 / 60)),
    })
}

/// 一件遠端工作現在的狀況。
pub fn transfer_status(job: &Transfer) -> String {
    if job.paused && !job.cancelling {
        let p = &job.progress;
        let mut text = fm_core::t!(app_archive::paused).to_owned();
        if p.bytes_total > 0 {
            text = format!(
                "{text} · {}",
                fm_core::t!(app_remote::done_of_total(
                    size_text(p.bytes_done),
                    size_text(p.bytes_total)
                ))
            );
        }
        return text;
    }
    status_text(job.cancelling, job.stage == Stage::Running, &job.progress)
}

fn status_text(cancelling: bool, running: bool, p: &WorkProgress) -> String {
    if cancelling {
        return fm_core::t!(app_remote::stopping).into();
    }
    if !running {
        return fm_core::t!(app_remote::checking).into();
    }
    if let Some(note) = &p.note {
        return note.clone();
    }
    let mut parts = Vec::new();
    if p.bytes_total > 0 {
        parts.push(fm_core::t!(app_remote::done_of_total(
            size_text(p.bytes_done),
            size_text(p.bytes_total)
        )));
    } else if p.bytes_done > 0 {
        parts.push(size_text(p.bytes_done));
    }
    if p.items_total > 1 {
        parts.push(fm_core::t!(app_remote::item_of(
            &p.items_done,
            &p.items_total
        )));
    }
    if p.bytes_per_second > 0 {
        parts.push(fm_core::t!(app_remote::per_second(size_text(
            p.bytes_per_second
        ))));
    }
    parts.extend(remaining(p));
    if parts.is_empty() {
        parts.push(fm_core::t!(app_remote::in_progress).into());
    }
    if p.relayed {
        parts.push(fm_core::t!(app_remote::via_this_pc).into());
    }
    parts.join(fm_core::t!(app_remote::part_gap))
}

/// 「未加密」「匿名」小標與它們占掉的寬度。文字小標會讓名稱被截斷就換成小圖示。
fn site_marks(
    site: &Site,
    room: f32,
    selected: bool,
    colors: Palette,
    window: &Window,
) -> (Vec<AnyElement>, f32) {
    let mut wanted = Vec::new();
    if site.unencrypted() {
        let text = fm_core::t!(app_downloads::not_encrypted);
        wanted.push(("site-plain", text, IconName::LockOpen, colors.warning));
    }
    if site.anonymous() {
        let text = fm_core::t!(app_downloads::anonymous);
        wanted.push(("site-anonymous", text, IconName::User, colors.muted));
    }
    // 4px 內距與 1px 框線，各兩邊；再加列裡 10px 的間隔。
    let full: f32 = wanted
        .iter()
        .map(|(_, text, ..)| mark_width(text, window) + 10.)
        .sum();
    let words = !cut_off(&site.name, room - full, selected, window);
    let taken = if words {
        full
    } else {
        wanted.len() as f32 * 22.
    };
    let marks = wanted
        .into_iter()
        .map(|(id, text, symbol, color)| {
            let mark = if words {
                mark(text, color).text_size(px(SMALL))
            } else {
                div().flex_shrink_0().child(icon(symbol, 12., color))
            };
            mark.id(id)
                .aria_label(text)
                .test_support()
                .into_any_element()
        })
        .collect();
    (marks, taken)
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
        let header = header.child(side_header(fm_core::t!(app_remote::remote_heading), colors));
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
                        tool(
                            "site-disconnect",
                            IconName::Unplug,
                            fm_core::t!(app_remote::disconnect),
                        )
                        .on_click(cx.listener(move |m, _, _, cx| {
                            cx.stop_propagation();
                            m.disconnect(&stop, cx);
                        })),
                    )
                })
                .child(
                    tool("site-edit", IconName::Pencil, fm_core::t!(app_remote::edit)).on_click(
                        cx.listener(move |m, _, w, cx| {
                            cx.stop_propagation();
                            m.edit_site(&edit, w, cx);
                        }),
                    ),
                )
                .child(
                    tool("site-copy", IconName::Copy, fm_core::t!(app_remote::copy)).on_click(
                        cx.listener(move |m, _, w, cx| {
                            cx.stop_propagation();
                            m.copy_site(&copy, w, cx);
                        }),
                    ),
                )
                .child(
                    tool(
                        "site-delete",
                        IconName::Trash,
                        fm_core::t!(app_remote::verb_delete),
                    )
                    .on_click(cx.listener(move |m, _, w, cx| {
                        cx.stop_propagation();
                        m.ask_remove_site(&delete, w, cx);
                    })),
                );
            let drop = self
                .dragging()
                .then(|| zone(&self.drop_zones, self.remote_place(&id, None, None)));
            let (open, tab, menu) = (id.clone(), id.clone(), id);
            let row = side_row(group.clone(), selected, colors);
            let label: SharedString = found.name.clone().into();
            let (marks, taken) = site_marks(found, room, selected, colors, window);
            let (row, name) = side_label(
                row,
                label,
                room - taken,
                selected,
                group.clone(),
                window,
                None,
            );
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
                    .children(marks)
                    .child(tools),
            ));
        }
        rows.push((
            None,
            side_row("site-add", false, colors)
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(cx.listener(|m, _, w, cx| m.add_site(w, cx)))
                .child(icon(IconName::Plus, 16., colors.text))
                .child(line(fm_core::t!(app_remote::new_connection))),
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
        let protocols = labelled(fm_core::t!(app_remote::type_label)).children(
            [
                (Protocol::Auto, "type-auto", fm_core::t!(app_remote::auto)),
                (Protocol::Sftp, "type-sftp", "SFTP"),
                (Protocol::FtpsExplicit, "type-ftps", "FTPS"),
                (
                    Protocol::FtpsImplicit,
                    "type-ftps-implicit",
                    fm_core::t!(app_remote::ftps_implicit),
                ),
                (Protocol::Ftp, "type-ftp", "FTP"),
            ]
            .map(|(value, id, label)| {
                option(id, label, site.protocol == value, colors)
                    .on_click(cx.listener(move |m, _, w, cx| m.set_protocol(value, w, cx)))
                    .test_support()
            }),
        );
        let mut body = scrolling("site-body")
            .child(field(
                fm_core::t!(app_remote::name_label),
                &form.inputs[net_forms::NAME],
            ))
            .child(protocols)
            .child(field(
                fm_core::t!(app_remote::host),
                &form.inputs[net_forms::HOST],
            ))
            .child(field(
                fm_core::t!(app_remote::port),
                &form.inputs[net_forms::PORT],
            ))
            .child(field(
                fm_core::t!(app_remote::user_name),
                &form.inputs[net_forms::USER],
            ));
        if matches!(site.protocol, Protocol::Sftp | Protocol::Auto) {
            let kind = match site.login {
                Login::Password => 0,
                Login::Key(_) => 1,
                Login::Agent => 2,
            };
            body = body.child(
                labelled(fm_core::t!(app_remote::login_method)).children(
                    [
                        (
                            0,
                            "login-password",
                            fm_core::t!(app_remote::password),
                            Login::Password,
                        ),
                        (
                            1,
                            "login-key",
                            fm_core::t!(app_remote::key_file),
                            Login::Key(Default::default()),
                        ),
                        (
                            2,
                            "login-agent",
                            fm_core::t!(app_remote::ssh_agent),
                            Login::Agent,
                        ),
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
                body = body.child(field(
                    fm_core::t!(app_remote::key_file),
                    &form.inputs[net_forms::KEY],
                ));
            }
        }
        body = body.child(field(
            fm_core::t!(app_remote::start_at),
            &form.inputs[net_forms::START],
        ));
        if self.can_connect_ai() {
            body = body.child(
                check(
                    "site-ai",
                    fm_core::t!(app_remote::ai_allowed),
                    site.ai.allowed,
                    colors,
                )
                .on_click(cx.listener(|m, _, _, cx| m.toggle_site_ai(cx)))
                .test_support(),
            );
            if site.ai.allowed {
                body = body
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(fm_core::t!(app_remote::ai_root_label)),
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
                    text_button(
                        "password-clear",
                        fm_core::t!(app_remote::clear_password),
                        false,
                        colors,
                    )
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
                    .child(fm_core::t!(app_remote::ftp_warning))
                    .child(
                        check(
                            "plain-ok",
                            fm_core::t!(app_remote::use_anyway_confirm),
                            site.plain_accepted,
                            colors,
                        )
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
                .child(fm_core::t!(app_remote::advanced)),
        );
        if form.advanced {
            body = body.child(
                labelled(fm_core::t!(app_remote::name_encoding)).children(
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
                    labelled(fm_core::t!(app_remote::tls_version)).children(
                        [
                            (TlsVersion::Auto, "tls-auto", fm_core::t!(app_remote::auto)),
                            (
                                TlsVersion::Only12,
                                "tls-12",
                                fm_core::t!(app_remote::tls12_only),
                            ),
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
                            .child(note(fm_core::t!(app_remote::tls_note), colors))
                            .test_support(),
                    );
                }
            }
            body = body.child(
                check(
                    "site-direct",
                    fm_core::t!(app_remote::direct_upload),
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
                        .child(fact(
                            fm_core::t!(app_remote::identity),
                            fingerprint.clone(),
                            colors,
                        ))
                        .child(
                            div().flex().child(
                                text_button(
                                    "identity-clear",
                                    fm_core::t!(app_remote::clear_identity),
                                    false,
                                    colors,
                                )
                                .h(px(24.))
                                .on_click(cx.listener(|m, _, _, cx| m.forget_identity(cx)))
                                .test_support(),
                            ),
                        ),
                    None => note(fm_core::t!(app_remote::no_identity), colors),
                });
            }
        }
        let title = if form.adding {
            fm_core::t!(app_remote::new_connection)
        } else {
            fm_core::t!(app_remote::connection_settings)
        };
        card(title, colors)
            .child(body)
            .child(note(fm_core::t!(app_remote::password_later), colors))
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
                    button("site-save", fm_core::t!(app_remote::save), true, colors)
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
        card(fm_core::t!(app_remote::remove_title), colors)
            .child(text(fm_core::t!(app_remote::quoted(self.site_name(id)))))
            .child(text(fm_core::t!(app_remote::remove_body)))
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button(
                        "site-remove-ok",
                        fm_core::t!(app_remote::verb_delete),
                        true,
                        colors,
                    )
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
            true => (
                "disconnect-force",
                fm_core::t!(app_remote::force_disconnect),
            ),
            false => ("disconnect-ok", fm_core::t!(app_remote::disconnect_ok)),
        };
        card(fm_core::t!(app_remote::disconnect), colors)
            .child(text(fm_core::t!(app_remote::quoted(
                self.place_name(&ask.root)
            ))))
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
                        .child(fm_core::t!(app_remote::ai_wants_connect))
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
                    .child(fact(fm_core::t!(app_remote::host), host, colors))
                    .child(fact(fm_core::t!(app_remote::user_name), account, colors));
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
                    let label = if prompts
                        .iter()
                        .any(|p| p.text.contains(fm_core::t!(app_remote::passphrase_word)))
                    {
                        fm_core::t!(app_remote::remember_passphrase)
                    } else {
                        fm_core::t!(app_remote::remember_password)
                    };
                    body = body.child(
                        check("ask-remember", label, form.remember, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.toggle_remember(w, cx)))
                            .test_support(),
                    );
                }
                card(fm_core::t!(app_remote::connect_to(&name)), colors)
                    // 點空白處不要把打字框的焦點搶走。
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .child(body)
                    .child(
                        buttons().child(self.cancel_button(colors, cx)).child(
                            button("ask-ok", fm_core::t!(app_remote::connect), true, colors)
                                .on_click(cx.listener(|m, _, w, cx| m.answer_secrets(w, cx)))
                                .test_support(),
                        ),
                    )
            }
            Question::PlainOnly { port } => {
                let host = found.map_or_else(String::new, |s| format!("{}:{port}", s.host));
                // 有填埠就只試過那一個，別的埠有沒有加密不知道。
                let (title, why) = if found.is_some_and(|s| s.protocol == Protocol::Ftp) {
                    (
                        fm_core::t!(app_remote::plain_site_title),
                        fm_core::t!(app_remote::plain_body),
                    )
                } else if found.is_some_and(|s| s.port != 0) {
                    (
                        fm_core::t!(app_remote::plain_port_title),
                        fm_core::t!(app_remote::plain_port_body),
                    )
                } else {
                    (
                        fm_core::t!(app_remote::plain_host_title),
                        fm_core::t!(app_remote::plain_host_body),
                    )
                };
                let body = ask_body().child(text(why)).child(fact(
                    fm_core::t!(app_remote::host),
                    host,
                    colors,
                ));
                self.trust_card(title, fm_core::t!(app_remote::use_anyway), body, colors, cx)
            }
            Question::HostKey {
                algorithm,
                fingerprint,
                known,
            } => {
                let body = ask_body()
                    .child(text(fm_core::t!(app_remote::first_time)))
                    .child(fact(fm_core::t!(app_remote::host), host, colors))
                    .child(fact(
                        fm_core::t!(app_remote::key_type),
                        algorithm.clone(),
                        colors,
                    ))
                    .child(fact(
                        fm_core::t!(app_remote::fingerprint),
                        fingerprint.clone(),
                        colors,
                    ))
                    .when(*known, |this| {
                        this.child(text(fm_core::t!(app_remote::known_hosts)))
                    });
                self.trust_card(
                    fm_core::t!(app_remote::trust_host_title),
                    fm_core::t!(app_remote::trust_connect),
                    body,
                    colors,
                    cx,
                )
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
                    .child(text(fm_core::t!(app_remote::untrusted_cert(&reason))))
                    .child(text(fm_core::t!(app_remote::self_signed_note)))
                    .child(fact(fm_core::t!(app_remote::host), host, colors))
                    .child(fact(
                        fm_core::t!(app_remote::issued_to),
                        subject.clone(),
                        colors,
                    ))
                    .child(fact(
                        fm_core::t!(app_remote::issued_by),
                        issuer.clone(),
                        colors,
                    ))
                    .child(fact(
                        fm_core::t!(app_remote::valid_period),
                        fm_core::t!(app_remote::date_range(date(*not_before), date(*not_after))),
                        colors,
                    ))
                    .child(fact(
                        fm_core::t!(app_remote::fingerprint),
                        fingerprint.clone(),
                        colors,
                    ));
                self.trust_card(
                    fm_core::t!(app_remote::trust_cert_title),
                    fm_core::t!(app_remote::trust_connect),
                    body,
                    colors,
                    cx,
                )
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
                    button(
                        "dialog-cancel",
                        fm_core::t!(app_remote::cancel),
                        true,
                        colors,
                    )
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
        card(fm_core::t!(app_remote::identity_changed_title), colors)
            .child(text(fm_core::t!(app_remote::identity_changed_body(
                self.site_name(id)
            ))))
            .when_some(fingerprint_in(message), |this, found| {
                this.child(fact(
                    fm_core::t!(app_remote::new_fingerprint),
                    found,
                    colors,
                ))
            })
            .child(text(fm_core::t!(app_remote::identity_advice)))
            .child(
                buttons()
                    .child(
                        button(
                            "identity-settings",
                            fm_core::t!(app_remote::open_settings),
                            false,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.open_identity_settings(w, cx)))
                        .test_support(),
                    )
                    .child(
                        button(
                            "dialog-cancel",
                            fm_core::t!(app_remote::close),
                            true,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                    ),
            )
    }

    pub(super) fn closing_remote_card(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        card(fm_core::t!(app_remote::unfinished_title), colors)
            .child(text(self.closing_remote_text()))
            .child(
                buttons()
                    .child(
                        button(
                            "dialog-cancel",
                            fm_core::t!(app_remote::keep_open),
                            true,
                            colors,
                        )
                        .on_click(cx.listener(|m, _, w, cx| m.cancel_dialog(w, cx)))
                        .test_support(),
                    )
                    .child(
                        button(
                            "close-transfers",
                            fm_core::t!(app_remote::stop_close),
                            false,
                            colors,
                        )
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
                        button(
                            "dialog-cancel",
                            fm_core::t!(app_remote::cancel),
                            true,
                            colors,
                        )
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
                body = body.child(text(fm_core::t!(app_remote::path_message(
                    &item.path,
                    &item.message
                ))));
            }
            for warning in warnings {
                body = body.child(text(warning.clone()).text_color(colors.warning));
            }
            body
        };
        match dialog {
            NetDialog::Edited {
                name,
                changed,
                clash,
                warnings,
                ..
            } => {
                let title = if *changed {
                    fm_core::t!(app_remote::edit_changed_title)
                } else {
                    fm_core::t!(app_remote::check_first)
                };
                let body = changed.then(|| {
                    text(if *clash {
                        fm_core::t!(app_remote::edit_changed(name))
                    } else {
                        fm_core::t!(app_remote::edit_gone(name))
                    })
                });
                let go = if !*changed {
                    fm_core::t!(app_remote::edit_upload)
                } else if *clash {
                    fm_core::t!(app_remote::edit_overwrite)
                } else {
                    fm_core::t!(app_remote::edit_upload)
                };
                // 遠端那份被別人改過：主要按鈕是「另存新名」，「蓋過去」是一般按鈕。
                let overwrite = *changed && *clash;
                let id = if overwrite {
                    "edit-overwrite"
                } else {
                    "dialog-continue"
                };
                let row = buttons()
                    .child(self.cancel_button(colors, cx))
                    .child(
                        button(id, go, !overwrite, colors)
                            .on_click(cx.listener(|m, _, w, cx| m.confirm_net(w, cx)))
                            .test_support(),
                    )
                    .when(overwrite, |this| {
                        this.child(
                            button(
                                "edit-new-name",
                                fm_core::t!(app_remote::edit_new_name),
                                true,
                                colors,
                            )
                            .on_click(cx.listener(|m, _, w, cx| m.upload_as_new(w, cx)))
                            .test_support(),
                        )
                    });
                card(title, colors)
                    .children(body)
                    .child(refused_list(&[], warnings))
                    .child(row)
            }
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
                    listed.push(fm_core::t!(app_remote::and_more(count - SHOWN)));
                }
                // 標題已經有總數；只有含資料夾時才需要多說一句。
                let summary = (*folders > 0)
                    .then(|| text(fm_core::t!(app_remote::includes_folders(*folders))));
                card(fm_core::t!(app_remote::delete_title(count)), colors)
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
                            fm_core::t!(app_remote::no_recycle_gone)
                        } else {
                            fm_core::t!(app_remote::no_recycle)
                        })
                        .text_color(colors.danger),
                    )
                    .child(self.net_confirm_buttons(
                        fm_core::t!(app_remote::delete_forever),
                        colors,
                        cx,
                    ))
            }
            NetDialog::Confirm {
                ready,
                refused,
                warnings,
                clashes,
                ..
            } => card(fm_core::t!(app_remote::check_first), colors)
                .child(refused_list(refused, warnings))
                .child(text(if refused.is_empty() {
                    fm_core::t!(app_remote::ask_continue).to_owned()
                } else {
                    fm_core::t!(app_remote::others_continue((*ready).max(clashes.len())))
                }))
                .child(self.net_confirm_buttons(
                    fm_core::t!(app_remote::continue_button),
                    colors,
                    cx,
                )),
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
                    (
                        "all-skip",
                        fm_core::t!(app_remote::skip),
                        fm_core::ops::Choice::Skip,
                    ),
                    (
                        "all-keep",
                        fm_core::t!(app_remote::keep_both),
                        fm_core::ops::Choice::KeepBoth,
                    ),
                    (
                        "all-replace",
                        fm_core::t!(app_remote::replace),
                        fm_core::ops::Choice::Replace,
                    ),
                ];
                let apply_all = segments()
                    .text_size(px(SMALL))
                    .child(fm_core::t!(app_remote::apply_all))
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
                    fm_core::t!(app_remote::replace_upload)
                } else {
                    fm_core::t!(app_remote::replace_download)
                };
                card(fm_core::t!(app_remote::same_names(count)), colors)
                    .child(note(warning, colors))
                    .child(apply_all)
                    .child(list)
                    .child(self.net_confirm_buttons(
                        fm_core::t!(app_remote::continue_button),
                        colors,
                        cx,
                    ))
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
            fm_core::t!(app_remote::verb_rename)
        } else {
            fm_core::t!(app_remote::verb_create)
        };
        card(title, colors)
            // Enter 只在這裡接：整個主檔名選著的時候，打字框不一定送得出 `PressEnter`。
            .on_key_down(cx.listener(|m, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "enter" {
                    cx.stop_propagation();
                    m.confirm_name(w, cx);
                }
            }))
            .child(field(fm_core::t!(app_remote::name_label), &form.input))
            .when_some(form.error.clone(), |this, error| {
                this.child(text(error).text_color(colors.danger))
            })
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button("name-ok", fm_core::t!(app_remote::ok), true, colors)
                        .on_click(cx.listener(|m, _, w, cx| m.confirm_name(w, cx)))
                        .test_support(),
                ),
            )
    }

    pub(super) fn fetch_card(&self, fetch: &Fetch, colors: Palette, cx: &mut Context<Self>) -> Div {
        let what = match &fetch.items[..] {
            [one] => fm_core::t!(app_remote::quoted_size(
                one.path.name().unwrap_or("/"),
                one.size
                    .map_or_else(String::new, |s| fm_core::t!(app_remote::in_parentheses(
                        size_text(s)
                    )))
            )),
            items => fm_core::t!(app_remote::items_count(items.len())),
        };
        card(fm_core::t!(app_remote::ask_download), colors)
            .child(text(what))
            .child(text(fm_core::t!(app_remote::download_to_folder(
                fetch.into.to_string_lossy()
            ))))
            .child(note(fm_core::t!(app_remote::no_auto_open), colors))
            .child(
                buttons().child(self.cancel_button(colors, cx)).child(
                    button(
                        "fetch-ok",
                        fm_core::t!(app_remote::verb_download),
                        true,
                        colors,
                    )
                    .on_click(cx.listener(|m, _, w, cx| m.confirm_fetch(w, cx)))
                    .test_support(),
                ),
            )
    }

    /// 下面有沒有傳輸的清單或原因。
    pub(super) fn has_transfers(&self) -> bool {
        self.net
            .jobs
            .iter()
            .any(|j| j.stage != Stage::Asking && !j.hidden())
            || self.net.ai.iter().any(|j| j.shown())
            || !self.net.reports.is_empty()
    }

    /// 傳輸中的清單與沒成功的原因。
    pub(super) fn transfers(
        &self,
        cap: Option<f32>,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        let shown: Vec<&Transfer> = self
            .net
            .jobs
            .iter()
            .filter(|j| j.stage != Stage::Asking && !j.hidden())
            .collect();
        let ai: Vec<&AiTransfer> = self.net.ai.iter().filter(|j| j.shown()).collect();
        if !shown.is_empty() || !ai.is_empty() {
            let mut list = band(colors)
                .id("transfers")
                .max_h(px(cap.map_or(132., |room| (room - 6.).min(132.))))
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
                                .flex_wrap()
                                .justify_end()
                                .child(line(job.title.clone()).flex_1().min_w(px(160.)))
                                .when_some(fraction, |this, fraction| {
                                    this.child(progress_bar(90., Some(fraction), colors))
                                })
                                .when(
                                    job.stage == Stage::Running
                                        && job.moves_files()
                                        && !job.cancelling,
                                    |this| {
                                        let paused = job.paused;
                                        this.child(
                                            text_button(
                                                ("pause-transfer", id as usize),
                                                if paused {
                                                    fm_core::t!(app_archive::resume)
                                                } else {
                                                    fm_core::t!(app_archive::pause)
                                                },
                                                false,
                                                colors,
                                            )
                                            .on_click(cx.listener(move |m, _, _, cx| {
                                                m.pause_transfer(id, !paused, cx)
                                            }))
                                            .test_support(),
                                        )
                                    },
                                )
                                .child(
                                    text_button(
                                        ("cancel-transfer", id as usize),
                                        fm_core::t!(app_remote::cancel),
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
                    fm_core::t!(app_remote::waiting_you).to_owned()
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
                                .child(line(format!("{}{}", prefix(), job.title)).flex_1())
                                .when_some(fraction, |this, fraction| {
                                    this.child(progress_bar(90., Some(fraction), colors))
                                })
                                .child(
                                    text_button(
                                        ("cancel-ai-transfer", id as usize),
                                        fm_core::t!(app_remote::cancel),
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
                    fm_core::t!(app_remote::name_text(&name, &item.text))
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
                                    text_button(
                                        ("resume", index),
                                        fm_core::t!(app_remote::continue_button),
                                        false,
                                        colors,
                                    )
                                    .on_click(
                                        cx.listener(move |m, _, _, cx| m.resume_report(index, cx)),
                                    )
                                    .test_support(),
                                )
                            })
                            .child(
                                text_button(
                                    ("net-report-close", index),
                                    fm_core::t!(app_remote::close),
                                    false,
                                    colors,
                                )
                                .on_click(
                                    cx.listener(move |m, _, _, cx| m.close_net_report(index, cx)),
                                )
                                .test_support(),
                            ),
                    )
                    .child(lines)
                    .test_support()
                    .into_any_element(),
            );
        }
        // 矮視窗：進行中的和錯誤列一起限高，放不下用捲的。
        if let Some(room) = cap
            && !self.net.reports.is_empty()
        {
            let all = div()
                .id("transfer-errors")
                .flex_shrink_0()
                .max_h(px(room))
                .overflow_y_scroll()
                .children(parts);
            return vec![all.test_support().into_any_element()];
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
