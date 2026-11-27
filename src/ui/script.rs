//! Debug-only UI scripting for visual checks without a human at the mouse.
//!
//! `PRAAT_SCRIPT="word:4;shot:/tmp/a.ppm;zoom:0:2;shiftword:3;shot:/tmp/b.ppm"` runs the
//! steps after boot, saves window screenshots as PPM, then exits.

use std::time::Duration;

use iced::{Task, window};

use super::app::Message;

#[derive(Debug, Clone)]
pub enum Step {
    Do(Message),
    Shot(String),
}

pub fn from_env() -> Option<Vec<Step>> {
    let raw = std::env::var("PRAAT_SCRIPT").ok()?;
    let mut steps = Vec::new();
    for item in raw.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let parts: Vec<&str> = item.split(':').collect();
        let f = |i: usize| parts.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let n = |i: usize| f(i) as usize;
        let step = match parts[0] {
            "word" => Step::Do(Message::WordClick(n(1))),
            "shiftword" => Step::Do(Message::WordShiftClick(n(1))),
            "segment" => Step::Do(Message::SegmentClick(n(1))),
            "cursor" => Step::Do(Message::SetCursor(f(1))),
            "select" => Step::Do(Message::SelectRange { a: f(1), b: f(2), done: true }),
            "zoom" => Step::Do(Message::DebugView(f(1), f(2))),
            "grab" => Step::Do(Message::DebugGrab(n(1))),
            "move" => Step::Do(Message::BoundaryMove(f(1))),
            "release" => Step::Do(Message::BoundaryRelease),
            "undo" => Step::Do(Message::Undo),
            "save" => Step::Do(Message::Save),
            "shot" => Step::Shot(parts[1..].join(":")),
            other => {
                tracing::warn!(step = other, "unknown script step");
                continue;
            }
        };
        steps.push(step);
    }
    Some(steps)
}

/// Wait for the frame to settle, then capture the window.
pub fn capture(path: String, rest: Vec<Step>) -> Task<Message> {
    Task::perform(async { std::thread::sleep(Duration::from_millis(700)) }, |_| ())
        .then(|_| window::latest())
        .and_then(window::screenshot)
        .map(move |shot| Message::DebugShot(path.clone(), shot, rest.clone()))
}

pub fn save_ppm(path: &str, shot: &window::Screenshot) {
    let (w, h) = (shot.size.width as usize, shot.size.height as usize);
    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
    out.reserve(w * h * 3);
    for px in shot.rgba.as_chunks::<4>().0 {
        out.extend_from_slice(&px[..3]);
    }
    match std::fs::write(path, out) {
        Ok(()) => tracing::info!(path, w, h, "screenshot saved"),
        Err(e) => tracing::error!(path, error = %e, "screenshot failed"),
    }
}
