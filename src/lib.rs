//! Praat Reborn: a fast Praat-like editor for reviewing forced-alignment output.
//!
//! The core (this library) has no GUI dependency; the iced app lives in `main.rs` + `ui/`.

pub mod audio;
pub mod edit;
pub mod io;
pub mod model;
pub mod peaks;
pub mod selection;
pub mod timeview;
