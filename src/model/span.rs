use std::ops::Range;

use super::{Doc, Token};

/// A borrowed view over a contiguous run of tokens (spaCy's `Span`).
#[derive(Debug, Clone, Copy)]
pub struct Span<'a> {
    doc: &'a Doc,
    start: u32,
    end: u32,
}

impl<'a> Span<'a> {
    /// `tokens` must be a non-empty, in-bounds range.
    pub fn new(doc: &'a Doc, tokens: Range<u32>) -> Self {
        assert!(tokens.start < tokens.end, "empty span");
        assert!(tokens.end as usize <= doc.tokens().len(), "span out of bounds");
        Self { doc, start: tokens.start, end: tokens.end }
    }

    #[inline]
    pub fn range(&self) -> Range<u32> {
        self.start..self.end
    }

    #[inline]
    pub fn tokens(&self) -> &'a [Token] {
        &self.doc.tokens()[self.start as usize..self.end as usize]
    }

    #[inline]
    pub fn start(&self) -> f64 {
        self.tokens()[0].start
    }

    #[inline]
    pub fn end(&self) -> f64 {
        self.tokens()[self.tokens().len() - 1].end
    }

    pub fn text(&self) -> String {
        join_tokens(self.tokens())
    }
}

/// Join token texts with single spaces (punctuation already lives in the tokens).
pub fn join_tokens(tokens: &[Token]) -> String {
    let cap = tokens.iter().map(|t| t.text.len() + 1).sum();
    let mut s = String::with_capacity(cap);
    for t in tokens {
        if t.text.is_empty() {
            continue;
        }
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(&t.text);
    }
    s
}
