//! A pretend app and a pretend screen, walked through every short order of what can happen.
//!
//! The app steps Rune's own store by Rune's own rule for late frames. The screen shows, at each
//! refresh, the last picture and the last layers that had got to it. What is checked is only what a
//! person at that screen would see: the group is there exactly once in every refresh, it never jumps,
//! and a press finds it where it was.
//!
//! The group moves by its own offset, or comes in and goes out. Then its place says how far it has come:
//! at 0 it is there, at [`ABSENT`] it is not.
//!
//! Pictures and layers don't get to the screen together. On a Mac, what changes about a layer is seen
//! with the next refresh, and a window's picture handed over at the same moment one refresh later,
//! also in one transaction and with the GPU done. Rune draws a picture for the refresh it is seen in.
//! Nothing says it always is so, and everything runs as if both came with the next refresh too.

use super::*;
use rune_core::runtime_pods::frame_clock::{MAX_GAP, split};
use rune_motion::{Curve, Easing, Mount, NodeSpec, Rect, Spring, SpringPair, Transition, Vec2, prop};

const P: f64 = 1.0 / 120.0;
const G: NodeId = NodeId(1);
const OTHER: NodeId = NodeId(2);
const SPRING: Spring = Spring::new(0.2, 0.0);
/// How far away something is that isn't there.
const ABSENT: f32 = 180.0;
/// Points a second.
const THROW: f32 = 1500.0;
/// Where the screen's clock is when the store's is at 0.
const AHEAD: f64 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act { Nothing, To(f32), Throw(f32), Put(f32), Tween(f32), OtherMoves }
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault { No, NoSurface, NotPresented, Lost, Late, GiveBack, Drop, Covered }
#[derive(Clone, Copy, Debug)]
struct Turn {
    act: Act,
    /// The app does it between two frames, as for a key press, not in the frame.
    between: bool,
    /// How long the handler takes after that, in refreshes.
    slow: f64,
    fault: Fault,
}

const fn turn(act: Act, slow: f64, fault: Fault) -> Turn { Turn { act, between: false, slow, fault } }
const QUIET: Turn = turn(Act::Nothing, 0.0, Fault::No);

#[derive(Clone, Copy, Debug)]
enum Layer { Gone, Runs { on: Played } }
/// What becomes of the patch: a picture of the window, over which the layer is or which is over the layer
/// from some time on.
#[derive(Clone, Copy, Debug)]
enum Cover { Bare, Under(Has), Over(Has, f64) }

fn y(on: &Played, at: f64) -> f32 { on.pose(at).offset.y }

/// Where a picture of the window has the group, if it does, and how fast it moves it, a refresh.
type Has = Option<(f32, f32)>;

struct World {
    scene: Scene,
    by: Mover,
    away: Away,
    /// The refresh the app wakes for next.
    k: i64,
    last: f64,
    /// Something still moved after the last frame.
    running: bool,
    /// The window's pictures, each with the first refresh that has it.
    windows: Vec<(i64, Has)>,
    layers: Vec<(i64, Layer)>,
    patches: Vec<(i64, Cover)>,
    /// Refreshes in which nothing was on the screen.
    hidden: Vec<(i64, i64)>,
    /// Refreshes up to which the app itself made the group jump, or nothing was on the screen.
    excused: Vec<(i64, i64)>,
    /// Refreshes in which it has just been sent elsewhere.
    turned: Vec<std::ops::RangeInclusive<i64>>,
    /// Refreshes in which it was just given another speed at once.
    thrown: Vec<(i64, i64)>,
    lifts: usize,
    stays: usize,
    /// How many refreshes after a layer a picture of the window is seen that was handed over with it.
    lag: i64,
    /// By how much of a refresh even a quick frame is late.
    after: f64,
    /// Where the app last sent it.
    goal: f32,
    /// Since when it has to come home.
    asked: Option<f64>,
    /// The first refresh with a picture of the window that the patch waits for.
    back: Option<i64>,
}

impl World {
    fn new((lag, after): Screen, by: Mover) -> Self {
        let mut scene = Scene::new();
        for id in [G, OTHER] { scene.insert(id, Self::spec(), Mount::Initial); }
        scene.store_mut().set(G, prop::OFFSET, Vec2::ZERO);
        scene.store_mut().set(OTHER, prop::OFFSET, Vec2::ZERO);
        scene.frame_at(0.0);
        Self { scene, by, away: Away::default(), k: 1, last: 0.0, running: false, windows: vec![(0, Some((0.0, 0.0)))], layers: vec![(0, Layer::Gone)], patches: vec![(0, Cover::Bare)], hidden: Vec::new(), excused: Vec::new(), turned: Vec::new(), thrown: Vec::new(), lifts: 0, stays: 0, lag, after, goal: 0.0, asked: None, back: None }
    }

    fn spec() -> NodeSpec {
        NodeSpec::new(Rect::new(0.0, 0.0, 100.0, 100.0)).transition(Transition::offset(0.0, ABSENT).springs(SpringPair::new(SPRING, SPRING)))
    }

    /// Where the app has the group.
    fn place(&self) -> f32 {
        if self.by == Mover::Presence && !self.scene.contains(G) { return ABSENT; }
        self.scene.pose(G, self.by).map_or(0.0, |p| p.offset.y)
    }

    fn path(&self, id: NodeId, by: Mover) -> Option<Path> { self.scene.path(id, by, 0.0).ok() }

    fn has(&self) -> Has {
        let speed = match self.scene.path(G, self.by, 0.0) {
            Ok(path) => path.speed(self.scene.store().now()),
            Err(_) if self.by == Mover::Offset => self.scene.store().velocity(G, prop::OFFSET).map_or(0.0, |v| v.y.abs()),
            Err(_) => 0.0,
        };
        Some((self.place(), speed * P as f32))
    }

    fn act(&mut self, act: Act) {
        let to = |y| Vec2 { x: 0.0, y };
        if let Act::OtherMoves = act {
            let there = self.scene.store().target(OTHER, prop::OFFSET) == Some(to(50.0));
            self.scene.store_mut().animate(OTHER, prop::OFFSET, to(if there { 0.0 } else { 50.0 }), SPRING);
        }
        let (Act::To(v) | Act::Throw(v) | Act::Put(v) | Act::Tween(v)) = act else { return };
        self.goal = v;
        if self.by == Mover::Presence {
            // It can only come and go.
            self.goal = if v < 60.0 { 0.0 } else { ABSENT };
            if v < 60.0 { self.scene.insert(G, Self::spec(), Mount::Animated); } else { self.scene.remove(G); }
            return;
        }
        let store = self.scene.store_mut();
        match act {
            Act::Throw(_) => { store.animate_with_velocity(G, prop::OFFSET, to(v), to(-THROW), SPRING); }
            Act::Tween(_) => { store.animate(G, prop::OFFSET, to(v), Curve::tween(0.1, Easing::Linear)); }
            Act::Put(_) => { store.set(G, prop::OFFSET, to(v)); }
            _ => { store.animate(G, prop::OFFSET, to(v), SPRING); }
        }
    }

    /// Does them, to be seen from refresh `on` on. `has` is the window's newest picture.
    fn effects(&mut self, effects: Effects<Effect>, on: i64, has: Has) {
        for e in effects {
            match e {
                Effect::Show(leg) => { self.lifts += 1; self.layers.push((on, Layer::Runs { on: Played::new(leg.path) })); }
                Effect::Turn { to, at, .. } => {
                    let Some((_, Layer::Runs { on: mut played })) = self.layers.last().copied() else { panic!("no layer") };
                    played.turn(to.path, at);
                    self.layers.push((on, Layer::Runs { on: played }));
                }
                Effect::Hide => self.layers.push((on, Layer::Gone)),
                Effect::Under => self.patches.push((on, Cover::Under(has))),
                Effect::Over(at) => self.patches.push((on, Cover::Over(has, at))),
                Effect::Bare => self.patches.push((on, Cover::Bare)),
                Effect::Stays(_) => self.stays += 1,
                Effect::Prepare(_) | Effect::Whole => {}
            }
        }
    }

    /// One frame of the app, begun at refresh `k`. When it takes no time, what it changes about layers is
    /// seen at `k + 1`, and its picture then or one later.
    fn frame(&mut self, t: Turn) {
        let begin = self.k as f64 * P;
        if self.back.is_some_and(|r| r < self.k) { self.back = None; let e = self.away.step(Event::Shown); self.effects(e, self.k + 1, None); }
        if t.fault == Fault::Drop {
            let e = self.away.step(Event::Drop);
            self.back = None;
            self.effects(e, self.k + 1, None);
            // Hidden, and shown again with a whole picture.
            self.hidden.push((self.k, self.k + 1));
            self.excused.push((self.k, self.k + 1));
            self.windows.push((self.k, self.has()));
        }
        if t.fault == Fault::GiveBack { let e = self.away.step(Event::GiveBack(Home::Window)); self.effects(e, self.k + 1, None); }
        if t.between { self.act(t.act); }
        let step = split(begin - self.last, self.running);
        // The refresh its picture is for.
        let due = AHEAD + begin + P * (1 + self.lag) as f64;
        let ahead = due - (self.scene.store().now() + step.total());
        self.away.before_step(&mut self.scene, ahead, due - step.dt);
        self.scene.set_time(self.scene.store().now() + step.catch_up);
        if !t.between { self.act(t.act); }
        self.scene.frame_at(self.scene.store().now() + step.dt);
        let now = begin + t.slow * P;
        let seen = due.max(AHEAD + now + if t.slow < 1.0 { 0.0 } else { P }) + self.after * P;
        let may = if t.fault == Fault::Covered { Err(Home::Covered) } else { Ok(()) };
        let moves = |id, by| self.scene.path(id, by, 0.0) != Err(rune_motion::NoPath::Still);
        let (group, others) = (moves(G, self.by).then_some((G, self.by, may)), moves(OTHER, Mover::Offset));
        let motion = self.away.motion(&self.scene, group, others);
        let e = self.away.step(Event::Frame { motion, due, seen, period: P });
        let prepares = e.clone().into_iter().find_map(|e| if let Effect::Prepare(leg) = e { Some(leg.path.pose(leg.path.start()).offset.y) } else { None });
        self.effects(e, self.k + 1, None);
        if prepares.is_some() { let e = self.away.step(Event::Ready(t.fault != Fault::NoSurface)); self.effects(e, self.k + 1, None); }
        // One that waited in vain for a frame in time comes home wherever that has it.
        self.asked = self.away.leg().and(self.away.why()).map(|_| self.asked.unwrap_or(seen));
        let forced = self.asked.is_some_and(|at| seen - at >= PATIENCE - 1e-9);
        let has = self.has().filter(|_| self.away.left_out().is_none());
        // The first refresh after the app is done with it.
        let on = if t.slow < 1.0 { self.k + 1 } else { (now / P + 1e-6).floor() as i64 + 1 };
        let ok = t.fault != Fault::NotPresented;
        // The GPU may need longer than the app knows.
        let there = on + self.lag + i64::from(t.fault == Fault::Late);
        // A window that moves the group itself has it jump when it is late, as it does without a layer.
        // The refresh it does so in proves nothing.
        // So does one whose last picture before it goes never got to the screen.
        let from = has.map(|h| h.0).or(prepares);
        if let (Some(a), Some((_, Some((b, _))))) = (from, self.windows.last()) && (a - b).abs() > 0.6 { self.excused.push((on, there + 1)); }
        if forced && ok { self.excused.push((on, there + 1)); }
        if ok {
            // A patch waits for the picture it came with, or for a later one.
            if self.away.hands_over() { self.back = None; }
            let waits = self.away.patched() || self.away.patches();
            // Handed over, and dropped by the system.
            if t.fault != Fault::Lost { self.windows.push((there, has)); if waits { self.back.get_or_insert(there); } }
        }
        // As the host does.
        if self.away.changes() { let e = self.away.step(Event::Presented(ok)); self.effects(e, on, has); }
        self.away.after_present(&mut self.scene);
        if matches!(t.act, Act::Put(_) | Act::Tween(_)) { self.excused.push((self.k, on + 3 + self.lag)); }
        if matches!(t.act, Act::Throw(_)) { self.thrown.push((self.k, on + 3)); }
        if matches!(t.act, Act::To(_)) { self.turned.push(on..=on + 1); }
        // Rune starts what a late frame started when it shows, not when it was due. An away group's
        // path does that itself.
        let late = (now - begin).min(MAX_GAP);
        if ok && late > 0.0 && self.away.leg().is_none() { let mut started = self.scene.store().started().to_vec(); self.scene.store_mut().delay(&mut started, late); }
        self.last = begin;
        self.running = [(G, self.by), (OTHER, Mover::Offset)].iter().any(|(id, by)| self.scene.path(*id, *by, 0.0) != Err(rune_motion::NoPath::Still));
        self.k = on.max(self.k + 1);
    }

    /// Everything a person would notice, over all refreshes so far.
    fn check(&self) -> Result<(), String> {
        // What is on the screen at each refresh: the last of each that had got there. The patch covers the window.
        fn last<T: Copy>(of: &[(i64, T)], n: i64) -> Vec<T> {
            let mut all = vec![of[0].1; n as usize + 1];
            for (on, is) in of { all.iter_mut().skip(*on as usize).for_each(|r| *r = *is); }
            all
        }
        let (windows, layers) = (last(&self.windows, self.k), last(&self.layers, self.k));
        // The patch on the screen at refresh `r`. One whose time hasn't come leaves the one before it.
        let patch = |r: i64| self.patches.iter().take_while(|(on, _)| *on <= r).fold(Cover::Bare, |was, (_, is)| match is {
            Cover::Over(_, at) if AHEAD + r as f64 * P < *at => was,
            is => *is,
        });
        // What the window's own place shows, and whether the group's layer is over it.
        let picture = |r: i64| match patch(r) { Cover::Bare => (windows[r as usize], true), Cover::Under(has) => (has, true), Cover::Over(has, _) => (has, false) };
        let among = |of: &[(i64, i64)], r: i64| of.iter().any(|(a, b)| (*a..=*b).contains(&r));
        let excused = |r: i64| among(&self.excused, r);
        let was_at = std::cell::Cell::new(0.0);
        // How far the quickest turn or throw here takes it from its old path in the first two refreshes.
        let turn = |r: i64| {
            let turned = if self.turned.iter().any(|t| t.contains(&r)) { 2.0 * 240.0 * (std::f32::consts::TAU / 0.2 * P as f32).powi(2) } else { 0.0 };
            if among(&self.thrown, r) { turned + 2.0 * THROW * P as f32 } else { turned }
        };
        // Where the screen has it at refresh `r`, how far it could go in one refresh, and if a layer shows it.
        let look = |r: i64| -> Result<(f32, f32, bool), String> {
            let s = AHEAD + r as f64 * P;
            let (shown, over) = picture(r);
            match (shown, layers[r as usize]) {
                (Some((y, speed)), layer) if !over || matches!(layer, Layer::Gone) => Ok((y, speed * (1.0 + self.after) as f32 + 0.6, false)),
                (None, Layer::Runs { on }) if over => {
                    // At a turn both ways count: one of them moves it up to the turn, the other after it.
                    let speed = (0..=32).map(|i| s - P + f64::from(i) * P / 16.0).map(|t| on.on(t).speed(t)).fold(0.0, f32::max);
                    // Frames that are all a little late have it go a little further between two of them.
                    Ok((y(&on, s), speed * (P * (1.0 + self.after)) as f32 + 0.6, true))
                }
                _ if among(&self.hidden, r) => Ok((was_at.get(), 0.0, false)),
                (Some(_), _) => Err(format!("refresh {r}: shown twice")),
                (None, _) => Err(format!("refresh {r}: not shown")),
            }
        };
        let mut was = look(0)?;
        for r in 1..self.k {
            let now = look(r)?;
            // While the window has it, it is where the app moves it.
            // The last of what goes out is too faint to be seen, and is gone from one frame to the next.
            let faint = self.by == Mover::Presence && now.0.min(was.0) > ABSENT * 0.97;
            if (now.2 || was.2) && !excused(r) && !faint {
                let most = now.1.max(was.1);
                if (now.0 - was.0).abs() > most { return Err(format!("refresh {r}: from {:.2} to {:.2}, at most {most:.2}", was.0, now.0)); }
            }
            // Input made between this refresh and the next finds it here, give or take that refresh.
            if now.2 && !excused(r) && !excused(r + 1) && !self.excused.iter().any(|(a, _)| *a >= r) {
                let m = AHEAD + (r as f64 + 0.5) * P;
                match self.away.seen(m) {
                    Seen::At(G, _, at) if (at.offset.y - now.0).abs() <= now.1 + look(r + 1).map_or(0.0, |n| n.1) + 0.6 => {}
                    // The app has painted it there itself, in a picture that is a refresh late.
                    Seen::AsPainted if picture(r + 1).0.is_some_and(|(at, _)| (at - now.0).abs() <= now.1 + 0.6 + turn(r).max(turn(r + 1))) => {}
                    other => return Err(format!("input at refresh {r}: the screen has {:.2}, input finds {other:?}", now.0)),
                }
            }
            was = now;
            was_at.set(now.0);
        }
        Ok(())
    }

    fn run(turns: &[Turn], screen: Screen, by: Mover) -> Result<Self, String> {
        let mut w = Self::new(screen, by);
        w.frame(QUIET);
        for t in turns { w.frame(*t); }
        // Until everything has come to rest, and a little longer.
        let mut still = 0;
        for _ in 0..200 { w.frame(QUIET); still = if w.running || w.away.leg().is_some() { 0 } else { still + 1 }; if still == 7 { break; } }
        w.k -= 1;
        w.check()?;
        let rest = match by { Mover::Offset => w.scene.store().target(G, prop::OFFSET).unwrap().y, Mover::Presence => w.place() };
        if w.away.leg().is_some() || w.away.left_out().is_some() || !matches!(w.layers.last(), Some((_, Layer::Gone))) || !matches!(w.patches.last().unwrap().1, Cover::Bare) { return Err("still away after everything has come to rest".into()); }
        if (rest - w.goal).abs() > 0.01 { return Err(format!("rests at {rest}, was sent to {}", w.goal)); }
        if w.windows.last().unwrap().1.is_none_or(|h| (h.0 - rest).abs() > 0.01) { return Err(format!("rests at {:?}, not {rest}", w.windows.last())); }
        Ok(w)
    }
}

/// How many refreshes a picture comes after a layer, and by how much of one even a quick frame is late.
type Screen = (i64, f64);
/// The last is what a Mac does.
const SCREENS: [Screen; 3] = [(0, 0.0), (1, 0.25), (1, 0.0)];

fn must(turns: &[Turn]) -> World {
    let on = |by| SCREENS.map(|s| World::run(turns, s, by).unwrap_or_else(|e| panic!("{e}, by its {by:?} on {s:?}: {}", told(turns)))).into_iter().next_back().unwrap();
    on(Mover::Presence);
    on(Mover::Offset)
}

/// What a turn of the app can be, for the exhaustive walk: each act quick, slow and very slow, and each fault.
fn turns() -> Vec<Turn> {
    let mut all = vec![QUIET, turn(Act::Nothing, 1.3, Fault::No), turn(Act::Nothing, 18.4, Fault::No), turn(Act::Nothing, 40.0, Fault::No)];
    for act in [Act::To(180.0), Act::To(-60.0)] {
        for slow in [0.0, 1.3, 18.4, 40.0] { all.push(turn(act, slow, Fault::No)); all.push(Turn { between: true, ..turn(act, slow, Fault::No) }); }
        for fault in [Fault::NoSurface, Fault::NotPresented, Fault::Lost, Fault::Late, Fault::Covered] { all.push(turn(act, 0.0, fault)); all.push(turn(act, 18.4, fault)); }
    }
    for act in [Act::Throw(0.0), Act::Put(33.0), Act::Tween(90.0), Act::OtherMoves] { all.push(turn(act, 0.0, Fault::No)); all.push(turn(act, 18.4, Fault::No)); }
    all.push(turn(Act::OtherMoves, 0.0, Fault::Late));
    for fault in [Fault::NotPresented, Fault::Lost, Fault::Late, Fault::GiveBack, Fault::Drop, Fault::Covered] { all.push(turn(Act::Nothing, 0.0, fault)); all.push(turn(Act::Nothing, 18.4, fault)); }
    all
}

#[test]
fn every_order_of_two_turns_keeps_the_laws_whatever_the_time_between() {
    let (all, mut lifts, mut runs) = (turns(), 0, 0);
    for a in &all { for b in &all { for gap in [0, 1, 6] {
        let mut run = vec![*a];
        run.extend(std::iter::repeat_n(QUIET, gap));
        run.push(*b);
        lifts += must(&run).lifts;
        runs += 1;
    } } }
    assert!(lifts > runs / 3, "enough of them go away, or this proves little: {lifts} of {runs}");
}

/// A run in few words: what happens, with the quiet frames between counted.
fn told(run: &[Turn]) -> String {
    let (mut out, mut quiet) = (String::new(), 0);
    for t in run {
        if format!("{t:?}") == format!("{QUIET:?}") { quiet += 1; continue; }
        if quiet > 0 { out += &format!("{quiet} quiet, "); quiet = 0; }
        out += &format!("{:?}{}{}{}, ", t.act, if t.between { " between" } else { "" }, if t.slow > 0.0 { format!(" slow {}", t.slow) } else { String::new() }, if t.fault == Fault::No { String::new() } else { format!(" {:?}", t.fault) });
    }
    if quiet > 0 { out += &format!("{quiet} quiet"); }
    out
}

fn fails(run: &[Turn]) -> bool { SCREENS.iter().any(|s| [Mover::Offset, Mover::Presence].iter().any(|by| World::run(run, *s, *by).is_err())) }

/// The run without whatever it fails without too.
fn shortest(mut run: Vec<Turn>) -> Vec<Turn> {
    loop {
        let shorter = (0..run.len()).map(|i| { let mut r = run.clone(); r.remove(i); r });
        let calmer = (0..run.len()).filter(|i| format!("{:?}", run[*i]) != format!("{QUIET:?}")).map(|i| { let mut r = run.clone(); r[i] = QUIET; r });
        let Some(next) = shorter.chain(calmer).find(|r| fails(r)) else { return run };
        run = next;
    }
}

fn long_runs(n: usize, mut seed: u64) {
    let all = turns();
    let mut next = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 20) as usize % n };
    for _ in 0..n {
        let run: Vec<Turn> = (0..14).map(|_| if next(3) == 0 { QUIET } else { all[next(all.len())] }).collect();
        if fails(&run) { must(&shortest(run)); }
    }
}

#[test]
fn long_mixed_up_runs_keep_the_laws() { long_runs(250, 0x2545_f491_4f6c_dd1d); }

/// The same laws over far more: every order of three turns, and long runs from `AWAY_SEED`.
#[test]
#[ignore = "a search, not a gate: about a minute"]
fn a_long_search_keeps_the_laws() {
    let all = turns();
    for a in &all { for b in &all { for c in &all { must(&[*a, *b, *c]); } } }
    long_runs(30_000, rune_core::env::var("AWAY_SEED").and_then(|s| s.parse().ok()).unwrap_or(0x9e37_79b9_7f4a_7c15));
}

#[test]
fn a_plain_move_goes_away_on_its_first_frame_and_comes_back_when_it_ends() {
    let w = must(&[turn(Act::To(180.0), 0.0, Fault::No)]);
    assert_eq!((w.lifts, w.layers.len()), (1, 3), "there and back once");
    assert_eq!(w.layers[1].0, 3, "with the frame that starts it");
    let Layer::Runs { on } = w.layers[1].1 else { panic!() };
    let back = AHEAD + w.layers[2].0 as f64 * P;
    // Under the patch, until the window's own picture is there.
    assert!(back >= on.path().end() && back < on.path().end() + 5.0 * P, "back at {back}, ended at {}", on.path().end());
}

#[test]
fn a_late_picture_of_the_landing_leaves_no_gap_and_no_layer_behind_whatever_comes_next() {
    let away = |w: &mut World| { w.frame(QUIET); w.frame(turn(Act::To(180.0), 0.0, Fault::No)); };
    let mut w = World::new((1, 0.0), Mover::Offset);
    away(&mut w);
    let mut frames = 0;
    while w.away.leg().is_some() { w.frame(QUIET); frames += 1; }
    // The frame that brings it home is late, and then everything there is, twice.
    for a in turns() { for b in turns() {
        let mut run = vec![turn(Act::To(180.0), 0.0, Fault::No)];
        run.extend(std::iter::repeat_n(QUIET, frames - 1));
        run.extend([turn(Act::Nothing, 0.0, Fault::Late), a, b]);
        must(&run);
    } }
}

#[test]
fn a_pause_of_any_length_changes_nothing_on_the_screen() {
    let calm = must(&[turn(Act::To(180.0), 0.0, Fault::No)]);
    for slow in [1.5, 18.4, 29.0, 60.0] {
        let w = must(&[turn(Act::To(180.0), 0.0, Fault::No), QUIET, QUIET, turn(Act::Nothing, slow, Fault::No)]);
        let (Layer::Runs { on: a }, Layer::Runs { on: b }) = (calm.layers[1].1, w.layers[1].1) else { panic!() };
        assert_eq!((a, w.lifts, w.layers.len()), (b, 1, 3), "{slow}");
    }
}

#[test]
fn a_handler_that_turns_it_and_then_blocks_turns_it_from_where_the_screen_has_it() {
    for slow in [0.0, 5.0, 18.4] {
        let w = must(&[turn(Act::To(180.0), 0.0, Fault::No), QUIET, QUIET, turn(Act::To(0.0), slow, Fault::No)]);
        let Layer::Runs { on: Played { before: Some((at, from)), path: to } } = w.layers[2].1 else { panic!("no turn") };
        assert!((from.pose(at).offset.y - to.pose(at).offset.y).abs() < 1e-2, "{slow}: {:?} and {:?}", from.pose(at), to.pose(at));
        assert_eq!(w.lifts, 1);
    }
}

#[test]
fn what_steers_it_brings_it_home_and_it_goes_away_again_after_it_has_rested() {
    let chase: Vec<Turn> = (0..12).map(|i| turn(Act::To(20.0 * i as f32 + 20.0), 0.0, Fault::No)).collect();
    let w = must(&chase);
    assert_eq!((w.lifts, w.away.why()), (1, Some(Home::MidWay)), "home for the rest of that move");
    let mut again = chase;
    again.extend([QUIET; 80]);
    again.push(turn(Act::To(0.0), 0.0, Fault::No));
    assert_eq!(must(&again).lifts, 2);
}

#[test]
fn input_from_before_more_turns_than_it_remembers_finds_nothing_rather_than_a_guess() {
    let mut w = World::new((1, 0.0), Mover::Offset);
    w.frame(turn(Act::To(180.0), 0.0, Fault::No));
    let early = AHEAD + 2.5 * P;
    for i in 0..(PAST + 2) {
        for _ in 0..5 { w.frame(QUIET); }
        assert!(matches!(w.away.seen(early), Seen::At(..)) || i > PAST, "{i}");
        w.frame(turn(Act::To(if i % 2 == 0 { 0.0 } else { 180.0 }), 0.0, Fault::No));
    }
    assert_eq!(w.away.seen(early), Seen::Unknown);
}


#[test]
fn a_group_that_has_to_come_home_does_so_though_no_frame_is_on_time() {
    for (after, slow, frames) in [(0.25, 0.0, 1), (0.0, 1.3, 1), (0.0, 4.2, 5)] {
        let mut w = World::new((1, after), Mover::Offset);
        w.frame(QUIET);
        w.frame(turn(Act::To(180.0), 0.0, Fault::No));
        for _ in 0..3 { w.frame(turn(Act::Nothing, slow, Fault::No)); }
        assert!(w.away.leg().is_some());
        for _ in 0..frames { w.frame(turn(Act::Nothing, slow, Fault::GiveBack)); }
        assert!(w.away.leg().is_none(), "frames {slow} refreshes long and {after} late: still away after {frames}");
    }
}

#[test]
fn a_movement_that_stays_with_the_window_counts_once() {
    let mut w = World::new((1, 0.0), Mover::Offset);
    let mut counted = 0;
    w.frame(QUIET);
    for (k, fault) in std::iter::repeat_n(Fault::Covered, 40).enumerate() {
        let act = if k == 0 { Act::To(180.0) } else { Act::Nothing };
        w.frame(turn(act, 0.0, fault));
        counted += std::mem::take(&mut w.stays);
    }
    assert_eq!((counted, w.lifts), (1, 0));
}

#[test]
fn a_turn_whose_frame_was_dropped_is_made_with_the_next() {
    must(&[turn(Act::To(-60.0), 0.0, Fault::No), turn(Act::Nothing, 40.0, Fault::No), turn(Act::To(180.0), 40.0, Fault::No), turn(Act::To(-60.0), 0.0, Fault::NotPresented)]);
}
