use serde::Serialize;

/// The smallest unit of the alignment: one `segments[i].words[j]` entry.
///
/// Text is trimmed at load time; times are in seconds.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Token {
    pub text: Box<str>,
    pub start: f64,
    pub end: f64,
    /// Position of this token in [`crate::model::Doc::tokens`].
    pub i: u32,
    /// Index of the owning [`crate::model::Segment`].
    pub segment: u32,
}

impl Token {
    #[inline]
    pub fn duration(&self) -> f64 {
        self.end - self.start
    }
}
