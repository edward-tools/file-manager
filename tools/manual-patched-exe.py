"""手冊截圖用：示範模式不會自己跳「AI 要求」的確認視窗。

把原始碼複製到 target/tmp/patched-src（工作區的 crates/ 不動），只改示範資料：
環境變數 FM_SHOT_AI=delete 或 upload 時，開起來幾秒後假裝 AI 提出那個要求。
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
fn shot_ask(calls: &async_channel::Sender<AppCall>, kind: &str) {
    use fm_core::net::RemotePath;
    let connection = d("家裡 NAS", "Home NAS").to_owned();
    let remote = |p: &str| RemotePath::parse(p).unwrap();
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
        _ => return,
    };
    let job = fm_core::ai_job::AiJob::new(1, "shot", String::new(), Vec::new());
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

    # 示範的本機路徑在磁碟上不存在，上傳前「位置沒被換掉」的核對會擋下，截圖時跳過。
    ai_net = SRC / "crates" / "fm-app" / "src" / "main_view" / "ai_net.rs"
    text = ai_net.read_text(encoding="utf-8").replace("\r\n", "\n")
    old = "fn local_in_place(work: &Work) -> bool {\n"
    assert text.count(old) == 1, "main_view/ai_net.rs changed"
    skip = '    if std::env::var_os("FM_SHOT_AI").is_some() {\n        return true;\n    }\n'
    ai_net.write_text(text.replace(old, old + skip), encoding="utf-8", newline="\n")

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
