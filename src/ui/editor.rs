//! The main editor canvas: waveform, words tier, segments tier, time bars.
//!
//! Three geometry layers: the waveform (cached, redrawn only when the view or the size
//! changes), the tiers (cached, also redrawn on edits or selection), and a cheap,
//! uncached overlay (selection, cursor, playhead, time bars).

use iced::alignment::{Horizontal, Vertical};
use iced::keyboard;
use iced::mouse::{self, Button, ScrollDelta};
use iced::widget::canvas::{self, Event, Frame, Geometry, LineDash, Path, Stroke, Text};
use iced::{Color, Font, Point, Rectangle, Renderer, Size, Theme, font};

use praat_reborn::edit::{Boundary, SHARED_EPS};
use praat_reborn::model::Doc;
use praat_reborn::peaks::Column;
use praat_reborn::timeview::TimeView;

use super::app::{App, Message, Session};
use super::style::*;

const LEFT: f32 = 104.0;
const RIGHT: f32 = 104.0;
const TOP: f32 = 26.0;
const ROW: f32 = 24.0;
const SCROLL: f32 = 12.0;
const GRAB_PX: f32 = 5.0;
const DRAG_PX: f32 = 2.0;

const SERIF: Font = Font { family: font::Family::Serif, ..Font::DEFAULT };

/// Screen regions, recomputed from the canvas bounds (cheap, no allocation).
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub x0: f32,
    pub w: f32,
    pub width: f32,
    pub top: Rectangle,
    pub wave: Rectangle,
    pub words: Rectangle,
    pub segs: Rectangle,
    pub rows: [Rectangle; 3],
    pub scroll: Rectangle,
}

impl Layout {
    pub fn new(size: Size) -> Self {
        let x0 = LEFT;
        let w = (size.width - LEFT - RIGHT).max(10.0);
        let body = (size.height - TOP - 3.0 * ROW - SCROLL).max(60.0);
        let wave_h = (body * 0.54).floor();
        let tier_h = ((body - wave_h) * 0.5).floor();
        let strip = |y: f32, h: f32| Rectangle::new(Point::new(x0, y), Size::new(w, h));
        let top = strip(0.0, TOP);
        let wave = strip(TOP, wave_h);
        let words = strip(wave.y + wave_h, tier_h);
        let segs = strip(words.y + tier_h, body - wave_h - tier_h);
        let y = segs.y + segs.height;
        let rows = [strip(y, ROW), strip(y + ROW, ROW), strip(y + 2.0 * ROW, ROW)];
        let scroll = strip(y + 3.0 * ROW, SCROLL);
        Self { x0, w, width: size.width, top, wave, words, segs, rows, scroll }
    }

    #[inline]
    fn x(&self, v: &TimeView, t: f64) -> f32 {
        v.x_of(t, self.x0, self.w)
    }

    #[inline]
    fn t(&self, v: &TimeView, x: f32) -> f64 {
        v.t_of(x, self.x0, self.w)
    }

    /// Plot area spanning waveform + both tiers.
    fn plot(&self) -> Rectangle {
        Rectangle::new(self.wave.position(), Size::new(self.w, self.segs.y + self.segs.height - self.wave.y))
    }

    fn scroll_x(&self, v: &TimeView, t: f64) -> f32 {
        self.x0 + (t / v.total) as f32 * self.w
    }

    fn scroll_t(&self, v: &TimeView, x: f32) -> f64 {
        ((x - self.x0) / self.w) as f64 * v.total
    }
}

pub struct Editor<'a> {
    pub app: &'a App,
    pub s: &'a Session,
}

#[derive(Debug, Default)]
pub struct Interaction {
    drag: Drag,
    shift: bool,
    hover_boundary: bool,
}

#[derive(Debug, Default, Clone, Copy)]
enum Drag {
    #[default]
    None,
    Select {
        anchor: f64,
        press_x: f32,
        moved: bool,
    },
    Boundary,
    Thumb {
        grab: f64,
    },
}

impl canvas::Program<Message> for Editor<'_> {
    type State = Interaction;

    fn update(
        &self,
        st: &mut Interaction,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let l = Layout::new(bounds.size());
        let v = &self.s.view;
        let doc = &self.s.align.doc;
        let publish = |m| Some(canvas::Action::publish(m).and_capture());

        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => {
                st.shift = m.shift();
                None
            }
            Event::Mouse(mouse::Event::ButtonPressed(Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                let t = l.t(v, p.x).clamp(0.0, v.total);
                let inside_x = p.x >= l.x0 && p.x <= l.x0 + l.w;

                if inside_x && (l.wave.contains(p) || l.top.contains(p)) {
                    if st.shift {
                        return publish(Message::ExtendTo(t));
                    }
                    st.drag = Drag::Select { anchor: t, press_x: p.x, moved: false };
                    return publish(Message::SetCursor(t));
                }
                if inside_x && l.words.contains(p) {
                    if let Some(b) = boundary_near(doc, v, &l, p.x) {
                        st.drag = Drag::Boundary;
                        return publish(Message::BoundaryGrab(b));
                    }
                    return publish(match doc.token_at(t) {
                        Some(i) if st.shift => Message::WordShiftClick(i),
                        Some(i) => Message::WordClick(i),
                        None => Message::SetCursor(t),
                    });
                }
                if inside_x && l.segs.contains(p) {
                    return publish(match doc.segment_at(t) {
                        Some(s) => Message::SegmentClick(s),
                        None => Message::SetCursor(t),
                    });
                }
                if inside_x && l.rows[0].contains(p) {
                    // Praat: clicking a duration cell plays that part.
                    let (a, b) = cell_at(self.s, t);
                    return publish(Message::PlayRange { a, b });
                }
                if l.scroll.contains(p) {
                    let tt = l.scroll_t(v, p.x);
                    if tt >= v.t0 && tt <= v.t1 {
                        st.drag = Drag::Thumb { grab: tt - v.t0 };
                        return Some(canvas::Action::capture());
                    }
                    return publish(Message::PanTo(tt - 0.5 * v.span()));
                }
                None
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let p = cursor.position_from(bounds.position())?;
                let t = l.t(v, p.x).clamp(0.0, v.total);
                match &mut st.drag {
                    Drag::Select { anchor, press_x, moved } => {
                        if !*moved && (p.x - *press_x).abs() < DRAG_PX {
                            return Some(canvas::Action::capture());
                        }
                        *moved = true;
                        publish(Message::SelectRange { a: *anchor, b: t, done: false })
                    }
                    Drag::Boundary => publish(Message::BoundaryMove(t)),
                    Drag::Thumb { grab } => publish(Message::PanTo(l.scroll_t(v, p.x) - *grab)),
                    Drag::None => {
                        let hover = cursor.position_in(bounds).is_some_and(|p| {
                            l.words.contains(p) && boundary_near(doc, v, &l, p.x).is_some()
                        });
                        if hover != st.hover_boundary {
                            st.hover_boundary = hover;
                            return Some(canvas::Action::request_redraw());
                        }
                        None
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(Button::Left)) => {
                let drag = std::mem::take(&mut st.drag);
                let t = cursor.position_from(bounds.position()).map(|p| l.t(v, p.x).clamp(0.0, v.total));
                match drag {
                    Drag::Select { anchor, moved: true, .. } => {
                        publish(Message::SelectRange { a: anchor, b: t.unwrap_or(anchor), done: true })
                    }
                    Drag::Boundary => publish(Message::BoundaryRelease),
                    Drag::None => None,
                    _ => Some(canvas::Action::capture()),
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let p = cursor.position_in(bounds)?;
                let (dx, dy) = match *delta {
                    ScrollDelta::Lines { x, y } => (x, y),
                    ScrollDelta::Pixels { x, y } => (x / 40.0, y / 40.0),
                };
                if st.shift {
                    // Some stacks turn shift+wheel into horizontal scrolling.
                    let d = if dy != 0.0 { dy } else { dx };
                    let anchor = l.t(v, p.x.clamp(l.x0, l.x0 + l.w));
                    return publish(Message::ZoomAt { factor: 1.25f64.powf(d as f64), anchor });
                }
                let d = if dx != 0.0 { -dx } else { -dy };
                publish(Message::PanBy(d as f64 * 0.1 * v.span()))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        st: &Interaction,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let l = Layout::new(bounds.size());
        let mut bg = Frame::new(renderer, bounds.size());
        draw_background(&mut bg, self.s, &l);
        let wave = self.app.wave_cache.draw(renderer, bounds.size(), |f| draw_wave(f, self.s, &l));
        let tiers = self.app.tiers_cache.draw(renderer, bounds.size(), |f| draw_tiers(f, self.s, &l));
        let mut f = Frame::new(renderer, bounds.size());
        draw_overlay(&mut f, self.s, &l);
        let _ = st;
        vec![bg.into_geometry(), wave, tiers, f.into_geometry()]
    }

    fn mouse_interaction(&self, st: &Interaction, bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Interaction {
        match st.drag {
            Drag::Boundary => mouse::Interaction::ResizingHorizontally,
            Drag::Thumb { .. } => mouse::Interaction::Grabbing,
            _ if st.hover_boundary => mouse::Interaction::ResizingHorizontally,
            _ => {
                let l = Layout::new(bounds.size());
                match cursor.position_in(bounds) {
                    Some(p) if l.words.contains(p) || l.segs.contains(p) || l.rows[0].contains(p) => {
                        mouse::Interaction::Pointer
                    }
                    Some(p) if l.wave.contains(p) => mouse::Interaction::Crosshair,
                    _ => mouse::Interaction::default(),
                }
            }
        }
    }
}

/// The boundary closest to `x` within [`GRAB_PX`], with shared edges merged.
fn boundary_near(doc: &Doc, v: &TimeView, l: &Layout, x: f32) -> Option<Boundary> {
    let tol = GRAB_PX as f64 / l.w as f64 * v.span();
    let t = l.t(v, x);
    let toks = doc.tokens();
    let r = doc.tokens_overlapping(t - tol, t + tol);
    let mut best: Option<(f64, Boundary)> = None;
    for i in r {
        let tok = &toks[i];
        let shared_prev = i > 0 && (toks[i - 1].end - tok.start).abs() <= SHARED_EPS;
        let shared_next = toks.get(i + 1).is_some_and(|n| (tok.end - n.start).abs() <= SHARED_EPS);
        let cands = [
            (tok.start, Boundary { left: shared_prev.then(|| i as u32 - 1), right: Some(i as u32) }),
            (tok.end, Boundary { left: Some(i as u32), right: shared_next.then_some(i as u32 + 1) }),
        ];
        for (bt, b) in cands {
            let d = (bt - t).abs();
            if d <= tol && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, b));
            }
        }
    }
    best.map(|(_, b)| b)
}

/// The duration cell under time `t` in the first bottom row.
fn cell_at(s: &Session, t: f64) -> (f64, f64) {
    let v = &s.view;
    let marks = marks(s);
    let mut edges = vec![v.t0];
    edges.extend(marks.iter().copied().filter(|&m| m > v.t0 && m < v.t1));
    edges.push(v.t1);
    edges.windows(2).find(|w| t >= w[0] && t <= w[1]).map_or((v.t0, v.t1), |w| (w[0], w[1]))
}

fn marks(s: &Session) -> Vec<f64> {
    match (&s.selection, s.cursor) {
        (Some(sel), _) => vec![sel.start_selection, sel.end_selection],
        (None, Some(c)) => vec![c],
        _ => vec![],
    }
}

// ---------------------------------------------------------------- drawing helpers

fn text(f: &mut Frame, s: impl Into<String>, at: Point, size: f32, color: Color, ax: Horizontal, ay: Vertical) {
    f.fill_text(Text {
        content: s.into(),
        position: at,
        size: size.into(),
        color,
        align_x: ax.into(),
        align_y: ay,
        ..Text::default()
    });
}

fn hline(f: &mut Frame, x0: f32, x1: f32, y: f32, c: Color, w: f32) {
    f.stroke(&Path::line(Point::new(x0, y), Point::new(x1, y)), Stroke::default().with_color(c).with_width(w));
}

fn vline(f: &mut Frame, x: f32, y0: f32, y1: f32, c: Color, w: f32) {
    f.stroke(&Path::line(Point::new(x, y0), Point::new(x, y1)), Stroke::default().with_color(c).with_width(w));
}

fn dashed_vline(f: &mut Frame, x: f32, y0: f32, y1: f32, c: Color) {
    f.stroke(
        &Path::line(Point::new(x, y0), Point::new(x, y1)),
        Stroke { line_dash: LineDash { segments: &[3.0, 3.0], offset: 0 }, ..Stroke::default().with_color(c) },
    );
}

/// Praat-style number: up to `sig` significant digits, no trailing zeros.
pub fn fmt_sig(v: f32, sig: i32) -> String {
    if v == 0.0 || !v.is_finite() {
        return "0".into();
    }
    let mag = v.abs().log10().floor() as i32;
    let decimals = (sig - 1 - mag).max(0) as usize;
    let s = format!("{v:.decimals$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

fn fmt_t(t: f64) -> String {
    format!("{t:.6}")
}

// ---------------------------------------------------------------- layer 1: waveform

fn channel_rects(s: &Session, l: &Layout) -> Vec<Rectangle> {
    let n = s.audio.channels.len().max(1);
    let h = l.wave.height / n as f32;
    (0..n)
        .map(|c| Rectangle::new(Point::new(l.x0, l.wave.y + c as f32 * h), Size::new(l.w, h)))
        .collect()
}

/// Visible min/max of a channel, used for the vertical scale (as Praat does).
fn visible_range(s: &Session, ch: usize) -> (f32, f32) {
    let (a, b) = s.audio.sample_range(s.view.t0, s.view.t1);
    let (mn, mx) = s.peaks[ch].range_min_max(&s.audio.channels[ch], a, b).unwrap_or((-1.0, 1.0));
    if mx - mn < 1e-6 { (mn - 0.5, mx + 0.5) } else { (mn, mx) }
}

/// Uncached bottom layer: plot backgrounds, the active word and the selection, so that
/// the waveform and texts are drawn on top of the pink, as in Praat. A handful of rects.
fn draw_background(f: &mut Frame, s: &Session, l: &Layout) {
    let v = &s.view;
    f.fill_rectangle(Point::ORIGIN, Size::new(l.width, l.scroll.y + l.scroll.height), PANEL);
    for r in [l.wave, l.words, l.segs] {
        f.fill_rectangle(r.position(), r.size(), PLOT_BG);
    }
    let (px0, px1) = (l.x0, l.x0 + l.w);
    let span = |t0: f64, t1: f64| {
        let (a, b) = (l.x(v, t0).max(px0), l.x(v, t1).min(px1));
        (b > a).then_some((a, b))
    };
    let sel = s.selection.as_ref().map(|s| (s.start_selection, s.end_selection));
    if let Some((a, b)) = sel.and_then(|(t0, t1)| span(t0, t1)) {
        let plot = l.plot();
        f.fill_rectangle(Point::new(a, plot.y), Size::new(b - a, plot.height), SELECTION);
    }
    // Active word: yellow, orange where it overlaps the selection (Fig3).
    if let Some(t) = s.active_token.map(|i| s.align.doc.token(i)) {
        let r = l.words;
        if let Some((a, b)) = span(t.start, t.end) {
            f.fill_rectangle(Point::new(a, r.y), Size::new(b - a, r.height), YELLOW);
        }
        if let Some((a, b)) = sel.and_then(|(s0, s1)| span(t.start.max(s0), t.end.min(s1))) {
            f.fill_rectangle(Point::new(a, r.y), Size::new(b - a, r.height), ACTIVE_SELECTED);
        }
    }
}

fn draw_wave(f: &mut Frame, s: &Session, l: &Layout) {

    let v = &s.view;
    let sr = s.audio.sample_rate as f64;
    let s0 = v.t0 * sr;
    let spp = v.span() * sr / l.w as f64;
    let ncols = l.w.ceil() as usize;
    let mut cols = vec![Column::default(); ncols];

    for (ch, r) in channel_rects(s, l).into_iter().enumerate() {
        let samples = &s.audio.channels[ch];
        let (mn, mx) = visible_range(s, ch);
        let pad = 2.0;
        let y = |a: f32| r.y + pad + (mx - a) / (mx - mn) * (r.height - 2.0 * pad);

        if spp >= 1.0 {
            s.peaks[ch].columns(samples, s0, spp, &mut cols);
            let path = Path::new(|b| {
                for (x, c) in cols.iter().enumerate() {
                    if c.min.is_nan() {
                        continue;
                    }
                    let (yt, yb) = (y(c.max), y(c.min));
                    b.rectangle(Point::new(l.x0 + x as f32, yt), Size::new(1.0, (yb - yt).max(1.0)));
                }
            });
            f.fill(&path, WAVE);
        } else {
            // Zoomed past one sample per pixel: polyline through the real samples.
            let i0 = s0.floor().max(0.0) as usize;
            let i1 = ((s0 + l.w as f64 * spp).ceil() as usize + 1).min(samples.len());
            let px = |i: usize| l.x0 + ((i as f64 - s0) / spp) as f32;
            if i1 > i0 {
                let path = Path::new(|b| {
                    b.move_to(Point::new(px(i0), y(samples[i0])));
                    for i in i0 + 1..i1 {
                        b.line_to(Point::new(px(i), y(samples[i])));
                    }
                });
                f.with_clip(r, |f| {
                    f.stroke(&path, Stroke::default().with_color(WAVE).with_width(1.0));
                    if spp < 0.15 {
                        let dots = Path::new(|b| (i0..i1).for_each(|i| b.circle(Point::new(px(i), y(samples[i])), 2.0)));
                        f.fill(&dots, WAVE);
                    }
                });
            }
        }

        let lx = l.x0 - 4.0;
        text(f, fmt_sig(mx, 4), Point::new(lx, r.y), 13.0, TEXT, Horizontal::Right, Vertical::Top);
        text(f, fmt_sig(mn, 4), Point::new(lx, r.y + r.height), 13.0, TEXT, Horizontal::Right, Vertical::Bottom);
        if ch > 0 {
            hline(f, l.x0, l.x0 + l.w, r.y, BAR_LINE, 1.0);
        }
    }
    text(
        f,
        "~ non-modifiable copy of sound",
        Point::new(l.x0 + l.w - 4.0, l.wave.y + 2.0),
        12.0,
        TEXT,
        Horizontal::Right,
        Vertical::Top,
    );
}

// ---------------------------------------------------------------- layer 2: tiers

fn draw_tiers(f: &mut Frame, s: &Session, l: &Layout) {
    let v = &s.view;
    let doc = &s.align.doc;
    let toks = doc.tokens();

    // Words.
    let vis = doc.tokens_overlapping(v.t0, v.t1);
    for i in vis.clone() {
        let t = &toks[i];
        let (a, b) = (l.x(v, t.start), l.x(v, t.end));
        let active = s.active_token == Some(i);
        interval_text(f, &t.text, a, b, l, l.words, 20.0, if active { ORANGE } else { TEAL });
    }
    // Word boundaries (shared ones drawn once).
    let tier_bounds = |f: &mut Frame, r: Rectangle, times: &mut dyn Iterator<Item = f64>| {
        let path = Path::new(|bld| {
            for t in times {
                if v.contains(t) {
                    let x = l.x(v, t);
                    bld.move_to(Point::new(x, r.y));
                    bld.line_to(Point::new(x, r.y + r.height));
                }
            }
        });
        f.stroke(&path, Stroke::default().with_color(TEAL).with_width(4.0));
    };
    let mut word_times = toks[vis.clone()].iter().enumerate().flat_map(|(k, t)| {
        let i = vis.start + k;
        let shared_prev = i > 0 && (toks[i - 1].end - t.start).abs() <= SHARED_EPS;
        (!shared_prev).then_some(t.start).into_iter().chain(std::iter::once(t.end))
    });
    tier_bounds(f, l.words, &mut word_times);

    // Segments.
    let mut seg_times = Vec::new();
    for si in 0..doc.segments().len() {
        let (Some(a), Some(b)) = (doc.segment_start(si), doc.segment_end(si)) else { continue };
        if b < v.t0 || a > v.t1 {
            continue;
        }
        seg_times.extend([a, b]);
        interval_text(f, &doc.segment_text(si), l.x(v, a), l.x(v, b), l, l.segs, 18.0, TEAL);
    }
    tier_bounds(f, l.segs, &mut seg_times.into_iter());

    // Frames and labels.
    let frame = Stroke::default().with_color(TIER_FRAME).with_width(1.5);
    f.stroke(&Path::rectangle(l.words.position(), l.words.size()), frame);
    f.stroke(&Path::rectangle(l.segs.position(), l.segs.size()), frame);
    text(f, "≡ modifiable TextGrid", Point::new(l.x0 + l.w - 4.0, l.words.y - 2.0), 12.0, TEAL, Horizontal::Right, Vertical::Bottom);

    let n_words = toks.len();
    let words_label = match s.active_token {
        Some(i) => format!("({}/{} int)  1", i + 1, n_words),
        None => format!("({n_words} int)  1"),
    };
    let wl_color = if s.active_token.is_some() { ORANGE } else { TEAL };
    let right = l.x0 + l.w;
    f.fill_rectangle(Point::new(0.0, l.words.y), Size::new(l.x0, l.words.height), YELLOW);
    f.fill_rectangle(Point::new(right, l.words.y), Size::new(l.width - right, l.words.height), YELLOW);
    let mid = |r: Rectangle| r.y + r.height / 2.0;
    text(f, words_label, Point::new(l.x0 - 6.0, mid(l.words)), 14.0, wl_color, Horizontal::Right, Vertical::Center);
    text(f, format!("({} int)  2", doc.segments().len()), Point::new(l.x0 - 6.0, mid(l.segs)), 14.0, TEAL, Horizontal::Right, Vertical::Center);
    let rx = right + (l.width - right) / 2.0;
    text(f, "words", Point::new(rx, mid(l.words)), 24.0, ORANGE, Horizontal::Center, Vertical::Center);
    text(f, "segments", Point::new(rx, mid(l.segs)), 18.0, TEAL, Horizontal::Center, Vertical::Center);
}

/// Text centered in the visible part of `[a, b]`, wrapped to its width and clipped to it.
#[allow(clippy::too_many_arguments)]
fn interval_text(f: &mut Frame, s: &str, a: f32, b: f32, l: &Layout, r: Rectangle, size: f32, color: Color) {
    let (a, b) = (a.max(l.x0), b.min(l.x0 + l.w));
    let w = b - a;
    if w < 3.0 || s.is_empty() {
        return;
    }
    let clip = Rectangle::new(Point::new(a + 2.0, r.y), Size::new(w - 4.0, r.height));
    f.with_clip(clip, |f| {
        f.fill_text(Text {
            content: s.to_owned(),
            position: Point::new(a + w / 2.0, r.y + r.height / 2.0),
            max_width: (w - 6.0).max(1.0),
            size: size.into(),
            color,
            font: SERIF,
            align_x: Horizontal::Center.into(),
            align_y: Vertical::Center,
            ..Text::default()
        });
    });
}

// ---------------------------------------------------------------- layer 3: overlay

fn draw_overlay(f: &mut Frame, s: &Session, l: &Layout) {
    let v = &s.view;
    let plot = l.plot();
    let (px0, px1) = (l.x0, l.x0 + l.w);
    let clampx = |x: f32| x.clamp(px0, px1);

    // Selection shading + top time bar.
    if let Some(sel) = &s.selection {
        let (a, b) = (l.x(v, sel.start_selection), l.x(v, sel.end_selection));
        let (ca, cb) = (clampx(a), clampx(b));
        if cb > ca {
            f.fill_rectangle(Point::new(ca, l.top.y + 3.0), Size::new(cb - ca, l.top.height - 6.0), BAR);
            f.stroke(
                &Path::rectangle(Point::new(ca, l.top.y + 3.0), Size::new(cb - ca, l.top.height - 6.0)),
                Stroke::default().with_color(BAR_LINE),
            );
        }
        for x in [a, b] {
            if (px0..=px1).contains(&x) {
                dashed_vline(f, x, plot.y, plot.y + plot.height, RED);
            }
        }
        let d = sel.duration_selection;
        let label = if d > 0.0 { format!("{d:.6} ({:.3} / s)", 1.0 / d) } else { "0".into() };
        let cy = l.top.y + l.top.height / 2.0;
        text(f, label, Point::new((ca + cb) / 2.0, cy), 14.0, TEXT, Horizontal::Center, Vertical::Center);
        text(f, fmt_t(sel.start_selection), Point::new(ca - 2.0, cy), 14.0, RED, Horizontal::Right, Vertical::Center);
        text(f, fmt_t(sel.end_selection), Point::new(cb + 2.0, cy), 14.0, RED, Horizontal::Left, Vertical::Center);
    } else if let Some(c) = s.cursor.filter(|&c| v.contains(c)) {
        let x = l.x(v, c);
        dashed_vline(f, x, plot.y, plot.y + plot.height, RED);
        let cy = l.top.y + l.top.height / 2.0;
        text(f, fmt_t(c), Point::new(x, cy), 14.0, RED, Horizontal::Center, Vertical::Center);
        for r in [l.words, l.segs] {
            f.stroke(&Path::circle(Point::new(x, r.y + 4.0), 5.0), Stroke::default().with_color(BLUE));
        }
    }

    // Middle amplitude label: value at the cursor (red), else the zero line (as Praat).
    for (ch, r) in channel_rects(s, l).into_iter().enumerate() {
        let (mn, mx) = visible_range(s, ch);
        let pad = 2.0;
        let y = |a: f32| r.y + pad + (mx - a) / (mx - mn) * (r.height - 2.0 * pad);
        let lx = l.x0 - 4.0;
        let at_cursor = s.selection.is_none().then_some(s.cursor).flatten().and_then(|c| s.audio.value_at(ch, c));
        match at_cursor {
            Some(val) => {
                let yy = y(val).clamp(r.y + 16.0, r.y + r.height - 16.0);
                text(f, fmt_sig(val, 4), Point::new(lx, yy), 13.0, RED, Horizontal::Right, Vertical::Center);
                hline(f, px0, px1, y(val), Color { a: 0.25, ..RED }, 1.0);
            }
            None if mn < 0.0 && mx > 0.0 => {
                let yy = y(0.0).clamp(r.y + 16.0, r.y + r.height - 16.0);
                text(f, "0", Point::new(lx, yy), 13.0, TEXT, Horizontal::Right, Vertical::Center);
            }
            None => {}
        }
    }

    // Boundary being dragged.
    if let Some((b, _)) = s.dragging {
        let t = b.time(&s.align.doc);
        if v.contains(t) {
            let x = l.x(v, t);
            vline(f, x, l.words.y, l.words.y + l.words.height, RED, 4.0);
            dashed_vline(f, x, l.wave.y, l.wave.y + l.wave.height, RED);
            let cy = l.top.y + l.top.height / 2.0;
            f.fill_rectangle(Point::new(x - 44.0, l.top.y + 2.0), Size::new(88.0, l.top.height - 4.0), PANEL);
            text(f, fmt_t(t), Point::new(x, cy), 14.0, RED, Horizontal::Center, Vertical::Center);
        }
    }

    // Playhead.
    if let Some(t) = s.playhead.filter(|&t| v.contains(t)) {
        let x = l.x(v, t);
        vline(f, x, plot.y, plot.y + plot.height, PLAYHEAD, 1.5);
    }

    draw_bottom(f, s, l);
}

fn bar_cell(f: &mut Frame, x0: f32, x1: f32, r: Rectangle, fill: Color) {
    f.fill_rectangle(Point::new(x0, r.y + 1.0), Size::new((x1 - x0).max(0.0), r.height - 2.0), fill);
    f.stroke(
        &Path::rectangle(Point::new(x0, r.y + 1.0), Size::new((x1 - x0).max(0.0), r.height - 2.0)),
        Stroke::default().with_color(BAR_LINE),
    );
}

fn draw_bottom(f: &mut Frame, s: &Session, l: &Layout) {
    let v = &s.view;
    let right = l.x0 + l.w;
    let cy = |r: Rectangle| r.y + r.height / 2.0;

    // Row 1: durations of the parts split by cursor / selection (clickable to play).
    let r = l.rows[0];
    let mut edges = vec![v.t0];
    edges.extend(marks(s).into_iter().filter(|&m| m > v.t0 && m < v.t1));
    edges.push(v.t1);
    for w in edges.windows(2) {
        let (x0, x1) = (l.x(v, w[0]), l.x(v, w[1]));
        let in_sel = s.selection.as_ref().is_some_and(|sel| w[0] >= sel.start_selection && w[1] <= sel.end_selection);
        bar_cell(f, x0, x1, r, if in_sel { BAR_DARK } else { BAR });
        if x1 - x0 > 30.0 {
            text(f, format!("{:.6}", w[1] - w[0]), Point::new((x0 + x1) / 2.0, cy(r)), 13.0, TEXT, Horizontal::Center, Vertical::Center);
        }
    }

    // Row 2: visible part.
    let r = l.rows[1];
    bar_cell(f, l.x0, right, r, BAR);
    bar_cell(f, right, l.width - 2.0, r, BAR);
    text(f, format!("Visible part {:.6} seconds", v.span()), Point::new(l.x0 + l.w / 2.0, cy(r)), 13.0, TEXT, Horizontal::Center, Vertical::Center);
    text(f, fmt_sig(v.t0 as f32, 7), Point::new(l.x0 + 3.0, cy(r)), 13.0, BLUE, Horizontal::Left, Vertical::Center);
    text(f, format!("{:.6}", v.t1), Point::new(right - 3.0, cy(r)), 13.0, BLUE, Horizontal::Right, Vertical::Center);
    text(f, format!("{:.6}", v.total - v.t1), Point::new(right + 6.0, cy(r)), 13.0, TEXT, Horizontal::Left, Vertical::Center);

    // Row 3: total duration.
    let r = l.rows[2];
    bar_cell(f, l.x0, l.width - 2.0, r, BAR);
    text(f, format!("Total duration {:.6} seconds", v.total), Point::new(l.x0 + l.w / 2.0, cy(r)), 13.0, TEXT, Horizontal::Center, Vertical::Center);

    // Scrollbar.
    let r = l.scroll;
    f.fill_rectangle(Point::new(l.x0, r.y + 2.0), Size::new(l.w, r.height - 4.0), BAR);
    let (a, b) = (l.scroll_x(v, v.t0), l.scroll_x(v, v.t1));
    f.fill_rectangle(Point::new(a, r.y + 2.0), Size::new((b - a).max(6.0), r.height - 4.0), BAR_LINE);
}

#[cfg(test)]
mod tests {
    use super::fmt_sig;

    #[test]
    fn praat_like_numbers() {
        assert_eq!(fmt_sig(0.574_83, 4), "0.5748");
        assert_eq!(fmt_sig(-0.709_02, 4), "-0.709");
        assert_eq!(fmt_sig(-0.012_594, 4), "-0.01259");
        assert_eq!(fmt_sig(0.0, 4), "0");
    }
}
