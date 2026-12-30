//! 分段：誰下載哪一段；先做完的接手剩下最大那段的一半。純邏輯。
//! 位置一律是「起（含）－迄（不含）」。

pub type Range = (u64, u64);

#[derive(Clone, Copy, Debug)]
struct Segment {
    start: u64,
    end: u64,
    /// 下一個要寫的位置；`start..pos` 已經寫進檔案。
    pos: u64,
    taken: bool,
    failures: u32,
    /// 連續幾次網路不通；有實質進展就重新算。
    offline: u32,
}

#[derive(Debug)]
pub struct Plan {
    segments: Vec<Segment>,
    min: u64,
}

impl Plan {
    /// `done` 是已經寫好的區間，其餘成為待下載的段。
    pub fn new(total: u64, done: &[Range], min: u64) -> Plan {
        let done = merge(done.to_vec(), total);
        let mut segments: Vec<Segment> = done.iter().map(|&(a, b)| piece(a, b, b)).collect();
        let mut at = 0;
        for &(a, b) in done.iter().chain([&(total, total)]) {
            if a > at {
                segments.push(piece(at, a, at));
            }
            at = b;
        }
        segments.sort_by_key(|s| s.start);
        Plan { segments, min }
    }

    /// 領一段：先領沒人做的；沒有就把剩下最多的那段對半切。回傳段號。
    pub fn take(&mut self) -> Option<usize> {
        let free = self.segments.iter().position(|s| !s.taken && s.pos < s.end);
        let index = match free {
            Some(index) => index,
            None => self.split()?,
        };
        self.segments[index].taken = true;
        Some(index)
    }

    fn split(&mut self) -> Option<usize> {
        let (index, segment) = self
            .segments
            .iter()
            .enumerate()
            .filter(|(_, s)| s.taken)
            .max_by_key(|(_, s)| s.end - s.pos)?;
        let remaining = segment.end - segment.pos;
        // 兩半都至少要 `min`，再小就不值得多開一條。
        if remaining / 2 < self.min {
            return None;
        }
        let middle = segment.pos + remaining / 2;
        let end = segment.end;
        self.segments[index].end = middle;
        self.segments.push(piece(middle, end, middle));
        Some(self.segments.len() - 1)
    }

    /// 這一段現在要跟伺服器要的範圍。
    pub fn wanted(&self, index: usize) -> Range {
        let s = &self.segments[index];
        (s.pos, s.end)
    }

    /// 收到 `count` 位元組：回傳要寫的位置與可以寫幾個（段被別人切走的部分不寫）。
    pub fn advance(&mut self, index: usize, count: usize) -> (u64, usize) {
        let s = &mut self.segments[index];
        let at = s.pos;
        let accepted = (s.end - s.pos).min(count as u64);
        s.pos += accepted;
        (at, accepted as usize)
    }

    /// 寫檔失敗時把位置退回去。
    pub fn rewind(&mut self, index: usize, at: u64) {
        self.segments[index].pos = at;
    }

    pub fn finished(&self, index: usize) -> bool {
        let s = &self.segments[index];
        s.pos >= s.end
    }

    pub fn release(&mut self, index: usize) {
        self.segments[index].taken = false;
    }

    /// 記一次失敗，回傳這段累計幾次；有實質進展就重新算。
    pub fn failed(&mut self, index: usize, progressed: bool) -> u32 {
        let s = &mut self.segments[index];
        s.failures = if progressed { 1 } else { s.failures + 1 };
        s.failures
    }

    /// 記一次網路不通，回傳連續幾次。不算在 `failed` 的次數裡。
    pub fn offline(&mut self, index: usize, progressed: bool) -> u32 {
        let s = &mut self.segments[index];
        s.offline = if progressed { 1 } else { s.offline + 1 };
        s.offline
    }

    pub fn done(&self) -> Vec<Range> {
        let written = self.segments.iter().map(|s| (s.start, s.pos)).collect();
        merge(written, u64::MAX)
    }

    pub fn done_bytes(&self) -> u64 {
        self.segments.iter().map(|s| s.pos - s.start).sum()
    }

    pub fn complete(&self) -> bool {
        self.segments.iter().all(|s| s.pos >= s.end)
    }
}

fn piece(start: u64, end: u64, pos: u64) -> Segment {
    Segment {
        start,
        end,
        pos,
        taken: false,
        failures: 0,
        offline: 0,
    }
}

/// 排序、去掉超出範圍與空的、相連的併起來。
pub fn merge(mut ranges: Vec<Range>, total: u64) -> Vec<Range> {
    ranges.retain(|r| r.0 < r.1 && r.1 <= total);
    ranges.sort_unstable();
    let mut out: Vec<Range> = Vec::new();
    for (a, b) in ranges {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newcomers_take_half_of_the_largest_rest() {
        let mut plan = Plan::new(100, &[], 10);
        let first = plan.take().unwrap();
        assert_eq!(plan.wanted(first), (0, 100));
        plan.advance(first, 20);
        let second = plan.take().unwrap();
        assert_eq!(plan.wanted(first), (20, 60));
        assert_eq!(plan.wanted(second), (60, 100));
        // 第一條送來超過新終點的部分不寫。
        assert_eq!(plan.advance(first, 50), (20, 40));
        assert!(plan.finished(first));
        let third = plan.take().unwrap();
        assert_eq!(plan.wanted(third), (80, 100));
    }

    #[test]
    fn every_piece_is_at_least_the_minimum() {
        let mut plan = Plan::new(19, &[], 10);
        assert!(plan.take().is_some());
        assert_eq!(plan.take(), None);
        let mut plan = Plan::new(100, &[], 10);
        let taken: Vec<usize> = std::iter::from_fn(|| plan.take()).collect();
        assert!(taken.len() > 4);
        for i in taken {
            let (a, b) = plan.wanted(i);
            assert!(b - a >= 10);
        }
    }

    #[test]
    fn an_unsplittable_plan_stays_one_piece() {
        let mut plan = Plan::new(u64::MAX, &[], u64::MAX);
        assert!(plan.take().is_some());
        assert_eq!(plan.take(), None);
    }

    #[test]
    fn resume_covers_exactly_the_gaps() {
        let mut plan = Plan::new(100, &[(10, 20), (20, 30), (90, 100)], 1000);
        assert_eq!(plan.done(), vec![(10, 30), (90, 100)]);
        assert_eq!(plan.done_bytes(), 30);
        let mut wanted = Vec::new();
        while let Some(i) = plan.take() {
            wanted.push(plan.wanted(i));
            let (a, b) = plan.wanted(i);
            plan.advance(i, (b - a) as usize);
        }
        assert_eq!(wanted, vec![(0, 10), (30, 90)]);
        assert!(plan.complete());
        assert_eq!(plan.done(), vec![(0, 100)]);
    }

    #[test]
    fn released_pieces_are_taken_again_and_failures_counted() {
        let mut plan = Plan::new(50, &[], 100);
        let i = plan.take().unwrap();
        plan.advance(i, 5);
        plan.release(i);
        assert_eq!(plan.failed(i, false), 1);
        assert_eq!(plan.failed(i, false), 2);
        assert_eq!(plan.failed(i, true), 1);
        assert_eq!(plan.take(), Some(i));
        assert_eq!(plan.wanted(i), (5, 50));
    }
}
