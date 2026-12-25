//! A window's moving group in the hands of macOS ([`rune_present::away`], `RUNE_CA_MOTION=1`): what
//! the window tells the state machine about each frame, and what it does with the answers.

use std::sync::{Arc, atomic::{AtomicU8, Ordering}};

use rune_core::machine::Effects;
use rune_motion::{Mover, NodeId, Pose, Vec2};
use rune_present::away::{Away, Effect, Event, Home, Seen};
use rune_runtime::runtime::paint::spatial::{at_time::GroupPlace, rigid::moves_groups};
use rune_runtime::runtime::hooks::paint::moving;
use rune_runtime::runtime::paint::leaving::Picture;

use super::*;
use crate::frame::present_time::metal::{Fate, when_shown};
use crate::platform::macos::moving::{GroupLayers, LONGEST, Place, media_now};

/// One window's moving group: who shows it, its picture, and the layers macOS moves.
#[doc(hidden)] pub struct MovingGroup {
    away: Away,
    layers: GroupLayers,
    /// Its picture in the frame under way.
    picture: Option<Picture>,
    /// What it showed when it was drawn for its layer.
    content: u64,
    /// The window size and scale the layers were made for.
    made_for: ((u32, u32), f32),
    /// When a refresh of the screen is, and how long one takes.
    refresh: (f64, f64),
    /// What became of the pictures the patch waits for ([`Fate`]).
    fate: Arc<AtomicU8>,
    /// The window's own picture isn't what it showed last.
    whole: bool,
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

/// Input is never older than this when it is handled: a window blocked for longer is as good as gone.
const OLDEST_INPUT: f64 = 60.0;

impl MovingGroup {
    #[doc(hidden)] pub fn new() -> Self {
        Self {
            away: Away::default(), layers: GroupLayers::default(), picture: None, content: 0, made_for: ((0, 0), 0.0), refresh: (0.0, 0.0), fate: Arc::default(), whole: false,
            stayed: Vec::new(), went: 0, too_old: Default::default(), log: rune_core::env::var_os("RUNE_MOTION_LOG").is_some(),
        }
    }

    /// A group is away, or the frame under way changes that.
    #[doc(hidden)] pub fn busy(&self) -> bool { self.away.leg().is_some() || self.away.changes() || self.away.patched() || self.whole }

    /// Another frame is needed: the window goes on making them while a group is away, for that is how it
    /// learns where the app sends it, and one that was dropped has to be made again. Taking the patch
    /// away needs none.
    #[doc(hidden)] pub fn wants_frame(&self) -> bool { self.away.leg().is_some() || self.whole }

    /// The frame under way has to draw all of the window.
    #[doc(hidden)] pub fn needs_whole(&self) -> bool { self.whole || self.away.changes() }

    fn note(&self, what: std::fmt::Arguments<'_>) { if self.log { eprintln!("@{:.3} group: {what}", media_now() * 1e3); } }

    /// When what was on the screen at `at` got there: the refresh before it.
    fn refreshed(&self, at: f64) -> f64 {
        let (one, period) = self.refresh;
        if period > 0.0 { one + ((at - one) / period).floor() * period } else { at }
    }

    /// Before `frame` is presented: has the screen say when it shows it, if a patch waits for that. One
    /// that comes with a hand-over waits for that frame or a later one, whatever became of those before.
    #[doc(hidden)] pub fn watch(&mut self, frame: &rune_gpu::SurfaceTexture) {
        if self.away.hands_over() { self.fate = Arc::default(); }
        if self.away.patched() || self.away.patches() { when_shown(frame, self.fate.clone()); }
    }

    /// Takes the patch away, once the screen has the window's own picture. Returns whether that takes
    /// another picture, as the last one was dropped.
    #[doc(hidden)] pub fn settle(&mut self) -> bool {
        let fate = self.fate.swap(Fate::Open as u8, Ordering::AcqRel);
        if fate == Fate::Shown as u8 { let e = self.away.step(Event::Shown); self.act(e); }
        self.away.patched() && fate == Fate::Dropped as u8
    }

    /// Does what the state machine asks. Those that touch layers run in the transaction that is open, if one is.
    fn act(&mut self, effects: Effects<Effect>) {
        for e in effects {
            match e {
                Effect::Prepare(_) => {}
                Effect::Show(leg) => { self.went += 1; self.layers.show(&leg.path); self.note(format_args!("away until {:.3}", leg.path.end() * 1e3)); }
                Effect::Turn { to, at, .. } => { self.layers.turn(&to.path, at); self.note(format_args!("turns at {:.3}, until {:.3}", at * 1e3, to.path.end() * 1e3)); }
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

    /// The window shows nothing any more, or has lost what drew it.
    #[doc(hidden)] pub fn drop_all(&mut self) {
        if !moves_groups() { return; }
        // What is still on its way to the screen says nothing about what comes next.
        self.fate = Arc::default();
        let effects = self.away.step(Event::Drop);
        self.act(effects);
        self.layers.drop_all();
        self.picture = None;
    }
}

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
        if g.away.leg().is_some() && (!offered || g.made_for != (size, scale)) { let e = g.away.step(Event::GiveBack(Home::Window)); g.act(e); }
        let rt = self.host.app.rt_mut();
        let step = crate::frame::clock::split(frame_time.saturating_duration_since(last).as_secs_f64(), rt.animating || compositing);
        let due = media(frame_time) + period;
        g.refresh = (due, period);
        let ahead = due - (rt.scene.store().now() + step.total());
        g.away.before_step(&mut rt.scene, ahead, due - step.dt);
        g.away.forget(due - OLDEST_INPUT);
        (rt.paint.leaving.offered, rt.paint.leaving.id) = (offered, g.away.leg().map(|leg| (leg.id, leg.by)));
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

    /// After the step: what becomes of the group.
    pub(super) fn plan_moving(&mut self) {
        if !moves_groups() { return; }
        let frame_time = self.state.frame_time.unwrap_or_else(crate::time::now);
        let rt = self.host.app.rt_mut();
        let Some(l) = self.host.win.as_mut() else { return };
        let period = period(l);
        let g = &mut l.native.moving;
        let (due, now) = (media(frame_time) + period, media_now());
        // Work that ran past the refresh this frame was for is seen with a later one.
        let seen = due.max(now + period);
        let leg = g.away.leg();
        let found = moving(rt, leg.as_ref().map(|l| (l.id, l.by, &l.path)), due);
        g.picture = found.group.as_ref().and_then(|(_, _, p)| p.ok());
        let too_long = |id: NodeId, by: Mover| rt.scene.path(id, by, 0.0).is_ok_and(|p| p.end() - rt.scene.store().now() > LONGEST);
        let most = 1.5 * f64::from(l.config.width) * f64::from(l.config.height);
        let group = found.group.map(|(id, by, p)| (id, by, match p {
            Err(why) => Err(why),
            Ok(p) if f64::from(p.crop[2] - p.crop[0]) * f64::from(p.crop[3] - p.crop[1]) > most => Err(Home::TooBig),
            Ok(p) if leg.is_some() && p.content != g.content => Err(Home::Changes),
            Ok(_) if too_long(id, by) => Err(Home::NotASpring),
            Ok(_) if !rt.paint.leaving.offered => Err(Home::Window),
            Ok(_) => Ok(()),
        }));
        // Without a scope of its own the window can't leave it out: then it is home with this frame.
        let scoped = |id: NodeId| rt.paint.spatial.rigid.scopes.iter().any(|rs| rs.by_offset && rs.node_id == id);
        // One that the app has gone already isn't in the window's picture anyway.
        let lost = leg.is_some_and(|leg| !scoped(leg.id) && rt.scene.contains(leg.id));
        let motion = if lost { rune_present::away::Motion::Other(Home::Changes) } else { g.away.motion(&rt.scene, group, found.others) };
        let effects = g.away.step(Event::Frame { motion, due, seen, period });
        g.act(effects);
        // Painted as if it were there, for a layer to show it on its way. The window does so itself with
        // this frame, so it is painted once more, as it is.
        if let Some(id) = rt.paint.leaving.finished && g.away.left_out_with(id).is_none() && !rt.scene.pose(id, Mover::Presence).unwrap_or(Pose::REST).close(&Pose::REST) {
            (rt.paint.leaving.offered, rt.paint.leaving.id) = (false, None);
            rune_runtime::runtime::hooks::paint::build(rt);
        }
        if g.away.changes() { g.note(format_args!("changes hands or turns, due {:.3} seen {:.3}", due * 1e3, seen * 1e3)); }
        if g.away.patches() && let Some(surface) = l.surface.as_ref() { g.layers.find(&l.window, surface); }
    }
}

fn period(l: &Win) -> f64 { l.native.pacing.as_ref().map_or(1.0 / 60.0, |p| p.hw_period().as_secs_f64()) }

/// Has `present` present the frame, and with it whatever changes about the group. `present` runs what it
/// is given before the screen can have the frame, which isn't to be seen before the time that returns,
/// and says whether it did, or whether the frame was handed over if it was given nothing.
#[doc(hidden)] pub fn present_moving(g: &mut MovingGroup, present: impl FnOnce(Option<&mut dyn FnMut() -> Option<f64>>) -> bool) {
    if !g.away.changes() { present(None); return; }
    let shown = if g.away.patches() {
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
    g.layers.drop_drawn();
}

/// After the frame has been drawn for the window: draws it for the patch too, if it comes with one.
#[doc(hidden)] pub fn encode_patch(l: &Win, renderer: &crate::render::Renderer, encoder: &mut rune_gpu::CommandEncoder, rt: &crate::runtime::RuntimeCore, size: (u32, u32)) {
    if l.native.moving.away.patches() { l.native.moving.layers.draw_patch(renderer, encoder, rt.clear_color_for([size.0 as f32, size.1 as f32])); }
}

impl Host {
    /// While the frame is encoded, before the window's own picture: draws a group that goes, and has
    /// the window leave out one that is away.
    #[doc(hidden)] pub fn encode_moving(&mut self, encoder: &mut rune_gpu::CommandEncoder) {
        if !moves_groups() { return; }
        let scale = self.app.rt().env.scale;
        let (Some(l), Some((gpu, renderer))) = (self.win.as_mut(), self.gpu.as_mut()) else { return };
        let g = &mut l.native.moving;
        if g.away.changes() && g.away.leg().is_none() && let Some(p) = g.picture {
            // A clear pixel around it, for a soft edge between pixels.
            let crop = [p.crop[0] - 1, p.crop[1] - 1, p.crop[2] + 1, p.crop[3] + 1];
            let place = Place { crop, clip: p.clip, scale, anchor: p.anchor };
            let ok = g.layers.draw(gpu, renderer, encoder, p.sid, place) && g.layers.make_patch(gpu, renderer, (l.config.width, l.config.height), f64::from(scale));
            let effects = g.away.step(Event::Ready(ok));
            g.act(effects);
            if !ok { g.layers.drop_drawn(); }
            g.content = p.content;
            g.made_for = ((l.config.width, l.config.height), l.window.scale_factor() as f32);
        } else if g.away.patches() {
            // Without one the group is gone for a refresh, or there twice.
            if !g.layers.make_patch(gpu, renderer, (l.config.width, l.config.height), f64::from(scale)) { g.note(format_args!("no patch")); }
        }
        let sid = g.away.left_out().and_then(|id| self.app.rt().paint.spatial.rigid.scopes.iter().find(|rs| rs.by_offset && rs.node_id == id).map(|rs| rs.sid));
        renderer.core.leave_out(sid);
        g.whole = false;
    }

    /// After presenting: the store goes along with a turn.
    #[doc(hidden)] pub fn moving_after_present(&mut self) {
        if !moves_groups() { return; }
        let Some(l) = self.win.as_mut() else { return };
        let g = &mut l.native.moving;
        let rt = self.app.rt_mut();
        g.away.after_present(&mut rt.scene);
        rt.paint.leaving.id = g.away.leg().map(|leg| (leg.id, leg.by));
    }

    /// Whenever the app wakes: see [`MovingGroup::settle`].
    #[doc(hidden)] pub fn settle_moving(&mut self) {
        if let Some(l) = self.win.as_mut().filter(|l| l.native.moving.away.patched()) && l.native.moving.settle() { l.request_redraw(); }
    }

    /// Input was made at `at`: puts the group where the screen had it then, for everything that looks
    /// up where things are. `None` when nobody knows any more where that was.
    #[doc(hidden)] pub fn put_group(&mut self, at: Option<Instant>) -> Option<Option<(GroupPlace, Vec2)>> {
        let Some(l) = self.win.as_ref().filter(|_| moves_groups()) else { return Some(None) };
        let Some(at) = at else { return Some(None) };
        match l.native.moving.away.seen(l.native.moving.refreshed(media(at))) {
            Seen::AsPainted => Some(None),
            Seen::At(id, by, pose) => {
                let rt = self.app.rt();
                let scale = rt.env.scale;
                // Its size isn't looked at yet: at most a few points at its edges, as it comes in.
                let own = if by == Mover::Presence { rt.scene.pose(id, Mover::Offset).map_or(Vec2::ZERO, |p| p.offset) } else { Vec2::ZERO };
                let place = Vec2::new(own.x + pose.offset.x, own.y + pose.offset.y);
                Some(self.app.rt_mut().paint.spatial.put_group(id, place, scale).map(|was| (was, place)))
            }
            Seen::Unknown => { let g = &l.native.moving; g.too_old.set(g.too_old.get() + 1); g.note(format_args!("input too old to place")); None }
        }
    }

    /// Undoes [`Self::put_group`].
    #[doc(hidden)] pub fn put_group_back(&mut self, was: Option<(GroupPlace, Vec2)>) {
        let Some((was, put)) = was else { return };
        let rt = self.app.rt_mut();
        let scale = rt.env.scale;
        rt.paint.spatial.put_back(was, put, scale);
    }
}
