//! spaCy-like core: a [`Doc`] owns [`Token`]s and [`Segment`]s; a [`Span`] is a view.

mod doc;
mod segment;
mod span;
mod token;

pub use doc::Doc;
pub use segment::Segment;
pub use span::{Span, join_tokens};
pub use token::Token;
