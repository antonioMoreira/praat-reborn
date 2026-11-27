# Praat Reborn

A fast, Praat-like editor in Rust (iced + wgpu) for reviewing forced-alignment output
(MFA / CTC). Input: a `.wav` plus an alignment `.json`, which replaces the TextGrid.
Built for Ubuntu 26+ / GNOME 50 (Wayland).

## Build

```bash
sudo apt install pkg-config libasound2-dev libxkbcommon-dev
cargo run --release -- sound.wav alignment.json
```

`pixi run run -- sound.wav alignment.json`, `pixi run test` and `pixi run bench` also work.

## Input

```json
{ "segments": [ { "words": [ { "word": "E", "start": 0.091, "end": 0.484 } ] } ] }
```

Each `word` is trimmed when loaded. The `text` fields are ignored, because segment text
is always derived from the words. Other fields (e.g. `probability`) are kept on save.
The input file is never written: **Ctrl+S** writes `<name>.reviewed.json` next to it.

## Controls

| Input | Action |
|---|---|
| Click / drag on the waveform | Set the cursor / select a time range |
| Shift+click on the waveform | Extend the selection from the cursor |
| Click a word | Select that word |
| Click a word, Shift+click another | Select the word range |
| Click a segment | Select that segment |
| Drag a word boundary | Move it (shared boundaries move both words) |
| Click a duration cell (bottom bar) | Play that part |
| Ctrl+P / Ctrl+Shift+P (or Tab / Shift+Tab) | Play once / on repeat; Esc stops |
| Ctrl+= / Ctrl+- (Ctrl+I / Ctrl+O) | Zoom in / out |
| Shift+wheel | Zoom at the mouse; wheel pans |
| Ctrl+N / Ctrl+A / Ctrl+B | Zoom to selection / show all / back |
| Ctrl+Z | Undo the last boundary edit |
| Ctrl+S / Ctrl+Shift+S | Save `.reviewed.json` / Save as |

`RUST_LOG=praat_reborn=debug` logs every selection as JSON (`start_selection`,
`end_selection`, `duration_selection`, `words[].fully_included`).

## Layout

- `src/model`: spaCy-like `Doc` / `Token` / `Span` / `Segment` (tokens are the single source of truth)
- `src/io/json.rs`: load and normalize, save in the same schema
- `src/selection.rs`, `src/edit.rs`, `src/timeview.rs`: selections, boundary edits and undo, zoom/pan
- `src/audio`: in-memory buffer and sample-accurate cpal player (lock-free commands, atomic playhead)
- `src/peaks.rs`: min/max pyramid, so the waveform draws in O(pixel width)
- `src/ui`: the iced app (four canvas layers: background, cached waveform, cached tiers, live overlay)
