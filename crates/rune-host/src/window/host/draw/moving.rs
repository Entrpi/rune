//! A window's moving groups in the hands of macOS ([`rune_present::away`], `RUNE_CA_MOTION=1`): what
//! the window tells the state machine about each frame, and what it does with the answers.

use std::sync::{Arc, atomic::{AtomicU8, Ordering}};

use rune_core::machine::Effects;
use rune_motion::{Mover, NodeId, Pose, Vec2};
use rune_present::away::{Away, Effect, Event, Home, Leg, Motion, Seen};
use rune_runtime::runtime::paint::spatial::{at_time::GroupPlace, rigid::moves_groups};
use rune_runtime::runtime::hooks::paint::moving;
use rune_runtime::runtime::paint::leaving::{Picture, Shows};

use super::*;
use crate::frame::present_time::metal::{Fate, when_shown};
use crate::platform::macos::moving::{GroupLayers, LONGEST, Place, media_now};

/// One window's moving groups: who shows them, their pictures, and the layers macOS moves.
#[doc(hidden)] pub struct MovingGroup {
    away: Away,
    layers: GroupLayers,
    /// What each shows in the frame under way, in the order they are painted.
    pictures: Vec<(NodeId, Shows)>,
    /// What each showed when it was drawn for its layer.
    drawn: Vec<(NodeId, Shows)>,
    /// The window size and scale the layers were made for.
    made_for: ((u32, u32), f32),
    /// When a refresh of the screen is, and how long one takes.
    refresh: (f64, f64),
    /// What became of the pictures the patch waits for ([`Fate`]).
    fate: Arc<AtomicU8>,
    /// The window's own picture isn't what it showed last.
    whole: bool,
    /// The frame under way was stepped after [`WindowFrame::moving_before_step`], and whether something
    /// could go with it.
    prepared: Option<bool>,
    /// What becomes of the groups is decided already for the frame under way, before it is known whether
    /// it is drawn at all.
    planned: bool,
    /// The frame under way has been painted for groups to go that can't after all: some are in it as if
    /// they were there already. Nobody may see it.
    spoiled: bool,
    /// How many movements stayed with the window or came back to it before their end, by [`Home`], how many
    /// went, and how much input was too old to place. Told at the end with `RUNE_MOTION_LOG`.
    stayed: Vec<(Home, u32)>,
    went: u32,
    too_old: std::cell::Cell<u32>,
    log: bool,
}

impl Drop for MovingGroup {
    fn drop(&mut self) {
        if self.went > 0 || !self.stayed.is_empty() { self.note(format_args!("{} movements went, {:?} stayed or came back, {} inputs too old", self.went, self.stayed, self.too_old.get())); }
    }
}

/// The time on macOS's clock for what is on the screen.
fn media(at: Instant) -> f64 {
    let (now, media) = (crate::time::now(), media_now());
    media + at.saturating_duration_since(now).as_secs_f64() - now.saturating_duration_since(at).as_secs_f64()
}

/// The most that the groups may cover together, in windows: each pixel of it is four bytes. A hand-over
/// takes one more window for a few refreshes, for the patch.
const MOST_COVERED: f64 = 1.5;
/// So many pixels of what has one colour are enough, each way.
const PLAIN: i32 = 4;
/// How long after the step the layers of a frame are handed over, or so: a movement is that much further
/// on when it is first seen if it takes longer.
const WORK: f64 = 0.003;
/// For so long the screen's refreshes are where they were, in seconds.
const REFRESHES_KNOWN: f64 = 1.0;
/// Input is never older than this when it is handled: a window blocked for longer is as good as gone.
const OLDEST_INPUT: f64 = 60.0;

impl MovingGroup {
    #[doc(hidden)] pub fn new() -> Self {
        Self {
            away: Away::default(), layers: GroupLayers::default(), pictures: Vec::new(), drawn: Vec::new(), made_for: ((0, 0), 0.0), refresh: (0.0, 0.0), fate: Arc::default(), whole: false, prepared: None, planned: false, spoiled: false,
            stayed: Vec::new(), went: 0, too_old: Default::default(), log: rune_core::env::var_os("RUNE_MOTION_LOG").is_some(),
        }
    }

    /// The frame under way has to be drawn, whatever the window itself shows: it changes something about
    /// the groups, or one before it got lost. And while a patch lies over the window with nothing moving
    /// on it: macOS shows the frame under it, and says so, only when another one comes.
    #[doc(hidden)] pub fn needs_frame(&self) -> bool { self.whole || self.away.changes() || (self.away.patched() && !self.away.is_away()) }

    /// The window goes on stepping while groups are away, for that is how it learns where the app sends
    /// them, and when they are there.
    #[doc(hidden)] pub fn keeps_going(&self) -> bool { self.away.leaves_out() }

    /// The frame under way has to draw all of the window.
    #[doc(hidden)] pub fn needs_whole(&self) -> bool { self.whole || self.away.changes() }

    fn note(&self, what: std::fmt::Arguments<'_>) { if self.log { eprintln!("@{:.3} group: {what}", media_now() * 1e3); } }

    /// When what was on the screen at `at` got there: the refresh before it.
    fn refreshed(&self, at: f64) -> f64 {
        let (one, period) = self.refresh;
        if period > 0.0 { one + ((at - one) / period).floor() * period } else { at }
    }

    /// Before `frame` is presented: has the screen say when it shows it, if a patch waits for that, or
    /// whether it does, if it is the last one for a while. One that comes with a hand-over waits for that
    /// frame or a later one, whatever became of those before.
    #[doc(hidden)] pub fn watch(&mut self, frame: &rune_gpu::SurfaceTexture) {
        if self.away.hands_over() { self.fate = Arc::default(); }
        if self.away.patched() || self.away.patches() || self.away.hands_over() { when_shown(frame, self.fate.clone()); }
    }

    /// Takes the patch away, once the screen has the window's own picture, or can't say whether it has.
    /// Returns whether that takes another picture, as the last one was dropped.
    #[doc(hidden)] pub fn settle(&mut self) -> bool {
        let fate = self.fate.swap(Fate::Open as u8, Ordering::AcqRel);
        if fate != Fate::Open as u8 { self.note(format_args!("the window's picture {}", if fate == Fate::Shown as u8 { "is there" } else { "got lost" })); }
        if fate == Fate::Open as u8 { return false; }
        let effects = self.away.step(if fate == Fate::Shown as u8 { Event::Shown } else { Event::Lost });
        let again = effects.clone().into_iter().any(|e| e == Effect::Whole);
        self.act(effects);
        again
    }

    /// Does what the state machine asks. Those that touch layers run in the transaction that is open, if one is.
    fn act(&mut self, effects: Effects<Effect>) {
        for e in effects {
            match e {
                Effect::Prepare(_) => {}
                Effect::Show(legs) => {
                    self.went += 1;
                    self.layers.show(&legs);
                    self.note(format_args!("{} away until {:.3}", legs.len(), end(&legs) * 1e3));
                }
                Effect::Turn { from, to, at } => {
                    let turned: Vec<Leg> = to.iter().zip(from.iter()).filter(|(to, from)| to != from).map(|(to, _)| *to).collect();
                    self.layers.turn(&turned, at);
                    self.note(format_args!("{} of {} turn at {:.3}, until {:.3}", turned.len(), to.len(), at * 1e3, end(&to) * 1e3));
                }
                Effect::Hide => { self.layers.hide(); self.note(format_args!("home, {:?}", self.away.why())); }
                Effect::Stays(why) => {
                    match self.stayed.iter_mut().find(|(w, _)| *w == why) { Some((_, n)) => *n += 1, None => self.stayed.push((why, 1)) }
                    self.note(format_args!("stays home: {why:?}"));
                }
                Effect::Under => self.layers.cover(None),
                Effect::Over(at) => self.layers.cover(Some(at)),
                Effect::Bare => self.layers.bare(),
                Effect::Whole => self.whole = true,
            }
        }
    }

    /// Tells the painter which are away: with the frame that brings them home none is.
    fn tell(&self, rt: &mut crate::runtime::RuntimeCore) {
        rt.paint.leaving.away.clear();
        if self.away.leaves_out() { rt.paint.leaving.away.extend(self.away.legs().map(|leg| (leg.id, leg.by))); }
    }

    /// The window shows nothing any more, or has lost what drew it.
    #[doc(hidden)] pub fn drop_all(&mut self) {
        if !moves_groups() { return; }
        // What is still on its way to the screen says nothing about what comes next.
        self.fate = Arc::default();
        let effects = self.away.step(Event::Drop);
        self.act(effects);
        self.layers.drop_all();
        self.pictures.clear();
    }

    /// Whether what a group shows is what it did when it was drawn for its layer.
    fn as_drawn(&self, id: NodeId, shows: &Shows) -> bool {
        let was = self.drawn.iter().find(|(other, _)| *other == id).map(|(_, was)| was);
        match (was, shows) {
            (_, Shows::Nothing) => true,
            (Some(Shows::Picture(was)), Shows::Picture(now)) => (was.content, was.veil) == (now.content, now.veil),
            (was, now) => was == Some(now),
        }
    }
}

/// When the last of them is there.
fn end(legs: &[Leg]) -> f64 { legs.iter().map(|leg| leg.path.end()).fold(f64::NEG_INFINITY, f64::max) }

impl WindowFrame<'_> {
    /// Before the runtime steps: whether a group could go with this frame, and the store set to where
    /// the screen will have one that is away.
    pub(super) fn moving_before_step(&mut self, frame_time: Instant) {
        if !moves_groups() { return; }
        let offered = self.offers_group();
        let last = self.host.clock.last();
        let compositing = self.host.app.compositor_animating();
        let Some(l) = self.host.win.as_mut() else { return };
        let (period, size, scale) = (period(l), (l.config.width, l.config.height), l.window.scale_factor() as f32);
        let g = &mut l.native.moving;
        // Of a frame that was given up.
        g.layers.drop_drawn();
        g.settle();
        if g.away.is_away() && (!offered || g.made_for != (size, scale)) { let e = g.away.step(Event::GiveBack(Home::Window)); g.act(e); }
        let rt = self.host.app.rt_mut();
        let step = crate::frame::clock::split(frame_time.saturating_duration_since(last).as_secs_f64(), rt.animating || compositing);
        let due = media(frame_time) + period;
        // An app that wakes by itself says nothing about when the screen refreshes.
        if self.state.target.is_some() || due - g.refresh.0 > REFRESHES_KNOWN { g.refresh = (due, period); }
        let ahead = due - (rt.scene.store().now() + step.total());
        g.away.before_step(&mut rt.scene, ahead, due - step.dt);
        g.away.forget(due - OLDEST_INPUT);
        (g.prepared, g.planned) = (Some(offered), false);
        // What starts while something moves stays with the window anyway.
        rt.paint.leaving.offered = offered && g.away.at_rest();
        g.tell(rt);
    }

    /// Whether this is an ordinary frame of a window that shows, drawn straight into its drawable.
    fn offers_group(&self) -> bool {
        let rt = self.host.app.rt();
        let tracing = self.host.is_tracing();
        let Some(l) = self.host.win.as_ref() else { return false };
        !self.state.live_resize && self.host.life.shown() && self.host.life.uncovered() && l.surface_ok
            && Self::wants_native_dot_cycles(self.state.hidden, rt, tracing) && !self.host.app.has_compositor() && !self.host.virtual_clock_enabled()
            && l.alpha.is_none() && !l.has_offscreen_pass() && self.state.corners <= 0.0 && rt.srgb_blend() && rt.time_scale == 1.0
            && matches!(l.config.format, rune_gpu::TextureFormat::Bgra8Unorm | rune_gpu::TextureFormat::Bgra8UnormSrgb)
    }

    /// After a step of which it isn't known yet whether it is drawn: what becomes of groups that are away.
    /// If nothing does, and the window shows what it did, nobody has to draw. Returns whether they go on.
    pub(super) fn plan_away(&mut self) -> bool {
        if !self.host.win.as_ref().is_some_and(|l| l.native.moving.away.is_away()) { return false; }
        self.plan_moving();
        let rt = self.host.app.rt_mut();
        let Some(l) = self.host.win.as_mut() else { return false };
        let g = &mut l.native.moving;
        g.planned = true;
        g.tell(rt);
        g.keeps_going()
    }

    /// After the step: what becomes of the groups.
    pub(super) fn plan_moving(&mut self) {
        if !moves_groups() || self.host.win.as_mut().is_some_and(|l| std::mem::take(&mut l.native.moving.planned)) { return; }
        let frame_time = self.state.frame_time.unwrap_or_else(crate::time::now);
        let rt = self.host.app.rt_mut();
        let Some(l) = self.host.win.as_mut() else { return };
        let period = period(l);
        let g = &mut l.native.moving;
        let (due, now) = (media(frame_time) + period, media_now());
        // Without that the store's clock says nothing about the screen's.
        let offered = g.prepared.take().unwrap_or(false);
        // Work that ran past the refresh this frame was for is seen with a later one.
        let seen = due.max(now + period);
        // Its layers are handed over once the GPU has drawn them, and seen with the next refresh.
        let soon = now + WORK;
        let away: Vec<_> = g.away.legs().map(|leg| (leg.id, leg.by, leg.path)).collect();
        let found = moving(rt, &away, due);
        g.pictures = found.groups.iter().filter_map(|(id, _, shows)| shows.ok().map(|shows| (*id, shows))).collect();
        let too_long = |id: NodeId, by: Mover| rt.scene.path(id, by, 0.0).is_ok_and(|p| p.end() - rt.scene.store().now() > LONGEST);
        let area = |p: &Picture| if p.plain.is_some() { 0.0 } else { f64::from(p.crop[2] - p.crop[0]) * f64::from(p.crop[3] - p.crop[1]) };
        let covers: f64 = g.pictures.iter().map(|(_, shows)| if let Shows::Picture(p) = shows { area(p) } else { 0.0 }).sum();
        let may = found.groups.iter().try_for_each(|(id, by, shows)| match shows {
            Err(why) => Err(*why),
            Ok(shows) if !away.is_empty() && !g.as_drawn(*id, shows) => Err(Home::Changes),
            Ok(_) if too_long(*id, *by) => Err(Home::NotASpring),
            Ok(_) => Ok(()),
        }).and(if covers > MOST_COVERED * f64::from(l.config.width) * f64::from(l.config.height) { Err(Home::TooBig) } else if !offered { Err(Home::Window) } else { Ok(()) });
        // Without a scope of its own the window can't leave one out: then all are home with this frame. One
        // that shows nothing isn't in the window's picture anyway.
        let scoped = |id: NodeId| rt.paint.spatial.rigid.scopes.iter().any(|rs| rs.by_offset && rs.node_id == id);
        let there = |id: NodeId| g.pictures.iter().any(|(other, shows)| *other == id && !matches!(shows, Shows::Picture(_)));
        let lost = away.iter().any(|(id, ..)| !scoped(*id) && !there(*id));
        let motion = if lost { Motion::Other(Home::Changes) } else { g.away.motion(&rt.scene, found.groups.iter().map(|(id, by, _)| (*id, *by)), may, found.others) };
        let effects = g.away.step(Event::Frame { motion, due, seen, soon, period });
        g.act(effects);
        // Painted as if they were there, for layers to show them on their way. The window does so itself
        // with this frame, so it is painted once more, as it is.
        if !g.away.may_leave_out() && rt.paint.leaving.finished.iter().any(|id| rt.scene.pose(*id, Mover::Presence).is_none_or(|p| !p.close(&Pose::REST))) {
            let leaving = &mut rt.paint.leaving;
            leaving.away.clear();
            if away.is_empty() { leaving.unfit.append(&mut leaving.finished); }
            rune_runtime::runtime::hooks::paint::build(rt);
        }
        if g.away.changes() { g.note(format_args!("changes hands or turns, due {:.3} seen {:.3}", due * 1e3, seen * 1e3)); }
        if (g.away.patches() || g.away.hands_over()) && let Some(surface) = l.surface.as_ref() { g.layers.find(&l.window, surface); }
    }
}

fn period(l: &Win) -> f64 { l.native.pacing.as_ref().map_or(1.0 / 60.0, |p| p.hw_period().as_secs_f64()) }

/// Has `present` present the frame, and with it whatever changes about the group. `present` runs what it
/// is given before the screen can have the frame, which isn't to be seen before the time that returns,
/// and says whether it did, or whether the frame was handed over if it was given nothing.
#[doc(hidden)] pub fn present_moving(g: &mut MovingGroup, present: impl FnOnce(Option<&mut dyn FnMut() -> Option<f64>>) -> bool) {
    // The next one has them on their way, as ever.
    if std::mem::take(&mut g.spoiled) { g.whole = true; g.note(format_args!("a frame that nobody may see")); return; }
    if !g.away.changes() { let shown = present(None); g.away.pictured(shown); g.whole |= !shown && g.away.is_away(); return; }
    let shown = if g.away.patches() || g.away.hands_over() {
        // The layers mustn't be seen later than the frame, and it not before the patch that covers them.
        present(Some(&mut || {
            let mut tx = GroupLayers::transaction();
            let effects = g.away.step(Event::Presented(true));
            let from = effects.clone().into_iter().find_map(|e| if let Effect::Over(at) = e { Some(at) } else { None });
            g.act(effects);
            tx.commit();
            // Now, and not when the app next waits: what it does before that may take long.
            crate::platform::macos::flush_present_transaction();
            from
        }))
    } else {
        let shown = present(None);
        if shown { let effects = g.away.step(Event::Presented(true)); g.act(effects); }
        shown
    };
    if !shown { let effects = g.away.step(Event::Presented(false)); g.act(effects); }
    g.away.pictured(shown);
    g.layers.drop_drawn();
}

/// After the frame has been drawn for the window: draws it for the patch too, if it comes with one.
#[doc(hidden)] pub fn encode_patch(l: &Win, renderer: &crate::render::Renderer, encoder: &mut rune_gpu::CommandEncoder, rt: &crate::runtime::RuntimeCore, size: (u32, u32)) {
    if l.native.moving.away.patches() { l.native.moving.layers.draw_patch(renderer, encoder, rt.clear_color_for([size.0 as f32, size.1 as f32])); }
}

impl Host {
    /// While the frame is encoded, before the window's own picture: draws groups that go, and has the
    /// window leave out those that are away.
    #[doc(hidden)] pub fn encode_moving(&mut self, encoder: &mut rune_gpu::CommandEncoder) {
        if !moves_groups() { return; }
        let scale = self.app.rt().env.scale;
        let (Some(l), Some((gpu, renderer))) = (self.win.as_mut(), self.gpu.as_mut()) else { return };
        let g = &mut l.native.moving;
        if g.away.hands_over() && !g.away.is_away() {
            let ok = g.pictures.iter().all(|(id, shows)| {
                let Shows::Picture(p) = shows else { return true };
                let (crop, shown) = if let Some(area) = p.plain {
                    // Any bit of it is as good as all.
                    ([area[0], area[1], area[0] + PLAIN, area[1] + PLAIN], area)
                } else {
                    // A clear pixel around it, for a soft edge between pixels.
                    let crop = [p.crop[0] - 1, p.crop[1] - 1, p.crop[2] + 1, p.crop[3] + 1];
                    (crop, crop)
                };
                g.layers.draw(gpu, renderer, encoder, (*id, p.veil), p.sid, crop, Place { shown, clip: p.clip, scale, anchor: p.anchor })
            }) && (!g.away.patches() || g.layers.make_patch(gpu, renderer, (l.config.width, l.config.height), f64::from(scale)));
            let effects = g.away.step(Event::Ready(ok));
            g.act(effects);
            if !ok {
                g.layers.drop_drawn();
                let leaving = &mut self.app.rt_mut().paint.leaving;
                g.spoiled = !leaving.finished.is_empty();
                for (id, _) in &g.pictures { leaving.refuse(*id); }
            }
            g.drawn.clone_from(&g.pictures);
            g.made_for = ((l.config.width, l.config.height), l.window.scale_factor() as f32);
        } else if g.away.patches() {
            // Without one the groups are gone for a refresh, or there twice.
            if !g.layers.make_patch(gpu, renderer, (l.config.width, l.config.height), f64::from(scale)) { g.note(format_args!("no patch")); }
        }
        // By the scopes they have now: the window may have been painted again since they were asked about.
        let scopes = &self.app.rt().paint.spatial.rigid.scopes;
        renderer.core.leave_out(g.pictures.iter().filter(|_| g.away.leaves_out()).filter_map(|(id, _)| scopes.iter().find(|rs| rs.by_offset && rs.node_id == *id).map(|rs| rs.sid)));
        g.whole = false;
    }

    /// After presenting: the store goes along with a turn.
    #[doc(hidden)] pub fn moving_after_present(&mut self) {
        if !moves_groups() { return; }
        let Some(l) = self.win.as_mut() else { return };
        let g = &mut l.native.moving;
        let rt = self.app.rt_mut();
        g.away.after_present(&mut rt.scene);
        g.tell(rt);
    }

    /// Whenever the app wakes: see [`MovingGroup::settle`].
    #[doc(hidden)] pub fn settle_moving(&mut self) {
        if let Some(l) = self.win.as_mut().filter(|l| l.native.moving.away.patched() || l.native.moving.away.is_away()) && l.native.moving.settle() { l.request_redraw(); }
    }

    /// Input was made at `at`: puts the groups where the screen had them then, for everything that looks
    /// up where things are. `None` when nobody knows any more where that was.
    #[doc(hidden)] pub fn put_groups(&mut self, at: Option<Instant>) -> Option<Vec<(GroupPlace, Vec2)>> {
        let Some(l) = self.win.as_ref().filter(|_| moves_groups()) else { return Some(Vec::new()) };
        let Some(at) = at else { return Some(Vec::new()) };
        match l.native.moving.away.seen(l.native.moving.refreshed(media(at))) {
            Seen::AsPainted => Some(Vec::new()),
            Seen::At(all) => {
                let rt = self.app.rt_mut();
                let scale = rt.env.scale;
                Some(all.into_iter().filter_map(|(id, by, pose)| {
                    // Its size isn't looked at yet: at most a few points at its edges, as it comes in.
                    let own = if by == Mover::Presence { rt.scene.pose(id, Mover::Offset).map_or(Vec2::ZERO, |p| p.offset) } else { Vec2::ZERO };
                    let place = Vec2::new(own.x + pose.offset.x, own.y + pose.offset.y);
                    rt.paint.spatial.put_group(id, place, scale).map(|was| (was, place))
                }).collect())
            }
            Seen::Unknown => { let g = &l.native.moving; g.too_old.set(g.too_old.get() + 1); g.note(format_args!("input too old to place")); None }
        }
    }

    /// Undoes [`Self::put_groups`].
    #[doc(hidden)] pub fn put_groups_back(&mut self, was: Vec<(GroupPlace, Vec2)>) {
        let rt = self.app.rt_mut();
        let scale = rt.env.scale;
        for (was, put) in was { rt.paint.spatial.put_back(was, put, scale); }
    }
}
