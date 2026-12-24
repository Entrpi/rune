//! Who shows a group that moves by itself: the window's picture, or a layer of its own that the
//! system moves while the app is busy.
//!
//! The group is *home* while the window draws it, and *away* while the system does. Away, its
//! [`Path`] alone says where it is: the app's store is set from it before every step
//! ([`Away::before_step`]), and input made at some time finds it where the path had it then
//! ([`Away::seen`]). So a frame that comes late, or not at all, leaves nothing to catch up on.
//!
//! [`Away::step`] decides, once a frame, whether that changes. A change is only planned until the
//! frame that carries it has been presented: until then the old owner still shows the group, and if
//! the frame never gets there, nothing has changed.
//!
//! A picture and a layer that change together don't get to the screen together: on a Mac the layer is
//! a refresh earlier, whatever transaction they share. So the two overlap, in the same place, and the
//! group is never missing: the layer comes with the picture that leaves the group out, and stays until
//! a picture that has it again is known to be on the screen ([`Event::Shown`]).

use rune_core::machine::Effects;
use rune_motion::{AnimationStore, NoPath, NodeId, Path, Prop, Vec2};

/// Why a group stays with the window, or goes back to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Home {
    /// More than one thing moves, or something moves in another way.
    OtherMotion,
    /// It isn't on one plain spring.
    NotASpring,
    /// It was on its way already, so the window has shown part of it.
    MidWay,
    /// It can't be drawn by itself: glass, video, native views, whole-pixel steps.
    Kind,
    /// What it shows changes on its way.
    Changes,
    /// Something is painted over where it goes.
    Covered,
    /// It would uncover what was never painted.
    Unpainted,
    /// Its surface would be too big.
    TooBig,
    /// The window can't take part now: a resize, a capture, another scale or colour format.
    Window,
    /// It turned so often that something steers it.
    Steered,
    /// Its surface or its layer couldn't be made.
    Failed,
}

/// A group on its way: which, and where it is when, on the screen's clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leg {
    pub id: NodeId,
    pub path: Path,
}

/// What moves in the frame just stepped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// Nothing. Where a group that is away, or whose layer is still there, is at rest.
    Still(Option<Vec2>),
    /// A group, on its path as if the frame were seen when it was meant to be, and whether the system
    /// may move it. While a group is away and on a path, this is that group, whatever else moves.
    One(Leg, Result<(), Home>),
    /// Something, but no group that could go away.
    Other(Home),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// The frame has stepped and is about to be drawn. It was meant to be seen at `due`, and nothing
    /// it changes can be seen before `seen`, which is later when the step took long. The screen shows a
    /// new picture every `period` seconds.
    Frame { motion: Motion, due: f64, seen: f64, period: f64 },
    /// What the planned change needs is there, or can't be had.
    Ready(bool),
    /// The frame has reached the screen, or was dropped.
    Presented(bool),
    /// A picture of the window that has the group again is known to be on the screen.
    Shown,
    /// The window can't take part from now on, but still shows what it shows.
    GiveBack(Home),
    /// The window shows nothing any more, or has lost what drew it.
    Drop,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    /// Draw the group into a surface of its own, and answer [`Event::Ready`]. Until that is `true`
    /// the window draws it.
    Prepare(Leg),
    /// No later than this frame: the layer appears on this path, in place of one that is still there.
    Show(Leg),
    /// The layer goes on along `to` from `at` on, and along `from` until then.
    Turn { from: Leg, to: Leg, at: f64 },
    /// The layer goes by itself from this time on, if it isn't gone by then: the window has the group
    /// again, but not at rest in the same place, and the app may be too busy to say more.
    Until(f64),
    /// The layer goes: a picture of the window that has the group again is on the screen.
    Hide,
    /// The window's own picture is not what it showed last: draw all of it.
    Whole,
    /// Another frame is needed.
    Again,
}

/// Turns a group may take within [`STEERED_WITHIN`] before it counts as steered.
const TURNS: usize = 3;
const STEERED_WITHIN: f64 = 0.1;
/// Paths kept for input made before the last turns.
const PAST: usize = 16;
/// Points the app and the screen may have a group apart and still agree where it is.
const CLOSE: f32 = 0.5;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    /// The window draws it, and shows it at rest.
    #[default]
    Rest,
    /// The window draws it, and shows it on its way or where it was before.
    Moves,
    /// The frame under way takes it there; `ready` once its surface is.
    Lifting { leg: Leg, ready: bool },
    /// `track` is the store's motion as last read. It is the leg's own but for a turn the screen
    /// has yet to show, which is `owed`.
    Away { leg: Leg, track: Path, owed: Option<Path>, back: Option<Home> },
    /// The frame under way turns it.
    Turning { from: Leg, to: Leg, track: Path, back: Option<Home>, at: f64 },
    /// The frame under way has it again. `until` is when the layer goes by itself, unless both are at
    /// rest in the same place.
    Landing { from: Leg, track: Path, owed: Option<Path>, at: f64, until: Option<f64> },
}

/// Where something was on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen {
    /// Where the app's last frame has it.
    AsPainted,
    At(NodeId, Vec2),
    /// It was elsewhere then, and nobody knows where any more.
    Unknown,
}

/// What a layer plays: a path, and until each of the last turns the one before it. A change to a layer
/// can be on the screen before the turn it is about, and before the last one too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Played {
    /// Each until when, oldest first.
    before: [Option<(f64, Path)>; 2],
    path: Path,
}

impl Played {
    pub fn new(path: Path) -> Self { Self { before: [None; 2], path } }
    pub fn path(&self) -> &Path { &self.path }
    pub fn turn(&mut self, to: Path, at: f64) { *self = Self { before: [self.before[1], Some((at, self.path))], path: to }; }
    /// The path it is on at `t`.
    pub fn on(&self, t: f64) -> &Path { self.before.iter().flatten().find(|(until, _)| t < *until).map_or(&self.path, |(_, path)| path) }
    pub fn at(&self, t: f64) -> Vec2 { self.on(t).at(t) }
}

fn close(a: Vec2, b: Vec2) -> bool { (a.x - b.x).abs() < CLOSE && (a.y - b.y).abs() < CLOSE }

/// Where the store has an away group going. It may have it at its goal already when the screen doesn't:
/// it was behind and took a turn for one that leads nowhere, or ran on with a turn the screen still
/// `owes`.
fn read(store: &AnimationStore, prop: Prop<Vec2>, leg: &Leg, ahead: f64, owes: bool) -> Result<Path, NoPath> {
    store.path(leg.id, prop, ahead).or_else(|none| {
        store.arrived(leg.id, prop).filter(|p| none == NoPath::Still && (owes || p.target() != leg.path.target())).ok_or(none)
    })
}

/// The layer of a group that the window has again.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cover {
    leg: Leg,
    /// Whether it goes by itself, and when: at rest over a picture that has the group in the same place
    /// it can wait as long as it takes.
    goes: Goes,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Goes { Not, Once(f64), Set }

/// One window's group that may go away.
#[derive(Clone, Debug, Default)]
pub struct Away {
    state: State,
    covers: Option<Cover>,
    /// How far the screen's clock is ahead of the store's.
    ahead: f64,
    /// What the screen showed before, each until when: a group on its way, or none, when the window had
    /// all. Oldest first.
    past: Vec<(f64, Option<Leg>)>,
    /// Up to when anything older has been forgotten.
    forgotten: f64,
    why: Option<Home>,
}

impl Away {
    /// The group the system moves, and its path.
    pub fn leg(&self) -> Option<Leg> {
        match self.state {
            State::Away { leg, .. } | State::Turning { from: leg, .. } | State::Landing { from: leg, .. } => Some(leg),
            State::Rest | State::Moves | State::Lifting { .. } => None,
        }
    }

    /// Whether the picture being drawn leaves the group out.
    pub fn left_out(&self) -> Option<NodeId> {
        match self.state {
            State::Lifting { leg, ready: true } | State::Away { leg, .. } | State::Turning { to: leg, .. } => Some(leg.id),
            State::Rest | State::Moves | State::Lifting { ready: false, .. } | State::Landing { .. } => None,
        }
    }

    /// Whether the layer is still there though the window has the group again: [`Event::Shown`] is due.
    pub fn covers(&self) -> bool { self.covers.is_some() }

    /// Whether the frame under way takes the group away: its layer mustn't get to the screen later than
    /// the picture that leaves it out.
    pub fn lifts(&self) -> bool { matches!(self.state, State::Lifting { .. }) }

    /// Whether [`Event::Shown`] is due for the picture that is about to be presented, or was before.
    pub fn lands(&self) -> bool { self.covers() || matches!(self.state, State::Landing { .. }) }

    /// Whether the frame under way changes who shows the group, or its path.
    pub fn changes(&self) -> bool { matches!(self.state, State::Lifting { .. } | State::Turning { .. } | State::Landing { .. }) }

    /// Why the group last stayed home or went back.
    pub fn why(&self) -> Option<Home> { self.why }

    /// What moves in the frame just stepped, for [`Event::Frame`]. `group` is the one that moves, if
    /// just one does and it is a scope of its own, and whether the system may move it; `others` whether
    /// anything else moves.
    pub fn motion(&self, store: &AnimationStore, prop: Prop<Vec2>, group: Option<(NodeId, Result<(), Home>)>, others: bool) -> Motion {
        let away = match &self.state {
            State::Away { leg, owed, .. } => Some((leg, owed.is_some())),
            _ => None,
        };
        let id = away.map(|(leg, _)| leg.id).or(group.map(|(id, _)| id));
        let may = if others { Err(Home::OtherMotion) } else { group.filter(|g| Some(g.0) == id).map_or(Ok(()), |g| g.1) };
        let path = match (away, id) {
            (Some((leg, owes)), _) => read(store, prop, leg, self.ahead, owes),
            (None, Some(id)) => store.path(id, prop, self.ahead),
            (None, None) => Err(NoPath::Still),
        };
        match (path, id) {
            (Ok(path), Some(id)) => Motion::One(Leg { id, path }, may),
            (Err(NoPath::NotASpring), _) => Motion::Other(Home::NotASpring),
            _ if others => Motion::Other(Home::OtherMotion),
            _ => Motion::Still(away.map(|(leg, _)| leg).or(self.covers.as_ref().map(|c| &c.leg)).and_then(|leg| store.get(leg.id, prop))),
        }
    }

    /// Before a frame steps the store: has an away group's track go along its path, so that the store
    /// has it where the screen will when the frame is seen, however long the app stood still.
    ///
    /// `ahead` is by how much the screen's clock is then ahead of the store's, and `first` when, on the
    /// screen's clock, motion that starts with this frame starts. A turn the app has made since the
    /// last frame, or one whose frame was dropped, starts then too: from where the screen has the
    /// group, not from where the store has run on to unseen.
    pub fn before_step(&mut self, store: &mut AnimationStore, prop: Prop<Vec2>, ahead: f64, first: f64) {
        if let State::Away { leg, track, owed, .. } = &mut self.state {
            // Nothing to put on another clock: what it does next is read on the new one.
            let Ok(now) = read(store, prop, leg, self.ahead, owed.is_some()) else { self.ahead = ahead; return };
            if !now.same_motion(track) { *owed = Some(leg.path.turned(&now, track, first)); }
            else if let Some(to) = owed { *owed = Some(leg.path.turned(to, &leg.path, first)); }
            let goes = owed.unwrap_or(leg.path);
            if !store.follow(leg.id, prop, &goes, ahead) { return; }
            *track = goes;
        }
        self.ahead = ahead;
    }

    /// After [`Event::Presented`]: has the store go along a turn the way the screen does, so that what
    /// the app does before the next frame starts from there.
    pub fn after_present(&mut self, store: &mut AnimationStore, prop: Prop<Vec2>) {
        if let State::Away { leg, track, owed: None, .. } = &mut self.state && store.follow(leg.id, prop, &leg.path, self.ahead) { *track = leg.path; }
    }

    /// Where the screen had the group at `at`.
    pub fn seen(&self, at: f64) -> Seen {
        if at < self.forgotten { return Seen::Unknown; }
        let then = self.past.iter().find(|(until, _)| at < *until).map_or_else(|| self.leg(), |(_, leg)| *leg);
        then.map_or(Seen::AsPainted, |leg| Seen::At(leg.id, leg.path.at(at)))
    }

    /// Forgets what the screen showed before `at`: no input is that old any more.
    pub fn forget(&mut self, at: f64) { self.past.retain(|(until, _)| *until > at); }

    fn was(&mut self, until: f64, leg: Option<Leg>) {
        if self.past.len() == PAST { self.forgotten = self.past.remove(0).0; }
        self.past.push((until, leg));
    }

    fn steered(&self, id: NodeId, at: f64) -> bool {
        self.past.iter().rev().take(TURNS).filter(|(until, leg)| leg.is_some_and(|leg| leg.id == id) && at - until < STEERED_WITHIN).count() == TURNS
    }

    pub fn step(&mut self, event: Event) -> Effects<Effect> {
        match event {
            Event::Frame { motion, due, seen, period } => {
                // A frame that was given up before it was presented changed nothing.
                let mut effects = if self.changes() { self.step(Event::Presented(false)) } else { Effects::none() };
                effects.extend(self.frame(motion, due, seen, period));
                effects
            }
            Event::Ready(ok) => {
                if let State::Lifting { ready, .. } = &mut self.state {
                    if ok { *ready = true; } else { self.state = State::Moves; self.why = Some(Home::Failed); }
                }
                Effects::none()
            }
            Event::Presented(ok) => self.presented(ok),
            Event::Shown => if self.covers.take().is_some() { Effects::one(Effect::Hide) } else { Effects::none() },
            Event::GiveBack(why) => {
                // The frame under way was never shown.
                let mut effects = if self.changes() { self.step(Event::Presented(false)) } else { Effects::none() };
                if let State::Away { back, .. } = &mut self.state && back.is_none() { *back = Some(why); effects.push(Effect::Again); }
                effects
            }
            Event::Drop => {
                let shown = self.covers.take().is_some() || self.leg().is_some();
                let was_left_out = self.left_out().is_some();
                if !matches!(self.state, State::Rest) { self.state = State::Moves; }
                self.past.clear();
                match (shown, was_left_out) {
                    (true, _) => Effects::two(Effect::Hide, Effect::Whole),
                    (false, true) => Effects::one(Effect::Whole),
                    (false, false) => Effects::none(),
                }
            }
        }
    }

    fn frame(&mut self, motion: Motion, due: f64, seen: f64, period: f64) -> Effects<Effect> {
        // The window's picture may be a refresh late, and a layer that goes on without it is a ghost.
        let until = Some(seen + 0.5 * period);
        match self.state {
            State::Rest | State::Moves => {
                let rested = self.state == State::Rest;
                // The window has it elsewhere from this frame on.
                if let Some(Cover { leg, goes }) = &mut self.covers && *goes != Goes::Set {
                    let same = matches!(motion, Motion::Still(Some(at)) if close(at, leg.path.target()));
                    *goes = if same { Goes::Not } else { Goes::Once(seen + 0.5 * period) };
                }
                self.state = match motion {
                    Motion::Still(_) => State::Rest,
                    Motion::One(leg, Ok(())) if rested => {
                        // Nobody has seen it move yet, so it starts when it is first seen.
                        let leg = Leg { path: leg.path.later(seen - due), ..leg };
                        self.state = State::Lifting { leg, ready: false };
                        return Effects::one(Effect::Prepare(leg));
                    }
                    Motion::One(_, may) => { self.why = Some(may.err().unwrap_or(Home::MidWay)); State::Moves }
                    Motion::Other(why) => { self.why = Some(why); State::Moves }
                };
                Effects::none()
            }
            State::Away { leg, track, owed, back } => {
                let (now, may) = match motion {
                    Motion::One(now, may) if now.id == leg.id => (now.path, may),
                    // At its end, or put somewhere by the app: that is where it is now.
                    Motion::Still(_) | Motion::One(..) => {
                        // Over a picture that has it in the same place the layer can wait as long as it takes.
                        let same = leg.path.end() <= seen && matches!(motion, Motion::Still(Some(at)) if close(at, leg.path.target()));
                        self.state = State::Landing { from: leg, track, owed, at: seen, until: until.filter(|_| !same) };
                        return Effects::none(); }
                    Motion::Other(why) => { self.why = Some(why); self.state = State::Landing { from: leg, track, owed, at: seen, until }; return Effects::none(); }
                };
                let to = if !now.same_motion(&track) { Some(leg.path.turned(&now, &track, seen)) } else { owed.map(|to| leg.path.turned(&to, &leg.path, seen)) };
                let turned = to.is_some();
                let to = Leg { path: to.unwrap_or(leg.path), ..leg };
                let back = back.or(may.err()).or((turned && self.steered(leg.id, seen)).then_some(Home::Steered));
                if let Some(why) = back {
                    self.why = Some(why);
                    // The window can only take it over where the screen has it.
                    if seen <= due && close(now.at(due), to.path.at(due)) {
                        self.state = State::Landing { from: leg, track, owed, at: seen, until };
                        return Effects::none();
                    }
                }
                self.state = if turned { State::Turning { from: leg, to, track: now, back, at: seen } } else { State::Away { leg, track, owed, back } };
                if back.is_some() { Effects::one(Effect::Again) } else { Effects::none() }
            }
            State::Lifting { .. } | State::Turning { .. } | State::Landing { .. } => unreachable!("given up before the frame"),
        }
    }

    fn presented(&mut self, ok: bool) -> Effects<Effect> {
        match self.state {
            State::Lifting { leg, ready: true } if ok => {
                self.was(leg.path.start(), None);
                self.covers = None;
                self.state = State::Away { leg, track: leg.path, owed: None, back: None }; Effects::one(Effect::Show(leg)) }
            State::Lifting { ready, .. } => { self.state = State::Moves; if ready { Effects::one(Effect::Whole) } else { Effects::none() } }
            State::Turning { from, to, track, back, at } if ok => {
                self.was(at, Some(from));
                self.state = State::Away { leg: to, track, owed: None, back };
                Effects::one(Effect::Turn { from, to, at })
            }
            State::Turning { from, to, track, back, .. } => { self.state = State::Away { leg: from, track, owed: Some(to.path), back }; Effects::one(Effect::Again) }
            State::Landing { from, at, until, .. } if ok => {
                self.was(at, Some(from));
                self.state = if until.is_some() { State::Moves } else { State::Rest };
                self.covers = Some(Cover { leg: from, goes: if until.is_some() { Goes::Set } else { Goes::Not } });
                until.map_or(Effects::one(Effect::Again), |at| Effects::two(Effect::Until(at), Effect::Again))
            }
            State::Landing { from, track, owed, .. } => { self.state = State::Away { leg: from, track, owed, back: None }; Effects::two(Effect::Whole, Effect::Again) }
            // The window still shows it where it was before it came to rest.
            State::Rest if !ok => { self.state = State::Moves; Effects::none() }
            State::Rest | State::Moves if ok => match &mut self.covers {
                Some(Cover { goes, .. }) if let Goes::Once(at) = *goes => { *goes = Goes::Set; Effects::one(Effect::Until(at)) }
                _ => Effects::none(),
            },
            State::Rest | State::Moves | State::Away { .. } => Effects::none(),
        }
    }
}

#[cfg(test)]
#[path = "away_tests.rs"]
mod tests;
