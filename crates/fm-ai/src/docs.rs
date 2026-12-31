//! 給人與 AI 看的說明。`agent\` 裡的檔案編進執行檔，跟安裝時附的是同一份來源。

use fm_core::i18n::{self, Lang};
use fm_core::remote::Refusal;
use fm_core::t;

/// `fm-ai guide`。
pub fn guide() -> &'static str {
    match i18n::lang() {
        Lang::Zh => include_str!("../../../agent/AGENT-GUIDE.md"),
        Lang::En => include_str!("../../../agent/en/AGENT-GUIDE.md"),
    }
}

/// `fm-ai skill`。
pub fn skill() -> &'static str {
    match i18n::lang() {
        Lang::Zh => include_str!("../../../agent/SKILL.md"),
        Lang::En => include_str!("../../../agent/en/SKILL.md"),
    }
}

/// `fm-ai version`。
pub const VERSION: &str = concat!("fm-ai ", env!("CARGO_PKG_VERSION"));

/// 所有指令；說明與程式的一致性由測試對照。
pub const COMMANDS: [&str; 41] = [
    "propose-plan",
    "undo-list",
    "undo",
    "space",
    "overview",
    "state",
    "list",
    "search",
    "open",
    "archive-list",
    "hash",
    "compare",
    "duplicates",
    "git-status",
    "who-locks",
    "extract",
    "compress",
    "image",
    "encode",
    "split",
    "join",
    "mount",
    "unmount",
    "job",
    "remote-sites",
    "remote-add",
    "remote-list",
    "remote-download",
    "remote-upload",
    "remote-rename",
    "remote-delete",
    "remote-move",
    "propose-rename",
    "propose-move",
    "propose-trash",
    "download-url",
    "mcp",
    "guide",
    "skill",
    "help",
    "version",
];

/// 指令寫錯時印在標準錯誤。
pub fn usage() -> &'static str {
    t!(ai::usage)
}

pub fn help() -> &'static str {
    t!(ai::help)
}

/// 失敗時的結束代碼。0 是成功、2 是指令寫錯。
pub fn exit_code(code: Refusal) -> u8 {
    match code {
        Refusal::BadRequest | Refusal::Busy | Refusal::Failed => 1,
        Refusal::NotRunning => 3,
        Refusal::AiOff => 4,
        Refusal::NotAllowed => 5,
    }
}

#[cfg(test)]
mod tests;
