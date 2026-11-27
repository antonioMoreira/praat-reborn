use std::ops::Range;

/// One `json_input.segments[i]`.
///
/// It stores only a token range: its text and times are derived from the
/// tokens, so the tokens stay the single source of truth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub tokens: Range<u32>,
}

impl Segment {
    #[inline]
    pub fn token_range(&self) -> Range<usize> {
        self.tokens.start as usize..self.tokens.end as usize
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }
}
