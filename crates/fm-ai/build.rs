fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/fm.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // 系統元件只從 System32 載入，不理程式旁邊放的同名 DLL（打包時會檢查）。
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    // 版本號由 Cargo.toml 帶入。
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_language(0x0404) // 繁體中文（台灣）
        .set("FileDescription", "檔案總管 FM：AI 連線程式")
        .set("ProductName", "檔案總管 FM")
        .set("CompanyName", "Edward")
        .set("InternalName", "fm-ai")
        .set("OriginalFilename", "fm-ai.exe")
        .set_icon("../../assets/fm.ico");
    // 只嵌進執行檔本身：fm-ai 的函式庫被 fm.exe 連結，不能把資源帶過去。
    resource.compile_for("fm-ai").expect("嵌入版本資訊失敗");
}
