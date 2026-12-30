//! fm-core 的 net、site、download（B）。

pub fn bad_remote_path() -> &'static str {
    "不是有效的遠端路徑"
}

pub fn ai_identity() -> &'static str {
    "主機的身分跟上次不一樣，請使用者在檔案總管確認。"
}

pub fn ai_certificate() -> &'static str {
    "伺服器的憑證有問題，請使用者在檔案總管確認。"
}

pub fn ai_key_file() -> &'static str {
    "金鑰檔讀不到，請使用者檢查連線設定。"
}

pub fn ai_encryption() -> &'static str {
    "加密連線沒有建立，請使用者在檔案總管查看原因。"
}

pub fn ai_private() -> &'static str {
    "沒有做成，詳細原因請使用者在檔案總管查看。"
}

pub fn left_partial() -> &'static str {
    "伺服器上留下不完整的檔案："
}

pub fn check_server() -> &'static str {
    "請到伺服器上檢查："
}

pub fn original_gone() -> &'static str {
    "原檔已經不在："
}

pub fn kind_folder() -> &'static str {
    "資料夾"
}

pub fn kind_link() -> &'static str {
    "連結"
}

pub fn kind_special() -> &'static str {
    "特殊檔案"
}

pub fn kind_extension(extension: impl std::fmt::Display) -> String {
    format!("{} 檔案", extension)
}

pub fn kind_file() -> &'static str {
    "檔案"
}

pub fn need_name() -> &'static str {
    "請幫這個連線取個名稱。"
}

pub fn need_host() -> &'static str {
    "請填主機名稱或 IP。"
}

pub fn host_no_scheme() -> &'static str {
    "主機只填名稱或 IP，不用打 sftp:// 這類開頭。"
}

pub fn host_bad_chars() -> &'static str {
    "主機名稱裡不能有空白、斜線或 @。"
}

pub fn bad_port() -> &'static str {
    "埠要填 1～65535 的數字。"
}

pub fn need_user() -> &'static str {
    "請填帳號。"
}

pub fn user_bad_chars() -> &'static str {
    "帳號裡有不能用的字元。"
}

pub fn key_full_path() -> &'static str {
    "請填金鑰檔的完整路徑，例如 C:\\Users\\我\\.ssh\\id_ed25519。"
}

pub fn bad_start() -> &'static str {
    "連上後開的資料夾要用 / 開頭，而且不能有「..」。"
}

pub fn ftp_unencrypted() -> &'static str {
    "FTP 沒有加密。要用的話請勾選下面那一項。"
}

pub fn busy_elsewhere() -> &'static str {
    "另一個檔案總管視窗正在下載，這個視窗不能同時下載。"
}
