fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/fm.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // 系統元件只從 System32 載入，不理程式旁邊放的同名 DLL（打包時會檢查）。
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    // 它們自己再匯入的 DLL 不受上面的旗標管：延後到 `main` 限定搜尋範圍之後才載入（見 fm-app）。
    for dll in ["crypt32", "mpr", "userenv"] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}.dll");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    // 版本號由 Cargo.toml 帶入。
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_language(0x0404) // 繁體中文（台灣）
        .set("FileDescription", "檔案總管 FM：遠端連線引擎")
        .set("ProductName", "檔案總管 FM")
        .set("CompanyName", "Edward")
        .set("InternalName", "fm-net")
        .set("OriginalFilename", "fm-net.exe")
        .set_icon("../../assets/fm.ico");
    resource.compile_for("fm-net").expect("嵌入版本資訊失敗");
}
