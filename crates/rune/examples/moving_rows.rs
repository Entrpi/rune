//! The same rows of text glide up and down in a window on the same spring, moved by `live_offset` or
//! by scrolling, or stay still while a small card slides above them. Prints the CPU time per drawn frame.
//! Usage: `moving_rows <rows> <characters> <offset|scroll|card>`
use rune::{App, AppSpec, Color, Cx, El, FrameOutcome, Live, ScrollSpec, Spring, TextStyle, col, el, text};
use std::{sync::atomic::{AtomicU64, Ordering::Relaxed}, sync::mpsc, thread::sleep, time::{Duration, Instant}};

struct State { x: Live<[f32; 2]>, edited: bool }
static FRAMES: AtomicU64 = AtomicU64::new(0);
/// CPU time so far at each frame of the first glide.
static FIRST: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());
static GLIDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const SPRING: Spring = Spring::new(0.65, 0.0);

fn arg(n: usize, default: &str) -> String { std::env::args().nth(n).unwrap_or_else(|| default.into()) }

fn line(row: usize, characters: usize) -> String {
    // Every character different: the most images a first frame can need.
    if std::env::var_os("MOVING_ROWS_MANY").is_some() {
        return (0..characters).filter_map(|i| char::from_u32(0x4e00 + (row * characters + i) as u32)).collect();
    }
    let words = ["signal", "harbor", "violet", "copper", "meadow", "lantern", "granite", "thistle", "orbit", "quarry", "saddle"];
    let text: String = (0..characters).map(|i| words[(row * 7 + i * (3 + row % 4)) % words.len()].to_owned() + " ").collect();
    text[..characters].to_owned()
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let (rows, characters): (usize, usize) = (arg(1, "40").parse().unwrap(), arg(2, "50").parse().unwrap());
    let h = 620. / rows as f32;
    // An edit replaces the last row by a new first one.
    let shown = s.edited.then_some(rows).into_iter().chain(0..rows - usize::from(s.edited));
    let list = shown.fold(col().w_full().h(620.), |c, i| {
        c.child(el().key(format!("r{i}")).w_full().h(h).child(text(line(i, characters)).font(TextStyle::new((h * 0.72).min(14.), 400.))))
    });
    let glide = s.x.smooth(SPRING);
    let mut card = el().absolute(20., 12.).key("card").size(72., 40.).fill(Color { r: 0.3, g: 0.7, b: 0.6, a: 1. });
    let port = match arg(3, "offset").as_str() {
        "scroll" => col().scroll(ScrollSpec { stick_bottom: false }).child(list),
        "offset" => el().clip_y().child(list.key("list").live_offset(glide)),
        _ => { card = card.live_offset(glide); el().clip_y().child(list) }
    };
    el().w_full().h_full().fill(Color::BLACK).child(port.absolute(20., 70.).key("port").size(800., 480.)).child(card)
}

/// This process's CPU time so far, in milliseconds.
fn cpu() -> f64 { procwatch::snapshot().expect("process counters").cpu_s * 1e3 }

fn main() {
    let (ready, started) = mpsc::sync_channel(1);
    let app = App::new(AppSpec::new("Moving rows", (1000., 700.), || State { x: Live::new([0., 0.]), edited: false }, view))
        .on_ready(move |_| { let _ = ready.try_send(()); })
        .on_frame_encoded(|f| if f.outcome() == FrameOutcome::Drawn {
            FRAMES.fetch_add(1, Relaxed);
            if GLIDING.load(Relaxed) { let mut v = FIRST.lock().unwrap(); if v.len() < 20 { v.push(cpu()); } }
        });
    let app = if std::env::var_os("MOVING_ROWS_OUTLINES").is_some() { app.font_smoothing(rune::FontSmoothing::WindfoilChromium) } else { app };
    let h = app.handle();
    std::thread::spawn(move || {
        started.recv().unwrap();
        // Launch work is over before the first glide, so its frames show what starting one costs.
        sleep(Duration::from_millis(500));
        if std::env::var_os("MOVING_ROWS_EDIT").is_some() { h.update(|s, _| s.edited = true); }
        sleep(Duration::from_millis(400));
        FIRST.lock().unwrap().push(cpu());
        GLIDING.store(true, Relaxed);
        let begin = Instant::now();
        let mut from = None;
        for k in 1.. {
            let to = if k % 2 == 1 { 140. } else { 0. };
            h.update(move |s, tx| match arg(3, "offset").as_str() {
                "scroll" => { tx.animated(); tx.scroll_to_with("port", 0., to, SPRING); }
                "offset" => { s.x.set([if std::env::var_os("MOVING_ROWS_DIAGONAL").is_some() { to * 0.6 } else { 0. }, -to]); }
                _ => { s.x.set([to, 0.]); }
            });
            sleep(Duration::from_millis(410));
            if from.is_none() && begin.elapsed() > Duration::from_millis(1600) { from = Some((FRAMES.load(Relaxed), cpu())); }
            if begin.elapsed() > Duration::from_millis(6600) { break; }
        }
        let (frames, ms) = from.unwrap();
        let drawn = FRAMES.load(Relaxed) - frames;
        println!("{drawn} frames, {:.2} ms of CPU each", (cpu() - ms) / drawn as f64);
        println!("first frames: {}", FIRST.lock().unwrap().windows(2).map(|w| format!("{:.1}", w[1] - w[0])).collect::<Vec<_>>().join(" "));
        println!("memory: {:.1} MB", procwatch::snapshot().map_or(0.0, |s| s.footprint as f64 / 1e6));
        h.quit();
    });
    app.run();
}
