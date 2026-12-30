//! 傳送到：把項目「放」到目標上，跟 Windows 的做法一樣由目標自己處理。
//! 只准複製與建立連結，不准搬移。

use std::path::{Path, PathBuf};

use fm_core::api::{ErrorKind, FmError};
use windows::Win32::Foundation::POINTL;
use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget};
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::{BHID_SFUIObject, IShellItem, SHCreateItemFromParsingName};
use windows::core::PCWSTR;

use crate::path::wide;
use crate::{error, shell};

pub(crate) fn send_to(target: &Path, items: &[PathBuf]) -> Result<(), FmError> {
    let failed = |e: windows::core::Error| error::from_windows(&e);
    let data = shell::data_object(items)?;
    let name = wide(shell::plain(target)?);
    // Ctrl 加左鍵＝複製；就算目標不理它，允許的動作裡也沒有搬移。
    let keys = MODIFIERKEYS_FLAGS(MK_LBUTTON.0 | MK_CONTROL.0);
    let allowed = DROPEFFECT_COPY | DROPEFFECT_LINK;
    let point = POINTL::default();
    // SAFETY: STA 執行緒上的 COM 物件；name 以 0 結尾。
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).map_err(failed)?;
        let drop: IDropTarget = item.BindToHandler(None, &BHID_SFUIObject).map_err(failed)?;
        let mut effect = allowed;
        drop.DragEnter(&data, keys, point, &mut effect)
            .map_err(failed)?;
        if effect == DROPEFFECT_NONE {
            let _ = drop.DragLeave();
            return Err(error::new(
                ErrorKind::Unsupported,
                fm_core::t!(win::ops::target_refuses),
            ));
        }
        let mut effect = allowed;
        drop.Drop(&data, keys, point, &mut effect).map_err(failed)
    }
}
