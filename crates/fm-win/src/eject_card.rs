//! 只退讀卡機裡的一張卡：鎖住、卸下、退出媒體。
//!
//! 同一張卡上的每個分割區都鎖得到才做；鎖不到代表有程式開著上面的檔案，
//! 放開全部、什麼都不做。卸除式媒體的磁碟區不需要系統管理員權限。

use std::thread;
use std::time::Duration;

use fm_core::api::{ErrorKind, FmError};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows::Win32::System::Ioctl::{
    FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME, IOCTL_STORAGE_EJECT_MEDIA,
    IOCTL_STORAGE_MEDIA_REMOVAL, PREVENT_MEDIA_REMOVAL,
};

use crate::eject::Device;

fn error(kind: ErrorKind, message: &str) -> FmError {
    FmError {
        kind,
        message: message.into(),
        code: None,
    }
}

pub(crate) fn eject(letters: &[char]) -> Result<(), FmError> {
    let in_use = || error(ErrorKind::InUse, fm_core::t!(win::device::in_use));
    // 中途回傳時 `volumes` 收掉，已經鎖住的跟著放開。
    let mut volumes = Vec::new();
    for letter in letters {
        let volume = Device::open(&format!(r"\\.\{letter}:"), GENERIC_READ.0 | GENERIC_WRITE.0)
            .ok_or_else(in_use)?;
        // 剛放掉的監看可能還沒收完：多試幾次。
        let locked = (0..10).any(|attempt| {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(200));
            }
            volume.control(FSCTL_LOCK_VOLUME)
        });
        if !locked {
            return Err(in_use());
        }
        volumes.push(volume);
    }
    if !volumes.iter().all(|v| v.control(FSCTL_DISMOUNT_VOLUME)) {
        return Err(error(
            ErrorKind::Other,
            fm_core::t!(win::device::dismount_failed),
        ));
    }
    let Some(volume) = volumes.first() else {
        return Err(error(
            ErrorKind::Unsupported,
            fm_core::t!(win::device::not_ejectable),
        ));
    };
    let allow = PREVENT_MEDIA_REMOVAL {
        PreventMediaRemoval: false,
    };
    volume.send(IOCTL_STORAGE_MEDIA_REMOVAL, &allow);
    if volume.control(IOCTL_STORAGE_EJECT_MEDIA) {
        Ok(())
    } else {
        Err(error(
            ErrorKind::Other,
            fm_core::t!(win::device::not_ejected),
        ))
    }
}
