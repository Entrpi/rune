//! A running spring as plain numbers on a clock of the caller's, such as the screen's.
//!
//! A store's track says where something is when the store steps. A [`Path`] says where it is at any
//! time, with no store and no step, so whoever shows it can go on while the thread that owns the
//! store is busy. [`AnimationStore::follow`] then sets the store from the path, never the other way.

use crate::curve::Curve;
use crate::layer::{Eps, Kind, Layer};
use crate::props::{NodeId, Prop};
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
}

/// Where a two-axis property is at any time. Before its start it holds its first place, and after
/// its end its last.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Path {
    lanes: [Lane; 2],
    eps: Eps,
}

impl Path {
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

    /// The box it stays in from `from` on, as its least and greatest corner.
    pub fn extent(&self, from: f64) -> (Vec2, Vec2) {
        let (from, first) = (from.max(self.start()), self.at(from));
        let (mut lo, mut hi) = (first, first);
        let mut see = |v: Vec2| {
            (lo.x, lo.y) = (lo.x.min(v.x), lo.y.min(v.y));
            (hi.x, hi.y) = (hi.x.max(v.x), hi.y.max(v.y));
        };
        see(self.target());
        // A spring swings at most a few times on its way, so close enough steps miss little of a peak.
        const STEPS: u32 = 96;
        let step = (self.end() - from) / f64::from(STEPS);
        if step.is_finite() && step > 0.0 { for k in 0..STEPS { see(self.at(from + f64::from(k) * step)); } }
        (lo, hi)
    }

    /// The same motion `by` seconds later.
    #[must_use]
    pub fn later(mut self, by: f64) -> Self {
        for l in &mut self.lanes { l.layer.t0 += by; l.layer.end += by; }
        self
    }

    /// The same spring, started when and as fast as this one is, from `first` to `last`: for a picture
    /// whose resting places are whole pixels.
    #[must_use]
    pub fn between(&self, first: Vec2, last: Vec2) -> Self {
        let mut out = *self;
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

    /// Whether `other` is this motion, at this time or another.
    pub fn same_motion(&self, other: &Self) -> bool {
        self.lanes.iter().zip(&other.lanes).all(|(a, b)| {
            a.target.to_bits() == b.target.to_bits() && a.layer.kind == b.layer.kind && a.layer.c.map(f32::to_bits) == b.layer.c.map(f32::to_bits)
        })
    }

    /// `next`, a motion that took over from `before` in the store, as the screen goes on with it when
    /// it has shown this one until `at`: from where this one is by then, at the speed it has by then.
    ///
    /// If `next` was put somewhere or given a speed of its own, rather than going on from where
    /// `before` was, it keeps those.
    #[must_use]
    pub fn turned(&self, next: &Self, before: &Self, at: f64) -> Self {
        let mut out = *next;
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
    /// The motion `prop` has on `node`, on a clock that reads `ahead` more than the store's.
    pub fn path(&self, node: NodeId, prop: Prop<Vec2>, ahead: f64) -> Result<Path, NoPath> {
        let lanes = self.spring_lanes(node, prop)?;
        if lanes.iter().all(|l| l.layer.kind == Kind::Rest) { return Err(NoPath::Still); }
        Ok(Path { lanes, eps: prop.class.eps(self.pixel_scale()) }.later(ahead))
    }

    /// Where a spring has brought `prop` on `node`, now that it stands still: `None` when it moves or
    /// was put there.
    pub fn arrived(&self, node: NodeId, prop: Prop<Vec2>) -> Option<Path> {
        let lanes = self.spring_lanes(node, prop).ok()?;
        let still = lanes.iter().all(|l| l.layer.kind == Kind::Rest) && lanes.iter().any(|l| l.spring.is_some());
        still.then(|| Path { lanes, eps: prop.class.eps(self.pixel_scale()) })
    }

    /// Has `prop` on `node` go along `path`, as read by a clock `ahead` of the store's: from now on
    /// the store has it where the path does. Says whether it did, which it doesn't once the track is
    /// gone or was put somewhere or sent to another target.
    pub fn follow(&mut self, node: NodeId, prop: Prop<Vec2>, path: &Path, ahead: f64) -> bool {
        let lanes = path.later(-ahead).lanes;
        self.set_spring_lanes(node, prop, &lanes.map(|l| (l.target, l.layer)))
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
