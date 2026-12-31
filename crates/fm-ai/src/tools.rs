//! 工具表：MCP 名稱、命令列指令、說明與參數都從這裡來。要加工具就加一列，
//! 再在 `fm_core::remote::Ask` 加同名的要求；測試會檢查各處說明有沒有跟上。

use fm_core::t;
use serde_json::{Value, json};

/// 這個工具會不會改動什麼。決定 MCP 的提示。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// 只看。
    Look,
    /// 改狀態，重做一次結果一樣。
    Change,
    /// 每做一次多出一份東西。
    Create,
    /// 會刪掉或蓋掉原有的東西（每一次都要使用者在視窗按下執行鈕）。
    Destroy,
}

pub struct Tool {
    /// MCP 工具名稱，也是管道要求的 `cmd`。
    pub name: &'static str,
    /// `fm-ai` 的指令。
    pub command: &'static str,
    pub effect: Effect,
    pub description: fn() -> &'static str,
    pub properties: fn() -> Value,
    pub required: &'static [&'static str],
}

fn text(description: &str) -> Value {
    json!({"type": "string", "description": description})
}

fn flag(description: &str) -> Value {
    json!({"type": "boolean", "description": description})
}

fn number(description: &str) -> Value {
    json!({"type": "integer", "description": description})
}

fn replace() -> Value {
    flag(t!(ai::replace))
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "state",
        command: "state",
        effect: Effect::Look,
        description: || t!(ai::state_desc),
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "list",
        command: "list",
        effect: Effect::Look,
        description: || t!(ai::list_desc),
        properties: || json!({"folder": text(t!(ai::list_folder))}),
        required: &["folder"],
    },
    Tool {
        name: "search",
        command: "search",
        effect: Effect::Look,
        description: || t!(ai::search_desc),
        properties: || {
            json!({
                "text": text(t!(ai::search_text)),
                "under": text(t!(ai::search_under)),
            })
        },
        required: &["text"],
    },
    Tool {
        name: "open",
        command: "open",
        effect: Effect::Change,
        description: || t!(ai::open_desc),
        properties: || json!({"path": text(t!(ai::open_path))}),
        required: &["path"],
    },
    Tool {
        name: "archive_list",
        command: "archive-list",
        effect: Effect::Look,
        description: || t!(ai::archive_list_desc),
        properties: || {
            json!({
                "archive": text(t!(ai::archive_list_archive)),
                "offset": number(t!(ai::archive_list_offset)),
            })
        },
        required: &["archive"],
    },
    Tool {
        name: "hash",
        command: "hash",
        effect: Effect::Look,
        description: || t!(ai::hash_desc),
        properties: || json!({"path": text(t!(ai::hash_path))}),
        required: &["path"],
    },
    Tool {
        name: "compare",
        command: "compare",
        effect: Effect::Look,
        description: || t!(ai::compare_desc),
        properties: || {
            json!({
                "first": text(t!(ai::compare_first)),
                "second": text(t!(ai::compare_second)),
                "by_content": flag(t!(ai::compare_by_content)),
                "offset": number(t!(ai::compare_offset)),
            })
        },
        required: &["first", "second"],
    },
    Tool {
        name: "duplicates",
        command: "duplicates",
        effect: Effect::Look,
        description: || t!(ai::duplicates_desc),
        properties: || {
            json!({
                "folder": text(t!(ai::duplicates_folder)),
                "offset": number(t!(ai::duplicates_offset)),
            })
        },
        required: &["folder"],
    },
    Tool {
        name: "git_status",
        command: "git-status",
        effect: Effect::Look,
        description: || t!(ai::git_status_desc),
        properties: || {
            json!({
                "folder": text(t!(ai::git_status_folder)),
                "offset": number(t!(ai::git_status_offset)),
            })
        },
        required: &["folder"],
    },
    Tool {
        name: "who_locks",
        command: "who-locks",
        effect: Effect::Look,
        description: || t!(ai::who_locks_desc),
        properties: || json!({"file": text(t!(ai::who_locks_file))}),
        required: &["file"],
    },
    Tool {
        name: "extract",
        command: "extract",
        effect: Effect::Create,
        description: || t!(ai::extract_desc),
        properties: || {
            json!({
                "archive": text(t!(ai::extract_archive)),
                "into": text(t!(ai::extract_into)),
                "replace": replace(),
            })
        },
        required: &["archive"],
    },
    Tool {
        name: "compress",
        command: "compress",
        effect: Effect::Create,
        description: || t!(ai::compress_desc),
        properties: || {
            json!({
                "output": text(t!(ai::compress_output)),
                "sources": json!({"type": "array", "items": {"type": "string"}, "description": t!(ai::compress_sources)}),
                "replace": replace(),
            })
        },
        required: &["output", "sources"],
    },
    Tool {
        name: "image",
        command: "image",
        effect: Effect::Create,
        description: || t!(ai::image_desc),
        properties: || {
            json!({
                "sources": json!({"type": "array", "items": {"type": "string"}, "description": t!(ai::image_sources)}),
                "to": text(t!(ai::image_to)),
                "percent": number(t!(ai::image_percent)),
                "width": number(t!(ai::image_width)),
                "height": number(t!(ai::image_height)),
                "rotate": number(t!(ai::image_rotate)),
                "flip": text(t!(ai::image_flip)),
                "quality": number(t!(ai::image_quality)),
            })
        },
        required: &["sources"],
    },
    Tool {
        name: "encode",
        command: "encode",
        effect: Effect::Create,
        description: || t!(ai::encode_desc),
        properties: || {
            json!({
                "file": text(t!(ai::encode_file)),
                "to": text(t!(ai::encode_to)),
                "from": text(t!(ai::encode_from)),
                "newline": text(t!(ai::encode_newline)),
            })
        },
        required: &["file", "to"],
    },
    Tool {
        name: "split",
        command: "split",
        effect: Effect::Create,
        description: || t!(ai::split_desc),
        properties: || {
            json!({
                "file": text(t!(ai::split_file)),
                "mb": number(t!(ai::split_mb)),
            })
        },
        required: &["file", "mb"],
    },
    Tool {
        name: "join",
        command: "join",
        effect: Effect::Create,
        description: || t!(ai::join_desc),
        properties: || json!({"file": text(t!(ai::join_file))}),
        required: &["file"],
    },
    Tool {
        name: "mount",
        command: "mount",
        effect: Effect::Change,
        description: || t!(ai::mount_desc),
        properties: || json!({"iso": text(t!(ai::mount_iso))}),
        required: &["iso"],
    },
    Tool {
        name: "unmount",
        command: "unmount",
        effect: Effect::Change,
        description: || t!(ai::unmount_desc),
        properties: || json!({"iso": text(t!(ai::unmount_iso))}),
        required: &["iso"],
    },
    Tool {
        name: "remote_sites",
        command: "remote-sites",
        effect: Effect::Look,
        description: || t!(ai::remote_sites_desc),
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "remote_add",
        command: "remote-add",
        effect: Effect::Change,
        description: || t!(ai::remote_add_desc),
        properties: || {
            json!({
                "name": text(t!(ai::remote_add_name)),
                "host": text(t!(ai::remote_add_host)),
                "user": text(t!(ai::remote_add_user)),
                "port": number(t!(ai::remote_add_port)),
                "protocol": text(t!(ai::remote_add_protocol)),
                "key": text(t!(ai::remote_add_key)),
                "agent": flag(t!(ai::remote_add_agent)),
                "start": text(t!(ai::remote_add_start)),
                "direct": flag(t!(ai::remote_add_direct)),
            })
        },
        required: &["name", "host", "user"],
    },
    Tool {
        name: "remote_list",
        command: "remote-list",
        effect: Effect::Look,
        description: || t!(ai::remote_list_desc),
        properties: || {
            json!({
                "connection": text(t!(ai::remote_list_connection)),
                "folder": text(t!(ai::remote_list_folder)),
                "offset": number(t!(ai::remote_list_offset)),
            })
        },
        required: &["connection"],
    },
    Tool {
        name: "remote_download",
        command: "remote-download",
        effect: Effect::Create,
        description: || t!(ai::remote_download_desc),
        properties: || {
            json!({
                "connection": text(t!(ai::remote_download_connection)),
                "paths": json!({"type": "array", "items": {"type": "string"}, "description": t!(ai::remote_download_paths)}),
                "into": text(t!(ai::remote_download_into)),
            })
        },
        required: &["connection", "paths", "into"],
    },
    Tool {
        name: "remote_upload",
        command: "remote-upload",
        effect: Effect::Destroy,
        description: || t!(ai::remote_upload_desc),
        properties: || {
            json!({
                "connection": text(t!(ai::remote_upload_connection)),
                "sources": json!({"type": "array", "items": {"type": "string"}, "description": t!(ai::remote_upload_sources)}),
                "into": text(t!(ai::remote_upload_into)),
                "replace": flag(t!(ai::remote_upload_replace)),
            })
        },
        required: &["connection", "sources", "into"],
    },
    Tool {
        name: "remote_rename",
        command: "remote-rename",
        effect: Effect::Change,
        description: || t!(ai::remote_rename_desc),
        properties: || {
            json!({
                "connection": text(t!(ai::remote_rename_connection)),
                "path": text(t!(ai::remote_rename_path)),
                "name": text(t!(ai::remote_rename_name)),
            })
        },
        required: &["connection", "path", "name"],
    },
    Tool {
        name: "remote_delete",
        command: "remote-delete",
        effect: Effect::Destroy,
        description: || t!(ai::remote_delete_desc),
        properties: || {
            json!({
                "connection": text(t!(ai::remote_delete_connection)),
                "paths": json!({"type": "array", "items": {"type": "string"}, "description": t!(ai::remote_delete_paths)}),
            })
        },
        required: &["connection", "paths"],
    },
    Tool {
        name: "remote_move",
        command: "remote-move",
        effect: Effect::Destroy,
        description: || t!(ai::remote_move_desc),
        properties: || {
            json!({
                "connection": text(t!(ai::remote_move_connection)),
                "paths": json!({"type": "array", "items": {"type": "string"}, "description": t!(ai::remote_move_paths)}),
                "into": text(t!(ai::remote_move_into)),
                "replace": flag(t!(ai::remote_move_replace)),
            })
        },
        required: &["connection", "paths", "into"],
    },
    Tool {
        name: "propose_rename",
        command: "propose-rename",
        effect: Effect::Destroy,
        description: || t!(ai::propose_rename_desc),
        properties: || {
            json!({
                "items": json!({
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {"path": {"type": "string"}, "name": {"type": "string"}},
                        "required": ["path", "name"],
                        "additionalProperties": false,
                    },
                    "description": t!(ai::propose_rename_items),
                }),
            })
        },
        required: &["items"],
    },
    Tool {
        name: "propose_move",
        command: "propose-move",
        effect: Effect::Destroy,
        description: || t!(ai::propose_move_desc),
        properties: || {
            json!({
                "paths": json!({"type": "array", "items": {"type": "string"}, "description": t!(ai::propose_paths)}),
                "into": text(t!(ai::propose_move_into)),
                "replace": flag(t!(ai::propose_move_replace)),
            })
        },
        required: &["paths", "into"],
    },
    Tool {
        name: "propose_trash",
        command: "propose-trash",
        effect: Effect::Destroy,
        description: || t!(ai::propose_trash_desc),
        properties: || {
            json!({
                "paths": json!({"type": "array", "items": {"type": "string"}, "description": t!(ai::propose_paths)}),
            })
        },
        required: &["paths"],
    },
    Tool {
        name: "download_url",
        command: "download-url",
        effect: Effect::Create,
        description: || t!(ai::download_url_desc),
        properties: || {
            json!({
                "url": text(t!(ai::download_url_url)),
                "into": text(t!(ai::download_url_into)),
            })
        },
        required: &["url", "into"],
    },
    Tool {
        name: "space",
        command: "space",
        effect: Effect::Look,
        description: || t!(ai::space_desc),
        properties: || {
            json!({
                "folder": text(t!(ai::space_folder)),
                "limit": number(t!(ai::space_limit)),
            })
        },
        required: &["folder"],
    },
    Tool {
        name: "overview",
        command: "overview",
        effect: Effect::Look,
        description: || t!(ai::overview_desc),
        properties: || json!({"folder": text(t!(ai::space_folder))}),
        required: &["folder"],
    },
    Tool {
        name: "undo_list",
        command: "undo-list",
        effect: Effect::Look,
        description: || t!(ai::undo_list_desc),
        properties: || json!({}),
        required: &[],
    },
    Tool {
        name: "undo",
        command: "undo",
        effect: Effect::Change,
        description: || t!(ai::undo_desc),
        properties: || json!({"id": number(t!(ai::undo_id))}),
        required: &["id"],
    },
    Tool {
        name: "propose_plan",
        command: "propose-plan",
        effect: Effect::Destroy,
        description: || t!(ai::propose_plan_desc),
        properties: || {
            json!({"steps": {
                "type": "array",
                "items": {"type": "object"},
                "description": t!(ai::propose_plan_steps),
            }})
        },
        required: &["steps"],
    },
    Tool {
        name: "job",
        command: "job",
        effect: Effect::Change,
        description: || t!(ai::job_desc),
        properties: || {
            json!({
                "id": number(t!(ai::job_id)),
                "cancel": flag(t!(ai::job_cancel)),
                "wait_seconds": number(t!(ai::job_wait)),
            })
        },
        required: &["id"],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use fm_core::remote::AiSwitch;

    #[test]
    fn every_tool_but_job_belongs_to_a_switch() {
        for tool in TOOLS {
            let needs = AiSwitch::of(tool.name);
            assert_eq!(needs.is_empty(), tool.name == "job", "{}", tool.name);
        }
    }

    #[test]
    fn local_tools_that_only_look_belong_to_look() {
        for tool in TOOLS.iter().filter(|t| t.effect == Effect::Look) {
            if !tool.name.starts_with("remote_") {
                assert_eq!(AiSwitch::of(tool.name), [AiSwitch::Look], "{}", tool.name);
            }
        }
    }
}
