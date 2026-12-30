//! 用目前使用者的 Windows 資料保護（DPAPI）加密、解密。只有同一個使用者解得開；
//! 不跳任何視窗，沒有另外的密碼。

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

fn run(input: &[u8], protect: bool) -> Option<Vec<u8>> {
    let source = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(input.len()).ok()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: source 指到呼叫期間有效的資料，系統只讀；out 由系統配置。
    let done = unsafe {
        if protect {
            CryptProtectData(
                &source,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &source,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        }
    };
    done.ok()?;
    // SAFETY: 成功時 out 是系統配置的 cbData 個位元組；複製完就釋放一次。
    unsafe {
        let copied = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(out.pbData.cast())));
        Some(copied)
    }
}

pub(crate) fn protect(plain: &[u8]) -> Option<Vec<u8>> {
    run(plain, true)
}

pub(crate) fn unprotect(sealed: &[u8]) -> Option<Vec<u8>> {
    run(sealed, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_bytes_do_not_show_the_text_and_open_again() {
        let plain = br"C:\Users\someone\secret-name.txt";
        let sealed = protect(plain).unwrap();
        assert!(!sealed.windows(11).any(|w| w == b"secret-name"));
        assert_eq!(unprotect(&sealed).unwrap(), plain);
        let mut broken = sealed.clone();
        let last = broken.len() - 1;
        broken[last] ^= 1;
        assert_eq!(unprotect(&broken), None);
    }
}
