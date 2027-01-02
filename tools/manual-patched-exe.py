"""手冊截圖用：示範模式不會自己跳「AI 要求」的確認視窗。

把原始碼複製到 target/tmp/patched-src（工作區的 crates/ 不動），只改示範資料：
環境變數 FM_SHOT_AI=delete、upload、rename、fetch、startup 等時，開起來幾秒後假裝 AI 提出那個要求。
編出 target/manual-shots/fm-shot.exe。這個執行檔只拿來截圖。

用法（要經過 cargo，跟平常編譯一樣）：python tools/manual-patched-exe.py
"""
import os
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "target" / "tmp" / "patched-src"
BUILD = ROOT / "target" / "patched"

HOOK = """        applied.push(settings);
        if let Ok(kind) = std::env::var("FM_SHOT_AI") {
            if applied.len() == 1 {
                let calls = self.calls.0.clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(2500));
                    shot_ask(&calls, &kind);
                });
            }
        }
"""

ASK = """
const STARTUP: &str = r"C:\\Users\\demo\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Startup";

fn shot_ask(calls: &async_channel::Sender<AppCall>, kind: &str) {
    use fm_core::net::RemotePath;
    use fm_core::remote::Propose;
    let connection = d("家裡 NAS", "Home NAS").to_owned();
    let remote = |p: &str| RemotePath::parse(p).unwrap();
    let at = |zh: &'static str, en: &'static str| PathBuf::from(d(zh, en));
    let src = |name: &'static str, en: &'static str| {
        PathBuf::from(d(r"D:\\專案\\網站", r"D:\\Projects\\Storefront")).join(d(name, en))
    };
    let work = match kind {
        "delete" => AiWork::RemoteDelete {
            connection,
            paths: vec![
                remote(d("/home/demo/報告.pdf", "/home/demo/Report.pdf")),
                remote("/home/demo/Readme.txt"),
            ],
        },
        "upload" => AiWork::RemoteUpload {
            connection,
            sources: vec![PathBuf::from(d(
                // 要在 AI 允許的資料夾裡，不然只會被拒絕、不跳確認視窗。
                r"D:\\專案\\網站\\Readme.txt",
                r"D:\\Projects\\Storefront\\Readme.txt",
            ))],
            into: remote("/home/demo"),
            replace: true,
        },
        "rename" => AiWork::Propose(Propose::Rename(
            [
                ("IMG_0012.jpg", "IMG_0012.jpg", "2026-第三季全通路首頁橫幅定稿版本（含門市與線上活動、修改第十二次）-給設計部最後確認用.jpg", "2026 third quarter all-channel home page banner final version with store and online campaigns, revision twelve, for design sign-off.jpg"),
                ("IMG_0013.jpg", "IMG_0013.jpg", "2026-商品照.jpg", "2026 product photo.jpg"),
                ("草稿.md", "draft.md", "README.md", "README.md"),
                ("報表最終版(2).xlsx", "report final (2).xlsx", "2026-第三季報表.xlsx", "2026 Q3 quarterly sales report.xlsx"),
                ("新文字文件.txt", "New Text Document.txt", "2026-待辦事項.txt", "2026 things to do.txt"),
            ]
            .into_iter()
            .map(|(a, b, c, e)| (src(a, b), std::ffi::OsString::from(d(c, e))))
            .collect(),
        )),
        "move" => AiWork::Propose(Propose::Move {
            paths: vec![
                src("第三季全通路銷售分析與庫存週轉明細報表（含各區門市、線上商城、團購）最終確認版第十二次修改.xlsx", "Q3 all-channel sales analysis and inventory turnover detail report including regional stores, online shop and group buying, final confirmed revision twelve.xlsx"),
                src("預算.xlsx", "Budget.xlsx"),
                src("會議紀錄.docx", "Meeting notes.docx"),
            ],
            into: at(r"D:\\專案\\封存", r"D:\\Projects\\Archive"),
            replace: true,
        }),
        "trash" => AiWork::Propose(Propose::Trash(vec![
            src("舊安裝檔-報表檢視器可攜版-2025年第四季更新包（含語系檔與說明文件，請勿再使用）備份二.exe", "old-setup-report-viewer-portable-2025-fourth-quarter-update-package-with-language-files-and-manual-do-not-use-backup-2.exe"),
            src("暫存匯出.zip", "temporary export.zip"),
        ])),
        "fetch" => AiWork::DownloadUrl {
            url: "https://files.example.com/releases/2026/tools/report-viewer-portable-2026-third-quarter-update-package-with-language-files-and-user-manual-x64.zip?version=4".into(),
            into: at(r"C:\\Users\\demo\\Downloads", r"C:\\Users\\demo\\Downloads"),
        },
        "startup" => AiWork::RemoteDownload {
            connection: "NAS".into(),
            paths: Vec::new(),
            into: PathBuf::new(),
        },
        "startup-move" => AiWork::Propose(Propose::Move {
            paths: vec![src("同步工具.exe", "sync-tool.exe"), src("啟動同步.bat", "start-sync.bat")],
            into: PathBuf::from(STARTUP),
            replace: false,
        }),
        _ => return,
    };
    let tool = match kind {
        "delete" => "remote_delete",
        "upload" => "remote_upload",
        "rename" => "propose_rename",
        "move" => "propose_move",
        "trash" => "propose_trash",
        "startup" => "remote_download",
        "startup-move" => "propose_move",
        _ => "download_url",
    };
    let job = fm_core::ai_job::AiJob::new(1, tool, String::new(), Vec::new());
    if kind.starts_with("startup") {
        job.ask_startup(vec![fm_core::ai_job::StartupPlace {
            folder: PathBuf::from(STARTUP),
            names: vec![d("同步工具-開機自動同步公司共用資料夾與每日備份排程設定（測試版第十二次修改）.exe", "sync-tool-that-synchronises-the-shared-folder-at-sign-in-and-schedules-the-daily-backup-test-revision-twelve.exe").into(), d("啟動同步.bat", "start-sync.bat").into()],
            all_users: false,
        }]);
    }
    let _ = calls.try_send(AppCall::Run(AiTicket(job), work));
}
"""


def main():
    if SRC.exists():
        shutil.rmtree(SRC)
    SRC.mkdir(parents=True)
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copy2(ROOT / name, SRC / name)
    for name in ("crates", "third_party", "assets", "agent"):
        shutil.copytree(ROOT / name, SRC / name)

    services = SRC / "crates" / "fm-app" / "src" / "demo" / "services.rs"
    text = services.read_text(encoding="utf-8").replace("\r\n", "\n")
    old = "        applied.push(settings);\n"
    assert text.count(old) == 1, "demo/services.rs changed"
    services.write_text(text.replace(old, HOOK) + ASK, encoding="utf-8", newline="\n")

    # 遠端預覽的示範內容原本是一直重複的路徑，截圖換成看得懂的字。
    servers = SRC / "crates" / "fm-app" / "src" / "demo" / "servers.rs"
    text = servers.read_text(encoding="utf-8").replace("\r\n", "\n")
    old = '                let line = format!("{path}\\n");\n'
    assert text.count(old) == 1, "demo/servers.rs changed"
    servers.write_text(
        text.replace(
            old,
            '                let line = d("家裡 NAS 使用說明\\n\\n備份：每天 03:00 自動執行，放在「備份」資料夾。\\n照片：手機的相片會自動傳到「照片」。\\n文件：合約與報價單，請不要直接改檔名。\\n\\n有問題請寫在同一層的 readme.txt。\\n", "About this NAS\\n\\nBackups: every day at 3:00, in the Backup folder.\\nPhotos: phone pictures are uploaded automatically.\\nDocuments: contracts and quotes, please do not rename them.\\n").to_owned();\n',
        ).replace(".cycle()\n                    .take(size.min(limit).min(2000) as usize)", ".take(2000)"),
        encoding="utf-8",
        newline="\n",
    )

    # 示範的本機路徑在磁碟上不存在，上傳前「位置沒被換掉」的核對會擋下，截圖時跳過。
    ai_net = SRC / "crates" / "fm-app" / "src" / "main_view" / "ai_net" / "mod.rs"
    text = ai_net.read_text(encoding="utf-8").replace("\r\n", "\n")
    old = "fn local_in_place(work: &Work) -> bool {\n"
    assert text.count(old) == 1, "main_view/ai_net/mod.rs changed"
    skip = '    if std::env::var_os("FM_SHOT_AI").is_some() {\n        return true;\n    }\n'
    ai_net.write_text(text.replace(old, old + skip), encoding="utf-8", newline="\n")

    ask = SRC / "crates" / "fm-app" / "src" / "main_view" / "ai_propose.rs"
    text = ask.read_text(encoding="utf-8").replace("\r\n", "\n")
    old = "pub(super) fn stamp(path: &Path) -> Stamp {\n"
    assert text.count(old) == 1, "main_view/ai_propose.rs changed"
    fake = """    if std::env::var_os("FM_SHOT_AI").is_some() {
        let all = path.to_string_lossy();
        let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        let archived = all.contains("封存") || all.contains("Archive");
        let exists = if archived {
            name.starts_with("預算") || name.starts_with("Budget")
        } else {
            !name.starts_with("2026")
        };
        return exists.then_some((48_000, None));
    }
"""
    text = text.replace(old, old + fake)
    # 示範的「封存」不在磁碟上：讓預算那個檔看起來撞名，表上才看得到會取代的標示。
    old = "let existing = std::fs::symlink_metadata(&target).ok();"
    assert text.count(old) == 1, "main_view/ai_propose.rs changed"
    seen = """let existing = if std::env::var_os("FM_SHOT_AI").is_some() {
                    let n = name.to_string_lossy();
                    (n.starts_with("預算") || n.starts_with("Budget"))
                        .then(|| std::fs::metadata(std::env::current_exe().unwrap()).unwrap())
                } else {
                    std::fs::symlink_metadata(&target).ok()
                };"""
    ask.write_text(text.replace(old, seen), encoding="utf-8", newline="\n")

    env = dict(os.environ, CARGO_TARGET_DIR=str(BUILD))
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "-p", "fm-app"], cwd=SRC, env=env, check=True
    )
    out = ROOT / "target" / "manual-shots"
    out.mkdir(parents=True, exist_ok=True)
    shutil.copy2(BUILD / "release" / "fm.exe", out / "fm-shot.exe")
    print(out / "fm-shot.exe")


if __name__ == "__main__":
    main()
