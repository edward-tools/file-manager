//! 圖示與縮圖：向後端要、快取、捲走就取消。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use fm_core::api::{Bitmap, IconKey, Reply};
use gpui_kit::*;

use crate::main_view::Main;

/// 縮圖快取張數上限。4K 螢幕（100% 縮放）一整頁小縮圖約 800 張，留兩倍以上。
const THUMB_LIMIT: usize = 2000;
/// 縮圖點陣圖合計上限，大張縮圖先碰到這一條，整個程式才守得住 500 MB。
const THUMB_BYTES: usize = 128 * 1024 * 1024;
/// 畫面上沒有任何縮圖時（離開了縮圖資料夾）只留最近看過的這些：
/// 175% 縮放下約 200 張中縮圖，回去時最後看的那一頁仍然直接有圖。
const IDLE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum ImageKey {
    Icon(IconKey, u32),
    /// 檔案被覆寫後時間或大小會變，就不會拿到舊圖。
    Thumb {
        file: PathBuf,
        pixels: u32,
        modified: Option<SystemTime>,
        size: Option<u64>,
    },
}

enum Slot {
    /// 丟掉 Task 就丟掉 Receiver，後端會停手。
    Pending {
        _task: Task<()>,
        seen: u64,
    },
    /// `used`：最後一次畫到它是哪一格。
    Ready {
        image: Arc<RenderImage>,
        used: u64,
        bytes: usize,
    },
    Failed {
        used: u64,
    },
}

impl ImageKey {
    /// 一個檔案一張的（縮圖、程式與捷徑的圖示）：捲走就取消，快取有上限。
    /// 回傳它屬於哪個檔案。
    fn file(&self) -> Option<&Path> {
        match self {
            Self::Thumb { file, .. } => Some(file),
            Self::Icon(IconKey::File { path, .. } | IconKey::CustomFolder(path), _) => Some(path),
            Self::Icon(..) => None,
        }
    }
}

#[derive(Default)]
pub struct Images {
    slots: HashMap<ImageKey, Slot>,
    frame: u64,
}

/// 超過上限時要丟掉哪些：最久沒畫到的先丟，畫面上正在用的一張都不丟。
/// `done` 是（最後用到的格、位元組、鍵）。
fn victims<K>(mut done: Vec<(u64, usize, K)>, frame: u64, limit: usize) -> Vec<K> {
    let mut count = done.len();
    let mut bytes: usize = done.iter().map(|d| d.1).sum();
    if count <= THUMB_LIMIT && bytes <= limit {
        return Vec::new();
    }
    done.sort_by_key(|d| d.0);
    let mut out = Vec::new();
    for (used, size, key) in done {
        if used >= frame || (count <= THUMB_LIMIT && bytes <= limit) {
            break;
        }
        count -= 1;
        bytes -= size;
        out.push(key);
    }
    out
}

impl Images {
    /// 每次重畫時呼叫。這一格畫完、知道用到哪些圖之後才收快取：
    /// 這樣就算沒有下一格（例如過濾成空清單），離開縮圖也收得下來。
    pub fn next_frame(&mut self, window: &Window, cx: &mut Context<Main>) {
        self.frame += 1;
        cx.defer_in(window, |main, window, cx| {
            for image in main.images.trim() {
                cx.drop_image(image, Some(window));
            }
        });
    }

    /// 這一格沒再要的請求取消，超量的快取丟掉。
    /// 回傳被丟掉、要從繪圖端釋放的圖。
    fn trim(&mut self) -> Vec<Arc<RenderImage>> {
        let frame = self.frame;
        self.slots.retain(|key, slot| match slot {
            Slot::Pending { seen, .. } => key.file().is_none() || *seen >= frame,
            _ => true,
        });
        // 這一格有沒有畫任何縮圖（含還在等的）。
        let showing = self.slots.iter().any(|(key, slot)| {
            matches!(key, ImageKey::Thumb { .. })
                && match slot {
                    Slot::Ready { used, .. } | Slot::Failed { used } => *used >= frame,
                    Slot::Pending { seen, .. } => *seen >= frame,
                }
        });
        let limit = if showing { THUMB_BYTES } else { IDLE_BYTES };
        let done = self
            .slots
            .iter()
            .filter(|(key, _)| key.file().is_some())
            .filter_map(|(key, slot)| match slot {
                Slot::Ready { used, bytes, .. } => Some((*used, *bytes, key.clone())),
                Slot::Failed { used } => Some((*used, 0, key.clone())),
                Slot::Pending { .. } => None,
            })
            .collect();
        let mut dropped = Vec::new();
        for key in victims(done, frame, limit) {
            if let Some(Slot::Ready { image, .. }) = self.slots.remove(&key) {
                dropped.push(image);
            }
        }
        dropped
    }

    /// 逐檔的圖（縮圖、自己的圖示）現在佔多少位元組。
    pub fn bytes(&self) -> usize {
        self.slots
            .iter()
            .filter(|(key, _)| key.file().is_some())
            .map(|(_, slot)| match slot {
                Slot::Ready { bytes, .. } => *bytes,
                _ => 0,
            })
            .sum()
    }

    /// 離開資料夾：它的逐檔圖示（含還在等的）丟掉。
    pub fn leave(&mut self, folder: &Path, cx: &mut App) {
        for image in self.remove_icons_in(folder) {
            cx.defer(move |cx| cx.drop_image(image, None));
        }
    }

    fn remove_icons_in(&mut self, folder: &Path) -> Vec<Arc<RenderImage>> {
        let keys: Vec<ImageKey> = self
            .slots
            .keys()
            .filter(|k| {
                matches!(k, ImageKey::Icon(..)) && k.file().and_then(Path::parent) == Some(folder)
            })
            .cloned()
            .collect();
        keys.iter()
            .filter_map(|key| match self.slots.remove(key) {
                Some(Slot::Ready { image, .. }) => Some(image),
                _ => None,
            })
            .collect()
    }

    /// 這些路徑要被改動了：它們與底下還在等的要求取消、縮圖丟掉。
    /// 已經讀好的圖示留著，作業期間照原樣畫（不可以重讀，會鎖住檔案）。
    pub fn drop_under(&mut self, held: &[PathBuf], cx: &mut App) {
        let inside = |file: &Path| held.iter().any(|h| fm_core::fileops::is_under(file, h));
        self.drop_slots(
            |key, slot| {
                let keep =
                    matches!(key, ImageKey::Icon(..)) && !matches!(slot, Slot::Pending { .. });
                !keep && key.file().is_some_and(inside)
            },
            cx,
        );
    }

    /// 作業做完：自訂資料夾圖示的鍵沒有修改時間，丟掉重取，不然會一直是舊的。
    pub fn drop_custom_folders(&mut self, held: &[PathBuf], cx: &mut App) {
        let inside = |file: &Path| held.iter().any(|h| fm_core::fileops::is_under(file, h));
        self.drop_slots(
            |key, _| matches!(key, ImageKey::Icon(IconKey::CustomFolder(path), _) if inside(path)),
            cx,
        );
    }

    /// F5：這個資料夾的縮圖（含還在等的）全部丟掉重取。
    pub fn drop_folder(&mut self, folder: &Path, cx: &mut App) {
        let inside = |key: &ImageKey| key.file().is_some_and(|file| file.parent() == Some(folder));
        self.drop_slots(|key, _| inside(key), cx);
    }

    fn drop_slots(&mut self, matches: impl Fn(&ImageKey, &Slot) -> bool, cx: &mut App) {
        let keys: Vec<ImageKey> = self
            .slots
            .iter()
            .filter(|(key, slot)| matches(key, slot))
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            if let Some(Slot::Ready { image, .. }) = self.slots.remove(&key) {
                cx.defer(move |cx| cx.drop_image(image, None));
            }
        }
    }

    /// 手上有就回傳，沒有也不去要。
    pub fn cached(&mut self, key: &ImageKey) -> Option<Arc<RenderImage>> {
        match self.slots.get_mut(key) {
            Some(Slot::Ready { image, used, .. }) => {
                *used = self.frame;
                Some(image.clone())
            }
            _ => None,
        }
    }

    /// 有就回傳；沒有就用 `request` 要一次。
    pub fn get(
        &mut self,
        key: ImageKey,
        request: impl FnOnce() -> Reply<Bitmap>,
        cx: &mut Context<Main>,
    ) -> Option<Arc<RenderImage>> {
        let now = self.frame;
        match self.slots.get_mut(&key) {
            Some(Slot::Ready { image, used, .. }) => {
                *used = now;
                return Some(image.clone());
            }
            Some(Slot::Failed { used }) => {
                *used = now;
                return None;
            }
            Some(Slot::Pending { seen, .. }) => {
                *seen = now;
                return None;
            }
            None => {}
        }
        let receiver = request();
        let done = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = receiver.recv().await;
            let _ = this.update(cx, |main, cx| {
                let image = result.ok().and_then(Result::ok).and_then(render_image);
                main.images.finish(done, image);
                cx.notify();
            });
        });
        self.slots.insert(
            key,
            Slot::Pending {
                _task: task,
                seen: now,
            },
        );
        None
    }

    fn finish(&mut self, key: ImageKey, image: Option<Arc<RenderImage>>) {
        let used = self.frame;
        let slot = match image {
            Some(image) => {
                let size = image.size(0);
                let bytes = size.width.0 as usize * size.height.0 as usize * 4;
                Slot::Ready { image, used, bytes }
            }
            None => Slot::Failed { used },
        };
        self.slots.insert(key, slot);
    }

    /// F5：失敗過的可以再要一次。
    pub fn retry_failed(&mut self) {
        self.slots
            .retain(|_, slot| !matches!(slot, Slot::Failed { .. }));
    }
}

/// 接口給預乘透明度的 BGRA；GPUI 要沒預乘的。
pub fn render_image(bitmap: Bitmap) -> Option<Arc<RenderImage>> {
    let mut data = bitmap.bgra.to_vec();
    for pixel in data.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    let buffer = image::RgbaImage::from_raw(bitmap.width, bitmap.height, data)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(buffer)
    ])))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use gpui_kit::Task;

    use super::{
        Bitmap, IDLE_BYTES, IconKey, ImageKey, Images, Slot, THUMB_BYTES, THUMB_LIMIT,
        render_image, victims,
    };

    #[test]
    fn the_cache_keeps_two_screens_of_small_thumbnails() {
        // 3840×2160 的小縮圖一頁約 41 欄 × 19 列。
        let page = 41 * 19;
        let small = 64 * 64 * 4;
        let done = (0..page * 2).map(|i| (1, small, i)).collect();
        assert!(victims(done, 2, THUMB_BYTES).is_empty());
    }

    #[test]
    fn the_least_recently_drawn_thumbnails_go_first() {
        // 超過張數：最早用到的丟掉。
        let done = (0..THUMB_LIMIT + 3).map(|i| (i as u64, 1, i)).collect();
        assert_eq!(victims(done, u64::MAX, THUMB_BYTES), [0, 1, 2]);
        // 超過位元組：一樣從最舊的丟，畫面上正在用的不丟。
        let half = THUMB_BYTES / 2;
        let done = vec![(9, half, 'a'), (3, half, 'b'), (9, half, 'c')];
        assert_eq!(victims(done, 9, THUMB_BYTES), ['b']);
    }

    #[test]
    fn leaving_the_thumbnails_keeps_only_the_recent_ones() {
        let piece = IDLE_BYTES / 2;
        let done = vec![(3, piece, 'a'), (7, piece, 'b'), (8, piece, 'c')];
        assert_eq!(victims(done, 9, IDLE_BYTES), ['a']);
    }

    fn own_icons(count: usize) -> Images {
        let picture = render_image(Bitmap {
            width: 1,
            height: 1,
            bgra: vec![0; 4].into(),
        })
        .unwrap();
        let mut images = Images::default();
        for i in 0..count {
            let path = PathBuf::from(format!(r"C:\f\{i}.exe"));
            let key = if i % 2 == 0 {
                IconKey::File {
                    path,
                    modified: None,
                }
            } else {
                IconKey::CustomFolder(path)
            };
            images.finish(ImageKey::Icon(key, 16), Some(picture.clone()));
        }
        let shared = IconKey::Extension("txt".into());
        images.finish(ImageKey::Icon(shared, 16), Some(picture));
        images
    }

    #[test]
    fn icons_of_single_files_are_capped_and_shared_ones_stay() {
        let mut images = own_icons(THUMB_LIMIT * 3);
        // 剛畫過的那一格不丟；下一格起超量的丟掉。
        assert!(images.trim().is_empty());
        images.frame += 1;
        let dropped = images.trim();
        assert_eq!(dropped.len(), THUMB_LIMIT * 2);
        assert_eq!(images.slots.len(), THUMB_LIMIT + 1);
    }

    #[test]
    fn leaving_a_folder_drops_its_own_icons() {
        let mut images = own_icons(10);
        assert!(images.remove_icons_in(Path::new(r"C:\other")).is_empty());
        assert_eq!(images.remove_icons_in(Path::new(r"C:\f")).len(), 10);
        assert_eq!(images.slots.len(), 1);
    }

    #[test]
    fn a_request_nobody_draws_any_more_is_cancelled() {
        let mut images = Images::default();
        let own = ImageKey::Icon(IconKey::CustomFolder(r"C:\f\a".into()), 16);
        let shared = ImageKey::Icon(IconKey::Folder, 16);
        for key in [own.clone(), shared.clone()] {
            let pending = Slot::Pending {
                _task: Task::ready(()),
                seen: 0,
            };
            images.slots.insert(key, pending);
        }
        images.trim();
        images.frame += 1;
        images.trim();
        assert!(!images.slots.contains_key(&own));
        assert!(images.slots.contains_key(&shared));
    }

    #[test]
    fn unpremultiplies_and_rejects_bad_length() {
        let image = render_image(Bitmap {
            width: 1,
            height: 1,
            bgra: vec![50, 25, 0, 128].into(),
        })
        .unwrap();
        assert_eq!(image.as_bytes(0).unwrap(), [100, 50, 0, 128]);
        assert!(
            render_image(Bitmap {
                width: 2,
                height: 2,
                bgra: vec![0; 4].into()
            })
            .is_none()
        );
    }
}
