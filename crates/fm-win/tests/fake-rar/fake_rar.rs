//! 測試用的假 `Rar.exe`：把收到的參數一行一個寫到自己旁邊的 `args.txt`，
//! 再把旁邊的 `result.rar` 複製成要求的輸出檔；沒有 `result.rar` 就回失敗。

fn main() {
    let arguments: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let here = std::env::current_exe().expect("自己的路徑");
    let _ = std::fs::write(here.with_file_name("args.txt"), arguments.join("\n"));
    let output = arguments
        .iter()
        .position(|a| a == "--")
        .and_then(|at| arguments.get(at + 1));
    let done =
        output.is_some_and(|out| std::fs::copy(here.with_file_name("result.rar"), out).is_ok());
    std::process::exit(i32::from(!done) * 2);
}
