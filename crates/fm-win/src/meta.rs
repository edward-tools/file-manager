//! 排序鍵與類型說明。

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::Foundation::LPARAM;
use windows::Win32::Globalization::{
    LCMAP_SORTKEY, LCMapStringEx, NORM_IGNORECASE, SORT_DIGITSASNUMBERS,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
};
use windows::core::PCWSTR;

use crate::path::{from_wide, wide};

/// 使用者地區設定的排序鍵，數字照大小、不分大小寫，與內建檔案總管同順序。
pub(crate) fn sort_key(name: &OsStr) -> Arc<[u8]> {
    let source: Vec<u16> = name.encode_wide().collect();
    let flags = LCMAP_SORTKEY | SORT_DIGITSASNUMBERS.0 | NORM_IGNORECASE.0;
    let map = |out: Option<&mut [u16]>| {
        // SAFETY: 地區名稱用空指標代表使用者預設；來源與輸出切片在呼叫期間有效。
        // 排序鍵的輸出大小以位元組計，傳 u16 切片長度只會少報容量，不會寫超過。
        unsafe { LCMapStringEx(PCWSTR::null(), flags, &source, out, None, None, LPARAM(0)) }
    };
    let needed = map(None).max(0) as usize;
    let mut buffer = vec![0u16; needed];
    let written = if needed == 0 {
        0
    } else {
        map(Some(&mut buffer)).max(0) as usize
    };
    buffer
        .iter()
        .flat_map(|unit| unit.to_le_bytes())
        .take(written)
        .collect()
}

/// 同副檔名共用同一份類型說明。
#[derive(Default)]
pub(crate) struct TypeNames {
    cache: Mutex<HashMap<Option<String>, Arc<str>>>,
}

impl TypeNames {
    pub(crate) fn folder(&self) -> Arc<str> {
        self.lookup(None)
    }

    pub(crate) fn file(&self, name: &OsStr) -> Arc<str> {
        self.lookup(Some(extension(name)))
    }

    fn lookup(&self, key: Option<String>) -> Arc<str> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache
            .entry(key)
            .or_insert_with_key(|key| query(key.as_deref()))
            .clone()
    }
}

/// 小寫、不含點；沒有副檔名是空字串。
pub(crate) fn extension(name: &OsStr) -> String {
    let name = name.to_string_lossy();
    match name.rfind('.') {
        Some(dot) => name[dot + 1..].to_lowercase(),
        None => String::new(),
    }
}

fn query(extension: Option<&str>) -> Arc<str> {
    let (name, attributes) = match extension {
        None => ("folder".to_string(), FILE_ATTRIBUTE_DIRECTORY),
        Some("") => ("file".to_string(), FILE_ATTRIBUTE_NORMAL),
        Some(ext) => (format!("file.{ext}"), FILE_ATTRIBUTE_NORMAL),
    };
    let name = wide(name);
    let mut info = SHFILEINFOW::default();
    // SAFETY: name 以 0 結尾；info 大小正確；USEFILEATTRIBUTES 不會開任何檔案。
    let found = unsafe {
        SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            attributes,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        )
    };
    if found == 0 {
        return Arc::from(fm_core::t!(win::type_file));
    }
    // SHFILEINFOW 是 packed，先複製出來再借用。
    let type_name = info.szTypeName;
    Arc::from(from_wide(&type_name).to_string_lossy().as_ref())
}
