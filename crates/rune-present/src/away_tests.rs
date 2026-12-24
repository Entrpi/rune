//! A pretend app and a pretend screen, walked through every short order of what can happen.
//!
//! The app steps Rune's own store by Rune's own rule for late frames. The screen shows, at each
//! refresh, the last picture and the last layer that had got to it. What is checked is only what a
//! person at that screen would see.

use super::*;
use rune_core::runtime_pods::frame_clock::{MAX_GAP, split};
use rune_motion::{Curve, Easing, Spring, prop};

const P: f64 = 1.0 / 120.0;
const G: NodeId = NodeId(1);
const OTHER: NodeId = NodeId(2);
const SPRING: Spring = Spring::new(0.2, 0.0);
/// Where the screen's clock is when the store's is at 0.
const AHEAD: f64 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act { Nothing, To(f32), Throw(f32), Put(f32), Tween(f32), OtherMoves }
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault { No, NoSurface, NotPresented, GiveBack, Drop, Covered }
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
enum Layer { Gone, Runs { from: Option<(Leg, f64)>, to: Leg } }

fn y(leg: &Leg, at: f64) -> f32 { leg.path.at(at).y }

struct World {
    store: AnimationStore,
    away: Away,
    /// The refresh the app wakes for next.
    k: i64,
    last: f64,
    /// Something still moved after the last frame.
    running: bool,
    /// (first refresh that has it, where the window has the group if it does)
    windows: Vec<(i64, Option<f32>)>,
    layers: Vec<(i64, Layer)>,
    /// Refreshes up to which the app itself made the group jump, or nothing was on the screen.
    excused: Vec<(i64, i64)>,
    lifts: usize,
}

impl World {
    fn new() -> Self {
        let mut store = AnimationStore::new();
        store.set(G, prop::OFFSET, Vec2::ZERO);
        store.set(OTHER, prop::OFFSET, Vec2::ZERO);
        store.tick_at(0.0);
        Self { store, away: Away::default(), k: 1, last: 0.0, running: false, windows: vec![(0, Some(0.0))], layers: vec![(0, Layer::Gone)], excused: Vec::new(), lifts: 0 }
    }

    fn act(&mut self, act: Act) {
        let to = |y| Vec2 { x: 0.0, y };
        match act {
            Act::Nothing => {}
            Act::To(v) => { self.store.animate(G, prop::OFFSET, to(v), SPRING); }
            Act::Throw(v) => { self.store.animate_with_velocity(G, prop::OFFSET, to(v), to(-1500.0), SPRING); }
            Act::Tween(v) => { self.store.animate(G, prop::OFFSET, to(v), Curve::tween(0.1, Easing::Linear)); }
            Act::OtherMoves => { self.store.animate(OTHER, prop::OFFSET, to(if self.store.target(OTHER, prop::OFFSET) == Some(to(50.0)) { 0.0 } else { 50.0 }), SPRING); }
            Act::Put(v) => { self.store.set(G, prop::OFFSET, to(v)); }
        }
    }

    fn effects(&mut self, effects: Effects<Effect>, on: i64) {
        for e in effects {
            match e {
                Effect::Show(leg) => { self.lifts += 1; self.layers.push((on, Layer::Runs { from: None, to: leg })); }
                Effect::Turn { from, to, at } => self.layers.push((on, Layer::Runs { from: Some((from, at)), to })),
                Effect::Hide => self.layers.push((on, Layer::Gone)),
                Effect::Prepare(_) | Effect::Whole | Effect::Again => {}
            }
        }
    }

    /// One frame of the app, for refresh `k`, seen at `k + 1` when it takes no time.
    fn frame(&mut self, t: Turn) {
        let begin = self.k as f64 * P;
        if t.fault == Fault::Drop {
            let e = self.away.step(Event::Drop);
            self.effects(e, self.k);
            // Hidden, and shown again with a whole picture.
            self.excused.push((self.k, self.k + 1));
            self.windows.push((self.k, Some(self.store.get(G, prop::OFFSET).unwrap().y)));
        }
        if t.fault == Fault::GiveBack { let e = self.away.step(Event::GiveBack(Home::Window)); self.effects(e, self.k); }
        if t.between { self.act(t.act); }
        let step = split(begin - self.last, self.running);
        let due = AHEAD + begin + P;
        let ahead = due - (self.store.now() + step.total());
        self.away.before_step(&mut self.store, prop::OFFSET, ahead, due - step.dt);
        self.store.set_time(self.store.now() + step.catch_up);
        if !t.between { self.act(t.act); }
        self.store.tick_at(self.store.now() + step.dt);
        let now = begin + t.slow * P;
        let seen = AHEAD + (begin + P).max(now + if t.slow < 1.0 { 0.0 } else { P });
        let may = if t.fault == Fault::Covered { Err(Home::Covered) } else { Ok(()) };
        let group = (self.store.path(G, prop::OFFSET, 0.0) != Err(rune_motion::NoPath::Still)).then_some((G, may));
        let others = self.store.path(OTHER, prop::OFFSET, 0.0) != Err(rune_motion::NoPath::Still);
        let motion = self.away.motion(&self.store, prop::OFFSET, group, others);
        let e = self.away.step(Event::Frame { motion, due, seen });
        let prepares = e.clone().into_iter().any(|e| matches!(e, Effect::Prepare(_)));
        self.effects(e, self.k);
        if prepares { let e = self.away.step(Event::Ready(t.fault != Fault::NoSurface)); self.effects(e, self.k); }
        let has = self.away.left_out().is_none().then(|| self.store.get(G, prop::OFFSET).unwrap().y);
        // The first refresh after the app is done with it.
        let on = if t.slow < 1.0 { self.k + 1 } else { (now / P).floor() as i64 + 1 };
        let ok = t.fault != Fault::NotPresented;
        if ok { self.windows.push((on, has)); }
        let e = self.away.step(Event::Presented(ok));
        self.effects(e, on);
        self.away.after_present(&mut self.store, prop::OFFSET);
        if matches!(t.act, Act::Put(_) | Act::Tween(_)) { self.excused.push((self.k, on + 1)); }
        // Rune starts what a late frame started when it shows, not when it was due. An away group's
        // path does that itself.
        let late = (now - begin).min(MAX_GAP);
        if ok && late > 0.0 && self.away.leg().is_none() { let mut started = self.store.started().to_vec(); self.store.delay(&mut started, late); }
        self.last = begin;
        self.running = [G, OTHER].iter().any(|n| self.store.path(*n, prop::OFFSET, 0.0) != Err(rune_motion::NoPath::Still));
        self.k = on.max(self.k + 1);
    }

    /// Everything a person would notice, over all refreshes so far.
    fn check(&self) -> Result<(), String> {
        // What is on the screen at each refresh: the last of each that had got there.
        let (mut windows, mut layers) = (vec![self.windows[0].1; self.k as usize + 1], vec![self.layers[0].1; self.k as usize + 1]);
        for w in &self.windows { windows.iter_mut().skip(w.0 as usize).for_each(|r| *r = w.1); }
        for l in &self.layers { layers.iter_mut().skip(l.0 as usize).for_each(|r| *r = l.1); }
        // Where the screen has it at refresh `r`, how far it could go in one refresh, and if a layer shows it.
        let look = |r: i64| -> Result<(f32, f32, bool), String> {
            let s = AHEAD + r as f64 * P;
            match (windows[r as usize], layers[r as usize]) {
                (Some(y), Layer::Gone) => Ok((y, 0.0, false)),
                (None, Layer::Runs { from, to }) => {
                    let leg = match from { Some((from, until)) if s < until => from, _ => to };
                    // At a turn both ways count: one of them moves it up to the turn, the other after it.
                    let speed = (0..=8).flat_map(|i| [leg, to].map(|l| l.path.velocity(s - P + f64::from(i) * P / 4.0).y.abs())).fold(0.0, f32::max);
                    Ok((y(&leg, s), speed * P as f32 + 0.6, true))
                }
                (Some(_), Layer::Runs { .. }) => Err(format!("refresh {r}: shown twice")),
                (None, Layer::Gone) => Err(format!("refresh {r}: not shown")),
            }
        };
        let excused = |r: i64| self.excused.iter().any(|(a, b)| (*a..=*b).contains(&r));
        let mut was = look(0)?;
        for r in 1..self.k {
            let now = look(r)?;
            if (now.2 || was.2) && !excused(r) {
                let most = now.1.max(was.1).max(if now.2 && was.2 { 0.0 } else { now.1 + was.1 });
                if (now.0 - was.0).abs() > most { return Err(format!("refresh {r}: from {:.2} to {:.2}, at most {most:.2}", was.0, now.0)); }
            }
            // Input made between this refresh and the next finds it here, give or take that refresh.
            if now.2 && !excused(r) && !excused(r + 1) && !self.excused.iter().any(|(a, _)| *a >= r) {
                let m = AHEAD + (r as f64 + 0.5) * P;
                match self.away.seen(m) {
                    Seen::At(G, at) if (at.y - now.0).abs() <= now.1 + look(r + 1).map_or(0.0, |n| n.1) + 0.6 => {}
                    other => return Err(format!("input at refresh {r}: the screen has {:.2}, input finds {other:?}", now.0)),
                }
            }
            was = now;
        }
        Ok(())
    }

    fn run(turns: &[Turn]) -> Result<Self, String> {
        let mut w = Self::new();
        w.frame(QUIET);
        for t in turns { w.frame(*t); }
        // Until everything has come to rest, and a little longer.
        let mut still = 0;
        for _ in 0..200 { w.frame(QUIET); still = if w.running { 0 } else { still + 1 }; if still == 4 { break; } }
        w.k -= 1;
        w.check()?;
        let rest = w.store.target(G, prop::OFFSET).unwrap().y;
        if w.away.leg().is_some() || w.away.left_out().is_some() || !matches!(w.layers.last(), Some((_, Layer::Gone))) { return Err("still away after everything has come to rest".into()); }
        if w.windows.last().unwrap().1 != Some(rest) { return Err(format!("rests at {:?}, not {rest}", w.windows.last())); }
        Ok(w)
    }
}

fn must(turns: &[Turn]) -> World { World::run(turns).unwrap_or_else(|e| panic!("{e}\n{turns:#?}")) }

/// What a turn of the app can be, for the exhaustive walk: each act quick, slow and very slow, and each fault.
fn turns() -> Vec<Turn> {
    let mut all = vec![QUIET, turn(Act::Nothing, 1.3, Fault::No), turn(Act::Nothing, 18.4, Fault::No), turn(Act::Nothing, 40.0, Fault::No)];
    for act in [Act::To(180.0), Act::To(-60.0)] {
        for slow in [0.0, 1.3, 18.4, 40.0] { all.push(turn(act, slow, Fault::No)); all.push(Turn { between: true, ..turn(act, slow, Fault::No) }); }
        for fault in [Fault::NoSurface, Fault::NotPresented, Fault::Covered] { all.push(turn(act, 0.0, fault)); all.push(turn(act, 18.4, fault)); }
    }
    for act in [Act::Throw(0.0), Act::Put(33.0), Act::Tween(90.0), Act::OtherMoves] { all.push(turn(act, 0.0, Fault::No)); all.push(turn(act, 18.4, Fault::No)); }
    for fault in [Fault::NotPresented, Fault::GiveBack, Fault::Drop, Fault::Covered] { all.push(turn(Act::Nothing, 0.0, fault)); all.push(turn(Act::Nothing, 18.4, fault)); }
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

fn long_runs(n: usize, mut seed: u64) {
    let all = turns();
    let mut next = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 20) as usize % n };
    for _ in 0..n {
        let run: Vec<Turn> = (0..14).map(|_| if next(3) == 0 { QUIET } else { all[next(all.len())] }).collect();
        must(&run);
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
    let Layer::Runs { to, .. } = w.layers[1].1 else { panic!() };
    let back = AHEAD + w.layers[2].0 as f64 * P;
    assert!(back >= to.path.end() && back < to.path.end() + 3.0 * P, "back at {back}, ended at {}", to.path.end());
}

#[test]
fn a_pause_of_any_length_changes_nothing_on_the_screen() {
    let calm = must(&[turn(Act::To(180.0), 0.0, Fault::No)]);
    for slow in [1.5, 18.4, 29.0, 60.0] {
        let w = must(&[turn(Act::To(180.0), 0.0, Fault::No), QUIET, QUIET, turn(Act::Nothing, slow, Fault::No)]);
        let (Layer::Runs { to: a, .. }, Layer::Runs { to: b, .. }) = (calm.layers[1].1, w.layers[1].1) else { panic!() };
        assert_eq!((a, w.lifts, w.layers.len()), (b, 1, 3), "{slow}");
    }
}

#[test]
fn a_handler_that_turns_it_and_then_blocks_turns_it_from_where_the_screen_has_it() {
    for slow in [0.0, 5.0, 18.4] {
        let w = must(&[turn(Act::To(180.0), 0.0, Fault::No), QUIET, QUIET, turn(Act::To(0.0), slow, Fault::No)]);
        let Layer::Runs { from: Some((from, at)), to } = w.layers[2].1 else { panic!("no turn") };
        assert!((y(&from, at) - y(&to, at)).abs() < 1e-2, "{slow}: {} and {}", y(&from, at), y(&to, at));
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
    let mut w = World::new();
    w.frame(turn(Act::To(180.0), 0.0, Fault::No));
    let early = AHEAD + 2.5 * P;
    for i in 0..(PAST + 2) {
        for _ in 0..5 { w.frame(QUIET); }
        assert!(matches!(w.away.seen(early), Seen::At(..)) || i > PAST, "{i}");
        w.frame(turn(Act::To(if i % 2 == 0 { 0.0 } else { 180.0 }), 0.0, Fault::No));
    }
    assert_eq!(w.away.seen(early), Seen::Unknown);
}

