use std::path::{Path, PathBuf};

use iced::keyboard::{self, Key, key::Named};
use iced::widget::canvas::Cache;
use iced::widget::{Canvas, button, column, container, row, text};
use iced::{Element, Length, Subscription, Task, window};

use praat_reborn::audio::{AudioBuffer, Player};
use praat_reborn::edit::{self, Boundary, EditLog};
use praat_reborn::io::Alignment;
use praat_reborn::peaks::Peaks;
use praat_reborn::selection::{Selection, SelectionOrigin};
use praat_reborn::timeview::TimeView;

use super::editor::Editor;
use super::script::{self, Step};
use super::style;

/// Everything that exists once a sound + alignment pair is open.
pub struct Session {
    pub audio: AudioBuffer,
    pub peaks: Vec<Peaks>,
    pub align: Alignment,
    pub edits: EditLog,
    pub view: TimeView,
    pub cursor: Option<f64>,
    pub selection: Option<Selection>,
    /// The word last clicked (yellow), anchor for shift+click word ranges.
    pub active_token: Option<usize>,
    pub player: Option<Player>,
    pub playhead: Option<f64>,
    /// Boundary being dragged and its time before the drag started.
    pub dragging: Option<(Boundary, f64)>,
    pub dirty: bool,
}

pub struct App {
    pub session: Option<Session>,
    pub status: String,
    pub wave_cache: Cache,
    pub tiers_cache: Cache,
}

#[derive(Debug, Clone)]
pub enum Message {
    Key(keyboard::Event),
    Tick,
    // pointer → model
    SetCursor(f64),
    SelectRange { a: f64, b: f64, done: bool },
    ExtendTo(f64),
    WordClick(usize),
    WordShiftClick(usize),
    SegmentClick(usize),
    BoundaryGrab(Boundary),
    BoundaryMove(f64),
    BoundaryRelease,
    // view
    ZoomIn,
    ZoomOut,
    ZoomAt { factor: f64, anchor: f64 },
    ZoomSel,
    ZoomAll,
    ZoomBack,
    PanBy(f64),
    PanTo(f64),
    // playback
    Play { looped: bool },
    PlayRange { a: f64, b: f64 },
    Stop,
    // files
    Undo,
    Save,
    SaveAs,
    SaveAsPicked(Option<PathBuf>),
    Open,
    OpenPicked(Option<(PathBuf, PathBuf)>),
    // debug scripting (PRAAT_SCRIPT)
    RunScript(Vec<Step>),
    DebugShot(String, window::Screenshot, Vec<Step>),
    DebugView(f64, f64),
    DebugGrab(usize),
}

impl App {
    pub fn boot(paths: Option<(PathBuf, PathBuf)>) -> (Self, Task<Message>) {
        let app = Self::boot_state(paths);
        let task = script::from_env().map_or_else(Task::none, |steps| Task::done(Message::RunScript(steps)));
        (app, task)
    }

    fn boot_state(paths: Option<(PathBuf, PathBuf)>) -> Self {
        let mut app =
            Self { session: None, status: String::new(), wave_cache: Cache::new(), tiers_cache: Cache::new() };
        match paths {
            Some((wav, json)) => app.open(&wav, &json),
            None => app.status = "Open a WAV and its alignment JSON (button “open”).".into(),
        }
        app
    }

    fn open(&mut self, wav: &Path, json: &Path) {
        match Session::load(wav, json) {
            Ok(s) => {
                self.status = format!(
                    "{} · {} · {} words",
                    file_name(wav),
                    file_name(json),
                    s.align.doc.tokens().len()
                );
                if s.player.is_none() {
                    self.status.push_str(" · ⚠ no audio output");
                }
                self.session = Some(s);
            }
            Err(e) => self.status = format!("Error: {e:#}"),
        }
        self.redraw_all();
    }

    pub fn title(&self) -> String {
        match &self.session {
            Some(s) => format!(
                "{}{} — Praat Reborn",
                if s.dirty { "● " } else { "" },
                file_name(&s.align.path)
            ),
            None => "Praat Reborn".into(),
        }
    }

    fn redraw_all(&self) {
        self.wave_cache.clear();
        self.tiers_cache.clear();
    }

    pub fn update(&mut self, msg: Message) -> Task<Message> {
        if let Message::Key(e) = &msg {
            return match key_to_message(e) {
                Some(m) => self.update(m),
                None => Task::none(),
            };
        }
        match msg {
            Message::Open => return Task::perform(pick_open(), Message::OpenPicked),
            Message::OpenPicked(Some((wav, json))) => {
                self.open(&wav, &json);
                return Task::none();
            }
            Message::OpenPicked(None) => return Task::none(),
            Message::RunScript(mut steps) => {
                while !steps.is_empty() {
                    match steps.remove(0) {
                        Step::Do(m) => {
                            let _ = self.update(m);
                        }
                        Step::Shot(path) => return script::capture(path, steps),
                    }
                }
                return iced::exit();
            }
            Message::DebugShot(path, shot, rest) => {
                script::save_ppm(&path, &shot);
                return self.update(Message::RunScript(rest));
            }
            _ => {}
        }
        let Some(s) = self.session.as_mut() else { return Task::none() };
        let mut view_changed = false;
        let mut tiers_changed = false;

        match msg {
            Message::Key(_)
            | Message::Open
            | Message::OpenPicked(_)
            | Message::RunScript(_)
            | Message::DebugShot(..) => unreachable!(),
            Message::DebugView(a, b) => view_changed = s.view.set(a, b),
            Message::DebugGrab(i) => {
                let doc = &s.align.doc;
                let shared = doc.tokens().get(i + 1).is_some_and(|n| (n.start - doc.token(i).end).abs() <= edit::SHARED_EPS);
                let b = Boundary { left: Some(i as u32), right: shared.then_some(i as u32 + 1) };
                s.dragging = Some((b, b.time(doc)));
            }
            Message::Tick => {
                if let Some(p) = &s.player {
                    let st = p.state();
                    s.playhead = st.playing.then(|| st.sample as f64 / p.sample_rate() as f64);
                }
            }
            Message::SetCursor(t) => {
                s.cursor = Some(t.clamp(0.0, s.audio.duration()));
                tiers_changed = s.selection.take().is_some() || s.active_token.take().is_some();
            }
            Message::SelectRange { a, b, done } => {
                let sel = Selection::from_times(&s.align.doc, a, b, SelectionOrigin::Drag);
                if done {
                    sel.log();
                }
                s.cursor = Some(a);
                s.selection = Some(sel);
                tiers_changed = s.active_token.take().is_some();
            }
            Message::ExtendTo(t) => {
                // Anchor: the selection edge farther from `t`, else the cursor (scenario 1.2).
                let anchor = match &s.selection {
                    Some(sel) if (t - sel.start_selection).abs() > (t - sel.end_selection).abs() => {
                        sel.start_selection
                    }
                    Some(sel) => sel.end_selection,
                    None => s.cursor.unwrap_or(s.view.t0),
                };
                let sel = Selection::from_times(&s.align.doc, anchor, t, SelectionOrigin::ShiftClick);
                sel.log();
                s.selection = Some(sel);
                tiers_changed = s.active_token.take().is_some();
            }
            Message::WordClick(i) => {
                let sel = Selection::from_word(&s.align.doc, i);
                sel.log();
                s.cursor = Some(sel.start_selection);
                s.selection = Some(sel);
                s.active_token = Some(i);
                tiers_changed = true;
            }
            Message::WordShiftClick(i) => {
                let sel = match s.active_token {
                    Some(a) => Selection::from_word_range(&s.align.doc, a, i),
                    None => Selection::from_word(&s.align.doc, i),
                };
                sel.log();
                if s.active_token.is_none() {
                    s.active_token = Some(i);
                }
                s.selection = Some(sel);
                tiers_changed = true;
            }
            Message::SegmentClick(seg) => {
                if let Some(sel) = Selection::from_segment(&s.align.doc, seg) {
                    sel.log();
                    s.cursor = Some(sel.start_selection);
                    s.selection = Some(sel);
                    tiers_changed = s.active_token.take().is_some();
                }
            }
            Message::BoundaryGrab(b) => {
                s.dragging = Some((b, b.time(&s.align.doc)));
            }
            Message::BoundaryMove(t) => {
                if let Some((b, _)) = s.dragging {
                    let t = edit::clamp_boundary(&s.align.doc, b, t);
                    edit::set_boundary(&mut s.align.doc, b, t);
                    s.refresh_selection();
                    tiers_changed = true;
                }
            }
            Message::BoundaryRelease => {
                if let Some((b, old)) = s.dragging.take() {
                    let new = b.time(&s.align.doc);
                    edit::set_boundary(&mut s.align.doc, b, old);
                    if s.edits.apply(&mut s.align.doc, b, new).is_some() {
                        s.dirty = true;
                    }
                    s.refresh_selection();
                    tiers_changed = true;
                }
            }
            Message::Undo => {
                if s.edits.undo(&mut s.align.doc).is_some() {
                    s.dirty = !s.edits.is_empty();
                    s.refresh_selection();
                    tiers_changed = true;
                }
            }
            Message::ZoomIn => view_changed = s.view.zoom(2.0, s.zoom_anchor()),
            Message::ZoomOut => view_changed = s.view.zoom(0.5, s.zoom_anchor()),
            Message::ZoomAt { factor, anchor } => view_changed = s.view.zoom(factor, anchor),
            Message::ZoomSel => {
                if let Some(sel) = &s.selection {
                    view_changed = s.view.set(sel.start_selection, sel.end_selection);
                }
            }
            Message::ZoomAll => view_changed = s.view.all(),
            Message::ZoomBack => view_changed = s.view.back(),
            Message::PanBy(dt) => view_changed = s.view.pan_by(dt),
            Message::PanTo(t0) => view_changed = s.view.pan_to(t0),
            Message::Play { looped } => {
                let (a, b) = match &s.selection {
                    Some(sel) => (sel.start_selection, sel.end_selection),
                    None => (s.cursor.filter(|&c| s.view.contains(c)).unwrap_or(s.view.t0), s.view.t1),
                };
                if let Some(p) = &mut s.player {
                    p.play(a, b, looped);
                    s.playhead = Some(a);
                }
            }
            Message::PlayRange { a, b } => {
                if let Some(p) = &mut s.player {
                    p.play(a, b, false);
                    s.playhead = Some(a);
                }
            }
            Message::Stop => {
                if let Some(p) = &mut s.player {
                    p.stop();
                }
                s.playhead = None;
            }
            Message::Save => {
                let path = s.align.default_output_path();
                self.status = s.save(&path);
            }
            Message::SaveAs => {
                let suggested = s.align.default_output_path();
                return Task::perform(pick_save(suggested), Message::SaveAsPicked);
            }
            Message::SaveAsPicked(Some(path)) => self.status = s.save(&path),
            Message::SaveAsPicked(None) => {}
        }

        if view_changed {
            self.redraw_all();
        } else if tiers_changed {
            self.tiers_cache.clear();
        }
        Task::none()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let keys = keyboard::listen().map(Message::Key);
        let playing = self.session.as_ref().is_some_and(|s| s.playhead.is_some());
        if playing {
            Subscription::batch([keys, window::frames().map(|_| Message::Tick)])
        } else {
            keys
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let top_text = self.session.as_ref().map(Session::selection_text).unwrap_or_default();
        let header = container(text(top_text).font(iced::Font::MONOSPACE).size(14))
            .padding([4, 8])
            .width(Length::Fill)
            .style(style::header);

        let body: Element<'_, Message> = match &self.session {
            Some(s) => Canvas::new(Editor { app: self, s }).width(Length::Fill).height(Length::Fill).into(),
            None => container(text("No sound open")).center(Length::Fill).into(),
        };

        let b = |label: &'static str, m: Message| button(text(label).size(13)).padding([2, 10]).on_press(m);
        let footer = row![
            b("all", Message::ZoomAll),
            b("in", Message::ZoomIn),
            b("out", Message::ZoomOut),
            b("sel", Message::ZoomSel),
            b("bak", Message::ZoomBack),
            text(&self.status).size(13).width(Length::Fill),
            b("open", Message::Open),
            b("save", Message::Save),
        ]
        .spacing(6)
        .padding(6)
        .align_y(iced::Alignment::Center);

        column![header, body, footer].into()
    }
}

impl Session {
    fn load(wav: &Path, json: &Path) -> anyhow::Result<Self> {
        let audio = AudioBuffer::load(wav)?;
        let align = Alignment::load(json)?;
        // One pyramid per channel, built in parallel.
        let peaks = std::thread::scope(|sc| {
            let hs: Vec<_> = audio.channels.iter().map(|c| sc.spawn(|| Peaks::build(c))).collect();
            hs.into_iter().map(|h| h.join().expect("peak builder panicked")).collect()
        });
        let player = Player::new(&audio)
            .inspect_err(|e| tracing::error!(error = %e, "audio output unavailable"))
            .ok();
        let total = audio.duration().max(align.doc.end().unwrap_or(0.0));
        Ok(Self {
            peaks,
            view: TimeView::new(total),
            audio,
            align,
            edits: EditLog::default(),
            cursor: None,
            selection: None,
            active_token: None,
            player,
            playhead: None,
            dragging: None,
            dirty: false,
        })
    }

    fn zoom_anchor(&self) -> f64 {
        let mid = 0.5 * (self.view.t0 + self.view.t1);
        match (&self.selection, self.cursor) {
            (Some(sel), _) => 0.5 * (sel.start_selection + sel.end_selection),
            (None, Some(c)) if self.view.contains(c) => c,
            _ => mid,
        }
    }

    fn refresh_selection(&mut self) {
        if let Some(sel) = &self.selection {
            // Word-based selections follow their words; free selections keep their times.
            let doc = &self.align.doc;
            self.selection = Some(match sel.origin {
                SelectionOrigin::Word { token } => Selection::from_word(doc, token as usize),
                SelectionOrigin::WordRange { first, last } => {
                    Selection::from_word_range(doc, first as usize, last as usize)
                }
                SelectionOrigin::Segment { segment } => {
                    Selection::from_segment(doc, segment as usize).unwrap_or_else(|| sel.refresh(doc))
                }
                _ => sel.refresh(doc),
            });
        }
    }

    fn save(&mut self, path: &Path) -> String {
        match self.align.save_as(&self.align.doc, path) {
            Ok(()) => {
                self.dirty = false;
                format!("Saved {} ({} edits)", path.display(), self.edits.len())
            }
            Err(e) => format!("Save failed: {e}"),
        }
    }

    fn selection_text(&self) -> String {
        let doc = &self.align.doc;
        match self.selection.as_ref().map(|s| s.origin) {
            Some(SelectionOrigin::Word { token }) => doc.token(token as usize).text.to_string(),
            Some(SelectionOrigin::WordRange { first, last }) => doc.span(first..last + 1).text(),
            Some(SelectionOrigin::Segment { segment }) => doc.segment_text(segment as usize),
            _ => self.active_token.map(|i| doc.token(i).text.to_string()).unwrap_or_default(),
        }
    }
}

fn key_to_message(e: &keyboard::Event) -> Option<Message> {
    let keyboard::Event::KeyPressed { key, modifiers, .. } = e else { return None };
    let ctrl = modifiers.command();
    let shift = modifiers.shift();
    match key.as_ref() {
        Key::Named(Named::Escape) => Some(Message::Stop),
        Key::Named(Named::Tab) => Some(Message::Play { looped: shift }),
        Key::Character(c) if ctrl => match c.to_lowercase().as_str() {
            "p" => Some(Message::Play { looped: shift }),
            "=" | "+" | "i" => Some(Message::ZoomIn),
            "-" | "_" | "o" => Some(Message::ZoomOut),
            "n" => Some(Message::ZoomSel),
            "a" => Some(Message::ZoomAll),
            "b" => Some(Message::ZoomBack),
            "z" => Some(Message::Undo),
            "s" if shift => Some(Message::SaveAs),
            "s" => Some(Message::Save),
            _ => None,
        },
        _ => None,
    }
}

async fn pick_open() -> Option<(PathBuf, PathBuf)> {
    let wav = rfd::AsyncFileDialog::new()
        .set_title("Open sound (WAV)")
        .add_filter("WAV", &["wav", "WAV"])
        .pick_file()
        .await?;
    let json = rfd::AsyncFileDialog::new()
        .set_title("Open alignment (JSON)")
        .add_filter("JSON", &["json"])
        .set_directory(wav.path().parent().unwrap_or(Path::new(".")))
        .pick_file()
        .await?;
    Some((wav.path().to_path_buf(), json.path().to_path_buf()))
}

async fn pick_save(suggested: PathBuf) -> Option<PathBuf> {
    let mut d = rfd::AsyncFileDialog::new().set_title("Save reviewed alignment").add_filter("JSON", &["json"]);
    if let Some(dir) = suggested.parent() {
        d = d.set_directory(dir);
    }
    if let Some(name) = suggested.file_name().and_then(|n| n.to_str()) {
        d = d.set_file_name(name);
    }
    d.save_file().await.map(|h| h.path().to_path_buf())
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
