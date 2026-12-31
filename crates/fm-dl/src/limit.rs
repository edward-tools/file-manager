//! 全部下載加起來的總速度上限。

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Limiter {
    /// 每秒位元組；0 是不限。
    rate: AtomicU64,
    /// 下一批資料最早可以用的時間。
    next: Mutex<Option<Instant>>,
}

impl Limiter {
    pub fn set(&self, bytes_per_second: u64) {
        if self.rate.swap(bytes_per_second, Ordering::Relaxed) != bytes_per_second {
            // 照舊速度排到很後面的時間不算數，新的上限立刻生效。
            *self.next.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// 記下用掉 `bytes`，超過上限就在這裡等；`stop` 成立時提早返回。
    pub fn consume(&self, bytes: usize, stop: &dyn Fn() -> bool) {
        let rate = self.rate.load(Ordering::Relaxed);
        if rate == 0 {
            return;
        }
        let until = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            let from = next.map_or_else(Instant::now, |n| n.max(Instant::now()));
            let until = from + Duration::from_secs_f64(bytes as f64 / rate as f64);
            *next = Some(until);
            until
        };
        while !stop() && self.rate.load(Ordering::Relaxed) == rate {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            thread::sleep(left.min(Duration::from_millis(50)));
        }
    }
}
