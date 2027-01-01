//! `fields`：清單類的回覆只留指定的欄位，讓 AI 少讀一點。只在 `fm-ai` 這一邊做，
//! 檔案總管收到的要求跟沒帶一樣；不帶 `fields` 的回覆一個位元組都不動。

use fm_core::t;
use serde_json::Value;

struct Kind {
    /// 回覆最外層的名稱（`Answer` 的種類）。
    answer: &'static str,
    /// 裡面哪幾個清單；空字串是回覆本身，`a/b` 是 `a` 每一筆裡的 `b`。
    lists: &'static [&'static str],
    /// 清單每一筆有哪些欄位。
    fields: &'static [&'static str],
}

const fn kind(
    answer: &'static str,
    lists: &'static [&'static str],
    fields: &'static [&'static str],
) -> Kind {
    Kind {
        answer,
        lists,
        fields,
    }
}

const KINDS: [Kind; 13] = [
    kind("state", &[""], &["tabs", "active_tab", "allowed", "drives"]),
    kind(
        "items",
        &["items"],
        &["path", "folder", "link", "size", "modified"],
    ),
    kind(
        "archive",
        &["entries"],
        &["path", "folder", "size", "modified", "encrypted", "problem"],
    ),
    kind(
        "folders",
        &["rows"],
        &["path", "state", "folder", "first_size", "second_size"],
    ),
    kind("duplicates", &["groups/files"], &["path", "modified"]),
    kind("git", &["entries"], &["name", "state"]),
    kind("holders", &["processes"], &["pid", "name"]),
    kind(
        "sites",
        &["sites"],
        &[
            "id",
            "name",
            "protocol",
            "host",
            "port",
            "user",
            "login",
            "start",
            "connected",
            "first_use_asks",
        ],
    ),
    kind(
        "remote",
        &["entries"],
        &["path", "kind", "size", "modified"],
    ),
    kind(
        "space",
        &["folders", "largest"],
        &["path", "files", "size", "modified"],
    ),
    kind(
        "overview",
        &["largest", "recent"],
        &["path", "size", "modified"],
    ),
    kind(
        "undos",
        &["items"],
        &[
            "id",
            "what",
            "tool",
            "task",
            "at_ms",
            "paths",
            "paths_total",
        ],
    ),
    // 兩個檔案的比對沒有清單；帶了 `fields` 也照原樣回。
    kind("compare", &[], &[]),
];

/// 這個工具可能回哪幾種清單。`job` 拿的是別的工具的結果，有清單的都可能。
fn answers(tool: &str) -> &'static [&'static str] {
    match tool {
        "state" => &["state"],
        "list" | "search" => &["items"],
        "archive_list" => &["archive"],
        "compare" => &["folders", "compare"],
        "duplicates" => &["duplicates"],
        "git_status" => &["git"],
        "who_locks" => &["holders"],
        "remote_sites" => &["sites"],
        "remote_list" => &["remote"],
        "space" => &["space"],
        "overview" => &["overview"],
        "undo_list" => &["undos"],
        "job" => &[
            "items",
            "archive",
            "folders",
            "duplicates",
            "git",
            "remote",
            "space",
            "overview",
            "compare",
        ],
        _ => &[],
    }
}

/// 這個工具收不收 `fields`。
pub fn takes(tool: &str) -> bool {
    !answers(tool).is_empty()
}

/// 這個工具可以要的欄位。
fn names(tool: &str) -> Vec<&'static str> {
    let mut all = Vec::new();
    for answer in answers(tool) {
        for kind in KINDS.iter().filter(|k| k.answer == *answer) {
            for name in kind.fields {
                if !all.contains(name) {
                    all.push(*name);
                }
            }
        }
    }
    all
}

/// 問檔案總管之前先看欄位名稱；寫錯就回清楚的原因。
pub fn check(tool: &str, wanted: &[String]) -> Result<(), String> {
    unknown(tool, wanted, &names(tool))
}

fn unknown(tool: &str, wanted: &[String], known: &[&str]) -> Result<(), String> {
    match wanted.iter().find(|w| !known.contains(&w.as_str())) {
        Some(wrong) => Err(t!(ai::no_such_field(tool, wrong, &known.join(", ")))),
        None => Ok(()),
    }
}

/// 回覆裡的清單只留 `wanted`。`job` 要看它的結果是哪一種。
pub fn apply(tool: &str, answer: &mut Value, wanted: &[String]) -> Result<(), String> {
    if wanted.is_empty() {
        return Ok(());
    }
    let Some(object) = answer.as_object_mut() else {
        return Ok(());
    };
    if let Some(job) = object.get_mut("job") {
        return match job.get_mut("result") {
            Some(result) => apply(tool, result, wanted),
            None => Ok(()),
        };
    }
    for (name, body) in object {
        let Some(kind) = KINDS.iter().find(|k| k.answer == name) else {
            continue;
        };
        if kind.lists.is_empty() {
            continue;
        }
        unknown(tool, wanted, kind.fields)?;
        let mut keep = wanted.to_vec();
        match kind.answer {
            // 解壓不出來的原因一定要看到。
            "archive" => keep.push("problem".into()),
            // 位置最多列 10 個，一共幾個要跟著。
            "undos" if wanted.iter().any(|w| w == "paths") => keep.push("paths_total".into()),
            _ => {}
        }
        for list in kind.lists {
            keep_in(body, list, &keep);
        }
    }
    Ok(())
}

fn keep_in(body: &mut Value, list: &str, wanted: &[String]) {
    let keep = |one: &mut Value| {
        if let Some(object) = one.as_object_mut() {
            object.retain(|key, _| wanted.iter().any(|w| w == key));
        }
    };
    if list.is_empty() {
        return keep(body);
    }
    let (first, rest) = list.split_once('/').unwrap_or((list, ""));
    let rows = body.get_mut(first).and_then(Value::as_array_mut);
    for one in rows.into_iter().flatten() {
        if rest.is_empty() {
            keep(one);
        } else {
            keep_in(one, rest, wanted);
        }
    }
}

#[cfg(test)]
mod tests {
    use fm_core::remote::*;
    use serde_json::json;

    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    fn cut(tool: &str, answer: Answer, wanted: &[&str]) -> Value {
        let mut value = serde_json::to_value(answer).unwrap();
        apply(tool, &mut value, &words(wanted)).unwrap();
        value
    }

    #[test]
    fn only_the_asked_fields_are_left_in_each_row() {
        let items = Answer::Items(Items {
            items: vec![Item {
                path: "p".into(),
                size: Some(3),
                ..Item::default()
            }],
            total: 1,
            partial: false,
            note: None,
        });
        assert_eq!(
            cut("list", items.clone(), &["size", "path"]),
            json!({"items": {"items": [{"path": "p", "size": 3}], "total": 1, "partial": false}})
        );
        // 不帶就原樣。
        assert_eq!(
            cut("list", items.clone(), &[]),
            serde_json::to_value(items).unwrap()
        );
    }

    #[test]
    fn nested_and_job_results_are_cut_too() {
        let found = Answer::Duplicates(Duplicates {
            groups: vec![DuplicateGroup {
                size: 1,
                count: 2,
                files: vec![DuplicateFile {
                    path: "a".into(),
                    modified: Some(1),
                }],
            }],
            ..Duplicates::default()
        });
        let job = Answer::Job(fm_core::ai_job::JobInfo {
            result: Some(Box::new(found)),
            ..Default::default()
        });
        let value = cut("job", job.clone(), &["path"]);
        let group = &value["job"]["result"]["duplicates"]["groups"][0];
        assert_eq!(group["files"], json!([{"path": "a"}]));
        assert_eq!(group["count"], 2);
        // 結果的種類沒有那一欄。
        let mut value = serde_json::to_value(job).unwrap();
        let why = apply("job", &mut value, &words(&["pid"])).unwrap_err();
        assert!(
            why.contains("pid") && why.contains("path, modified"),
            "{why}"
        );
    }

    /// 要了清單，「還有更多」與「為什麼做不到」的欄位一起留著。
    #[test]
    fn what_says_there_is_more_stays_with_its_list() {
        let mut undos = json!({"undos": {"items": [
            {"id": 1, "what": "w", "paths": ["a"], "paths_total": 30}], "note": ""}});
        apply("undo_list", &mut undos, &words(&["paths"])).unwrap();
        assert_eq!(
            undos["undos"]["items"],
            json!([{"paths": ["a"], "paths_total": 30}])
        );
        let mut archive = json!({"archive": {"entries": [
            {"path": "a", "size": 1, "problem": "p"}, {"path": "b", "size": 2}], "total": 2}});
        apply("archive_list", &mut archive, &words(&["path"])).unwrap();
        assert_eq!(
            archive["archive"]["entries"],
            json!([{"path": "a", "problem": "p"}, {"path": "b"}])
        );
    }

    #[test]
    fn a_wrong_name_lists_the_right_ones() {
        let why = check("list", &words(&["path", "sise"])).unwrap_err();
        assert!(why.contains("sise") && why.contains("path, folder, link, size, modified"));
        assert!(check("job", &words(&["sha"])).is_err());
        assert!(check("compare", &words(&["first_size"])).is_ok());
    }

    /// 欄位表跟回覆真正的欄位一樣。
    #[test]
    fn the_table_matches_what_the_answers_carry() {
        let item = serde_json::to_value(Item::default()).unwrap();
        for key in item.as_object().unwrap().keys() {
            assert!(names("list").contains(&key.as_str()), "{key}");
        }
        for tool in crate::tools::TOOLS {
            if takes(tool.name) {
                assert!(!names(tool.name).is_empty(), "{}", tool.name);
            }
        }
    }
}
