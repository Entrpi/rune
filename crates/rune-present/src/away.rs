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
//! a refresh earlier, whatever transaction they share. So with the frame that changes who shows the
//! group comes a *patch*, a layer with the window's whole new picture ([`Effect::Under`] and
//! [`Effect::Over`]). One that takes the group away lies under it, at once: the picture has nothing in
//! it that moves. One that has the group again lies over everything, from the refresh its picture is
//! made for. From then on the screen has the new picture, whenever the window's own gets there, and
//! once that is known ([`Event::Shown`]) the patch goes. The group is there once in every refresh,
//! however long the app is busy in between.

use rune_core::machine::Effects;
use rune_motion::{Mover, NoPath, NodeId, Path, Pose, Scene};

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

/// A group on its way: which, by what, and how it is shown when, on the screen's clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leg {
    pub id: NodeId,
    pub by: Mover,
    pub path: Path,
}

/// What moves in the frame just stepped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// Nothing. How a group that is away, or in the patch, is shown at rest.
    Still(Option<Pose>),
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
    /// The frame has been handed to the screen, or was dropped. Due only for one that [changes
    /// something](Away::changes).
    Presented(bool),
    /// The window's picture is known to be on the screen: that of the last frame that changed who shows
    /// the group, or a later one.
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
    /// With this frame: the layer appears on this path, in place of one that is still under a patch.
    Show(Leg),
    /// The layer goes on along `to` from `at` on, and along `from` until then.
    Turn { from: Leg, to: Leg, at: f64 },
    /// The layer goes.
    Hide,
    /// With this frame: a layer with the picture the window has from now on, over the window and under
    /// the group's layer, in place of whatever patch is there.
    Under,
    /// With this frame, but to be seen from this time on: a layer with the picture the window has from
    /// then on, over everything of ours.
    Over(f64),
    /// Every patch goes: the window's own picture is on the screen.
    Bare,
    /// A movement stays with the window, or goes back to it before its end: to be counted.
    Stays(Home),
    /// The window's own picture is not what it showed last: draw all of it.
    Whole,
}

/// Turns a group may take within [`STEERED_WITHIN`] before it counts as steered.
const TURNS: usize = 3;
const STEERED_WITHIN: f64 = 0.1;
/// Paths kept for input made before the last turns.
const PAST: usize = 16;
/// Points the app and the screen may have a group apart and still agree where it is.
const CLOSE: f32 = 0.5;
/// For how long a group that has to come home may wait for a frame that has it where the screen does.
const PATIENCE: f64 = 0.1;

/// Why an away group has to come home, and from when on it does wherever the frame has it. No time
/// before the first frame that could bring it.
type Back = Option<(Home, Option<f64>)>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    /// The window draws it, at rest.
    #[default]
    Rest,
    /// The window draws it, on its way.
    Moves,
    /// The frame under way takes it there; `ready` once its surface is.
    Lifting { leg: Leg, ready: bool },
    /// `track` is the store's motion as last read. It is the leg's own but for a turn the screen
    /// has yet to show, which is `owed`.
    Away { leg: Leg, track: Path, owed: Option<Path>, back: Back },
    /// The frame under way turns it.
    Turning { from: Leg, to: Leg, track: Path, back: Back, at: f64 },
    /// The frame under way has it again, at rest in this place if at all.
    Landing { from: Leg, track: Path, owed: Option<Path>, at: f64, rests: Option<Pose> },
}

/// Where something was on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen {
    /// Where the app's last frame has it.
    AsPainted,
    At(NodeId, Mover, Pose),
    /// It was elsewhere then, and nobody knows where any more.
    Unknown,
}

/// What a layer plays: a path, and until its last turn the one before it. A change to a layer can be on
/// the screen before the turn it is about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Played {
    /// And until when.
    before: Option<(f64, Path)>,
    path: Path,
}

impl Played {
    pub fn new(path: Path) -> Self { Self { before: None, path } }
    pub fn path(&self) -> &Path { &self.path }
    pub fn turn(&mut self, to: Path, at: f64) { *self = Self { before: Some((at, self.path)), path: to }; }
    /// The path it is on at `t`.
    pub fn on(&self, t: f64) -> &Path { self.before.as_ref().filter(|(until, _)| t < *until).map_or(&self.path, |(_, path)| path) }
    pub fn pose(&self, t: f64) -> Pose { self.on(t).pose(t) }
}

/// Where the store has an away group going. It may have it at its goal already when the screen doesn't:
/// it was behind and took a turn for one that leads nowhere, or ran on with a turn the screen still
/// `owes`.
fn read(scene: &Scene, leg: &Leg, ahead: f64, owes: bool) -> Result<Path, NoPath> {
    scene.path(leg.id, leg.by, ahead).or_else(|none| {
        scene.arrived(leg.id, leg.by).filter(|p| none == NoPath::Still && (owes || p.target() != leg.path.target())).ok_or(none)
    })
}

/// The window's picture in a layer over the window.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Patch {
    id: NodeId,
    by: Mover,
    /// How the picture has the group at rest. None while it is away or on its way.
    rests: Option<Pose>,
}

/// One window's group that may go away.
#[derive(Clone, Debug, Default)]
pub struct Away {
    state: State,
    patch: Option<Patch>,
    /// The frame under way shows something else than the patch does, so it brings another.
    redo: Option<Patch>,
    /// How far the screen's clock is ahead of the store's.
    ahead: f64,
    /// When the frame under way can be seen, and how long a refresh takes.
    seen: f64,
    period: f64,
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

    /// The group, if the picture being drawn leaves it out, or will once what that needs is there.
    pub fn left_out_with(&self, id: NodeId) -> Option<NodeId> {
        match self.state { State::Lifting { leg, .. } => Some(leg.id), _ => self.left_out() }.filter(|out| *out == id)
    }

    /// Whether the patch is there: [`Event::Shown`] is due.
    pub fn patched(&self) -> bool { self.patch.is_some() }

    /// Whether the frame under way comes with a patch. It and the window's picture then have to be
    /// handed over together, for the picture mustn't get to the screen first.
    pub fn patches(&self) -> bool { self.redo.is_some() || self.hands_over() }

    /// Whether the frame under way changes who shows the group.
    pub fn hands_over(&self) -> bool { matches!(self.state, State::Lifting { .. } | State::Landing { .. }) }

    /// Whether the frame under way changes who shows the group, or its path, or the patch.
    pub fn changes(&self) -> bool { self.patches() || matches!(self.state, State::Turning { .. }) }

    /// Why the group last stayed home or goes back, since it last went.
    pub fn why(&self) -> Option<Home> { self.why }

    /// What moves in the frame just stepped, for [`Event::Frame`]. `group` is the one that moves, if
    /// just one does and it is a scope of its own, and whether the system may move it; `others` whether
    /// anything else moves.
    pub fn motion(&self, scene: &Scene, group: Option<(NodeId, Mover, Result<(), Home>)>, others: bool) -> Motion {
        let away = match &self.state {
            State::Away { leg, owed, .. } => Some((leg, owed.is_some())),
            _ => None,
        };
        let which = away.map(|(leg, _)| (leg.id, leg.by)).or(group.map(|(id, by, _)| (id, by)));
        let may = if others { Err(Home::OtherMotion) } else { group.filter(|g| Some((g.0, g.1)) == which).map_or(Ok(()), |g| g.2) };
        let path = match (away, which) {
            (Some((leg, owes)), _) => read(scene, leg, self.ahead, owes),
            (None, Some((id, by))) => scene.path(id, by, self.ahead),
            (None, None) => Err(NoPath::Still),
        };
        match (path, which) {
            (Ok(path), Some((id, by))) => Motion::One(Leg { id, by, path }, may),
            (Err(NoPath::NotASpring), _) => Motion::Other(Home::NotASpring),
            (Err(NoPath::Looks), _) => Motion::Other(Home::Kind),
            // What came in or went out has nothing more to do with what else moves.
            _ if others && away.is_none_or(|(leg, _)| leg.by == Mover::Offset) => Motion::Other(Home::OtherMotion),
            _ => Motion::Still(away.map(|(leg, _)| (leg.id, leg.by)).or(self.patch.map(|p| (p.id, p.by))).and_then(|(id, by)| scene.pose(id, by))),
        }
    }

    /// Before a frame steps the store: has an away group's track go along its path, so that the store
    /// has it where the screen will when the frame is seen, however long the app stood still.
    ///
    /// `ahead` is by how much the screen's clock is then ahead of the store's, and `first` when, on the
    /// screen's clock, motion that starts with this frame starts. A turn the app has made since the
    /// last frame, or one whose frame was dropped, starts then too: from where the screen has the
    /// group, not from where the store has run on to unseen.
    pub fn before_step(&mut self, scene: &mut Scene, ahead: f64, first: f64) {
        if let State::Away { leg, track, owed, .. } = &mut self.state {
            // Nothing to put on another clock: what it does next is read on the new one.
            let Ok(now) = read(scene, leg, self.ahead, owed.is_some()) else { self.ahead = ahead; return };
            if !now.same_motion(track) { *owed = Some(leg.path.turned(&now, track, first)); }
            else if let Some(to) = owed { *owed = Some(leg.path.turned(to, &leg.path, first)); }
            let goes = owed.unwrap_or(leg.path);
            if !scene.follow(leg.id, leg.by, &goes, ahead) { return; }
            *track = goes;
        }
        self.ahead = ahead;
    }

    /// After [`Event::Presented`]: has the store go along a turn the way the screen does, so that what
    /// the app does before the next frame starts from there.
    pub fn after_present(&mut self, scene: &mut Scene) {
        if let State::Away { leg, track, owed: None, .. } = &mut self.state && scene.follow(leg.id, leg.by, &leg.path, self.ahead) { *track = leg.path; }
    }

    /// Where the screen had the group at `at`.
    pub fn seen(&self, at: f64) -> Seen {
        if at < self.forgotten { return Seen::Unknown; }
        let then = self.past.iter().find(|(until, _)| at < *until).map_or_else(|| self.leg(), |(_, leg)| *leg);
        then.map_or(Seen::AsPainted, |leg| Seen::At(leg.id, leg.by, leg.path.pose(at)))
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
            Event::Shown => match self.patch.take() {
                None => Effects::none(),
                Some(_) if self.leg().is_some() => Effects::one(Effect::Bare),
                Some(_) => Effects::two(Effect::Hide, Effect::Bare),
            },
            Event::GiveBack(why) => {
                // The frame under way was never shown.
                let effects = if self.changes() { self.step(Event::Presented(false)) } else { Effects::none() };
                if let State::Away { back, .. } = &mut self.state && back.is_none() { *back = Some((why, None)); }
                effects
            }
            Event::Drop => {
                let patched = self.patch.take().is_some();
                let mut effects = if patched { Effects::one(Effect::Bare) } else { Effects::none() };
                // The layer may still lie under the patch.
                if patched || self.leg().is_some() { effects.push(Effect::Hide); }
                if self.leg().is_some() || self.left_out().is_some() { effects.push(Effect::Whole); }
                if !matches!(self.state, State::Rest) { self.state = State::Moves; }
                self.redo = None;
                self.past.clear();
                effects
            }
        }
    }

    fn frame(&mut self, motion: Motion, due: f64, seen: f64, period: f64) -> Effects<Effect> {
        (self.seen, self.period) = (seen, period);
        match self.state {
            State::Rest | State::Moves => {
                let rested = self.state == State::Rest;
                self.redo = self.patch.and_then(|patch| {
                    let rests = if let Motion::Still(at) = motion { at } else { None };
                    let same = rests.zip(patch.rests).is_some_and(|(a, b)| a.close(&b));
                    (!same).then_some(Patch { rests, ..patch })
                });
                self.state = match motion {
                    Motion::Still(_) => State::Rest,
                    Motion::One(leg, Ok(())) if rested => {
                        // Nobody has seen it move yet, so it starts when it is first seen.
                        let leg = Leg { path: leg.path.later(seen - due), ..leg };
                        (self.state, self.redo) = (State::Lifting { leg, ready: false }, None);
                        return Effects::one(Effect::Prepare(leg));
                    }
                    Motion::One(_, may) => { self.why = Some(may.err().unwrap_or(Home::MidWay)); State::Moves }
                    Motion::Other(why) => { self.why = Some(why); State::Moves }
                };
                // Once for each movement.
                self.why.filter(|_| rested && self.state == State::Moves).map_or(Effects::none(), |why| Effects::one(Effect::Stays(why)))
            }
            State::Away { leg, track, owed, back } => {
                let (now, may) = match motion {
                    Motion::One(now, may) if (now.id, now.by) == (leg.id, leg.by) => (now.path, may),
                    // At its end, or put somewhere by the app: that is where it is now.
                    // What came in or went out is where it goes, or gone, as far as the app can tell. The
                    // screen may be behind, for the app stood still, and has to see it get there.
                    Motion::Still(rests) if leg.by == Mover::Presence && (leg.path.arrives() != rests.is_some() || leg.path.end() > seen) => {
                        if leg.path.arrives() != rests.is_some() {
                            let path = leg.path.goes(rests.is_some(), seen);
                            self.state = State::Turning { from: leg, to: Leg { path, ..leg }, track: path, back: None, at: seen };
                        }
                        return Effects::none();
                    }
                    Motion::Still(rests) => { self.state = State::Landing { from: leg, track, owed, at: seen, rests }; return Effects::none(); }
                    Motion::One(..) => { self.state = State::Landing { from: leg, track, owed, at: seen, rests: None }; return Effects::none(); }
                    Motion::Other(why) => { self.why = Some(why); self.state = State::Landing { from: leg, track, owed, at: seen, rests: None }; return Effects::one(Effect::Stays(why)); }
                };
                let to = if !now.same_motion(&track) { Some(leg.path.turned(&now, &track, seen)) } else { owed.map(|to| leg.path.turned(&to, &leg.path, seen)) };
                let turned = to.is_some();
                let to = Leg { path: to.unwrap_or(leg.path), ..leg };
                let mut back = back.or(may.err().map(|why| (why, None))).or((turned && self.steered(leg.id, seen)).then_some((Home::Steered, None)));
                if let Some((why, by)) = &mut back {
                    self.why = Some(*why);
                    let by = *by.get_or_insert(seen + PATIENCE);
                    // The window has it where it would be at `due`, the screen where it is at `seen`. A frame
                    // up to two refreshes late has it no further back than it moves in one, which looks like
                    // a frame that is missed. In an app whose every frame is later than that it jumps, as
                    // anything does there that the window moves.
                    let late = seen - due;
                    let speed = to.path.speed(due).max(to.path.speed(seen));
                    let same = now.pose(due).apart(&to.path.pose(seen)) <= speed * late as f32 + CLOSE;
                    if (same && late <= 2.0 * period) || seen >= by {
                        self.state = State::Landing { from: leg, track, owed, at: seen, rests: None };
                        return Effects::one(Effect::Stays(*why));
                    }
                }
                self.state = if turned { State::Turning { from: leg, to, track: now, back, at: seen } } else { State::Away { leg, track, owed, back } };
                Effects::none()
            }
            State::Lifting { .. } | State::Turning { .. } | State::Landing { .. } => unreachable!("given up before the frame"),
        }
    }

    fn presented(&mut self, ok: bool) -> Effects<Effect> {
        let redo = self.redo.take();
        match self.state {
            State::Lifting { leg, ready: true } if ok => {
                self.was(leg.path.start(), None);
                self.why = None;
                self.patch = Some(Patch { id: leg.id, by: leg.by, rests: None });
                self.state = State::Away { leg, track: leg.path, owed: None, back: None };
                Effects::two(Effect::Under, Effect::Show(leg))
            }
            State::Lifting { ready, .. } => { self.state = State::Moves; if ready { Effects::one(Effect::Whole) } else { Effects::none() } }
            State::Turning { from, to, track, back, at } if ok => {
                self.was(at, Some(from));
                self.state = State::Away { leg: to, track, owed: None, back };
                Effects::one(Effect::Turn { from, to, at })
            }
            State::Turning { from, to, track, back, .. } => { self.state = State::Away { leg: from, track, owed: Some(to.path), back }; Effects::none() }
            State::Landing { from, at, rests, .. } if ok => {
                self.was(at, Some(from));
                self.patch = Some(Patch { id: from.id, by: from.by, rests });
                self.state = if rests.is_some() { State::Rest } else { State::Moves };
                Effects::one(Effect::Over(at - 0.5 * self.period))
            }
            State::Landing { from, track, owed, .. } => { self.state = State::Away { leg: from, track, owed, back: None }; Effects::one(Effect::Whole) }
            State::Rest | State::Moves if ok && redo.is_some() => { self.patch = redo; Effects::one(Effect::Over(self.seen - 0.5 * self.period)) }
            State::Rest | State::Moves | State::Away { .. } => Effects::none(),
        }
    }
}

#[cfg(test)]
#[path = "away_tests.rs"]
mod tests;
