//! Time selections and the words they cover (scenarios 1.1–1.4 of the spec).

use serde::Serialize;

use crate::model::Doc;

/// Tolerance for "the selection edge sits exactly on a word boundary".
pub const EPS: f64 = 1e-9;

/// How a selection was created; useful for logging and UI highlighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SelectionOrigin {
    /// 1.1 click and drag on the waveform.
    Drag,
    /// 1.2 shift+click on the waveform.
    ShiftClick,
    /// 1.3 click on one word.
    Word { token: u32 },
    /// 1.4 click a word, then shift+click another one (inclusive).
    WordRange { first: u32, last: u32 },
    /// Click on a segment block.
    Segment { segment: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SelectedWord {
    pub word: Box<str>,
    pub start: f64,
    pub end: f64,
    pub fully_included: bool,
    #[serde(skip)]
    pub token: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Selection {
    pub start_selection: f64,
    pub end_selection: f64,
    pub duration_selection: f64,
    pub words: Vec<SelectedWord>,
    #[serde(skip)]
    pub origin: SelectionOrigin,
}

impl Selection {
    /// 1.1 / 1.2: an arbitrary time interval (order of `a` and `b` doesn't matter).
    pub fn from_times(doc: &Doc, a: f64, b: f64, origin: SelectionOrigin) -> Self {
        let (t0, t1) = if a <= b { (a, b) } else { (b, a) };
        let words = doc.tokens()[doc.tokens_overlapping(t0, t1)]
            .iter()
            .map(|t| SelectedWord {
                word: t.text.clone(),
                start: t.start,
                end: t.end,
                fully_included: t.start >= t0 - EPS && t.end <= t1 + EPS,
                token: t.i,
            })
            .collect();
        Self { start_selection: t0, end_selection: t1, duration_selection: t1 - t0, words, origin }
    }

    /// 1.3: snap to one word's boundaries.
    pub fn from_word(doc: &Doc, i: usize) -> Self {
        let t = doc.token(i);
        Self::from_times(doc, t.start, t.end, SelectionOrigin::Word { token: i as u32 })
    }

    /// 1.4: from the start of the first word to the end of the last word (either order).
    pub fn from_word_range(doc: &Doc, a: usize, b: usize) -> Self {
        let (first, last) = if a <= b { (a, b) } else { (b, a) };
        let span = doc.span(first as u32..last as u32 + 1);
        Self::from_times(
            doc,
            span.start(),
            span.end(),
            SelectionOrigin::WordRange { first: first as u32, last: last as u32 },
        )
    }

    pub fn from_segment(doc: &Doc, s: usize) -> Option<Self> {
        let (a, b) = (doc.segment_start(s)?, doc.segment_end(s)?);
        Some(Self::from_times(doc, a, b, SelectionOrigin::Segment { segment: s as u32 }))
    }

    /// Recompute the covered words after the doc changed (e.g. a boundary drag).
    pub fn refresh(&self, doc: &Doc) -> Self {
        Self::from_times(doc, self.start_selection, self.end_selection, self.origin)
    }

    #[inline]
    pub fn contains(&self, t: f64) -> bool {
        t >= self.start_selection && t <= self.end_selection
    }

    /// Emit this selection as a structured `debug` event (call once it is final).
    pub fn log(&self) {
        if tracing::enabled!(tracing::Level::DEBUG) {
            let json = serde_json::to_string(self).unwrap_or_default();
            tracing::debug!(origin = ?self.origin, selection = %json, "selection");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::Alignment;

    fn doc() -> Doc {
        Alignment::from_str("sample.json", include_str!("../tests/fixtures/sample.json")).unwrap().doc
    }

    /// Example 1 of the spec (Fig2): a free drag over part of two words.
    #[test]
    fn example_1_drag() {
        let d = doc();
        let s = Selection::from_times(&d, 2.091589, 1.149551, SelectionOrigin::Drag);
        assert_eq!(s.start_selection, 1.149551);
        assert_eq!(s.end_selection, 2.091589);
        assert!((s.duration_selection - 0.942038).abs() < 1e-9);
        let got: Vec<_> = s.words.iter().map(|w| (&*w.word, w.fully_included)).collect();
        assert_eq!(got, [("trabalho", false), ("especificamente", false)]);
        assert_eq!(s.words[0].start, 0.9585653867336168);
        assert_eq!(s.words[1].end, 2.343947505248801);
    }

    /// Example 2 of the spec (Fig4): click "hoje", shift+click "trabalho".
    #[test]
    fn example_2_word_range() {
        let d = doc();
        let s = Selection::from_word_range(&d, 3, 1);
        assert_eq!(s.start_selection, 0.4845458284471884);
        assert_eq!(s.end_selection, 1.484621983792008);
        let got: Vec<_> = s.words.iter().map(|w| (&*w.word, w.fully_included)).collect();
        assert_eq!(got, [("hoje", true), ("eu", true), ("trabalho", true)]);

        let v: serde_json::Value = serde_json::to_value(&s).unwrap();
        let keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["start_selection", "end_selection", "duration_selection", "words"]);
        let wkeys: Vec<_> = v["words"][0].as_object().unwrap().keys().cloned().collect();
        assert_eq!(wkeys, ["word", "start", "end", "fully_included"]);
    }

    /// Scenario 1.3 (Fig3): one word, snapped.
    #[test]
    fn word_click() {
        let d = doc();
        let s = Selection::from_word(&d, 4);
        assert_eq!((s.start_selection, s.end_selection), (1.484621983792008, 2.343947505248801));
        assert_eq!(s.words.len(), 1);
        assert!(s.words[0].fully_included);
    }

    #[test]
    fn selection_in_gap_has_no_words() {
        let d = doc();
        let s = Selection::from_times(&d, 5.0, 6.0, SelectionOrigin::Drag);
        assert!(s.words.is_empty());
    }
}
