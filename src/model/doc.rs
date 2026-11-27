use std::ops::Range;

use super::{Segment, Span, Token, span::join_tokens};

/// Owns every token and segment of one alignment (spaCy's `Doc`).
///
/// Tokens live in one flat, time-ordered vector so lookups are binary searches.
/// Segment text and times are always derived from the tokens.
#[derive(Debug, Clone, Default)]
pub struct Doc {
    tokens: Vec<Token>,
    segments: Vec<Segment>,
}

impl Doc {
    /// Build from already-normalized segments of `(text, start, end)` words.
    pub fn from_segments<I, W, S>(segments: I) -> Self
    where
        I: IntoIterator<Item = W>,
        W: IntoIterator<Item = (S, f64, f64)>,
        S: Into<Box<str>>,
    {
        let mut tokens = Vec::new();
        let mut segs = Vec::new();
        for (si, words) in segments.into_iter().enumerate() {
            let first = tokens.len() as u32;
            for (text, start, end) in words {
                let i = tokens.len() as u32;
                tokens.push(Token { text: text.into(), start, end, i, segment: si as u32 });
            }
            segs.push(Segment { tokens: first..tokens.len() as u32 });
        }
        Self { tokens, segments: segs }
    }

    #[inline]
    pub fn tokens(&self) -> &[Token] {
        &self.tokens
    }

    #[inline]
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    #[inline]
    pub fn token(&self, i: usize) -> &Token {
        &self.tokens[i]
    }

    pub fn span(&self, tokens: Range<u32>) -> Span<'_> {
        Span::new(self, tokens)
    }

    pub fn segment_tokens(&self, s: usize) -> &[Token] {
        &self.tokens[self.segments[s].token_range()]
    }

    pub fn segment_text(&self, s: usize) -> String {
        join_tokens(self.segment_tokens(s))
    }

    /// Segment start, derived from its first token (`None` for an empty segment).
    pub fn segment_start(&self, s: usize) -> Option<f64> {
        self.segment_tokens(s).first().map(|t| t.start)
    }

    pub fn segment_end(&self, s: usize) -> Option<f64> {
        self.segment_tokens(s).last().map(|t| t.end)
    }

    pub fn text(&self) -> String {
        (0..self.segments.len())
            .map(|s| self.segment_text(s))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn start(&self) -> Option<f64> {
        self.tokens.first().map(|t| t.start)
    }

    pub fn end(&self) -> Option<f64> {
        self.tokens.last().map(|t| t.end)
    }

    /// Index of the token whose `[start, end)` contains `t`.
    pub fn token_at(&self, t: f64) -> Option<usize> {
        // First token whose end is > t.
        let i = self.tokens.partition_point(|tok| tok.end <= t);
        (i < self.tokens.len() && self.tokens[i].start <= t).then_some(i)
    }

    /// Index of the segment whose `[start, end)` contains `t`.
    pub fn segment_at(&self, t: f64) -> Option<usize> {
        let ti = self.token_at(t);
        if let Some(ti) = ti {
            return Some(self.tokens[ti].segment as usize);
        }
        // `t` may fall in a gap between words that is still inside a segment.
        (0..self.segments.len()).find(|&s| {
            matches!((self.segment_start(s), self.segment_end(s)), (Some(a), Some(b)) if a <= t && t < b)
        })
    }

    /// Range of tokens that overlap the open interval `(t0, t1)`.
    pub fn tokens_overlapping(&self, t0: f64, t1: f64) -> Range<usize> {
        let a = self.tokens.partition_point(|tok| tok.end <= t0);
        let b = self.tokens.partition_point(|tok| tok.start < t1);
        a..b.max(a)
    }

    /// Mutable access used by [`crate::edit`] only; keeps ordering invariants there.
    pub(crate) fn tokens_mut(&mut self) -> &mut [Token] {
        &mut self.tokens
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Doc {
        Doc::from_segments([
            vec![("E", 0.0, 0.5), ("hoje", 0.5, 0.8), ("eu,", 0.8, 1.0)],
            vec![("Legal.", 1.2, 1.6)],
        ])
    }

    #[test]
    fn derived_segment_text_and_times() {
        let d = doc();
        assert_eq!(d.segment_text(0), "E hoje eu,");
        assert_eq!(d.segment_start(0), Some(0.0));
        assert_eq!(d.segment_end(0), Some(1.0));
        assert_eq!(d.segment_start(1), Some(1.2));
        assert_eq!(d.text(), "E hoje eu, Legal.");
    }

    #[test]
    fn lookups() {
        let d = doc();
        assert_eq!(d.token_at(0.0), Some(0));
        assert_eq!(d.token_at(0.5), Some(1));
        assert_eq!(d.token_at(1.1), None); // gap
        assert_eq!(d.segment_at(1.3), Some(1));
        assert_eq!(d.tokens_overlapping(0.6, 1.3), 1..4);
        assert_eq!(d.tokens_overlapping(1.05, 1.1), 3..3);
    }

    #[test]
    fn span_view() {
        let d = doc();
        let s = d.span(1..3);
        assert_eq!(s.text(), "hoje eu,");
        assert_eq!((s.start(), s.end()), (0.5, 1.0));
    }
}
