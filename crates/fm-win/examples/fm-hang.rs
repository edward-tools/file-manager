//! 測試用：什麼都不回、只會空等的「工作行程」。

fn main() {
    std::thread::sleep(std::time::Duration::from_secs(60));
}
