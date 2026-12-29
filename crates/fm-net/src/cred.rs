//! Windows 認證管理員：一般類型、本機保存、名稱 `FileManagerFm:net:<id>`。

use fm_core::net::{Login, Site};
use zeroize::{Zeroize, Zeroizing};

use crate::session::{Fail, Result};

/// 密碼存放處。測試用假的。
pub trait Vault: Send + Sync {
    fn read(&self, site: &str) -> Option<Zeroizing<String>>;
    fn write(&self, site: &str, user: &str, secret: &str) -> Result<()>;
    /// 本來就沒有也算成功。
    fn delete(&self, site: &str) -> Result<()>;
}

pub fn target_name(site: &str) -> String {
    format!("FileManagerFm:net:{site}")
}

/// 這份密碼屬於哪裡。裡面的欄位都不會有換行。
fn owner(site: &Site) -> String {
    let login = match &site.login {
        Login::Password => "password".to_owned(),
        Login::Key(path) => format!("key {}", path.display()),
        Login::Agent => "agent".to_owned(),
    };
    format!(
        "{:?} {} {} {} {login}",
        site.protocol, site.port, site.host, site.user
    )
}

/// 存進認證管理員的內容：第一行記它屬於哪裡，之後是密碼。
pub fn seal(site: &Site, secret: &str) -> Zeroizing<String> {
    Zeroizing::new(format!("{}\n{secret}", owner(site)))
}

/// 對不上現在的主機、埠、協定、帳號或登入方式就當作沒有，免得密碼送到別的地方。
pub fn unseal(site: &Site, stored: &str) -> Option<Zeroizing<String>> {
    let (found, secret) = stored.split_once('\n')?;
    (found == owner(site)).then(|| Zeroizing::new(secret.to_owned()))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub struct CredentialManager;

#[cfg(windows)]
impl Vault for CredentialManager {
    fn read(&self, site: &str) -> Option<Zeroizing<String>> {
        use windows::Win32::Security::Credentials::{
            CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW,
        };
        use windows::core::PCWSTR;

        let name = wide(&target_name(site));
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: name 以 0 結尾；成功時 found 指向系統配置的結構，下面用 CredFree 釋放。
        unsafe { CredReadW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None, &mut found) }.ok()?;
        // SAFETY: CredReadW 成功，指標有效；blob 長度由結構提供。
        let secret = unsafe {
            let credential = &*found;
            let length = credential.CredentialBlobSize as usize;
            let mut units = Zeroizing::new(Vec::with_capacity(length / 2));
            if length > 0 {
                let blob = std::slice::from_raw_parts_mut(credential.CredentialBlob, length);
                units.extend(
                    blob.as_chunks::<2>()
                        .0
                        .iter()
                        .map(|b| u16::from_le_bytes([b[0], b[1]])),
                );
                blob.zeroize();
            }
            CredFree(found.cast_const().cast());
            String::from_utf16(&units).ok()
        };
        secret.map(Zeroizing::new)
    }

    fn write(&self, site: &str, user: &str, secret: &str) -> Result<()> {
        use windows::Win32::Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
        };
        use windows::core::PWSTR;

        let mut name = wide(&target_name(site));
        let mut user = wide(user);
        let mut blob = Zeroizing::new(Vec::with_capacity(secret.len() * 2));
        for unit in secret.encode_utf16() {
            blob.extend_from_slice(&unit.to_le_bytes());
        }
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: 結構裡的指標在呼叫期間有效。
        unsafe { CredWriteW(&credential, 0) }.map_err(|e| {
            Fail::other(format!(
                "密碼存不進 Windows 認證管理員（0x{:08X}）。",
                e.code().0
            ))
        })
    }

    fn delete(&self, site: &str) -> Result<()> {
        use windows::Win32::Foundation::ERROR_NOT_FOUND;
        use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
        use windows::core::PCWSTR;

        let name = wide(&target_name(site));
        // SAFETY: name 以 0 結尾。
        match unsafe { CredDeleteW(PCWSTR(name.as_ptr()), CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
            Err(e) => Err(Fail::other(format!(
                "認證管理員裡的密碼刪不掉（0x{:08X}）。",
                e.code().0
            ))),
        }
    }
}
