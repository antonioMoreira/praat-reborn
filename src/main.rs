use std::path::PathBuf;

use anyhow::{Context, bail};
use tracing_subscriber::EnvFilter;

use praat_reborn::audio::{AudioBuffer, Player};

mod ui;

const USAGE: &str = "usage: praat-reborn [SOUND.wav ALIGNMENT.json]\n       praat-reborn SOUND.wav --play T0 T1   (headless playback check)";

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("praat_reborn=info")))
        .with_target(false)
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return Ok(());
    }
    if let Some(i) = args.iter().position(|a| a == "--play") {
        return headless_play(&args, i);
    }

    let paths = match args.as_slice() {
        [] => None,
        [a, b] => {
            let (a, b) = (PathBuf::from(a), PathBuf::from(b));
            let is_json = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
            Some(if is_json(&a) { (b, a) } else { (a, b) })
        }
        _ => bail!("{USAGE}"),
    };

    iced::application(move || ui::App::boot(paths.clone()), ui::App::update, ui::App::view)
        .title(ui::App::title)
        .subscription(ui::App::subscription)
        .theme(|_: &ui::App| iced::Theme::Light)
        .window_size((1400.0, 860.0))
        .antialiasing(true)
        .run()?;
    Ok(())
}

/// Play a part of a sound without the GUI (audio path smoke test).
fn headless_play(args: &[String], i: usize) -> anyhow::Result<()> {
    let wav = args.iter().find(|a| a.to_lowercase().ends_with(".wav")).context(USAGE)?;
    let t0: f64 = args.get(i + 1).context(USAGE)?.parse()?;
    let t1: f64 = args.get(i + 2).context(USAGE)?.parse()?;
    let audio = AudioBuffer::load(wav)?;
    let mut player = Player::new(&audio)?;
    player.play(t0, t1, false);
    let started = std::time::Instant::now();
    while player.state().playing {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    println!("played {t0}..{t1} s ({:.3} s expected) in {:.3} s", t1 - t0, started.elapsed().as_secs_f64());
    Ok(())
}
