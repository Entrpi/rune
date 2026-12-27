//! A pretend app and a pretend screen, walked through every short order of what can happen.
//!
//! The app steps Rune's own store by Rune's own rule for late frames. The screen shows, at each
//! refresh, the last picture and the last layers that had got to it. What is checked is only what a
//! person at that screen would see: the group is there exactly once in every refresh, it never jumps,
//! and a press finds it where it was.
//!
//! The group moves by its own offset, or comes in and goes out. Then its place says how far it has come:
//! at 0 it is there, at [`ABSENT`] it is not. In most runs a second group goes with it, less far and
//! slower: by the other way of moving, or fading where it is, as a dialog comes with a shade behind it.
//! Then its place says how faint it is. What is checked is checked for each.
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
/// The one that goes with it.
const MATE: NodeId = NodeId(3);
const SPRING: Spring = Spring::new(0.2, 0.0);
/// The mate takes longer, and goes this much of the way.
const SLOWER: Spring = Spring::new(0.3, 0.0);
const LESS: f32 = 0.5;
/// How far away something is that isn't there.
const ABSENT: f32 = 180.0;
/// Points a second.
const THROW: f32 = 1500.0;
/// Where the screen's clock is when the store's is at 0.
const AHEAD: f64 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act { Nothing, To(f32), Throw(f32), Put(f32), Tween(f32), OtherMoves, MateTo(f32), /** What comes and goes is taken away at once, with no way out. */ Gone, /** Something turns in place from now on, which holds while the app does: it never rests. */ Spins }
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

/// Where a picture of the window has each group, and how fast it moves it, a refresh. It has nothing of
/// one that is away.
type Has = [Option<(f32, f32)>; 2];

struct Group { id: NodeId, by: Mover, fades: bool, spring: Spring, absent: f32, /** Where the app last sent it. */ goal: f32 }

struct World {
    scene: Scene,
    /// One, or two that go together.
    groups: Vec<Group>,
    away: Away,
    /// The refresh the app wakes for next.
    k: i64,
    last: f64,
    /// Something still moved after the last frame.
    running: bool,
    spins: bool,
    /// The window's pictures, each with the first refresh that has it.
    windows: Vec<(i64, Has)>,
    layers: Vec<(i64, [Layer; 2])>,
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
    /// Refreshes that have a picture of the window older than the app knows, and since when one has.
    stale: Vec<(i64, i64)>,
    old: Option<i64>,
    /// The app knows that its last picture isn't there.
    failed: bool,
    /// The app's last picture. While groups are away it makes another only if that shows something else,
    /// or if it has to, because one got lost: it hears of that when the refresh is over that it was for.
    drawn: Has,
    whole: bool,
    /// The refreshes for which pictures were that it hears got lost.
    lost: Vec<i64>,
    /// The screen shows every picture, and says that it lost it.
    mute: bool,
    /// The app itself put something somewhere while a patch hid it, which is seen when that goes.
    hid: bool,
    /// Since when they have to come home.
    asked: Option<f64>,
    /// The first refresh with a picture of the window that the patch waits for.
    back: Option<i64>,
}

impl Group {
    fn spec(&self) -> NodeSpec {
        let way = if self.fades { Transition::opacity() } else { Transition::offset(0.0, self.absent) };
        NodeSpec::new(Rect::new(0.0, 0.0, 100.0, 100.0)).transition(way.springs(SpringPair::new(self.spring, self.spring)))
    }

    /// From here on what is left of it can go from one refresh to the next: 3 % of its opacity, or as much
    /// of its way as a point and that of its opacity.
    fn trace(&self) -> f32 { self.absent * if self.fades { 0.97 } else { 0.99 } }

    /// How far from its place it is, or how faint.
    fn way(&self, pose: Pose) -> f32 { if self.fades { (1.0 - pose.opacity) * self.absent } else { pose.offset.y } }

    /// Whether nothing of it is to be seen where that is, or hardly anything.
    fn gone(&self, at: f32) -> bool { self.by == Mover::Presence && at >= self.absent * 0.99 }

    /// How much of that way it goes a second at `at`.
    fn speed(&self, path: &Path, at: f64) -> f32 {
        // Not every fade goes at the pace of its spring.
        if self.fades { (self.way(path.pose(at + 1e-4)) - self.way(path.pose(at - 1e-4))).abs() / 2e-4 } else { path.speed(at) }
    }
}

impl World {
    fn new((lag, after): Screen, (by, mate): Cast) -> Self {
        let mut scene = Scene::new();
        let mut groups = vec![Group { id: G, by, fades: false, spring: SPRING, absent: ABSENT, goal: 0.0 }];
        if mate != Mate::No {
            let other = if by == Mover::Offset || mate == Mate::Fades { Mover::Presence } else { Mover::Offset };
            groups.push(Group { id: MATE, by: other, fades: mate == Mate::Fades, spring: SLOWER, absent: ABSENT * LESS, goal: 0.0 });
        }
        for g in &groups { scene.insert(g.id, g.spec(), Mount::Initial); }
        scene.insert(OTHER, groups[0].spec(), Mount::Initial);
        for id in groups.iter().map(|g| g.id).chain([OTHER]) { scene.store_mut().set(id, prop::OFFSET, Vec2::ZERO); }
        scene.frame_at(0.0);
        let at_rest = groups.iter().map(|_| Some((0.0, 0.0))).chain([None]).take(2).collect::<Vec<_>>();
        Self { scene, groups, away: Away::default(), k: 1, last: 0.0, running: false, spins: false, windows: vec![(0, [at_rest[0], at_rest[1]])], layers: vec![(0, [Layer::Gone; 2])], patches: vec![(0, Cover::Bare)], hidden: Vec::new(), excused: Vec::new(), turned: Vec::new(), thrown: Vec::new(), lifts: 0, stays: 0, lag, after, stale: Vec::new(), old: None, failed: false, drawn: [at_rest[0], at_rest[1]], whole: false, lost: Vec::new(), mute: false, hid: false, asked: None, back: None }
    }

    /// Where the app has a group.
    fn place(&self, g: &Group) -> f32 {
        if g.by == Mover::Presence && !self.scene.contains(g.id) { return g.absent; }
        self.scene.pose(g.id, g.by).map_or(0.0, |p| g.way(p))
    }

    fn moves(&self, id: NodeId, by: Mover) -> bool { self.scene.path(id, by, 0.0) != Err(rune_motion::NoPath::Still) }

    /// A picture of the window. It leaves out those that are away.
    fn has(&self, all: bool) -> Has {
        let mut has = [None; 2];
        for (g, has) in self.groups.iter().zip(&mut has) {
            if !all && self.left_out(g.id) { continue; }
            let speed = match self.scene.path(g.id, g.by, 0.0) {
                Ok(path) => g.speed(&path, self.scene.store().now()),
                Err(_) if g.by == Mover::Offset => self.scene.store().velocity(g.id, prop::OFFSET).map_or(0.0, |v| v.y.abs()),
                Err(_) => 0.0,
            };
            *has = Some((self.place(g), speed * P as f32));
        }
        has
    }

    fn left_out(&self, id: NodeId) -> bool {
        self.away.leaves_out() && (self.away.legs().any(|leg| leg.id == id) || if let State::Lifting { legs, .. } = &self.away.state { legs.iter().any(|leg| leg.id == id) } else { false })
    }

    fn act(&mut self, act: Act) {
        let to = |y| Vec2 { x: 0.0, y };
        match act {
            Act::Nothing => {}
            Act::Spins => self.spins = true,
            Act::OtherMoves => {
                let there = self.scene.store().target(OTHER, prop::OFFSET) == Some(to(50.0));
                self.scene.store_mut().animate(OTHER, prop::OFFSET, to(if there { 0.0 } else { 50.0 }), SPRING);
            }
            Act::To(v) => for i in 0..self.groups.len() { self.send(i, act, v); },
            Act::Gone => for g in self.groups.iter_mut().filter(|g| g.by == Mover::Presence) { self.scene.unmount(g.id); g.goal = g.absent; },
            Act::MateTo(v) => if self.groups.len() > 1 { self.send(1, act, v); },
            Act::Throw(v) | Act::Put(v) | Act::Tween(v) => self.send(0, act, v),
        }
    }

    fn send(&mut self, i: usize, act: Act, v: f32) {
        let (to, g) = (|y| Vec2 { x: 0.0, y }, &mut self.groups[i]);
        if g.by == Mover::Presence {
            // It can only come and go.
            g.goal = if v < 60.0 { 0.0 } else { g.absent };
            if v < 60.0 { self.scene.insert(g.id, g.spec(), Mount::Animated); } else { self.scene.remove(g.id); }
            return;
        }
        g.goal = if i == 0 { v } else { v * LESS };
        let store = self.scene.store_mut();
        match act {
            Act::Throw(_) => { store.animate_with_velocity(g.id, prop::OFFSET, to(g.goal), to(-THROW), g.spring); }
            Act::Tween(_) => { store.animate(g.id, prop::OFFSET, to(g.goal), Curve::tween(0.1, Easing::Linear)); }
            Act::Put(_) => { store.set(g.id, prop::OFFSET, to(g.goal)); }
            _ => { store.animate(g.id, prop::OFFSET, to(g.goal), g.spring); }
        }
    }

    /// Does them, to be seen from refresh `on` on. `has` is the window's newest picture.
    fn effects(&mut self, effects: Effects<Effect>, on: i64, has: Has) {
        for e in effects {
            match e {
                Effect::Show(legs) => {
                    self.lifts += 1;
                    let of = |g: &Group| legs.iter().find(|leg| leg.id == g.id).map_or(Layer::Gone, |leg| Layer::Runs { on: Played::new(leg.path) });
                    self.layers.push((on, [of(&self.groups[0]), self.groups.get(1).map_or(Layer::Gone, of)]));
                }
                Effect::Turn { from, to, at } => {
                    let mut layers = self.layers.last().unwrap().1;
                    for (leg, was) in to.iter().zip(from.iter()).filter(|(to, from)| to != from) {
                        assert_eq!((leg.id, leg.by), (was.id, was.by));
                        let Layer::Runs { on: played } = &mut layers[usize::from(leg.id == MATE)] else { panic!("no layer") };
                        played.turn(leg.path, at);
                    }
                    self.layers.push((on, layers));
                }
                Effect::Hide => self.layers.push((on, [Layer::Gone; 2])),
                Effect::Under => self.patches.push((on, Cover::Under(has))),
                Effect::Over(at) => self.patches.push((on, Cover::Over(has, at))),
                Effect::Bare => self.patches.push((on, Cover::Bare)),
                Effect::Stays(_) => self.stays += 1,
                Effect::Whole => self.whole = true,
                Effect::Prepare(_) => {}
            }
        }
    }

    /// One frame of the app, begun at refresh `k`. When it takes no time, what it changes about layers is
    /// seen at `k + 1`, and its picture then or one later.
    fn frame(&mut self, t: Turn) {
        let begin = self.k as f64 * P;
        // However many got lost since it last looked, it hears of it once, and not if one was shown.
        let (shown, lost) = (self.back.is_some_and(|r| r < self.k), self.lost.iter().any(|r| *r < self.k));
        if shown { self.back = None; }
        self.lost.retain(|r| *r >= self.k);
        if shown || lost { let e = self.away.step(if shown { Event::Shown } else { Event::Lost }); self.effects(e, self.k + 1, [None; 2]); }
        if t.fault == Fault::Drop {
            let e = self.away.step(Event::Drop);
            self.back = None;
            self.effects(e, self.k + 1, [None; 2]);
            // Hidden, and shown again with a whole picture.
            self.hidden.push((self.k, self.k + 1));
            self.excused.push((self.k, self.k + 1));
            self.windows.push((self.k, self.has(true)));
        }
        if t.fault == Fault::GiveBack { let e = self.away.step(Event::GiveBack(Home::Window)); self.effects(e, self.k + 1, [None; 2]); }
        if t.between { self.act(t.act); }
        let step = split(begin - self.last, self.running || self.spins);
        // The refresh its picture is for.
        let due = AHEAD + begin + P * (1 + self.lag) as f64;
        let ahead = due - (self.scene.store().now() + step.total());
        self.away.before_step(&mut self.scene, ahead, due - step.dt);
        self.scene.set_time(self.scene.store().now() + step.catch_up);
        if !t.between { self.act(t.act); }
        self.scene.frame_at(self.scene.store().now() + step.dt);
        let now = begin + t.slow * P;
        let seen = due.max(AHEAD + now + if t.slow < 1.0 { 0.0 } else { P }) + self.after * P;
        let soon = AHEAD + if t.slow < 1.0 { begin + P } else { (now / P + 1e-6).floor() * P + P };
        let may = if t.fault == Fault::Covered { Err(Home::Covered) } else { Ok(()) };
        let going: Vec<_> = self.groups.iter().map(|g| (g.id, g.by)).filter(|(id, by)| self.moves(*id, *by)).collect();
        // Painted by itself, one that starts while others are away can't join them.
        let late = self.away.is_away() && going.iter().any(|(id, _)| self.away.legs().all(|leg| leg.id != *id));
        let motion = self.away.motion(&self.scene, going, may, late || self.moves(OTHER, Mover::Offset));
        // The first refresh after the app is done with it.
        let on = if t.slow < 1.0 { self.k + 1 } else { (now / P + 1e-6).floor() as i64 + 1 };
        let e = self.away.step(Event::Frame { motion, due, seen, soon, period: P });
        let prepares = e.clone().into_iter().find_map(|e| if let Effect::Prepare(legs) = e { Some(legs) } else { None });
        self.effects(e, on, [None; 2]);
        if prepares.is_some() { let e = self.away.step(Event::Ready(t.fault != Fault::NoSurface)); self.effects(e, self.k + 1, [None; 2]); }
        // One that waited in vain for a frame in time comes home wherever that has it.
        self.asked = self.away.why().filter(|_| self.away.is_away()).map(|_| self.asked.unwrap_or(seen));
        let forced = self.asked.is_some_and(|at| seen - at >= PATIENCE - 1e-9);
        let has = self.has(false);
        let ok = t.fault != Fault::NotPresented;
        // The GPU may need longer than the app knows.
        let there = on + self.lag + i64::from(t.fault == Fault::Late);
        // A window that moves the group itself has it jump when it is late, as it does without a layer.
        // The refresh it does so in proves nothing.
        // So does one whose last picture before it goes never got to the screen.
        for (i, g) in self.groups.iter().enumerate() {
            let starts = prepares.iter().flat_map(|legs| legs.iter()).find(|leg| leg.id == g.id).map(|leg| g.way(leg.path.pose(leg.path.start())));
            if let (Some(a), Some((b, _))) = (has[i].map(|h| h.0).or(starts), self.windows.last().unwrap().1[i]) && (a - b).abs() > 0.6 { self.excused.push((on, there + 1)); }
        }
        if forced && ok { self.excused.push((on, there + 1)); }
        // One that comes in goes without a new picture of the window. When the last one is late or got lost,
        // which nobody hears of in time, an older one still has something of it, until the next is there.
        let there_now = self.windows.iter().rfind(|(r, _)| *r <= on).unwrap().1;
        if matches!(self.away.state, State::Lifting { new: true, .. }) && !self.failed && self.groups.iter().zip(there_now).any(|(g, has)| has.is_some_and(|(at, _)| !g.gone(at))) {
            match self.windows.iter().find(|(r, _)| *r > on) { Some((r, _)) => self.stale.push((on, *r)), None => self.old = Some(on) }
        }
        let draws = !self.away.is_away() || self.away.changes() || self.whole || has != self.drawn;
        if draws { (self.drawn, self.whole) = (has, !ok && self.away.is_away()); }
        if draws && ok {
            // A patch waits for the picture it came with, or for a later one.
            if self.away.hands_over() { self.back = None; self.lost.clear(); }
            let waits = self.away.patched() || self.away.patches();
            // Handed over, and dropped by the system.
            if (t.fault == Fault::Lost || self.mute) && (waits || self.away.hands_over()) { self.lost.push(there); }
            if t.fault != Fault::Lost {
                self.windows.push((there, has));
                if waits && !self.mute { self.back.get_or_insert(there); }
                if let Some(since) = self.old.take() { self.stale.push((since, there)); }
            }
        }
        if draws { self.away.pictured(ok); self.failed = !ok; }
        // As the host does.
        if self.away.changes() { let e = self.away.step(Event::Presented(ok)); self.effects(e, on, has); }
        self.away.after_present(&mut self.scene);
        // A patch keeps what it shows of anything but its groups until the window's own picture is there,
        // which is only looked at between two frames.
        if self.hid { for (r, _) in self.patches.iter().filter(|(r, _)| *r > self.k) { self.excused.push((*r, r + 1 + self.lag)); self.hid = false; } }
        if matches!(t.act, Act::Put(_) | Act::Tween(_) | Act::Gone) {
            self.hid = self.away.patched(); self.excused.push((self.k, on + 3 + self.lag)); }
        if matches!(t.act, Act::Throw(_)) { self.thrown.push((self.k, on + 3)); }
        if matches!(t.act, Act::To(_) | Act::MateTo(_)) { self.turned.push(on..=on + 1); }
        // Rune starts what a late frame started when it shows, not when it was due. An away group's
        // path does that itself.
        let late = (now - begin).min(MAX_GAP);
        if ok && late > 0.0 && !self.away.is_away() { let mut started = self.scene.store().started().to_vec(); self.scene.store_mut().delay(&mut started, late); }
        self.last = begin;
        self.running = self.groups.iter().map(|g| (g.id, g.by)).chain([(OTHER, Mover::Offset)]).any(|(id, by)| self.moves(id, by));
        self.k = on.max(self.k + 1);
    }

    /// Everything a person would notice, over all refreshes so far.
    fn check(&self) -> Result<(), String> { (0..self.groups.len()).try_for_each(|i| self.check_group(i).map_err(|e| if i == 0 { e } else { format!("{e} (the mate)") })) }

    fn check_group(&self, i: usize) -> Result<(), String> {
        let g = &self.groups[i];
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
        let picture = |r: i64| match patch(r) { Cover::Bare => (windows[r as usize][i], true), Cover::Under(has) => (has[i], true), Cover::Over(has, _) => (has[i], false) };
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
            match (shown, layers[r as usize][i]) {
                // Or the picture has nothing of it to be seen.
                (has, Layer::Runs { on }) if over && has.is_none_or(|(at, _)| g.gone(at) || among(&self.stale, r)) => {
                    // At a turn both ways count: one of them moves it up to the turn, the other after it.
                    let speed = (0..=32).map(|i| s - P + f64::from(i) * P / 16.0).map(|t| g.speed(on.on(t), t)).fold(0.0, f32::max);
                    // Frames that are all a little late have it go a little further between two of them.
                    Ok((g.way(on.pose(s)), speed * (P * (1.0 + self.after)) as f32 + 0.6, true))
                }
                (Some((y, speed)), layer) if !over || matches!(layer, Layer::Gone) => Ok((y, speed * (1.0 + self.after) as f32 + 0.6, false)),
                _ if among(&self.hidden, r) => Ok((was_at.get(), 0.0, false)),
                (Some(_), _) => Err(format!("refresh {r}: shown twice")),
                // The window never got to know that it was away: it was hardly there, and is gone.
                (None, _) if g.by == Mover::Presence && was_at.get() > g.trace() => Ok((g.absent, 0.0, false)),
                (None, _) => Err(format!("refresh {r}: not shown")),
            }
        };
        let mut was = look(0)?;
        for r in 1..self.k {
            let now = look(r)?;
            // While the window has it, it is where the app moves it.
            // The last of what goes out is too faint to be seen, and is gone from one frame to the next.
            let faint = g.by == Mover::Presence && now.0.min(was.0) > g.trace();
            if (now.2 || was.2) && !excused(r) && !faint {
                let most = now.1.max(was.1);
                if (now.0 - was.0).abs() > most { return Err(format!("refresh {r}: from {:.2} to {:.2}, at most {most:.2}", was.0, now.0)); }
            }
            // Input made between this refresh and the next finds it here, give or take that refresh.
            if now.2 && !excused(r) && !excused(r + 1) && !self.excused.iter().any(|(a, _)| *a >= r) {
                let m = AHEAD + (r as f64 + 0.5) * P;
                let seen = self.away.seen(m);
                let at = if let Seen::At(all) = &seen { all.iter().find(|(id, by, _)| (*id, *by) == (g.id, g.by)).map(|(.., at)| *at) } else { None };
                // What isn't among those that were away is as painted.
                let painted = seen != Seen::Unknown && at.is_none();
                match at {
                    Some(at) if (g.way(at) - now.0).abs() <= now.1 + look(r + 1).map_or(0.0, |n| n.1) + 0.6 => {}
                    // The app has painted it there itself, in a picture that is a refresh late.
                    None if painted && picture(r + 1).0.is_some_and(|(at, _)| (at - now.0).abs() <= now.1 + 0.6 + turn(r).max(turn(r + 1))) => {}
                    _ => return Err(format!("input at refresh {r}: the screen has {:.2}, input finds {seen:?}", now.0)),
                }
            }
            was = now;
            was_at.set(now.0);
        }
        Ok(())
    }

    fn run(turns: &[Turn], screen: Screen, cast: Cast) -> Result<Self, String> { Self::new(screen, cast).walk(turns) }

    /// On a screen that never says that it has shown something.
    fn run_mute(turns: &[Turn], cast: Cast) -> Result<Self, String> { Self { mute: true, ..Self::new((1, 0.0), cast) }.walk(turns) }

    fn walk(self, turns: &[Turn]) -> Result<Self, String> {
        let mut w = self;
        w.frame(QUIET);
        for t in turns { w.frame(*t); }
        // Until everything has come to rest, and a little longer.
        let mut still = 0;
        for _ in 0..200 { w.frame(QUIET); still = if w.running || w.away.is_away() { 0 } else { still + 1 }; if still == 7 + if w.mute { i32::from(LOST) } else { 0 } { break; } }
        w.k -= 1;
        w.check()?;
        if w.away.is_away() || w.away.leaves_out() || !matches!(w.layers.last(), Some((_, [Layer::Gone, Layer::Gone]))) || !matches!(w.patches.last().unwrap().1, Cover::Bare) { return Err("still away after everything has come to rest".into()); }
        for (i, g) in w.groups.iter().enumerate() {
            let rest = match g.by { Mover::Offset => w.scene.store().target(g.id, prop::OFFSET).unwrap().y, Mover::Presence => w.place(g) };
            if (rest - g.goal).abs() > 0.01 { return Err(format!("rests at {rest}, was sent to {}", g.goal)); }
            if !g.gone(rest) && w.windows.last().unwrap().1[i].is_none_or(|h| (h.0 - rest).abs() > 0.01) { return Err(format!("rests at {:?}, not {rest}", w.windows.last())); }
        }
        Ok(w)
    }
}

/// How many refreshes a picture comes after a layer, and by how much of one even a quick frame is late.
type Screen = (i64, f64);
/// The last is what a Mac does.
const SCREENS: [Screen; 3] = [(0, 0.0), (1, 0.25), (1, 0.0)];
/// Who goes with the group: one that is moved the other way, or one that fades.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mate { No, Other, Fades }
/// What moves the group, and who goes with it.
type Cast = (Mover, Mate);
const CASTS: [Cast; 5] = [(Mover::Presence, Mate::Fades), (Mover::Presence, Mate::Other), (Mover::Offset, Mate::Other), (Mover::Presence, Mate::No), ALONE];
const ALONE: Cast = (Mover::Offset, Mate::No);

fn must(turns: &[Turn]) -> World {
    let on = |screen, cast| World::run(turns, screen, cast).unwrap_or_else(|e| panic!("{e}, {cast:?} on {screen:?}: {}", told(turns)));
    // Two together only on a Mac's: [`fails`] has them on all.
    for cast in &CASTS[..3] { on(SCREENS[2], *cast); }
    for screen in SCREENS { on(screen, CASTS[3]); }
    for cast in CASTS { World::run_mute(turns, cast).unwrap_or_else(|e| panic!("{e}, {cast:?} on a mute screen: {}", told(turns))); }
    SCREENS.map(|screen| on(screen, ALONE)).into_iter().next_back().unwrap()
}

/// What a turn of the app can be, for the exhaustive walk: each act quick, slow and very slow, and each fault.
fn turns() -> Vec<Turn> {
    let mut all = vec![QUIET, turn(Act::Nothing, 1.3, Fault::No), turn(Act::Nothing, 18.4, Fault::No), turn(Act::Nothing, 40.0, Fault::No)];
    for act in [Act::To(180.0), Act::To(-60.0)] {
        for slow in [0.0, 1.3, 18.4, 40.0] { all.push(turn(act, slow, Fault::No)); all.push(Turn { between: true, ..turn(act, slow, Fault::No) }); }
        for fault in [Fault::NoSurface, Fault::NotPresented, Fault::Lost, Fault::Late, Fault::Covered] { all.push(turn(act, 0.0, fault)); all.push(turn(act, 18.4, fault)); }
    }
    for act in [Act::Throw(0.0), Act::Put(33.0), Act::Tween(90.0), Act::OtherMoves, Act::Gone] { all.push(turn(act, 0.0, Fault::No)); all.push(turn(act, 18.4, Fault::No)); }
    for act in [Act::MateTo(180.0), Act::MateTo(-60.0)] { all.push(turn(act, 0.0, Fault::No)); all.push(turn(act, 18.4, Fault::No)); }
    all.push(turn(Act::OtherMoves, 0.0, Fault::Late));
    all.push(turn(Act::Spins, 0.0, Fault::No));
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

fn fails(run: &[Turn]) -> bool { CASTS.iter().any(|cast| World::run_mute(run, *cast).is_err() || SCREENS.iter().any(|s| World::run(run, *s, *cast).is_err())) }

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

/// The same laws over every order of three turns.
#[test]
#[ignore = "a search, not a gate: about a minute"]
fn every_order_of_three_turns_keeps_the_laws() {
    let all = turns();
    for a in &all { for b in &all { for c in &all { for cast in &CASTS[3..] {
        let run = [*a, *b, *c];
        for screen in SCREENS { World::run(&run, screen, *cast).unwrap_or_else(|e| panic!("{e}, {cast:?} on {screen:?}: {}", told(&run))); }
        World::run_mute(&run, *cast).unwrap_or_else(|e| panic!("{e}, {cast:?} on a mute screen: {}", told(&run)));
    } } } }
}

/// And over many long runs: `AWAY_RUNS` of them, from `AWAY_SEED`.
#[test]
#[ignore = "a search, not a gate"]
fn long_runs_only_keep_the_laws() {
    let set = |name: &str, or: u64| rune_core::env::var(name).and_then(|s| s.parse().ok()).unwrap_or(or);
    long_runs(set("AWAY_RUNS", 30_000) as usize, set("AWAY_SEED", 0x9e37_79b9_7f4a_7c15));
}

#[test]
fn a_plain_move_goes_away_on_its_first_frame_and_comes_back_when_it_ends() {
    let w = must(&[turn(Act::To(180.0), 0.0, Fault::No)]);
    assert_eq!((w.lifts, w.layers.len()), (1, 3), "there and back once");
    assert_eq!(w.layers[1].0, 3, "with the frame that starts it");
    let Layer::Runs { on } = w.layers[1].1[0] else { panic!() };
    let back = AHEAD + w.layers[2].0 as f64 * P;
    // Under the patch, until the window's own picture is there.
    assert!(back >= on.path().end() && back < on.path().end() + 5.0 * P, "back at {back}, ended at {}", on.path().end());
}

#[test]
fn a_late_picture_of_the_landing_leaves_no_gap_and_no_layer_behind_whatever_comes_next() {
    let away = |w: &mut World| { w.frame(QUIET); w.frame(turn(Act::To(180.0), 0.0, Fault::No)); };
    let mut w = World::new((1, 0.0), ALONE);
    away(&mut w);
    let mut frames = 0;
    while w.away.is_away() { w.frame(QUIET); frames += 1; }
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
        let (Layer::Runs { on: a }, Layer::Runs { on: b }) = (calm.layers[1].1[0], w.layers[1].1[0]) else { panic!() };
        assert_eq!((a, w.lifts, w.layers.len()), (b, 1, 3), "{slow}");
    }
}

#[test]
fn a_handler_that_turns_it_and_then_blocks_turns_it_from_where_the_screen_has_it() {
    for slow in [0.0, 5.0, 18.4] {
        let w = must(&[turn(Act::To(180.0), 0.0, Fault::No), QUIET, QUIET, turn(Act::To(0.0), slow, Fault::No)]);
        let Layer::Runs { on: Played { before: Some((at, from)), path: to } } = w.layers[2].1[0] else { panic!("no turn") };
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
    let mut w = World::new((1, 0.0), ALONE);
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
        let mut w = World::new((1, after), ALONE);
        w.frame(QUIET);
        w.frame(turn(Act::To(180.0), 0.0, Fault::No));
        for _ in 0..3 { w.frame(turn(Act::Nothing, slow, Fault::No)); }
        assert!(w.away.is_away());
        for _ in 0..frames { w.frame(turn(Act::Nothing, slow, Fault::GiveBack)); }
        assert!(!w.away.is_away(), "frames {slow} refreshes long and {after} late: still away after {frames}");
    }
}

#[test]
fn a_movement_that_stays_with_the_window_counts_once() {
    let mut w = World::new((1, 0.0), ALONE);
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

#[test]
fn two_that_are_away_are_both_found_where_they_are_and_turn_at_once() {
    for by in [Mover::Offset, Mover::Presence] {
        let mut w = World::new((1, 0.0), (by, Mate::Other));
        for t in [QUIET, turn(Act::To(180.0), 0.0, Fault::No), QUIET, QUIET] { w.frame(t); }
        let Seen::At(all) = w.away.seen(AHEAD + 5.5 * P) else { panic!("away") };
        assert_eq!(all.iter().map(|a| a.0).collect::<Vec<_>>(), [G, MATE], "{by:?}");
        // However long the handler that turns them then takes.
        w.frame(turn(Act::To(0.0), 18.4, Fault::No));
        assert!(matches!(w.layers.last().unwrap().1, [Layer::Runs { on: Played { before: Some(_), .. } }, Layer::Runs { on: Played { before: Some(_), .. } }]), "{by:?}");
    }
}

#[test]
fn what_the_window_moves_when_another_comes_home_stays_with_it() {
    // One goes, the other starts later and stays home. Then the first is put somewhere, so it comes home.
    let cast = (Mover::Offset, Mate::Other);
    let w = World::run(&[turn(Act::Throw(180.0), 0.0, Fault::No), QUIET, turn(Act::MateTo(180.0), 0.0, Fault::No), turn(Act::Put(33.0), 0.0, Fault::No)], (1, 0.0), cast).unwrap();
    assert_eq!(w.lifts, 1);
    // Or it is just there when the other starts, in a frame that isn't seen.
    let run = [turn(Act::Gone, 0.0, Fault::No), turn(Act::Put(33.0), 0.0, Fault::No), turn(Act::Nothing, 40.0, Fault::No), turn(Act::To(-60.0), 18.4, Fault::Covered), turn(Act::To(-60.0), 0.0, Fault::Lost), turn(Act::Nothing, 18.4, Fault::No)];
    assert_eq!(World::run(&run, (1, 0.0), (Mover::Presence, Mate::Other)).unwrap().lifts, 1);
}

#[test]
fn what_a_press_starts_after_a_pause_starts_when_it_is_first_seen() {
    // The store catches up on what spins, and on this.
    let w = must(&[turn(Act::Spins, 0.0, Fault::No), QUIET, turn(Act::Nothing, 60.0, Fault::No), Turn { between: true, ..turn(Act::To(180.0), 0.0, Fault::No) }]);
    let Layer::Runs { on } = w.layers[1].1[0] else { panic!("away") };
    let first = AHEAD + w.layers[1].0 as f64 * P;
    assert!((on.path().start() - first).abs() < 1.1 * P, "starts at {}, first seen at {first}", on.path().start());
}

#[test]
fn two_that_start_together_go_together_and_the_first_there_waits_for_the_other() {
    for by in [Mover::Offset, Mover::Presence] {
        let mut w = World::new((1, 0.0), (by, Mate::Other));
        // One of them comes in: what goes out is over once nobody can see it.
        w.frame(turn(Act::To(180.0), 0.0, Fault::No));
        for _ in 0..120 { w.frame(QUIET); }
        w.frame(turn(Act::To(0.0), 0.0, Fault::No));
        while w.moves(G, by) { w.frame(QUIET); }
        for _ in 0..5 { w.frame(QUIET); assert!(w.away.is_away() && !w.moves(G, by), "it waits, and stands still in the store too"); }
        let w = World::run(&[&[turn(Act::To(180.0), 0.0, Fault::No)][..], &[QUIET; 120], &[turn(Act::To(0.0), 0.0, Fault::No)]].concat(), (1, 0.0), (by, Mate::Other)).unwrap();
        assert_eq!((w.lifts, w.layers.len()), (2, 5), "there and back twice, {by:?}");
        let [Layer::Runs { on: quick }, Layer::Runs { on: slow }] = w.layers[3].1 else { panic!("both go") };
        assert!(slow.path().end() > quick.path().end() + 5.0 * P);
        assert!(AHEAD + w.layers[4].0 as f64 * P >= slow.path().end(), "none comes home before both are there");
    }
}

#[test]
fn one_that_is_there_already_can_be_sent_on_while_it_waits() {
    // By then the quick one is there and the slow one isn't.
    let run = [&[turn(Act::To(180.0), 0.0, Fault::No)][..], &[QUIET; 120], &[turn(Act::To(0.0), 0.0, Fault::No)], &[QUIET; 62], &[turn(Act::Throw(180.0), 0.0, Fault::No)]].concat();
    let w = World::run(&run, (1, 0.0), (Mover::Offset, Mate::Other)).unwrap();
    let Layer::Runs { on: Played { before: Some((at, before)), .. } } = w.layers[4].1[0] else { panic!("no turn") };
    assert!(before.end() < at, "it was there: {} and {at}", before.end());
    assert_eq!(w.lifts, 2);
}

#[test]
fn one_that_starts_while_another_is_away_brings_that_home() {
    let w = World::run(&[turn(Act::MateTo(180.0), 0.0, Fault::No), QUIET, QUIET, turn(Act::Throw(180.0), 0.0, Fault::No)], (1, 0.0), (Mover::Offset, Mate::Other)).unwrap();
    assert_eq!((w.lifts, w.stays, w.layers.len()), (1, 1, 3));
    let Layer::Runs { on } = w.layers[1].1[1] else { panic!() };
    assert!(AHEAD + (w.layers[2].0 as f64) * P < on.path().end(), "home before its end");
}

#[test]
fn a_still_frame_that_may_not_go_leaves_the_next_movement_free_to() {
    let mut w = World::new((1, 0.0), ALONE);
    w.frame(QUIET);
    // Nothing moves, and the window can't take part in this frame.
    w.frame(turn(Act::Nothing, 0.0, Fault::Covered));
    assert_eq!(w.stays, 0, "nothing moved, so nothing stayed");
    w.frame(turn(Act::To(180.0), 0.0, Fault::No));
    assert_eq!(w.lifts, 1, "the first movement after it goes away");
}

#[test]
fn what_has_gone_out_is_home_when_the_app_has_it_gone() {
    for cast in [(Mover::Presence, Mate::No), (Mover::Presence, Mate::Fades)] {
        let mut w = World::new((1, 0.0), cast);
        w.frame(turn(Act::To(180.0), 0.0, Fault::No));
        while w.groups.iter().any(|g| w.scene.contains(g.id)) { assert!(w.away.is_away(), "{cast:?}: on its way"); w.frame(QUIET); }
        assert!(!w.away.is_away(), "{cast:?}: nobody sees the rest of the way");
        // So that what comes next can go at once.
        w.frame(turn(Act::To(0.0), 0.0, Fault::No));
        assert_eq!(w.lifts, 2, "{cast:?}");
        w.check().unwrap();
    }
}

#[test]
fn what_is_sent_back_before_the_app_has_it_move_is_seen_to_go_back() {
    // Two slow handlers, one after the other. While the second one runs the screen shows what the first did.
    let slow = |to| Turn { between: true, ..turn(Act::To(to), 40.0, Fault::No) };
    for mate in [Mate::No, Mate::Fades] { for (first, then) in [(0.0, 180.0), (180.0, 0.0)] {
        let mut run = vec![turn(Act::To(180.0 - first), 0.0, Fault::No)];
        run.extend([QUIET; 120]);
        run.extend([slow(first), slow(then)]);
        let w = World::run(&run, (1, 0.0), (Mover::Presence, mate)).unwrap_or_else(|e| panic!("{first} {mate:?}: {e}"));
        let turned = w.layers.iter().any(|(_, of)| matches!(of[0], Layer::Runs { on: Played { before: Some(_), path } } if path.arrives() == (then == 0.0)));
        assert!(turned, "{first} {mate:?}: on the screen it goes back");
    } }
}

#[test]
fn one_that_is_taken_away_at_once_is_gone_with_the_apps_next_picture() {
    let run = [turn(Act::Gone, 0.0, Fault::No), QUIET, turn(Act::To(0.0), 0.0, Fault::No), QUIET, QUIET, QUIET];
    for cast in [(Mover::Presence, Mate::No), (Mover::Presence, Mate::Fades)] { for t in [turn(Act::Gone, 0.0, Fault::No), Turn { between: true, ..turn(Act::Gone, 0.0, Fault::No) }] {
        let mut w = World::new((1, 0.0), cast);
        for t in run { w.frame(t); }
        assert_eq!((w.lifts, w.away.is_away()), (1, true), "{cast:?}: it comes in");
        w.frame(t);
        assert!(!w.away.is_away(), "{cast:?}: it has no way out to be seen");
    } }
}

#[test]
fn only_what_the_window_shows_twice_or_lacks_needs_another_picture_of_it() {
    for cast in [(Mover::Presence, Mate::No), (Mover::Presence, Mate::Fades)] {
        let mut w = World::new((1, 0.0), cast);
        let mut goes = |to: f32| {
            let was = w.patches.len();
            w.frame(turn(Act::To(to), 0.0, Fault::No));
            assert!(w.away.is_away());
            for _ in 0..120 { w.frame(QUIET); }
            w.patches[was..].iter().map(|(_, c)| match c { Cover::Bare => "bare", Cover::Under(_) => "under", Cover::Over(..) => "over" }).collect::<Vec<_>>()
        };
        // The window has it, and may not when it goes out. Then it lacks nothing.
        assert_eq!(goes(180.0), ["under", "bare"], "{cast:?}");
        // The window hasn't got it yet, and has to have it when it is there.
        assert_eq!(goes(0.0), ["over", "bare"], "{cast:?}");
        w.k -= 1;
        w.check().unwrap();
    }
}

#[test]
fn a_way_out_that_is_cut_short_is_over_at_once() {
    // Closing, and then the page it is on is replaced.
    for cast in [(Mover::Presence, Mate::No), (Mover::Presence, Mate::Fades)] { for gap in [1, 6] {
        let mut w = World::new((1, 0.0), cast);
        w.frame(turn(Act::To(180.0), 0.0, Fault::No));
        for _ in 0..gap { w.frame(QUIET); }
        assert!(w.away.is_away());
        w.frame(turn(Act::Gone, 0.0, Fault::No));
        assert!(!w.away.is_away(), "{cast:?}, after {gap}: it doesn't go on over what is there now");
    } }
}

#[test]
fn a_screen_that_never_says_what_it_shows_gets_a_few_more_pictures_and_then_none() {
    let mut w = World { mute: true, ..World::new((1, 0.0), ALONE) };
    w.frame(turn(Act::To(180.0), 0.0, Fault::No));
    let (mut needed, mut home) = (Vec::new(), 0);
    for _ in 0..120 {
        w.frame(QUIET);
        needed.push(w.away.patched() && !w.away.is_away());
        home += i32::from(!w.away.is_away());
    }
    let asked = needed.iter().filter(|n| **n).count();
    assert!(home > 60 && asked <= usize::from(LOST) + 3, "asked for {asked} more in {home} refreshes at rest");
    assert!(matches!(w.layers.last(), Some((_, [Layer::Gone, Layer::Gone]))) && matches!(w.patches.last().unwrap().1, Cover::Bare), "and all of ours is gone");
}

#[test]
fn a_screen_that_says_so_in_the_end_is_waited_for() {
    let mut w = World::new((1, 0.0), ALONE);
    w.frame(turn(Act::To(180.0), 0.0, Fault::No));
    while w.away.is_away() { w.frame(QUIET); }
    for _ in 1..LOST { assert_eq!(w.away.step(Event::Lost).into_iter().collect::<Vec<_>>(), [Effect::Whole]); assert!(w.away.patched()); }
    assert_eq!(w.away.step(Event::Shown).into_iter().collect::<Vec<_>>(), [Effect::Hide, Effect::Bare]);
    assert!(w.away.step(Event::Lost).into_iter().next().is_none(), "nothing waits any more");
}
