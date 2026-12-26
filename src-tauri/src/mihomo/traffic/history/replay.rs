//! 时间轴按秒计算同时存在的连接峰值。只保留扫描位置仍活跃的连接，不展开整段逐秒数据。
use serde_json::{Value, json};
use std::collections::BinaryHeap;

/// 按最后观测时间倒序扫描。相同秒内曾出现的连接都计入，口径与明细一致。
pub(super) struct Overview {
    start: i64,
    end: i64,
    /// 每根柱子覆盖的秒数，最后一根可以不足此长度。
    step: usize,
    peaks: Vec<usize>,
    /// 当前柱子索引，沿时间轴从右往左推进。
    index: usize,
    /// 堆顶是最晚开始的连接。向过去移动时，优先移除当时尚未建立的连接。
    active: BinaryHeap<usize>,
    first_active: Option<usize>,
}

impl Overview {
    /// 以起始秒为原点，短时段每五秒一柱，长时段至多返回 120 根柱子。
    pub(super) fn new(start: i64, end: i64) -> Self {
        let seconds = ((end - 1) / 1000 - start / 1000 + 1) as usize;
        let step = seconds.div_ceil(120).max(5);
        let size = seconds.div_ceil(step);
        Self {
            start,
            end,
            step,
            peaks: vec![0; size],
            index: size - 1,
            active: BinaryHeap::new(),
            first_active: None,
        }
    }

    /// 移除在目标秒之后才开始的连接，包含开始秒本身。
    fn rewind(&mut self, second: usize) {
        while self.active.peek().is_some_and(|&start| start > second) {
            self.active.pop();
        }
    }

    /// 跨过没有新观测的整柱时，只需在其最后一秒统计仍然存在的长连接。
    fn advance_to(&mut self, index: usize) {
        while self.index > index {
            self.index -= 1;
            self.rewind((self.index + 1) * self.step - 1);
            self.peaks[self.index] = self.active.len();
        }
    }

    /// 逆向扫描中只有遇到新的最后观测事件，当前柱的并发峰值才可能增加。
    pub(super) fn observe(&mut self, started: i64, seen: i64) {
        let left = ((started.max(self.start) / 1000) - self.start / 1000) as usize;
        let right = ((seen.min(self.end - 1) / 1000) - self.start / 1000) as usize;
        self.first_active = Some(self.first_active.map_or(left, |s| s.min(left)));
        self.advance_to(right / self.step);
        self.rewind(right);
        self.active.push(left);
        self.peaks[self.index] = self.peaks[self.index].max(self.active.len());
    }

    /// 将跨越首段的连接计入所有剩余柱子，空时段保留零值。
    pub(super) fn finish(mut self, snapshot: i64, failed: bool) -> Value {
        self.advance_to(0);
        json!({
            "start": self.start, "end": self.end, "snapshot": snapshot, "failed": failed,
            "step": self.step, "peaks": self.peaks, "firstActive": self.first_active
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 跨越多柱的长连接、单次观测和同秒交替均与逐秒明细核对。
    #[test]
    fn peaks_match_per_second_intersections() {
        let rows = [
            (0, 100000),
            (9500, 16500),
            (14999, 15000),
            (6345, 6345),
            (5000, 5200),
        ];
        let mut overview = Overview::new(1000, 22500);
        for (start, end) in rows {
            overview.observe(start, end);
        }
        let expected: Vec<_> = (1..=22)
            .map(|s| {
                rows.iter()
                    .filter(|&&(a, b)| a < (s + 1) * 1000 && b >= s * 1000)
                    .count()
            })
            .collect::<Vec<_>>()
            .chunks(5)
            .map(|part| *part.iter().max().unwrap())
            .collect();
        assert_eq!(overview.finish(1, false)["peaks"], json!(expected));
    }

    /// 一年的回放也只分配有限的柱子，不创建数千万个逐秒计数。
    #[test]
    fn sparse_year_has_bounded_peaks() {
        let end = 365 * 86_400_000i64;
        let mut overview = Overview::new(0, end);
        overview.observe(1, end - 1);
        let result = overview.finish(1, false);
        assert_eq!(result["peaks"], json!(vec![1; 120]));
    }
}
