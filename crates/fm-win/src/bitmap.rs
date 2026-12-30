//! GDI 的 HICON／HBITMAP → 預乘 BGRA。

use std::ffi::c_void;

use fm_core::api::{Bitmap, FmError};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDIBits, GetObjectW, HBITMAP, HDC,
    SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{DI_FLAGS, DI_MASK, DI_NORMAL, DrawIconEx, HICON};

use crate::error;

struct Dc(HDC);

impl Dc {
    fn new() -> Self {
        // SAFETY: 建立記憶體 DC，不需要參數。
        Dc(unsafe { CreateCompatibleDC(None) })
    }
}

impl Drop for Dc {
    fn drop(&mut self) {
        // SAFETY: 自己建的 DC，只刪一次（DeleteDC 不是刪檔案）。
        let _ = unsafe { DeleteDC(self.0) };
    }
}

pub(crate) struct OwnedBitmap(pub(crate) HBITMAP);

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        // SAFETY: 擁有這個 GDI 物件，只釋放一次。
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

fn top_down(width: u32, height: u32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn draw(icon: HICON, size: u32, flags: DI_FLAGS) -> Result<Vec<u8>, FmError> {
    let dc = Dc::new();
    let info = top_down(size, size);
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: info 有效；bits 由系統填入指向 size*size*4 位元組的記憶體。
    let section = OwnedBitmap(
        unsafe { CreateDIBSection(Some(dc.0), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .map_err(|e| error::from_windows(&e))?,
    );
    // SAFETY: DC 與 bitmap 有效；畫完先換回原本的物件，再讀像素。
    unsafe {
        let previous = SelectObject(dc.0, section.0.into());
        let drawn = DrawIconEx(dc.0, 0, 0, icon, size as i32, size as i32, 0, None, flags);
        let _ = GdiFlush();
        SelectObject(dc.0, previous);
        drawn.map_err(|e| error::from_windows(&e))?;
        Ok(std::slice::from_raw_parts(bits.cast::<u8>(), (size * size * 4) as usize).to_vec())
    }
}

pub(crate) fn from_icon(icon: HICON, size: u32) -> Result<Bitmap, FmError> {
    let mut pixels = draw(icon, size, DI_NORMAL)?;
    // 沒有透明色版的舊圖示：用遮罩決定哪裡不透明。
    if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
        let mask = draw(icon, size, DI_MASK)?;
        for (pixel, mask) in pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(mask.as_chunks::<4>().0)
        {
            if mask[0] == 0 {
                pixel[3] = 255;
            } else {
                pixel.fill(0);
            }
        }
    }
    Ok(Bitmap {
        width: size,
        height: size,
        bgra: pixels.into(),
    })
}

pub(crate) fn from_hbitmap(bitmap: &OwnedBitmap) -> Result<Bitmap, FmError> {
    let failed = || {
        error::new(
            fm_core::api::ErrorKind::Other,
            fm_core::t!(win::thumbnail_pixels),
        )
    };
    let mut shape = BITMAP::default();
    // SAFETY: 輸出大小與 BITMAP 一致。
    let got = unsafe {
        GetObjectW(
            bitmap.0.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut shape).cast()),
        )
    };
    if got == 0 || shape.bmWidth <= 0 || shape.bmHeight == 0 {
        return Err(failed());
    }
    let (width, height) = (shape.bmWidth as u32, shape.bmHeight.unsigned_abs());
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    let mut info = top_down(width, height);
    let dc = Dc::new();
    // SAFETY: pixels 大小正好是 width*height*4，對應 info 描述的 32 位元格式。
    let lines = unsafe {
        GetDIBits(
            dc.0,
            bitmap.0,
            0,
            height,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        return Err(failed());
    }
    let opaque = pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        if opaque {
            pixel[3] = 255;
        } else {
            // 保證符合預乘格式。
            let alpha = pixel[3];
            for channel in &mut pixel[..3] {
                *channel = (*channel).min(alpha);
            }
        }
    }
    Ok(Bitmap {
        width,
        height,
        bgra: pixels.into(),
    })
}
