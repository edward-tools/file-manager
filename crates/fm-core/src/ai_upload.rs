//! AI 上傳要不要提醒使用者。只提醒，不擋。

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// 這段時間內累計這麼多個檔就提醒。
const WINDOW: Duration = Duration::from_secs(60);
const MANY: u64 = 20;
/// 同一條連線提醒過「傳很多」之後，這麼久內不再提醒。
const QUIET: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Line {
    /// 最近一分鐘開始的上傳：時間與檔數。
    recent: Vec<(Instant, u64)>,
    told: Option<Instant>,
}

#[derive(Default)]
pub struct Watch(HashMap<String, Line>);

impl Watch {
    /// AI 開始上傳 `files` 個檔到 `site`；`first` 是這條連線第一次。
    /// 要提醒時回傳要寫的檔數，與這些檔裡最早那一批開始的時間。
    pub fn upload(
        &mut self,
        site: &str,
        files: u64,
        first: bool,
        now: Instant,
    ) -> Option<(u64, Instant)> {
        let line = self.0.entry(site.to_owned()).or_default();
        line.recent
            .retain(|(at, _)| now.saturating_duration_since(*at) < WINDOW);
        line.recent.push((now, files));
        let total: u64 = line.recent.iter().map(|(_, n)| n).sum();
        let quiet = line
            .told
            .is_some_and(|at| now.saturating_duration_since(at) < QUIET);
        let many = total >= MANY && !quiet;
        // 第一次的提醒不算在內：之後馬上大量上傳還是要講。
        if many {
            line.told = Some(now);
        }
        let since = line.recent.first().map_or(now, |(at, _)| *at);
        (first || many).then_some((total, since))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_time_many_in_a_minute_and_once_per_ten_minutes() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut inner = Watch::default();
        let mut upload =
            |site, files, first, now| inner.upload(site, files, first, now).map(|(n, _)| n);
        assert_eq!(upload("a", 1, true, at(0)), Some(1));
        // 第一次的提醒不壓掉一分鐘內達到二十個的那一次。
        assert_eq!(upload("a", 18, false, at(20)), None);
        assert_eq!(upload("a", 1, false, at(30)), Some(20));
        // 大量上傳的提醒十分鐘內只一次。
        assert_eq!(upload("a", 100, false, at(40)), None);
        // 別條連線自己算；沒到二十個不提醒。
        assert_eq!(upload("b", 19, false, at(30)), None);
        assert_eq!(upload("b", 1, false, at(89)), Some(20));
        // 超過一分鐘的不累計。
        assert_eq!(upload("c", 19, false, at(100)), None);
        assert_eq!(upload("c", 1, false, at(160)), None);
        // 第一次就很多：算一次大量上傳的提醒。
        assert_eq!(upload("d", 30, true, at(200)), Some(30));
        assert_eq!(upload("d", 30, false, at(210)), None);
        // 過了十分鐘又可以提醒。
        assert_eq!(upload("a", 19, false, at(630)), None);
        assert_eq!(upload("a", 1, false, at(631)), Some(20));
    }

    #[test]
    fn the_time_is_when_the_counted_files_started() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut watch = Watch::default();
        assert_eq!(watch.upload("a", 5, false, at(0)), None);
        assert_eq!(watch.upload("a", 20, false, at(40)), Some((25, at(0))));
        assert_eq!(watch.upload("b", 30, true, at(70)), Some((30, at(70))));
    }
}
