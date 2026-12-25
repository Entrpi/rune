//! A kit dialog, sheet or drawer comes and goes while the app thread is blocked on the way.
//! Prints when each movement was asked for, and when each pause began and ended.
//! Usage: `kit_busy <dialog|sheet|drawer> [pause ms] [times]`
//!
//! `BUSY_WAIT` and `BUSY_REST` are the milliseconds before and after a pause, `BUSY_STEP` makes each
//! round so much later than the one before, `BUSY_TURN` sends what moves back after so long and then
//! on again, and `BUSY_SIZE=<w>x<h>` is the window's size in points.
#![allow(unsafe_code)]
use rune::{App, AppSpec, Color, Cx, El, Tx, col, el, text};
use rune_kit::{Button, Dialog, Drawer, DrawerState, Kit, Sheet, SheetDetent, SheetState, root};
use std::{sync::mpsc, thread::sleep, time::Duration};

struct State { sheet: SheetState, drawer: DrawerState, dialog: bool }

fn arg(n: usize, default: &str) -> String { std::env::args().nth(n).unwrap_or_else(|| default.into()) }
fn setting(name: &str, default: u64) -> u64 { std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default) }
fn size() -> Option<(f32, f32)> {
    let size = std::env::var("BUSY_SIZE").ok()?;
    let (w, h) = size.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// The clock macOS stamps events and presented frames with.
fn stamp() -> f64 {
    #[cfg(target_os = "macos")]
    {
        #[link(name = "QuartzCore", kind = "framework")]
        unsafe extern "C" { fn CACurrentMediaTime() -> f64; }
        // SAFETY: takes nothing and only reads the clock.
        unsafe { CACurrentMediaTime() }
    }
    #[cfg(not(target_os = "macos"))]
    { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() }
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let k = Kit::neutral(true);
    let mut layer = Vec::new();
    // What the shade lies over: a white bar at each side, for a watcher of the screen, and rows.
    let bar = |x: f32| el().absolute(x, 0.).size(20., 600.).fill(Color::WHITE);
    let rows = (0..14).map(|i| text(format!("Row {i} of the page, under everything that comes")));
    let page = el().w_full().h_full().fill(k.c.page).child(bar(10.)).child(bar(770.))
        .child(col().absolute(60., 20.).gap(8.).children(rows));
    let lines = |what: &str| (0..8).map(|i| text(format!("Line {i} of the {what}"))).collect::<Vec<_>>();
    match arg(1, "dialog").as_str() {
        "sheet" => Sheet::new("details", &s.sheet).title("Details").children(lines("sheet"))
            .bind(|s: &mut State| &mut s.sheet).build(&k, cx, &mut layer),
        "drawer" => Drawer::new("side", &s.drawer).width(260.).children(lines("drawer"))
            .bind(|s: &mut State| &mut s.drawer).build(&k, cx, &mut layer),
        _ => Dialog::new("ask", "Really?").open(s.dialog).child(text("A line of the dialog"))
            .child(Button::new("Yes").on_press(|_: &mut State| println!("yes {:.6}", stamp())).build(&k).key("yes"))
            .build(&k, &mut layer),
    }
    root(page, layer)
}

fn go(s: &mut State, tx: &mut Tx, open: bool) {
    match (arg(1, "dialog").as_str(), open) {
        ("sheet", true) => drop(s.sheet.open_at(SheetDetent::Medium)),
        ("sheet", false) => drop(s.sheet.close()),
        ("drawer", true) => drop(s.drawer.open()),
        ("drawer", false) => drop(s.drawer.close()),
        _ => s.dialog = open,
    }
    tx.animated();
    println!("go {open} {:.6}", stamp());
}

fn main() {
    let (ready, started) = mpsc::sync_channel(1);
    let state = || State { sheet: SheetState::new(), drawer: DrawerState::new(), dialog: false };
    let app = App::new(AppSpec::new("Kit busy", size().unwrap_or((800., 600.)), state, view))
        .on_ready(move |_| { let _ = ready.try_send(()); });
    let h = app.handle();
    std::thread::spawn(move || {
        let wait = |ms: u64| sleep(Duration::from_millis(ms));
        started.recv().unwrap();
        wait(1500);
        let pause: u64 = arg(2, "150").parse().unwrap();
        for k in 0..arg(3, "10").parse::<u64>().unwrap() {
            let (open, later) = (k % 2 == 0, k * setting("BUSY_STEP", 0));
            h.update(move |s, tx| go(s, tx, open));
            let turn = setting("BUSY_TURN", 0);
            if turn > 0 {
                wait(turn + later);
                h.update(move |s, tx| go(s, tx, !open));
                wait(60);
                h.update(move |s, tx| go(s, tx, open));
            }
            wait(setting("BUSY_WAIT", 60) + later);
            if pause > 0 {
                h.update_if(move |_, _| {
                    let from = stamp();
                    sleep(Duration::from_millis(pause));
                    println!("pause {from:.6} {:.6}", stamp());
                    false
                });
            }
            wait(pause + setting("BUSY_REST", 900));
        }
        h.quit();
    });
    app.run();
}
