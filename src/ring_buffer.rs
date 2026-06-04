use std::collections::VecDeque;

const DEFAULT_CAPACITY: usize = 10_000;

pub struct RingBuffer {
    lines: VecDeque<String>,
    capacity: usize,
    pub scroll_offset: usize,
}

impl RingBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            lines: VecDeque::with_capacity(capacity),
            capacity,
            scroll_offset: 0,
        }
    }

    pub fn push(&mut self, line: String) {
        if self.lines.len() >= self.capacity {
            self.lines.pop_front();
            if self.scroll_offset >= self.lines.len() {
                self.scroll_offset = self.lines.len().saturating_sub(1);
            }
        }
        self.lines.push_back(line);
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Return lines visible in a viewport of `height` rows.
    /// scroll_offset=0 shows the newest lines (pinned to bottom).
    pub fn visible_lines(&self, height: usize) -> Vec<String> {
        if self.lines.is_empty() || height == 0 {
            return vec![];
        }
        let total = self.lines.len();
        let start = total.saturating_sub(self.scroll_offset + height);
        let start = start.min(total);
        let end = total.saturating_sub(self.scroll_offset);
        let end = end.min(total);
        self.lines.iter().skip(start).take(end.saturating_sub(start)).cloned().collect()
    }

    pub fn scroll_up(&mut self, amount: usize, viewport_height: usize) {
        let total = self.lines.len();
        if total <= viewport_height {
            return;
        }
        let max_offset = total - viewport_height;
        self.scroll_offset = (self.scroll_offset + amount).min(max_offset);
    }

    pub fn scroll_down(&mut self, amount: usize) {
        self.scroll_offset = self.scroll_offset.saturating_sub(amount);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll_offset = 0;
    }
}

impl Default for RingBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_CAPACITY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_push_and_len() {
        let mut buf = RingBuffer::new(3);
        buf.push("a".into());
        buf.push("b".into());
        assert_eq!(buf.len(), 2);
    }

    #[test]
    fn test_eviction_on_overflow() {
        let mut buf = RingBuffer::new(2);
        buf.push("a".into());
        buf.push("b".into());
        buf.push("c".into());
        assert_eq!(buf.len(), 2);
        let visible = buf.visible_lines(2);
        assert_eq!(visible, vec!["b", "c"]);
    }

    #[test]
    fn test_visible_bottom_pinned() {
        let mut buf = RingBuffer::new(10);
        for i in 0..5 {
            buf.push(i.to_string());
        }
        let visible = buf.visible_lines(2);
        assert_eq!(visible, vec!["3", "4"]);
    }

    #[test]
    fn test_scroll_up_shows_older() {
        let mut buf = RingBuffer::new(10);
        for i in 0..5 {
            buf.push(i.to_string());
        }
        buf.scroll_up(2, 2);
        let visible = buf.visible_lines(2);
        assert_eq!(visible, vec!["1", "2"]);
    }

    #[test]
    fn test_scroll_down_reduces_offset() {
        let mut buf = RingBuffer::new(10);
        for i in 0..5 {
            buf.push(i.to_string());
        }
        buf.scroll_up(4, 2);
        buf.scroll_down(2);
        let visible = buf.visible_lines(2);
        assert_eq!(visible, vec!["2", "3"]);
    }

    #[test]
    fn test_scroll_to_bottom() {
        let mut buf = RingBuffer::new(10);
        for i in 0..5 {
            buf.push(i.to_string());
        }
        buf.scroll_up(10, 2);
        buf.scroll_to_bottom();
        assert_eq!(buf.scroll_offset, 0);
    }

    #[test]
    fn test_empty_buffer() {
        let buf = RingBuffer::default();
        assert!(buf.visible_lines(10).is_empty());
    }

    #[test]
    fn test_scroll_offset_clamped_after_eviction() {
        let mut buf = RingBuffer::new(3);
        for i in 0..5 {
            buf.push(i.to_string());
        }
        assert_eq!(buf.scroll_offset, 0);
        buf.scroll_up(5, 2);
        assert_eq!(buf.scroll_offset, 1);
    }

    #[test]
    fn test_cannot_scroll_past_viewport() {
        let mut buf = RingBuffer::new(10);
        for i in 0..3 {
            buf.push(i.to_string());
        }
        // Buffer fits in viewport: scroll is a no-op.
        buf.scroll_up(10, 5);
        assert_eq!(buf.scroll_offset, 0);
    }

    #[test]
    fn test_scroll_clamp_at_viewport_boundary() {
        let mut buf = RingBuffer::new(10);
        for i in 0..5 {
            buf.push(i.to_string());
        }
        // viewport=3, max_offset=5-3=2. Scroll past limit.
        buf.scroll_up(10, 3);
        assert_eq!(buf.scroll_offset, 2);
        let visible = buf.visible_lines(3);
        // Should show oldest 3 lines: "0", "1", "2"
        assert_eq!(visible, vec!["0", "1", "2"]);
    }
}
