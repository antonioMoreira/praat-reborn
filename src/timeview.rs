//! The visible time window: zoom, pan and a "back" history (Praat's all/in/out/sel/bak).

/// Smallest visible window, in seconds.
pub const MIN_SPAN: f64 = 0.0005;

#[derive(Debug, Clone, PartialEq)]
pub struct TimeView {
    pub t0: f64,
    pub t1: f64,
    pub total: f64,
    history: Vec<(f64, f64)>,
}

impl TimeView {
    pub fn new(total: f64) -> Self {
        let total = total.max(MIN_SPAN);
        Self { t0: 0.0, t1: total, total, history: Vec::new() }
    }

    #[inline]
    pub fn span(&self) -> f64 {
        self.t1 - self.t0
    }

    #[inline]
    pub fn contains(&self, t: f64) -> bool {
        t >= self.t0 && t <= self.t1
    }

    /// Set the window (clamped), remembering the previous one for [`Self::back`].
    pub fn set(&mut self, a: f64, b: f64) -> bool {
        let (t0, t1) = self.clamped(a, b);
        if (t0, t1) == (self.t0, self.t1) {
            return false;
        }
        self.history.push((self.t0, self.t1));
        if self.history.len() > 256 {
            self.history.remove(0);
        }
        (self.t0, self.t1) = (t0, t1);
        true
    }

    /// Scroll without adding to history.
    pub fn pan_to(&mut self, t0: f64) -> bool {
        let span = self.span();
        let t0 = t0.clamp(0.0, (self.total - span).max(0.0));
        if t0 == self.t0 {
            return false;
        }
        (self.t0, self.t1) = (t0, t0 + span);
        true
    }

    pub fn pan_by(&mut self, dt: f64) -> bool {
        self.pan_to(self.t0 + dt)
    }

    /// Zoom by `factor` (> 1 zooms in) keeping `anchor` at the same screen position.
    pub fn zoom(&mut self, factor: f64, anchor: f64) -> bool {
        let anchor = anchor.clamp(self.t0, self.t1);
        let frac = (anchor - self.t0) / self.span();
        let span = (self.span() / factor).clamp(MIN_SPAN, self.total);
        let t0 = anchor - frac * span;
        self.set(t0, t0 + span)
    }

    pub fn all(&mut self) -> bool {
        self.set(0.0, self.total)
    }

    pub fn back(&mut self) -> bool {
        match self.history.pop() {
            Some((a, b)) => {
                (self.t0, self.t1) = (a, b);
                true
            }
            None => false,
        }
    }

    fn clamped(&self, a: f64, b: f64) -> (f64, f64) {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let span = (b - a).clamp(MIN_SPAN, self.total);
        let t0 = a.clamp(0.0, (self.total - span).max(0.0));
        (t0, t0 + span)
    }

    /// Time → x in a strip `[x0, x0 + w]`.
    #[inline]
    pub fn x_of(&self, t: f64, x0: f32, w: f32) -> f32 {
        x0 + ((t - self.t0) / self.span()) as f32 * w
    }

    /// x → time in a strip `[x0, x0 + w]` (not clamped).
    #[inline]
    pub fn t_of(&self, x: f32, x0: f32, w: f32) -> f64 {
        self.t0 + ((x - x0) / w) as f64 * self.span()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_anchor_and_back_restores() {
        let mut v = TimeView::new(30.0);
        v.zoom(2.0, 10.0);
        assert!((v.span() - 15.0).abs() < 1e-12);
        // anchor 10 was at 1/3 of the window and stays there.
        assert!(((10.0 - v.t0) / v.span() - 1.0 / 3.0).abs() < 1e-12);
        v.zoom(0.25, 10.0);
        assert_eq!((v.t0, v.t1), (0.0, 30.0)); // clamped to the sound
        v.back();
        assert!((v.span() - 15.0).abs() < 1e-12);
        v.back();
        assert_eq!((v.t0, v.t1), (0.0, 30.0));
        assert!(!v.back());
    }

    #[test]
    fn pan_is_clamped_and_mapping_round_trips() {
        let mut v = TimeView::new(10.0);
        v.set(2.0, 4.0);
        v.pan_by(100.0);
        assert_eq!((v.t0, v.t1), (8.0, 10.0));
        let x = v.x_of(9.0, 100.0, 800.0);
        assert_eq!(x, 500.0);
        assert!((v.t_of(x, 100.0, 800.0) - 9.0).abs() < 1e-9);
    }
}
