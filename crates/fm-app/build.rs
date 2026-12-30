fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=../../assets/fm.ico");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=../../Cargo.toml");
    println!("cargo:rustc-env=FM_BUILD_DATE={}", today());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // 系統元件只從 System32 載入，不理程式旁邊放的同名 DLL（打包時會檢查）。
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    // 版本號由 Cargo.toml 帶入。
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_language(0x0404) // 繁體中文（台灣）
        .set("FileDescription", "檔案總管 FM")
        .set("ProductName", "檔案總管 FM")
        .set("CompanyName", "Edward")
        .set("InternalName", "fm")
        .set("OriginalFilename", "fm.exe")
        // 編號 1：gpui 的視窗類別就是拿這個當視窗與工作列圖示。
        .set_icon("../../assets/fm.ico")
        .set_manifest_file("app.manifest");
    resource.compile().expect("嵌入版本資訊與資訊清單失敗");
}

/// 建置當天（台灣時間）的年-月-日，「關於」視窗用。
fn today() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut days = (seconds + 8 * 3600) / 86_400;
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let february = 28 + u64::from(leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    format!("{year}-{month:02}-{:02}", days + 1)
}
