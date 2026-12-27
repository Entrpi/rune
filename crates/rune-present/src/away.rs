//! Who shows groups that move by themselves: the window's picture, or layers of their own that the
//! system moves while the app is busy.
//!
//! A group is *home* while the window draws it, and *away* while the system does. Away, its [`Path`]
//! alone says where it is: the app's store is set from it before every step ([`Away::before_step`]),
//! and input made at some time finds it where the path had it then ([`Away::seen`]). So a frame that
//! comes late, or not at all, leaves nothing to catch up on.
//!
//! What starts to move in one frame belongs together, like a dialog and the shade behind it, so it goes
//! together, or not at all: with one of them held up while the app is busy, the others would look torn
//! off. Each is on a path of its own from then on. One that has come to rest waits for the others in its
//! layer, and they come home together.
//!
//! [`Away::step`] decides, once a frame, whether that changes. A change is only planned until the
//! frame that carries it has been presented: until then the old owner still shows the group, and if
//! the frame never gets there, nothing has changed.
//!
//! A picture and a layer that change together don't get to the screen together: on a Mac the layer is
//! a refresh earlier, whatever transaction they share. So with the frame that changes who shows the
//! groups comes a *patch*, a layer with the window's whole new picture ([`Effect::Under`] and
//! [`Effect::Over`]). One that takes the group away lies under it, at once: the picture has nothing in
//! it that moves. One that has the group again lies over everything, from the refresh its picture is
//! made for. From then on the screen has the new picture, whenever the window's own gets there, and
//! once that is known ([`Event::Shown`]) the patch goes. The group is there once in every refresh,
//! however long the app is busy in between.

use std::rc::Rc;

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

/// Groups that go together, in the order they are painted.
pub type Legs = Rc<[Leg]>;

/// What a group does in the frame just stepped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    /// It is on this path, as if the frame were seen when it was meant to be.
    Goes(Path),
    /// It is at rest like this, or isn't there.
    Rests(Option<Pose>),
}

/// What moves in the frame just stepped.
#[derive(Clone, Debug, PartialEq)]
pub enum Motion {
    /// These groups, if they do, and whether the system may move them. While some are away it is about
    /// those, each in its place, and at rest it is about those in the patch.
    Of(Vec<(NodeId, Mover, Does)>, Result<(), Home>),
    /// Something that can't go away.
    Other(Home),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The frame has stepped and is about to be drawn. It was meant to be seen at `due`, and its picture
    /// can't be seen before `seen`, which is later when the step took long. What it changes about layers
    /// can be seen from `soon` on. The screen shows a new picture every `period` seconds.
    Frame { motion: Motion, due: f64, seen: f64, soon: f64, period: f64 },
    /// What the planned change needs is there, or can't be had.
    Ready(bool),
    /// The frame has been handed to the screen, or was dropped. Due only for one that [changes
    /// something](Away::changes).
    Presented(bool),
    /// The window's picture is known to be on the screen: that of the last frame that changed who shows
    /// the groups, or a later one.
    Shown,
    /// Such a picture was dropped, or so the screen says. The one a Mac makes up when it has no display
    /// connected says it of each.
    Lost,
    /// The window can't take part from now on, but still shows what it shows.
    GiveBack(Home),
    /// The window shows nothing any more, or has lost what drew it.
    Drop,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Draw each group into a surface of its own, and answer [`Event::Ready`]. Until that is `true`
    /// the window draws them.
    Prepare(Legs),
    /// With this frame: their layers appear on these paths, in place of any still under a patch.
    Show(Legs),
    /// The layers go on along `to` from `at` on, and along `from` until then. One that takes no turn has
    /// the same path in both.
    Turn { from: Legs, to: Legs, at: f64 },
    /// The layers go.
    Hide,
    /// With this frame: a layer with the picture the window has from now on, over the window and under
    /// the groups' layers, in place of whatever patch is there.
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

/// Turns the groups may take within [`STEERED_WITHIN`] before they count as steered.
const TURNS: usize = 3;
const STEERED_WITHIN: f64 = 0.1;
/// Paths kept for input made before the last turns.
const PAST: usize = 16;
/// Fainter than this nothing shows in 8 bits, and the scene has what goes out gone.
const UNSEEN: f32 = 1.0 / 255.0;
/// Sent out again when it is fainter than this, something is gone within a frame.
const HARDLY: f32 = 0.01;
/// So many pictures that got lost in a row were not: the screen just can't say. One that shows them loses
/// two in a row at most, and three when the app drops frames on purpose.
const LOST: u8 = 6;
/// For how long groups that have to come home may wait for a frame that has them where the screen does.
const PATIENCE: f64 = 0.1;

/// Why away groups have to come home, and from when on they do wherever the frame has them. No time
/// before the first frame that could bring them.
type Back = Option<(Home, Option<f64>)>;

/// How each of some groups is at rest, or that it isn't there. None while any of them is on its way.
type Rests = Option<Vec<Option<Pose>>>;

/// What the app has of a group that is away.
#[derive(Clone, Copy, Debug, PartialEq)]
enum App {
    /// It where the screen has it.
    Same,
    /// It coming in, with hardly anything of it to be seen yet. Sent out now, it is gone at once.
    Unshown,
    /// It there already, or gone. Only the screen still shows it come or go.
    Done,
}

/// A group that is away.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Going {
    leg: Leg,
    /// The store's motion as last read. It is the leg's own but for a turn the screen has yet to show.
    track: Path,
    /// That turn. The frame under way brings it, if that is one that turns.
    owed: Option<Path>,
    app: App,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum State {
    /// The window draws everything, at rest.
    #[default]
    Rest,
    /// The window draws what is on its way.
    Moves,
    /// The frame under way takes them there; `ready` once their surfaces are. They are `new` when the
    /// window shows nothing of them yet, so that it needs no other picture for them to go.
    Lifting { legs: Legs, ready: bool, new: bool },
    Away { all: Vec<Going>, back: Back },
    /// The frame under way turns some.
    Turning { all: Vec<Going>, back: Back, at: f64 },
    /// The frame under way has them again. `moves` if something still does then.
    Landing { all: Vec<Going>, at: f64, rests: Rests, moves: bool },
}

/// Where something was on the screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Seen {
    /// Where the app's last frame has it.
    AsPainted,
    /// These were here, and all else as painted.
    At(Vec<(NodeId, Mover, Pose)>),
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
/// it was behind and took a turn for one that leads nowhere, or ran on with a turn the screen still owes.
fn read(scene: &Scene, going: &Going, ahead: f64) -> Result<Path, NoPath> {
    let Leg { id, by, path } = &going.leg;
    scene.path(*id, *by, ahead).or_else(|none| {
        scene.arrived(*id, *by).filter(|p| none == NoPath::Still && (going.owed.is_some() || p.target() != path.target())).ok_or(none)
    })
}

fn legs(all: &[Going]) -> Legs { all.iter().map(|g| g.leg).collect() }

fn resting(now: &[(NodeId, Mover, Does)]) -> Rests { now.iter().map(|(.., does)| if let Does::Rests(pose) = does { Some(*pose) } else { None }).collect() }

/// The window's picture in a layer over the window.
#[derive(Clone, Debug, PartialEq)]
struct Patch {
    of: Vec<(NodeId, Mover)>,
    /// How the picture has them. None while they are away or on their way.
    rests: Rests,
}

impl Patch {
    /// Whether a picture that has them like this looks the same.
    fn shows(&self, rests: &Rests) -> bool {
        let same = |a: &Option<Pose>, b: &Option<Pose>| match (a, b) { (Some(a), Some(b)) => a.close(b), (a, b) => a.is_none() && b.is_none() };
        self.rests.as_ref().zip(rests.as_ref()).is_some_and(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b)))
    }
}

/// One window's groups that may go away.
#[derive(Clone, Debug, Default)]
pub struct Away {
    state: State,
    patch: Option<Patch>,
    /// The frame under way shows something else than the patch does, so it brings another.
    redo: Option<Patch>,
    /// How far the screen's clock is ahead of the store's.
    ahead: f64,
    /// When, on the screen's clock, motion that starts with the frame under way starts.
    first: f64,
    /// When the frame under way can be seen, and how long a refresh takes.
    seen: f64,
    period: f64,
    /// What the screen showed before, each until when: groups on their way, or none, when the window had
    /// all. Oldest first.
    past: Vec<(f64, Option<Legs>)>,
    /// Up to when anything older has been forgotten.
    forgotten: f64,
    why: Option<Home>,
    /// The window's last picture didn't get to the screen, so an older one is there.
    behind: bool,
    /// How many pictures in a row got lost since the last that didn't, or since the patch came.
    lost: u8,
}

impl Away {
    fn going(&self) -> &[Going] {
        match &self.state {
            State::Away { all, .. } | State::Turning { all, .. } | State::Landing { all, .. } => all,
            State::Rest | State::Moves | State::Lifting { .. } => &[],
        }
    }

    /// The groups the system moves, and their paths.
    pub fn legs(&self) -> impl ExactSizeIterator<Item = &Leg> { self.going().iter().map(|g| &g.leg) }

    pub fn is_away(&self) -> bool { !self.going().is_empty() }

    /// Whether what starts to move now could go: the window has everything, and it stood still.
    pub fn at_rest(&self) -> bool { self.state == State::Rest }

    /// Whether the picture being drawn leaves the groups out that are away or go with it.
    pub fn leaves_out(&self) -> bool {
        match self.state {
            State::Lifting { ready, .. } => ready,
            State::Away { .. } | State::Turning { .. } => true,
            State::Rest | State::Moves | State::Landing { .. } => false,
        }
    }

    /// Whether it does so, or will once what that needs is there.
    pub fn may_leave_out(&self) -> bool { self.leaves_out() || matches!(self.state, State::Lifting { .. }) }

    /// Whether the patch is there: [`Event::Shown`] is due.
    pub fn patched(&self) -> bool { self.patch.is_some() }

    /// Whether the frame under way comes with a patch. It and the window's picture then have to be
    /// handed over together, for the picture mustn't get to the screen first.
    pub fn patches(&self) -> bool { self.redo.is_some() || matches!(self.state, State::Lifting { new: false, .. } | State::Landing { .. }) }

    /// Whether the frame under way changes who shows the groups.
    pub fn hands_over(&self) -> bool { matches!(self.state, State::Lifting { .. } | State::Landing { .. }) }

    /// Whether the frame under way changes who shows the groups, or a path, or the patch.
    pub fn changes(&self) -> bool { self.redo.is_some() || self.hands_over() || matches!(self.state, State::Turning { .. }) }

    /// Whether a picture of the window that was due has been handed to the screen.
    pub fn pictured(&mut self, ok: bool) { self.behind = !ok; }

    /// Why groups last stayed home or go back, since some last went.
    pub fn why(&self) -> Option<Home> { self.why }

    /// What moves in the frame just stepped, for [`Event::Frame`]. `groups` are those that move and are
    /// scopes of their own, `may` whether the system may move them, or those that are away, and `others`
    /// whether anything else moves.
    pub fn motion(&self, scene: &Scene, groups: impl IntoIterator<Item = (NodeId, Mover)>, may: Result<(), Home>, others: bool) -> Motion {
        let may = if others { Err(Home::OtherMotion) } else { may };
        let does = |id, by, path: Result<Path, NoPath>| match path {
            Ok(path) => Ok((id, by, Does::Goes(path))),
            Err(NoPath::Still) => Ok((id, by, Does::Rests(scene.pose(id, by)))),
            Err(NoPath::NotASpring) => Err(Home::NotASpring),
            Err(NoPath::Looks) => Err(Home::Kind),
        };
        let away = self.going();
        let now: Result<Vec<_>, Home> = if away.is_empty() { groups.into_iter().map(|(id, by)| does(id, by, scene.path(id, by, self.ahead))).collect() }
            else { away.iter().map(|g| does(g.leg.id, g.leg.by, read(scene, g, self.ahead))).collect() };
        match (now, may) {
            (Err(why), _) => Motion::Other(why),
            (Ok(now), may) if !away.is_empty() => Motion::Of(now, may),
            // Home, what may not go is like anything else that can't. If nothing moves, nothing has to.
            (Ok(now), Err(why)) if others || resting(&now).is_none() => Motion::Other(why),
            (Ok(now), _) if resting(&now).is_none() => Motion::Of(now, may),
            _ => Motion::Of(self.patch.iter().flat_map(|p| &p.of).map(|&(id, by)| (id, by, Does::Rests(scene.pose(id, by)))).collect(), may),
        }
    }

    /// Before a frame steps the store: has the track of each away group go along its path, so that the
    /// store has it where the screen will when the frame is seen, however long the app stood still.
    ///
    /// `ahead` is by how much the screen's clock is then ahead of the store's, and `first` when, on the
    /// screen's clock, motion that starts with this frame starts. A turn the app has made since the
    /// last frame, or one whose frame was dropped, starts then too: from where the screen has the
    /// group, not from where the store has run on to unseen.
    pub fn before_step(&mut self, scene: &mut Scene, ahead: f64, first: f64) {
        if let State::Away { all, .. } = &mut self.state {
            let last = scene.store().now() + self.ahead;
            for g in all {
                if g.app != App::Done { g.app = if g.track.arrives() && g.track.pose(last).opacity < HARDLY { App::Unshown } else { App::Same }; }
                // Nothing to put on another clock: what it does next is read on the new one.
                let Ok(now) = read(scene, g, self.ahead) else { continue };
                if !now.same_motion(&g.track) { g.owed = Some(g.leg.path.turned(&now, &g.track, first)); }
                else if let Some(to) = g.owed { g.owed = Some(g.leg.path.turned(&to, &g.leg.path, first)); }
                let goes = g.owed.unwrap_or(g.leg.path);
                if scene.follow(g.leg.id, g.leg.by, &goes, ahead) { g.track = goes; }
            }
        }
        (self.ahead, self.first) = (ahead, first);
    }

    /// After [`Event::Presented`]: has the store go along turns the way the screen does, so that what
    /// the app does before the next frame starts from there.
    pub fn after_present(&mut self, scene: &mut Scene) {
        let State::Away { all, .. } = &mut self.state else { return };
        // One that is there already waits for the others.
        for g in all.iter_mut().filter(|g| g.owed.is_none() && g.leg.path.end() > self.seen) {
            if scene.follow(g.leg.id, g.leg.by, &g.leg.path, self.ahead) { g.track = g.leg.path; }
        }
    }

    /// Where the screen had the groups at `at`.
    pub fn seen(&self, at: f64) -> Seen {
        if at < self.forgotten { return Seen::Unknown; }
        let pose = |leg: &Leg| (leg.id, leg.by, leg.path.pose(at));
        match self.past.iter().find(|(until, _)| at < *until) {
            Some((_, Some(legs))) => Seen::At(legs.iter().map(pose).collect()),
            None if self.is_away() => Seen::At(self.legs().map(pose).collect()),
            _ => Seen::AsPainted,
        }
    }

    /// Forgets what the screen showed before `at`: no input is that old any more.
    pub fn forget(&mut self, at: f64) { self.past.retain(|(until, _)| *until > at); }

    fn was(&mut self, until: f64, legs: Option<Legs>) {
        if self.past.len() == PAST { self.forgotten = self.past.remove(0).0; }
        self.past.push((until, legs));
    }

    fn steered(&self, at: f64) -> bool {
        self.past.iter().rev().take(TURNS).filter(|(until, legs)| legs.is_some() && at - until < STEERED_WITHIN).count() == TURNS
    }

    pub fn step(&mut self, event: Event) -> Effects<Effect> {
        match event {
            Event::Frame { motion, due, seen, soon, period } => {
                // A frame that was given up before it was presented changed nothing.
                let mut effects = if self.changes() { self.step(Event::Presented(false)) } else { Effects::none() };
                effects.extend(self.frame(motion, due, seen, soon, period));
                effects
            }
            Event::Ready(ok) => {
                if let State::Lifting { ready, .. } = &mut self.state {
                    if ok { *ready = true; } else { self.state = State::Moves; self.why = Some(Home::Failed); }
                }
                Effects::none()
            }
            Event::Presented(ok) => self.presented(ok),
            Event::Shown => {
                self.lost = 0;
                match self.patch.take() {
                    None => Effects::none(),
                    Some(_) if self.is_away() => Effects::one(Effect::Bare),
                    Some(_) => Effects::two(Effect::Hide, Effect::Bare),
                }
            }
            Event::Lost if !self.patched() && !self.is_away() => Effects::none(),
            Event::Lost => {
                self.lost += 1;
                if self.lost < LOST { Effects::one(Effect::Whole) } else { self.step(Event::Shown) }
            }
            Event::GiveBack(why) => {
                // The frame under way was never shown.
                let effects = if self.changes() { self.step(Event::Presented(false)) } else { Effects::none() };
                if let State::Away { back, .. } = &mut self.state && back.is_none() { *back = Some((why, None)); }
                effects
            }
            Event::Drop => {
                let patched = self.patch.take().is_some();
                let mut effects = if patched { Effects::one(Effect::Bare) } else { Effects::none() };
                // The layers may still lie under the patch.
                if patched || self.is_away() { effects.push(Effect::Hide); }
                if self.is_away() || self.leaves_out() { effects.push(Effect::Whole); }
                if self.state != State::Rest { self.state = State::Moves; }
                self.redo = None;
                self.past.clear();
                effects
            }
        }
    }

    fn frame(&mut self, motion: Motion, due: f64, seen: f64, soon: f64, period: f64) -> Effects<Effect> {
        (self.seen, self.period) = (seen, period);
        match std::mem::take(&mut self.state) {
            was @ (State::Rest | State::Moves) => {
                let rested = was == State::Rest;
                let rests = if let Motion::Of(now, _) = &motion { resting(now) } else { None };
                let still = rests.is_some();
                self.redo = self.patch.as_ref().filter(|patch| !patch.shows(&rests)).map(|patch| Patch { of: patch.of.clone(), rests });
                self.state = match motion {
                    Motion::Of(..) if still => State::Rest,
                    Motion::Of(now, Ok(())) if rested && now.iter().all(|(.., does)| matches!(does, Does::Goes(_))) => {
                        // Nobody has seen them move yet, so they start when they are first seen: as soon as
                        // their layers are, for the patch has all the rest. One that a handler started after
                        // a pause has run on since the last frame, unseen.
                        let late = |path: Path| soon - due + (self.first - path.start()).max(0.0);
                        let legs: Legs = now.iter().filter_map(|&(id, by, does)| if let Does::Goes(path) = does { Some(Leg { id, by, path: path.later(late(path)) }) } else { None }).collect();
                        // A patch that is still there lies over all of it.
                        let new = self.patch.is_none() && !self.behind && legs.iter().all(|leg| leg.path.brings_in());
                        (self.state, self.redo) = (State::Lifting { legs: legs.clone(), ready: false, new }, None);
                        return Effects::one(Effect::Prepare(legs));
                    }
                    Motion::Of(_, may) => { self.why = Some(may.err().unwrap_or(Home::MidWay)); State::Moves }
                    Motion::Other(why) => { self.why = Some(why); State::Moves }
                };
                // Once for each movement.
                self.why.filter(|_| rested && self.state == State::Moves).map_or(Effects::none(), |why| Effects::one(Effect::Stays(why)))
            }
            State::Away { mut all, back } => {
                let (now, may) = match motion {
                    Motion::Of(now, may) => (now, may),
                    Motion::Other(why) => { self.why = Some(why); self.state = State::Landing { all, at: seen, rests: None, moves: true }; return Effects::one(Effect::Stays(why)); }
                };
                debug_assert!(all.iter().map(|g| (g.leg.id, g.leg.by)).eq(now.iter().map(|n| (n.0, n.1))), "about those that are away");
                // Whether the screen has all where they belong, and whether the app has put one somewhere.
                let (mut there, mut put) = (true, false);
                for (g, (.., does)) in all.iter_mut().zip(&now) {
                    let path = g.leg.path;
                    g.owed = match does {
                        Does::Goes(now) if !now.same_motion(&g.track) => { let to = path.turned(now, &g.track, seen); (g.track, g.app) = (*now, App::Same); Some(to) }
                        Does::Goes(_) => { g.app = App::Same; there = false; g.owed.map(|to| path.turned(&to, &path, seen)) }
                        // Sent the other way before the app had it move at all, it is there for the app, or gone.
                        // The screen went on meanwhile, and has yet to see it come or go. So also when the frame
                        // that was to say so got lost.
                        Does::Rests(rests) if g.leg.by == Mover::Presence && path.arrives() != rests.is_some() && (rests.is_some() || g.app != App::Same) => {
                            (g.track, g.app) = (path.goes(rests.is_some(), seen), App::Done);
                            Some(g.track)
                        }
                        Does::Rests(rests) => {
                            // What goes out is over once nobody can see it. One that doesn't fade itself is gone for
                            // the app with whatever fades it.
                            let (faint, gone) = (|pose: Pose| pose.opacity < UNSEEN, !path.arrives() && rests.is_none());
                            let unseen = gone && (faint(path.pose(seen)) || (g.app == App::Same && !faint(path.rest())));
                            let ended = unseen || path.end() <= seen;
                            there &= ended;
                            // Put somewhere, or taken away with no way out, or with no time left for it.
                            put |= if g.leg.by == Mover::Presence { path.arrives() != rests.is_some() || (gone && !ended && g.app == App::Same) } else { !(ended && rests.is_some_and(|p| p.close(&path.rest()))) };
                            None
                        }
                    };
                }
                let turned = all.iter().any(|g| g.owed.is_some());
                if put || (there && !turned) {
                    let rests = resting(&now);
                    // The window has been without them all along, and still is.
                    if !put && self.patch.is_none() && now.iter().all(|(.., does)| *does == Does::Rests(None)) {
                        self.was(seen, Some(legs(&all)));
                        self.state = if may == Err(Home::OtherMotion) { State::Moves } else { State::Rest };
                        return Effects::one(Effect::Hide);
                    }
                    self.state = State::Landing { all, at: seen, moves: rests.is_none() || may == Err(Home::OtherMotion), rests };
                    return Effects::none();
                }
                let mut back = back.or(may.err().map(|why| (why, None))).or((turned && self.steered(seen)).then_some((Home::Steered, None)));
                // Those that are at rest for the app are about to be for the screen.
                if let Some((why, by)) = &mut back && resting(&now).is_none() {
                    self.why = Some(*why);
                    let by = *by.get_or_insert(seen + PATIENCE);
                    // The window has them where the screen should have them at `due`, and the screen where they
                    // are at `seen`. A frame up to two refreshes late has them no further back than they move in
                    // one, which looks like a frame that is missed. In an app whose every frame is later than
                    // that they jump, as anything does there that the window moves.
                    let same = all.iter().zip(&now).all(|(g, (.., does))| match does {
                        Does::Goes(now) => now.pose(due).close(&g.leg.path.pose(due)),
                        Does::Rests(rests) => rests.unwrap_or(g.leg.path.rest()).close(&g.leg.path.pose(seen)),
                    });
                    if (same && seen - due <= 2.0 * period) || seen >= by {
                        let why = *why;
                        self.state = State::Landing { all, at: seen, rests: None, moves: true };
                        return Effects::one(Effect::Stays(why));
                    }
                }
                self.state = if turned { State::Turning { all, back, at: seen } } else { State::Away { all, back } };
                Effects::none()
            }
            State::Lifting { .. } | State::Turning { .. } | State::Landing { .. } => unreachable!("given up before the frame"),
        }
    }

    fn presented(&mut self, ok: bool) -> Effects<Effect> {
        // A new patch waits for its own picture.
        if ok && self.patches() { self.lost = 0; }
        let redo = self.redo.take();
        let of = |legs: &Legs| legs.iter().map(|leg| (leg.id, leg.by)).collect();
        match std::mem::take(&mut self.state) {
            State::Lifting { legs, ready: true, new } if ok => {
                self.was(legs.iter().map(|leg| leg.path.start()).fold(f64::INFINITY, f64::min), None);
                self.why = None;
                self.patch = (!new).then(|| Patch { of: of(&legs), rests: None });
                self.state = State::Away { all: legs.iter().map(|leg| Going { leg: *leg, track: leg.path, owed: None, app: App::Same }).collect(), back: None };
                if new { Effects::one(Effect::Show(legs)) } else { Effects::two(Effect::Under, Effect::Show(legs)) }
            }
            State::Lifting { ready, .. } => { self.state = State::Moves; if ready { Effects::one(Effect::Whole) } else { Effects::none() } }
            State::Turning { mut all, back, at } if ok => {
                let from = legs(&all);
                for g in &mut all { if let Some(to) = g.owed.take() { g.leg.path = to; } }
                let to = legs(&all);
                self.was(at, Some(from.clone()));
                self.state = State::Away { all, back };
                Effects::one(Effect::Turn { from, to, at })
            }
            State::Turning { all, back, .. } => { self.state = State::Away { all, back }; Effects::none() }
            State::Landing { all, at, rests, moves } if ok => {
                let from = legs(&all);
                self.patch = Some(Patch { of: of(&from), rests });
                self.was(at, Some(from));
                self.state = if moves { State::Moves } else { State::Rest };
                Effects::one(Effect::Over(at - 0.5 * self.period))
            }
            State::Landing { all, .. } => { self.state = State::Away { all, back: None }; Effects::one(Effect::Whole) }
            state @ (State::Rest | State::Moves | State::Away { .. }) => {
                self.state = state;
                if !ok || redo.is_none() { return Effects::none(); }
                self.patch = redo;
                Effects::one(Effect::Over(self.seen - 0.5 * self.period))
            }
        }
    }
}

#[cfg(test)]
#[path = "away_tests.rs"]
mod tests;
