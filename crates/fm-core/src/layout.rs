//! 清單的幾何：每一項畫在哪裡、一個框碰到哪些、上下移一行是哪一項。
//!
//! 只做算術，不建每一項的表：一萬個檔案框選、捲動都只算用得到的那些。
//! 座標是「內容座標」：清單區左上角、還沒捲動時是 (0, 0)。

/// 沒有分組時就是一段、沒有標題。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// 「清單」檢視：由上往下排滿再換下一欄，左右捲動。
    pub sideways: bool,
    /// 沿捲動方向一行多厚（列高、縮圖格高、欄寬）。
    pub line: f32,
    /// 另一個方向一格多長（詳細＝整欄寬、縮圖＝格寬、清單＝列高）。
    pub cell: f32,
    /// 一行幾格。
    pub per_line: usize,
    /// 另一個方向第一格從哪裡開始。
    pub pad: f32,
    /// 分組標題沿捲動方向佔多厚（「清單」的標題畫在上面那一格，這裡是 0）。
    pub header: f32,
    /// 一格裡真正屬於這一項的範圍：左、上、右、下各縮多少。
    pub inset: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub fn between(a: (f32, f32), b: (f32, f32)) -> Self {
        Self {
            left: a.0.min(b.0),
            top: a.1.min(b.1),
            right: a.0.max(b.0),
            bottom: a.1.max(b.1),
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// 一段：`first` 是它第一項的列號，`count` 是看得到的項數（收合時 0）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    pub first: usize,
    pub count: usize,
    /// 沿捲動方向從哪裡開始（含標題）。
    pub start: f32,
    pub lines: usize,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub metrics: Metrics,
    pub sections: Vec<Section>,
    grouped: bool,
    total: f32,
}

impl Layout {
    /// 沒有分組的 `count` 個項目。
    pub fn flat(mut metrics: Metrics, count: usize) -> Self {
        metrics.header = 0.;
        Self::build(metrics, [count].into_iter(), false)
    }

    /// 分組：每一段看得到幾項（收合的給 0）。
    pub fn grouped(metrics: Metrics, counts: impl IntoIterator<Item = usize>) -> Self {
        Self::build(metrics, counts.into_iter(), true)
    }

    fn build(mut metrics: Metrics, counts: impl Iterator<Item = usize>, grouped: bool) -> Self {
        metrics.per_line = metrics.per_line.max(1);
        metrics.line = metrics.line.max(1.);
        metrics.cell = metrics.cell.max(1.);
        let (mut first, mut start) = (0, 0.);
        let mut sections = Vec::new();
        for count in counts {
            let mut lines = count.div_ceil(metrics.per_line);
            // 「清單」的標題畫在欄上面：收合的那一段也要佔一欄。
            if grouped && metrics.sideways {
                lines = lines.max(1);
            }
            sections.push(Section {
                first,
                count,
                start,
                lines,
            });
            first += count;
            start += metrics.header + lines as f32 * metrics.line;
        }
        Self {
            metrics,
            sections,
            grouped,
            total: start,
        }
    }

    pub fn is_grouped(&self) -> bool {
        self.grouped
    }

    /// 沿捲動方向的總長。
    pub fn total(&self) -> f32 {
        self.total
    }

    pub fn len(&self) -> usize {
        self.sections.last().map_or(0, |s| s.first + s.count)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 這一列在哪一段、第幾行、第幾格。
    pub fn position(&self, row: usize) -> Option<(usize, usize, usize)> {
        // 空的段跟下一段的 `first` 相同：取最後一個不超過 `row` 的。
        let section = self
            .sections
            .partition_point(|s| s.first <= row)
            .checked_sub(1)?;
        let s = self.sections[section];
        let at = row - s.first;
        (at < s.count).then(|| {
            (
                section,
                at / self.metrics.per_line,
                at % self.metrics.per_line,
            )
        })
    }

    fn line_start(&self, section: usize, line: usize) -> f32 {
        self.sections[section].start + self.metrics.header + line as f32 * self.metrics.line
    }

    /// 這一列沿捲動方向的起點與終點（捲到看得見用）。
    pub fn span(&self, row: usize) -> Option<(f32, f32)> {
        let (section, line, _) = self.position(row)?;
        let start = self.line_start(section, line);
        Some((start, start + self.metrics.line))
    }

    /// 這一列屬於它的範圍。
    pub fn rect(&self, row: usize) -> Option<Rect> {
        let (section, line, cell) = self.position(row)?;
        Some(self.cell_rect(section, line, cell))
    }

    fn cell_rect(&self, section: usize, line: usize, cell: usize) -> Rect {
        let m = &self.metrics;
        let main = self.line_start(section, line);
        let cross = m.pad + cell as f32 * m.cell;
        let (x, y, width, height) = if m.sideways {
            (main, cross, m.line, m.cell)
        } else {
            (cross, main, m.cell, m.line)
        };
        let [left, top, right, bottom] = m.inset;
        Rect {
            left: x + left,
            top: y + top,
            right: x + width - right,
            bottom: y + height - bottom,
        }
    }

    /// 框碰到的每一項，照列號順序。
    pub fn hits(&self, frame: Rect, mut found: impl FnMut(usize)) {
        let m = self.metrics;
        let (low, high, near, far) = if m.sideways {
            (frame.left, frame.right, frame.top, frame.bottom)
        } else {
            (frame.top, frame.bottom, frame.left, frame.right)
        };
        // 另一個方向碰得到的格子（縮排另外逐格核對）。
        let from = ((near - m.pad) / m.cell).floor().max(0.) as usize;
        let to = (((far - m.pad) / m.cell).floor() + 1.).max(0.) as usize;
        let cells = from.min(m.per_line)..to.min(m.per_line);
        for (index, section) in self.sections.iter().enumerate() {
            let items = section.start + m.header;
            let end = items + section.lines as f32 * m.line;
            if end < low || items > high || section.count == 0 {
                continue;
            }
            let first = ((low - items) / m.line).floor().max(0.) as usize;
            let last = (((high - items) / m.line).floor() + 1.).max(0.) as usize;
            for line in first..last.min(section.lines) {
                for cell in cells.clone() {
                    let at = line * m.per_line + cell;
                    if at >= section.count {
                        break;
                    }
                    let rect = self.cell_rect(index, line, cell);
                    if rect.left <= frame.right
                        && rect.right >= frame.left
                        && rect.top <= frame.bottom
                        && rect.bottom >= frame.top
                    {
                        found(section.first + at);
                    }
                }
            }
        }
    }

    /// 往前或往後移 `delta` 行，停在同一格（那一行比較短就停在最後一格）。
    /// 超出頭尾停在第一行、最後一行的同一格。
    pub fn step(&self, row: usize, delta: isize) -> usize {
        let Some((mut section, line, cell)) = self.position(row) else {
            return row;
        };
        let per = self.metrics.per_line;
        let mut line = line;
        let mut left = delta.unsigned_abs();
        let down = delta > 0;
        while left > 0 {
            let here = self.sections[section].count.div_ceil(per);
            if down && line + 1 < here {
                line += 1;
            } else if !down && line > 0 {
                line -= 1;
            } else {
                let next = if down {
                    (section + 1..self.sections.len()).find(|&s| self.sections[s].count > 0)
                } else {
                    (0..section).rev().find(|&s| self.sections[s].count > 0)
                };
                let Some(next) = next else {
                    break;
                };
                section = next;
                line = match down {
                    true => 0,
                    false => self.sections[section].count.div_ceil(per) - 1,
                };
            }
            left -= 1;
        }
        let s = self.sections[section];
        s.first + (line * per + cell).min(s.count - 1)
    }

    /// 捲動方向 `low..high` 看得到哪幾段的哪幾行（畫面只畫這些）。
    pub fn visible(&self, low: f32, high: f32) -> Vec<(usize, std::ops::Range<usize>)> {
        let m = self.metrics;
        let mut out = Vec::new();
        for (index, section) in self.sections.iter().enumerate() {
            let items = section.start + m.header;
            let end = items + section.lines as f32 * m.line;
            if end < low || section.start > high {
                continue;
            }
            let first = ((low - items) / m.line).floor().max(0.) as usize;
            let last = ((high - items) / m.line).ceil().max(0.) as usize;
            out.push((index, first.min(section.lines)..last.min(section.lines)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Metrics {
        Metrics {
            sideways: false,
            line: 20.,
            cell: 400.,
            per_line: 1,
            pad: 0.,
            header: 30.,
            inset: [8., 1., 12., 1.],
        }
    }

    fn grid() -> Metrics {
        Metrics {
            sideways: false,
            line: 100.,
            cell: 80.,
            per_line: 3,
            pad: 2.,
            header: 30.,
            inset: [0., 0., 0., 4.],
        }
    }

    fn touched(layout: &Layout, frame: Rect) -> Vec<usize> {
        let mut found = Vec::new();
        layout.hits(frame, |row| found.push(row));
        found
    }

    #[test]
    fn a_frame_takes_the_rows_it_touches() {
        let layout = Layout::flat(rows(), 100);
        assert_eq!(layout.total(), 2000.);
        assert_eq!(
            touched(&layout, Rect::between((50., 25.), (60., 65.))),
            [1, 2, 3]
        );
        // 反方向拉一樣。
        assert_eq!(
            touched(&layout, Rect::between((60., 65.), (50., 25.))),
            [1, 2, 3]
        );
        // 只在左邊縮排裡：什麼都沒碰到。
        assert!(touched(&layout, Rect::between((0., 0.), (5., 500.))).is_empty());
        // 超出最後一列不會多算。
        let bottom = Rect::between((50., 1990.), (60., 9000.));
        assert_eq!(touched(&layout, bottom), [99]);
    }

    #[test]
    fn a_frame_in_a_grid_takes_cells_on_both_axes() {
        let layout = Layout::flat(grid(), 8);
        let frame = Rect::between((90., 10.), (170., 150.));
        assert_eq!(touched(&layout, frame), [1, 2, 4, 5]);
        // 最後一行只有兩格。
        let frame = Rect::between((0., 210.), (500., 290.));
        assert_eq!(touched(&layout, frame), [6, 7]);
    }

    #[test]
    fn a_sideways_list_runs_down_then_right() {
        let metrics = Metrics {
            sideways: true,
            line: 100.,
            cell: 20.,
            per_line: 5,
            pad: 0.,
            header: 0.,
            inset: [0., 1., 0., 1.],
        };
        let layout = Layout::flat(metrics, 12);
        assert_eq!(layout.total(), 300.);
        let frame = Rect::between((50., 25.), (150., 45.));
        assert_eq!(touched(&layout, frame), [1, 2, 6, 7]);
        assert_eq!(layout.step(1, 1), 6);
        assert_eq!(layout.step(9, 1), 11);
    }

    #[test]
    fn groups_push_later_rows_down_and_collapsed_ones_hold_nothing() {
        let layout = Layout::grouped(grid(), [4, 0, 2]);
        assert_eq!(layout.len(), 6);
        // 標題 30＋兩行、標題 30、標題 30＋一行。
        assert_eq!(layout.total(), 30. + 200. + 30. + 30. + 100.);
        assert_eq!(layout.position(3), Some((0, 1, 0)));
        assert_eq!(layout.position(4), Some((2, 0, 0)));
        assert_eq!(layout.position(6), None);
        assert_eq!(layout.rect(4).unwrap().top, 290.);
        // 框蓋到標題不會選到上一段以外的東西。
        assert_eq!(
            touched(&layout, Rect::between((0., 232.), (500., 280.))),
            [0usize; 0]
        );
        assert_eq!(
            touched(&layout, Rect::between((0., 225.), (500., 295.))),
            [3, 4, 5]
        );
    }

    #[test]
    fn stepping_keeps_the_column_across_groups() {
        let layout = Layout::grouped(grid(), [4, 0, 2]);
        // 第一段：0 1 2 / 3。
        assert_eq!(layout.step(2, 1), 3);
        assert_eq!(layout.step(3, 1), 4);
        assert_eq!(layout.step(1, 1), 3);
        // 下一段第二格。
        assert_eq!(layout.step(3, -1), 0);
        assert_eq!(layout.step(5, -1), 3);
        assert_eq!(layout.step(4, -1), 3);
        assert_eq!(layout.step(0, -1), 0);
        assert_eq!(layout.step(5, 1), 5);
        assert_eq!(layout.step(0, 100), 4);
    }

    #[test]
    fn only_the_visible_lines_are_listed() {
        let layout = Layout::grouped(rows(), [50, 50]);
        let seen = layout.visible(1000., 1100.);
        assert_eq!(seen, [(0, 48..50), (1, 0..2)]);
    }
}
