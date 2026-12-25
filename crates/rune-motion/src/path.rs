//! A running spring as plain numbers on a clock of the caller's, such as the screen's.
//!
//! A store's track says where something is when the store steps. A [`Path`] says where it is at any
//! time, with no store and no step, so whoever shows it can go on while the thread that owns the
//! store is busy. [`AnimationStore::follow`] then sets the store from the path, never the other way.

use crate::curve::Curve;
use crate::layer::{Eps, Kind, Layer};
use crate::props::{NodeId, Prop};
use crate::scene::phase::{FX_ID, Fx, lerp_fx_split};
use crate::spring::Spring;
use crate::store::AnimationStore;
use crate::value::Vec2;

/// Points a second (or points) two motions may differ by and still count as one going on.
const CLOSE: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Lane {
    pub target: f32,
    pub layer: Layer,
    /// What brought it there or is about to; `None` when it was put there.
    pub spring: Option<Spring>,
}

impl Lane {
    pub const STILL: Lane = Lane { target: 0.0, layer: Layer::REST, spring: None };

    fn sample(&self, at: f64) -> (f32, f32) {
        let (o, v) = self.layer.sample(at);
        (self.target + o, v)
    }
}

/// Why a track has no [`Path`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoPath {
    /// Nothing moves.
    Still,
    /// It moves, but not on one spring for each axis at the store's own speed: a tween, a fling, a
    /// delay, motions added up, or a clock of its own.
    NotASpring,
    /// It is on its way in or out by more than its place, size and opacity: a blur, a reveal, a drawing.
    Looks,
}

/// How something is shown, against how it rests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// How far it is moved, in points.
    pub offset: Vec2,
    pub opacity: f32,
    /// How large it is, about its anchor.
    pub scale: f32,
}

impl Pose {
    pub const REST: Pose = Pose { offset: Vec2::ZERO, opacity: 1.0, scale: 1.0 };

    /// Whether nobody can tell it from `other`: less than half a point apart, and hardly fainter or
    /// smaller.
    pub fn close(&self, other: &Pose) -> bool {
        self.apart(other) < CLOSE && (self.opacity - other.opacity).abs() < 0.02 && (self.scale - other.scale).abs() < 0.002
    }

    /// How far its place is from `other`'s, in points.
    pub fn apart(&self, other: &Pose) -> f32 { (self.offset.x - other.offset.x).hypot(self.offset.y - other.offset.y) }
}

/// What a path's two axes say.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    /// How far something is moved, across and down.
    Offset,
    /// How much of something is there: the first for its place and size, the second for its opacity.
    /// It looks like the first at 0 and like the second at 1, and is as large as this, in points.
    Presence(Fx, Fx, Vec2),
}

/// Where a two-axis property is at any time. Before its start it holds its first place, and after
/// its end its last.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Path {
    lanes: [Lane; 2],
    eps: Eps,
    look: Look,
}

impl Path {
    /// The way in or out of something `size` points large that looks like `at0` when it is absent and
    /// like `at1` when it is there. `lanes` say how much of it is there, for its place and size and for
    /// its opacity. With `reduced` motion it only fades.
    pub(crate) fn presence(lanes: [Lane; 2], eps: Eps, (at0, at1): (Fx, Fx), size: Vec2, reduced: bool) -> Result<Self, NoPath> {
        let only_fades = |fx: Fx| { let mut out = FX_ID; out[0] = fx[0]; out };
        let (at0, at1) = if reduced { (only_fades(at0), only_fades(at1)) } else { (at0, at1) };
        // Blur, reveal and drawing, from here on: a look solved near its end can be far off in them where
        // it never gets.
        let [from, to] = [|l: &Lane| l.sample(l.layer.t0).0, |l: &Lane| l.target].map(|at| lerp_fx_split(&at0, &at1, at(&lanes[0]), at(&lanes[1])));
        if [from, to].iter().any(|fx| (6..9).any(|k| (fx[k] - FX_ID[k]).abs() > 1e-2)) { return Err(NoPath::Looks); }
        let plain = |mut fx: Fx| { fx[6..9].copy_from_slice(&FX_ID[6..9]); fx };
        let (at0, at1) = (plain(at0), plain(at1));
        Ok(Self { lanes, eps, look: Look::Presence(at0, at1, size) })
    }

    pub(crate) fn lanes(&self) -> &[Lane; 2] { &self.lanes }

    /// The looks it goes between, when it comes in or goes out.
    pub(crate) fn between_looks(&self) -> Option<(Fx, Fx)> { if let Look::Presence(at0, at1, _) = self.look { Some((at0, at1)) } else { None } }

    /// How it looks when its axes have come to `at`.
    fn looks(&self, at: Vec2) -> Pose {
        match &self.look {
            Look::Offset => Pose { offset: at, ..Pose::REST },
            Look::Presence(at0, at1, size) => {
                let fx = lerp_fx_split(at0, at1, at.x, at.y);
                Pose { offset: Vec2::new(fx[2] + fx[4] * size.x, fx[3] + fx[5] * size.y), opacity: fx[0].clamp(0.0, 1.0), scale: fx[1].max(0.0) }
            }
        }
    }

    /// How it is shown at `at`.
    pub fn pose(&self, at: f64) -> Pose { self.looks(self.at(at)) }

    /// Whether it stays where it is, and as large, and only comes to show or stops showing.
    pub fn only_fades(&self) -> bool {
        let Look::Presence(at0, at1, _) = &self.look else { return false };
        [at0, at1].iter().all(|fx| (1..6).all(|k| (fx[k] - FX_ID[k]).abs() < 1e-3))
    }

    /// How it is shown when it has come to rest.
    pub fn rest(&self) -> Pose { self.looks(self.target()) }

    /// How fast it goes at `at`, in points a second, where it goes fastest.
    pub fn speed(&self, at: f64) -> f32 {
        let v = self.velocity(at);
        match &self.look {
            Look::Offset => v.x.hypot(v.y),
            Look::Presence(at0, at1, size) => {
                let (dx, dy) = (at1[2] - at0[2] + (at1[4] - at0[4]) * size.x, at1[3] - at0[3] + (at1[5] - at0[5]) * size.y);
                // An edge goes with the size, at most by all of it.
                (dx.hypot(dy) + (at1[1] - at0[1]).abs() * size.x.max(size.y)) * v.x.abs()
            }
        }
    }

    fn both(&self, at: f64) -> ([f32; 2], [f32; 2]) {
        let [(x, vx), (y, vy)] = self.lanes.each_ref().map(|l| l.sample(at));
        ([x, y], [vx, vy])
    }

    /// Where it is at `at`.
    pub fn at(&self, at: f64) -> Vec2 {
        let ([x, y], _) = self.both(at);
        Vec2 { x, y }
    }

    /// How fast it moves at `at`, a second.
    pub fn velocity(&self, at: f64) -> Vec2 {
        let (_, [x, y]) = self.both(at);
        if at < self.start() { Vec2::ZERO } else { Vec2 { x, y } }
    }

    /// Where it comes to rest.
    pub fn target(&self) -> Vec2 { Vec2 { x: self.lanes[0].target, y: self.lanes[1].target } }

    fn moving(&self) -> impl Iterator<Item = &Layer> {
        self.lanes.iter().map(|l| &l.layer).filter(|l| l.kind != Kind::Rest)
    }

    /// When it starts to move, or took its last turn.
    pub fn start(&self) -> f64 { self.moving().map(|l| l.t0).fold(f64::NEG_INFINITY, f64::max) }

    /// When it has come to rest.
    pub fn end(&self) -> f64 { self.moving().map(|l| l.end).fold(f64::NEG_INFINITY, f64::max) }

    /// Poses it takes from `from` on, close enough together that none goes much further: a spring swings
    /// at most a few times on its way.
    pub fn poses(&self, from: f64) -> impl Iterator<Item = Pose> + '_ {
        const STEPS: u32 = 96;
        let begin = from.max(self.start());
        let step = (self.end() - begin) / f64::from(STEPS);
        let steps = if step.is_finite() && step > 0.0 { STEPS } else { 0 };
        [self.pose(from), self.rest()].into_iter().chain((0..steps).map(move |k| self.pose(begin + f64::from(k) * step)))
    }

    /// The box its offset stays in from `from` on, as its least and greatest corner.
    pub fn extent(&self, from: f64) -> (Vec2, Vec2) {
        let first = self.pose(from).offset;
        self.poses(from).map(|p| p.offset).fold((first, first), |(lo, hi), v| {
            (Vec2::new(lo.x.min(v.x), lo.y.min(v.y)), Vec2::new(hi.x.max(v.x), hi.y.max(v.y)))
        })
    }

    /// The same motion `by` seconds later.
    #[must_use]
    pub fn later(mut self, by: f64) -> Self {
        for l in &mut self.lanes { l.layer.t0 += by; l.layer.end += by; }
        self
    }

    /// The same spring, started when and as fast as this one is, from `first` to `last`: for a picture
    /// whose resting places are whole pixels. What comes in or goes out rests on them anyway.
    #[must_use]
    pub fn between(&self, first: Vec2, last: Vec2) -> Self {
        let mut out = *self;
        if self.look != Look::Offset { return out; }
        for (lane, (first, last)) in out.lanes.iter_mut().zip([(first.x, last.x), (first.y, last.y)]) {
            let (t0, v) = (lane.layer.t0, lane.layer.sample(lane.layer.t0).1);
            lane.target = last;
            lane.layer = match lane.spring {
                Some(s) if lane.layer.kind != Kind::Rest => Layer::spring(s, t0, first - last, v, self.eps),
                _ => Layer::REST,
            };
        }
        out
    }

    /// The way on from `at` to being there, or to being gone, on the same spring: for something whose own
    /// motion is over, or that is gone itself, while the screen still has it on its way elsewhere.
    #[must_use]
    pub fn goes(&self, there: bool, at: f64) -> Self {
        let mut next = *self;
        for lane in &mut next.lanes { (lane.target, lane.layer) = (if there { 1.0 } else { 0.0 }, Layer::REST); }
        // Its first look, which may have been a trace of it.
        if let (false, Look::Presence(at0, ..)) = (there, &mut next.look) { at0[0] = 0.0; }
        self.turned(&next, self, at)
    }

    /// Whether it ends with something being there, rather than gone. An offset always does.
    pub fn arrives(&self) -> bool { self.look == Look::Offset || self.lanes[0].target > 0.5 }

    /// Whether it brings in something that isn't there yet when it starts.
    pub fn brings_in(&self) -> bool {
        let there = self.at(self.start());
        self.look != Look::Offset && self.arrives() && there.x.max(there.y) < 0.01
    }

    /// Whether `other` is this motion, at this time or another.
    pub fn same_motion(&self, other: &Self) -> bool {
        self.look == other.look && self.lanes.iter().zip(&other.lanes).all(|(a, b)| {
            a.target.to_bits() == b.target.to_bits() && a.layer.kind == b.layer.kind && a.layer.c.map(f32::to_bits) == b.layer.c.map(f32::to_bits)
        })
    }

    /// `next`, a motion that took over from `before` in the store, as the screen goes on with it when
    /// it has shown this one until `at`: from where this one is by then, at the speed it has by then.
    ///
    /// If an offset was put somewhere or given a speed of its own, rather than going on from where
    /// `before` was, it keeps those.
    #[must_use]
    pub fn turned(&self, next: &Self, before: &Self, at: f64) -> Self {
        let mut out = *next;
        if let (Look::Presence(was0, was1, _), Look::Presence(at0, _, size)) = (&self.look, &next.look) {
            let (there, v) = (self.at(at), self.velocity(at));
            let (cur, goes_in) = (lerp_fx_split(was0, was1, there.x, there.y), next.lanes[0].target > 0.5);
            // It goes on from the look it has then, also when the scene had it gone already and has it come
            // in anew. How much of it is there is read from that look, for what the axes say may have
            // been about looks of their own.
            let absent = if goes_in { was0 } else { at0 };
            let place = |fx: &Fx| [fx[2] + fx[4] * size.x, fx[3] + fx[5] * size.y, fx[1] * size.x.max(size.y)];
            let way = |a: &Fx, b: &Fx, fades: bool| {
                let (p, q) = (place(a), place(b));
                if fades { [b[0] - a[0], 0.0, 0.0] } else { [q[0] - p[0], q[1] - p[1], q[2] - p[2]] }
            };
            let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
            let share = |a: [f32; 3], b: [f32; 3]| if dot(b, b) > 1e-6 { dot(a, b) / dot(b, b) } else { 0.0 };
            // At rest it leaves as it is told to, else evenly.
            let rested = !goes_in && self.looks(there).close(&Pose::REST) && cur[0] > 0.999;
            let still = dot(way(absent, &FX_ID, false), way(absent, &FX_ID, false)) < 1e-6;
            let apart = self.lanes[0].layer != self.lanes[1].layer;
            let (mut a, mut b) = (*absent, FX_ID);
            let mut from = [(1.0, false); 2];
            for (axis, lanes) in [(0, 1..6), (1, 0..1)] {
                let fades = if apart { axis == 1 } else { still };
                // Never quite there, so that what is left of the way can be told.
                let p = if rested { 1.0 } else { share(way(absent, &cur, fades), way(absent, &FX_ID, fades)).clamp(0.0, 0.9) };
                for k in lanes {
                    if goes_in { a[k] = FX_ID[k] + (cur[k] - FX_ID[k]) / (1.0 - p); }
                    else if !rested && p > 1e-3 { b[k] = absent[k] + (cur[k] - absent[k]) / p; }
                }
                from[axis] = (p, fades);
            }
            if !rested { a[9..].copy_from_slice(&FX_ID[9..]); }
            out.look = Look::Presence(a, b, *size);
            // As fast as it is, in its new measure.
            let from = [(from[0], v.x), (from[1], v.y)].map(|((p, fades), v)| (p, v * share(way(was0, was1, fades), way(&a, &b, fades))));
            for (lane, (x, v)) in out.lanes.iter_mut().zip(from) {
                lane.layer = lane.spring.map_or(Layer::REST, |s| Layer::spring(s, at, x - lane.target, v, self.eps));
            }
            return out;
        }
        for (k, lane) in out.lanes.iter_mut().enumerate() {
            let (shown, had) = (&self.lanes[k], &before.lanes[k]);
            let (x, v) = match lane.spring {
                None => { lane.layer = Layer::REST; continue; }
                // The store found it at its goal at once. The screen may have it elsewhere.
                Some(_) if lane.layer.kind == Kind::Rest => shown.sample(at),
                Some(_) => {
                    let took_over = lane.layer.t0;
                    let ((x0, v0), (x, v), (nx, nv)) = (had.sample(took_over), shown.sample(at), lane.sample(took_over));
                    (if (x0 - nx).abs() < CLOSE { x } else { nx }, if (v0 - nv).abs() < CLOSE { v } else { nv })
                }
            };
            if let Some(s) = lane.spring { lane.layer = Layer::spring(s, at, x - lane.target, v, self.eps); }
        }
        out
    }
}

impl AnimationStore {
    fn axes(&self, node: NodeId, prop: Prop<Vec2>) -> Result<Path, NoPath> {
        Ok(Path { lanes: self.spring_lanes(node, prop.id)?, eps: prop.class.eps(self.pixel_scale()), look: Look::Offset })
    }

    /// The motion `prop` has on `node`, on a clock that reads `ahead` more than the store's.
    pub fn path(&self, node: NodeId, prop: Prop<Vec2>, ahead: f64) -> Result<Path, NoPath> { self.axes(node, prop)?.runs(ahead) }

    /// Where a spring has brought `prop` on `node`, now that it stands still: `None` when it moves or
    /// was put there.
    pub fn arrived(&self, node: NodeId, prop: Prop<Vec2>) -> Option<Path> { self.axes(node, prop).ok()?.still() }

    /// Has `prop` on `node` go along `path`, as read by a clock `ahead` of the store's: from now on
    /// the store has it where the path does. Says whether it did, which it doesn't once the track is
    /// gone or was put somewhere or sent to another target.
    pub fn follow(&mut self, node: NodeId, prop: Prop<Vec2>, path: &Path, ahead: f64) -> bool {
        self.set_spring_lanes(node, prop.id, &path.later(-ahead).lanes)
    }
}

impl Path {
    /// This motion on a clock that reads `ahead` more, if it is one.
    pub(crate) fn runs(self, ahead: f64) -> Result<Self, NoPath> {
        if self.lanes.iter().all(|l| l.layer.kind == Kind::Rest) { return Err(NoPath::Still); }
        Ok(self.later(ahead))
    }

    /// This, if a spring has brought it to rest.
    pub(crate) fn still(self) -> Option<Self> {
        (self.lanes.iter().all(|l| l.layer.kind == Kind::Rest) && self.lanes.iter().any(|l| l.spring.is_some())).then_some(self)
    }
}

impl Lane {
    /// One lane of a track, if a [`Path`] can say it.
    pub(crate) fn new(target: f32, layer: Layer, curve: &Curve) -> Option<Self> {
        match (layer.kind, curve) {
            (Kind::Rest, Curve::Spring(s)) => Some(Self { target, layer: Layer::REST, spring: Some(*s) }),
            (Kind::Rest, _) => Some(Self { target, layer: Layer::REST, spring: None }),
            (Kind::Under | Kind::Critical | Kind::Over, Curve::Spring(s)) => Some(Self { target, layer, spring: Some(*s) }),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
