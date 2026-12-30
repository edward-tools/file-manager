//! 安裝測試用的安裝包：身分跟正式版完全不同（GUID、名稱、資料夾、登錄值、捷徑），
//! 裝它碰不到使用者裝著的正式版。正式打包不經過這裡。
//!
//! `testmsi <版本> <exe 資料夾> <agent 資料夾> <docs 資料夾> <fm.ico> <輸出.msi>`

use std::path::Path;

use mkmsi::{
    EXECUTABLES, Identity, Input, MANUALS, OPTIONAL_MANUALS, Source, build_as, document_names,
};
use uuid::Uuid;

const TEST: Identity = Identity {
    namespace: Uuid::from_u128(0x8c41_6e2d_0a9f_4b37_a6d5_93f1_27c4_5e0b),
    product_name: "FM 安裝測試",
    folder: "FMTEST~1|FileManagerFmTest",
    shortcut: "FMTEST|FM 安裝測試",
    shortcut_en: "FMTSEN|FM Install Test",
    shortcut_text: "FM 安裝測試",
    registry_key: "Software\\FileManagerFmTest",
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [version, exe_dir, agent_dir, docs_dir, icon, out] = args.as_slice() else {
        return Err("用法：testmsi <版本> <exe> <agent> <docs> <fm.ico> <輸出.msi>".into());
    };
    let sources = |dir: &str, names: &[&str]| -> std::io::Result<Vec<Source>> {
        names
            .iter()
            .map(|name| {
                Ok(Source {
                    name: (*name).to_string(),
                    data: std::fs::read(Path::new(dir).join(name))?,
                })
            })
            .collect()
    };
    // 使用者說明在 `docs\` 裡的檔名跟裝好之後的不一樣。
    let mut manuals: Vec<Source> = sources(docs_dir, &["安裝與使用說明.html", MANUALS[1]])?
        .into_iter()
        .zip(MANUALS)
        .map(|(source, name)| Source {
            name: name.to_string(),
            ..source
        })
        .collect();
    if Path::new(docs_dir).join(OPTIONAL_MANUALS[0]).is_file() {
        manuals.extend(sources(docs_dir, &OPTIONAL_MANUALS)?);
    }
    let msi = build_as(
        &Input {
            version: version.parse()?,
            files: &sources(exe_dir, &EXECUTABLES)?,
            documents: &sources(agent_dir, &document_names(Path::new(agent_dir)))?,
            manuals: &manuals,
            icon: &std::fs::read(icon)?,
        },
        &TEST,
    )?;
    std::fs::write(out, msi)?;
    println!(
        "{}\nProductCode {}\nUpgradeCode {}",
        out,
        TEST.product_code(version.parse()?),
        TEST.upgrade_code()
    );
    Ok(())
}
