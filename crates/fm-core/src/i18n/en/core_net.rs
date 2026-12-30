//! fm-core 的 net、site、download（B）。

pub fn bad_remote_path() -> &'static str {
    "Not a valid remote path"
}

pub fn ai_identity() -> &'static str {
    "The server's identity is different from last time. Ask the user to check it in File Manager FM."
}

pub fn ai_certificate() -> &'static str {
    "There's a problem with the server's certificate. Ask the user to check it in File Manager FM."
}

pub fn ai_key_file() -> &'static str {
    "The key file can't be read. Ask the user to check the connection settings."
}

pub fn ai_encryption() -> &'static str {
    "The encrypted connection couldn't be set up. Ask the user to see why in File Manager FM."
}

pub fn ai_private() -> &'static str {
    "It didn't work. Ask the user to see the details in File Manager FM."
}

pub fn left_partial() -> &'static str {
    "An incomplete file was left on the server: "
}

pub fn check_server() -> &'static str {
    "Check on the server: "
}

pub fn original_gone() -> &'static str {
    "The original file is gone: "
}

pub fn kind_folder() -> &'static str {
    "Folder"
}

pub fn kind_link() -> &'static str {
    "Link"
}

pub fn kind_special() -> &'static str {
    "Special file"
}

pub fn kind_extension(extension: impl std::fmt::Display) -> String {
    format!("{extension} File")
}

pub fn kind_file() -> &'static str {
    "File"
}

pub fn need_name() -> &'static str {
    "Give this connection a name."
}

pub fn need_host() -> &'static str {
    "Enter a host name or IP address."
}

pub fn host_no_scheme() -> &'static str {
    "Enter only the host name or IP, without sftp:// or similar."
}

pub fn host_bad_chars() -> &'static str {
    "The host name can't contain spaces, slashes, or @."
}

pub fn bad_port() -> &'static str {
    "The port must be a number from 1 to 65535."
}

pub fn need_user() -> &'static str {
    "Enter a user name."
}

pub fn user_bad_chars() -> &'static str {
    "The user name has characters that can't be used."
}

pub fn key_full_path() -> &'static str {
    "Enter the full path of the key file, for example C:\\Users\\me\\.ssh\\id_ed25519."
}

pub fn bad_start() -> &'static str {
    "The start folder must start with / and can't contain \"..\"."
}

pub fn ftp_unencrypted() -> &'static str {
    "FTP isn't encrypted. Select the checkbox below to use it anyway."
}

pub fn busy_elsewhere() -> &'static str {
    "Another File Manager FM window is downloading, so this window can't download at the same time."
}
