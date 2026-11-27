//! Boundary edits for forced-alignment review, with an undo log.

use serde::Serialize;

use crate::model::Doc;

/// Two word edges closer than this are one shared boundary (like a Praat interval boundary).
pub const SHARED_EPS: f64 = 1e-9;
/// Minimum word duration kept when dragging.
pub const MIN_WORD: f64 = 0.001;

/// A draggable boundary: the end of `left` and/or the start of `right`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Boundary {
    pub left: Option<u32>,
    pub right: Option<u32>,
}

impl Boundary {
    pub fn time(&self, doc: &Doc) -> f64 {
        match (self.left, self.right) {
            (Some(l), _) => doc.token(l as usize).end,
            (None, Some(r)) => doc.token(r as usize).start,
            (None, None) => unreachable!("boundary with no side"),
        }
    }

    /// Allowed time range for this boundary, keeping every word at least [`MIN_WORD`] long
    /// and never crossing a neighbouring boundary.
    pub fn limits(&self, doc: &Doc) -> (f64, f64) {
        let toks = doc.tokens();
        let lo = match (self.left, self.right) {
            (Some(l), _) => toks[l as usize].start + MIN_WORD,
            // A lone start edge cannot cross the previous word's end.
            (None, Some(r)) => r.checked_sub(1).map_or(0.0, |p| toks[p as usize].end),
            _ => 0.0,
        };
        let hi = match (self.left, self.right) {
            (_, Some(r)) => toks[r as usize].end - MIN_WORD,
            (Some(l), None) => toks.get(l as usize + 1).map_or(f64::INFINITY, |n| n.start),
            _ => f64::INFINITY,
        };
        (lo, hi.max(lo))
    }
}

/// Every boundary in time order. Shared edges collapse into one boundary.
pub fn boundaries(doc: &Doc) -> Vec<Boundary> {
    let toks = doc.tokens();
    let mut out = Vec::with_capacity(toks.len() + 1);
    for (i, t) in toks.iter().enumerate() {
        let shared_with_prev = i > 0 && (toks[i - 1].end - t.start).abs() <= SHARED_EPS;
        if !shared_with_prev {
            out.push(Boundary { left: None, right: Some(i as u32) });
        }
        let shared_with_next = toks.get(i + 1).is_some_and(|n| (t.end - n.start).abs() <= SHARED_EPS);
        out.push(Boundary { left: Some(i as u32), right: shared_with_next.then_some(i as u32 + 1) });
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct BoundaryEdit {
    pub boundary: Boundary,
    pub old: f64,
    pub new: f64,
}

/// Applied edits; also the undo stack.
#[derive(Debug, Default, Clone)]
pub struct EditLog {
    done: Vec<BoundaryEdit>,
}

impl EditLog {
    /// Move `b` to `t` (clamped). Returns the applied edit, or `None` if nothing changed.
    pub fn apply(&mut self, doc: &mut Doc, b: Boundary, t: f64) -> Option<BoundaryEdit> {
        let old = b.time(doc);
        let new = clamp_boundary(doc, b, t);
        if (new - old).abs() <= f64::EPSILON {
            return None;
        }
        set_boundary(doc, b, new);
        let e = BoundaryEdit { boundary: b, old, new };
        tracing::info!(edit = %serde_json::to_string(&e).unwrap_or_default(), "boundary edit");
        self.done.push(e);
        Some(e)
    }

    pub fn undo(&mut self, doc: &mut Doc) -> Option<BoundaryEdit> {
        let e = self.done.pop()?;
        set_boundary(doc, e.boundary, e.old);
        tracing::info!(edit = %serde_json::to_string(&e).unwrap_or_default(), "undo");
        Some(e)
    }

    pub fn len(&self) -> usize {
        self.done.len()
    }

    pub fn is_empty(&self) -> bool {
        self.done.is_empty()
    }

    pub fn edits(&self) -> &[BoundaryEdit] {
        &self.done
    }
}

pub fn clamp_boundary(doc: &Doc, b: Boundary, t: f64) -> f64 {
    let (lo, hi) = b.limits(doc);
    t.clamp(lo, hi)
}

/// Move a boundary without logging (used live while dragging, and by undo).
pub fn set_boundary(doc: &mut Doc, b: Boundary, t: f64) {
    let toks = doc.tokens_mut();
    if let Some(l) = b.left {
        toks[l as usize].end = t;
    }
    if let Some(r) = b.right {
        toks[r as usize].start = t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Doc {
        // a|b shared, gap, c
        Doc::from_segments([vec![("a", 0.0, 1.0), ("b", 1.0, 2.0)], vec![("c", 3.0, 4.0)]])
    }

    #[test]
    fn shared_and_lone_boundaries() {
        let b = boundaries(&doc());
        assert_eq!(
            b,
            [
                Boundary { left: None, right: Some(0) },
                Boundary { left: Some(0), right: Some(1) },
                Boundary { left: Some(1), right: None },
                Boundary { left: None, right: Some(2) },
                Boundary { left: Some(2), right: None },
            ]
        );
    }

    #[test]
    fn shared_boundary_moves_both_and_clamps() {
        let mut d = doc();
        let mut log = EditLog::default();
        let shared = Boundary { left: Some(0), right: Some(1) };
        log.apply(&mut d, shared, 1.5).unwrap();
        assert_eq!((d.token(0).end, d.token(1).start), (1.5, 1.5));
        // Clamped so "b" keeps MIN_WORD.
        let e = log.apply(&mut d, shared, 9.0).unwrap();
        assert!((e.new - (2.0 - MIN_WORD)).abs() < 1e-12);
        // Segment 0 end follows its last token.
        assert_eq!(d.segment_end(0), Some(2.0));
    }

    #[test]
    fn lone_edges_cannot_cross_gap_neighbours() {
        let mut d = doc();
        let mut log = EditLog::default();
        log.apply(&mut d, Boundary { left: Some(1), right: None }, 3.5).unwrap();
        assert_eq!(d.token(1).end, 3.0);
        log.apply(&mut d, Boundary { left: None, right: Some(2) }, 0.5);
        assert_eq!(d.token(2).start, 3.0); // already touching b's end
    }

    #[test]
    fn undo_restores() {
        let mut d = doc();
        let mut log = EditLog::default();
        let b = Boundary { left: Some(0), right: Some(1) };
        log.apply(&mut d, b, 0.7);
        log.apply(&mut d, b, 0.9);
        log.undo(&mut d);
        assert_eq!(d.token(0).end, 0.7);
        log.undo(&mut d);
        assert_eq!((d.token(0).end, d.token(1).start), (1.0, 1.0));
        assert!(log.undo(&mut d).is_none());
    }
}
