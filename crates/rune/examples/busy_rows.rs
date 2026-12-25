//! Rows of text slide on a spring while the app thread is blocked again and again. Public API only.
//! Prints when each pause began and ended, and which row took each press.
//! Usage: `busy_rows <rows> <characters> <pause ms> <update|press> [pauses]`
//!
//! A profile build with `RUNE_LANDINGS=<file>` also writes when each frame reached the screen.
#![allow(unsafe_code)]
use rune::{App, AppSpec, Color, Cx, El, Live, Spring, TextStyle, Tx, col, el, text};
use std::{sync::mpsc, thread::sleep, time::Duration};

struct State { x: Live<[f32; 2]>, up: bool, n: u32 }
const SPRING: Spring = Spring::new(0.65, 0.0);

fn arg(n: usize, default: &str) -> String { std::env::args().nth(n).unwrap_or_else(|| default.into()) }
fn pause() -> Duration { Duration::from_millis(arg(3, "150").parse().unwrap()) }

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

fn line(row: usize, characters: usize) -> String {
    let words = ["signal", "harbor", "violet", "copper", "meadow", "lantern", "granite", "thistle", "orbit", "quarry", "saddle"];
    let text: String = (0..characters).map(|i| words[(row * 7 + i * (3 + row % 4)) % words.len()].to_owned() + " ").collect();
    text[..characters].to_owned()
}

fn on(name: &str) -> bool { std::env::var_os(name).is_some() }

fn block() {
    let from = stamp();
    sleep(pause());
    println!("pause {from:.6} {:.6}", stamp());
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let (rows, characters): (usize, usize) = (arg(1, "20").parse().unwrap(), arg(2, "50").parse().unwrap());
    let h = 480. / rows as f32;
    // `BUSY_CARD=1`: one plain card moves, without any text.
    let list = if on("BUSY_CARD") { el().w_full().h(480.).radius(16.).fill(Color { r: 0.5, g: 0.2, b: 0.6, a: 1. }) } else { (0..rows).fold(col().w_full().h(480.), |c, i| {
        c.child(el().key(format!("r{i}")).w_full().h(h).child(text(if i == 3 && s.n > 0 { format!("changed {} times", s.n) } else { line(i, characters) }).font(TextStyle::new((h * 0.72).min(14.), 400.)))
            .on_press(move |_: &mut State, _: &mut Tx| println!("row {i} {:.6}", stamp())))
    }) };
    // `BUSY_MARK=1`: a white bar that moves with the rows, for a watcher of the screen. `BUSY_MARK=soft`: one
    // that lets half through, so that it is brighter where it is drawn twice.
    let list = if let Ok(mark) = std::env::var("BUSY_MARK") { list.child(el().absolute(780., 0.).key("mark").size(16., 40.).fill(Color { a: if mark == "soft" { 0.5 } else { 1.0 }, ..Color::WHITE })) } else { list };
    el().w_full().h_full().fill(Color::BLACK)
        .child({
            let list = list.absolute(if on("BUSY_CLIP") { 0. } else { 20. }, if on("BUSY_CLIP") { 0. } else { 20. }).size(800., 480.).key("list").live_offset(s.x.smooth(SPRING));
            // `BUSY_CLIP=1`: the rows move behind a window of their own.
            if on("BUSY_CLIP") { el().absolute(20., 20.).size(800., 400.).key("clip").clip_y().child(list) } else { list }
        })
        // `BUSY_OVER=1`: a pane one can see through, painted over the rows.
        .children(on("BUSY_OVER").then(|| el().absolute(60., 180.).size(240., 160.).key("over").radius(16.).fill(Color { r: 0.2, g: 0.3, b: 0.9, a: 0.6 }).child(text("painted over the rows"))))
        // Away from the rows: a press here blocks the app, as slow work in a handler does.
        .child(el().absolute(880., 20.).key("work").size(100., 60.).fill(Color { r: 0.3, g: 0.7, b: 0.6, a: 1. })
            .on_press(|s: &mut State, _: &mut Tx| {
                // `BUSY_FIRST=1`: the work comes after the change, in the same handler.
                if !on("BUSY_FIRST") { block(); }
                s.up = !s.up; s.x.set([0., if s.up { 180. } else { 0. }]); println!("turn {} {:.6}", s.up, stamp());
                if on("BUSY_FIRST") { block(); }
            }))
}

/// Real mouse events for a blocked app, put in its queue from another thread as macOS does.
#[cfg(target_os = "macos")]
mod mouse {
    use std::ffi::{CStr, c_char, c_long, c_ulong, c_void};
    use std::sync::atomic::{AtomicIsize, AtomicPtr, Ordering::SeqCst};
    type Id = *mut c_void;
    #[repr(C)]
    struct Point(f64, f64);
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Id;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> Id;
        fn objc_autoreleasePoolPop(pool: Id);
    }
    fn class(n: &CStr) -> Id { unsafe { objc_getClass(n.as_ptr()) } }
    fn sel(n: &CStr) -> Id { unsafe { sel_registerName(n.as_ptr()) } }
    static APP: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
    static WINDOW: AtomicIsize = AtomicIsize::new(0);

    /// Notes the app and its window. On the app thread.
    pub fn find() {
        // SAFETY: AppKit on its own thread, each call cast to the selector's signature.
        unsafe {
            let get: extern "C" fn(Id, Id) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let number: extern "C" fn(Id, Id) -> c_long = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let app = get(class(c"NSApplication"), sel(c"sharedApplication"));
            WINDOW.store(number(get(get(app, sel(c"windows")), sel(c"firstObject")), sel(c"windowNumber")) as isize, SeqCst);
            APP.store(app, SeqCst);
        }
    }

    /// Clicks at window point (`x`, `y` from the top). From any thread.
    pub fn click(x: f64, y: f64) {
        #[allow(clippy::type_complexity)]
        // SAFETY: making an event and `postEvent:atStart:` are allowed off the main thread.
        unsafe {
            let post: extern "C" fn(Id, Id, Id, bool) = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let make: extern "C" fn(Id, Id, c_ulong, Point, c_ulong, f64, c_long, Id, c_long, c_long, f32) -> Id = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
            let pool = objc_autoreleasePoolPush();
            for (kind, n) in [(1, 1), (2, 2)] {
                let at = super::stamp();
                let event = make(class(c"NSEvent"), sel(c"mouseEventWithType:location:modifierFlags:timestamp:windowNumber:context:eventNumber:clickCount:pressure:"),
                    kind, Point(x, 720. - y), 0, at, WINDOW.load(SeqCst) as c_long, std::ptr::null_mut(), n, 1, 1.);
                if kind == 1 { println!("click {y} {at:.6}"); }
                post(APP.load(SeqCst), sel(c"postEvent:atStart:"), event, false);
                std::thread::sleep(std::time::Duration::from_millis(3));
            }
            objc_autoreleasePoolPop(pool);
        }
    }
}
#[cfg(not(target_os = "macos"))]
mod mouse {
    pub fn find() {}
    pub fn click(_: f64, _: f64) {}
}
use mouse::click;

fn main() {
    let (ready, started) = mpsc::sync_channel(1);
    let app = App::new(AppSpec::new("Busy rows", (1000., 720.), || State { x: Live::new([0., 0.]), up: false, n: 0 }, view))
        .on_ready(move |_| { mouse::find(); let _ = ready.try_send(()); });
    // `BUSY_AT=x,y` opens it there, for another screen.
    let at = std::env::var("BUSY_AT").ok().and_then(|v| { let (x, y) = v.split_once(',')?; Some((x.parse().ok()?, y.parse().ok()?)) });
    let app = if let Some(at) = at { app.logical_position(at) } else { app };
    let h = app.handle();
    // `BUSY_TICK=1`: a row's text changes ten times a second, moving or not.
    if on("BUSY_TICK") { let h = app.handle(); std::thread::spawn(move || for _ in 0..40 { sleep(Duration::from_millis(100)); h.update(|s, _| s.n += 1); }); }
    std::thread::spawn(move || {
        started.recv().unwrap();
        sleep(Duration::from_millis(900));
        for k in 0..arg(5, "6").parse::<u32>().unwrap() {
            h.update(|s, _| { s.up = !s.up; s.x.set([0., if s.up { 180. } else { 0. }]); println!("go {} {:.6}", s.up, stamp()); });
            // `BUSY_WAIT=<ms>`: how long after it started the pause comes, `BUSY_STEP=<ms>` later each time.
            let ms = |name: &str, or: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or);
            sleep(Duration::from_millis(ms("BUSY_WAIT", 135) + u64::from(k) * ms("BUSY_STEP", 0)));
            if arg(4, "update") == "update" { h.update_if(|_, _| { block(); false }); }
            if arg(4, "update") == "press" { click(930., 50.); }
            // Clicks on the rows at different moments of the pause.
            let wait = Duration::from_millis(20 + (u64::from(k) * 37) % 100);
            if arg(6, "") == "click" { sleep(wait); click(300., 260.); }
            // `BUSY_REST=<ms>`: how long the rows rest between two moves.
            sleep(pause() + Duration::from_millis(ms("BUSY_REST", 700)));
        }
        h.quit();
    });
    app.run();
}
