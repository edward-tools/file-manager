//! 說明和程式不一致就失敗：指令、錯誤代號、結束代碼、輸出欄位、技能檔頭。

use fm_core::remote::{Answer, Refusal};
use serde_json::Value;

use super::*;

fn install() -> &'static str {
    match i18n::lang() {
        Lang::Zh => include_str!("../../../../agent/安裝到AI工具.md"),
        Lang::En => include_str!("../../../../agent/install-for-ai-tools.md"),
    }
}

/// 同一組檢查兩種語言各跑一次（只釘這條執行緒的語言）。
fn both(check: fn()) {
    for language in [Lang::Zh, Lang::En] {
        let _pinned = i18n::pin(language);
        check();
    }
}

/// 每一種錯誤代號。多了一種而沒加在這裡，下面的 `match` 會編譯不過。
fn codes() -> [(Refusal, &'static str); 6] {
    let all = [
        Refusal::NotAllowed,
        Refusal::BadRequest,
        Refusal::Busy,
        Refusal::Failed,
        Refusal::NotRunning,
        Refusal::AiOff,
    ];
    all.map(|code| {
        let name = match code {
            Refusal::NotAllowed => "not_allowed",
            Refusal::BadRequest => "bad_request",
            Refusal::Busy => "busy",
            Refusal::Failed => "failed",
            Refusal::NotRunning => "not_running",
            Refusal::AiOff => "ai_off",
        };
        (code, name)
    })
}

#[test]
fn every_document_matches_the_program_in_both_languages() {
    both(every_error_code_is_documented_with_its_exit_code);
    both(every_command_is_documented_and_no_other_is);
    both(every_tool_and_parameter_is_written_everywhere);
    both(the_output_examples_have_exactly_the_real_fields);
    both(the_skill_header_follows_the_format);
}

fn every_error_code_is_documented_with_its_exit_code() {
    for (code, name) in codes() {
        assert_eq!(serde_json::to_value(code).unwrap(), name);
        let row = format!("| `{name}` | {} |", exit_code(code));
        assert!(guide().contains(&row), "AGENT-GUIDE.md 缺 {row}");
        assert!(help().contains(name), "help 缺 {name}");
    }
}

fn every_command_is_documented_and_no_other_is() {
    for command in COMMANDS {
        let written = format!("fm-ai {command}");
        assert!(help().contains(&written), "help 缺 {written}");
        assert!(guide().contains(&written), "AGENT-GUIDE.md 缺 {written}");
        assert!(usage().contains(command), "用法缺 {command}");
    }
    for text in [help(), guide(), skill(), install()] {
        for after in text.split("fm-ai ").skip(1) {
            let word: String = after
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || *c == '-')
                .collect();
            let flag = word.starts_with('-');
            assert!(
                word.is_empty() || flag || COMMANDS.contains(&word.as_str()),
                "說明裡有不存在的指令：fm-ai {word}"
            );
        }
    }
}

fn every_tool_and_parameter_is_written_everywhere() {
    for tool in crate::tools::TOOLS {
        let name = format!("`{}`", tool.name);
        assert!(guide().contains(&name), "AGENT-GUIDE.md 缺 {name}");
        assert!(skill().contains(&name), "SKILL.md 缺 {name}");
        assert!(skill().contains(&format!("fm-ai {}", tool.command)));
        let properties = (tool.properties)();
        for parameter in properties.as_object().unwrap().keys() {
            // 命令列上是旗標或位置參數；旗標要寫在說明裡。
            const FLAGS: [&str; 26] = [
                "limit",
                "wait_seconds",
                "replace",
                "into",
                "cancel",
                "offset",
                "under",
                "by_content",
                "to",
                "from",
                "newline",
                "percent",
                "width",
                "height",
                "rotate",
                "flip",
                "quality",
                "mb",
                "host",
                "user",
                "port",
                "protocol",
                "key",
                "agent",
                "start",
                "direct",
            ];
            if FLAGS.contains(&parameter.as_str()) {
                let flag = format!("--{}", parameter.replace('_', "-"));
                for (what, text) in [("help", help()), ("GUIDE", guide()), ("USAGE", usage())] {
                    assert!(text.contains(&flag), "{what} 缺 {flag}");
                }
            }
        }
    }
    // 工作的狀態名稱跟程式一樣。
    use fm_core::ai_job::JobStatus;
    for status in [
        JobStatus::Queued,
        JobStatus::Running,
        JobStatus::WaitingUser,
        JobStatus::Paused,
        JobStatus::Done,
        JobStatus::Failed,
        JobStatus::Cancelled,
    ] {
        let name = serde_json::to_value(status).unwrap();
        let name = name.as_str().unwrap();
        assert!(guide().contains(&format!("`{name}`")), "GUIDE 缺 {name}");
        assert!(help().contains(name), "help 缺 {name}");
    }
}

/// ` ```json ` 區塊。
fn examples(text: &str) -> Vec<&str> {
    text.split("```json")
        .skip(1)
        .map(|rest| rest.split("```").next().unwrap().trim())
        .collect()
}

fn the_output_examples_have_exactly_the_real_fields() {
    let examples = examples(guide());
    assert_eq!(
        examples.len(),
        28,
        "state（本機、遠端分頁）、list、open、archive-list、hash、compare（檔案、資料夾）、duplicates、git-status、who-locks、extract、compress、轉檔類、mount、unmount、job、遠端八個、提議、下載、錯誤"
    );
    for example in examples {
        let written: Value = serde_json::from_str(example).unwrap();
        let answer: Answer = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(serde_json::to_value(answer).unwrap(), written, "{example}");
    }
}

fn the_skill_header_follows_the_format() {
    let mut parts = skill().splitn(3, "---");
    assert_eq!(parts.next(), Some(""), "檔頭要在第一行");
    let header = parts.next().unwrap();
    let field = |name: &str| {
        header
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}: ")))
            .unwrap_or_else(|| panic!("缺 {name}"))
    };
    let name = field("name");
    assert!(name.len() <= 64);
    assert!(
        name.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    );
    assert!(field("description").chars().count() <= 1024);
    assert!(
        install().contains(name),
        "安裝說明的資料夾名稱要跟 name 一樣"
    );
}
