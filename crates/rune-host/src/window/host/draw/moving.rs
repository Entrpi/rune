//! A window's moving group in the hands of macOS ([`rune_present::away`], `RUNE_CA_MOTION=1`): what
//! the window tells the state machine about each frame, and what it does with the answers.

use std::sync::{Arc, atomic::{AtomicU8, Ordering}};

use rune_core::machine::Effects;
use rune_motion::{NodeId, Vec2, prop};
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
    /// What became of the pictures that have the group again ([`Fate`]).
    fate: Arc<AtomicU8>,
    /// The window's own picture isn't what it showed last.
    whole: bool,
    /// How often a group stayed home or came back, by [`Home`], and how often one went.
    stayed: [u32; 16],
    went: u32,
    log: bool,
}

/// The time on macOS's clock for what is on the screen.
fn media(at: Instant) -> f64 {
    let (now, media) = (crate::time::now(), media_now());
    media + at.saturating_duration_since(now).as_secs_f64() - now.saturating_duration_since(at).as_secs_f64()
}

/// Input is never older than this when it is handled: a window blocked for longer is as good as gone.
const OLDEST_INPUT: f64 = 60.0;

impl MovingGroup {
    #[doc(hidden)] pub fn new(flag: std::rc::Rc<std::cell::Cell<crate::window::shell_hooks::PresentFlag>>) -> Self {
        Self {
            away: Away::default(), layers: GroupLayers::new(flag), picture: None, content: 0, made_for: ((0, 0), 0.0), refresh: (0.0, 0.0), fate: Arc::default(), whole: false,
            stayed: [0; 16], went: 0, log: rune_core::env::var_os("RUNE_MOTION_LOG").is_some(),
        }
    }

    /// A group is away, or the frame under way changes that.
    #[doc(hidden)] pub fn busy(&self) -> bool { self.away.leg().is_some() || self.away.changes() || self.away.covers() || self.whole }

    /// The frame under way has to draw all of the window.
    #[doc(hidden)] pub fn needs_whole(&self) -> bool { self.whole || self.away.changes() }

    fn note(&self, what: std::fmt::Arguments<'_>) { if self.log { eprintln!("@{:.3} group: {what}", media_now() * 1e3); } }

    /// When what was on the screen at `at` got there: the refresh before it.
    fn refreshed(&self, at: f64) -> f64 {
        let (one, period) = self.refresh;
        if period > 0.0 { one + ((at - one) / period).floor() * period } else { at }
    }

    /// Before `frame` is presented: has the screen say when it shows it, if the group's layer waits for that.
    #[doc(hidden)] pub fn watch(&mut self, frame: &rune_gpu::SurfaceTexture) {
        if self.away.lands() { when_shown(frame, self.fate.clone()); }
    }

    /// Has the layer of a group that is home again go, once the screen has the window's picture of it.
    /// Returns whether that takes another picture, as the last one was dropped.
    #[doc(hidden)] pub fn settle(&mut self) -> bool {
        let fate = self.fate.swap(Fate::Open as u8, Ordering::AcqRel);
        if fate == Fate::Shown as u8 { let e = self.away.step(Event::Shown); self.act(e); }
        self.away.covers() && fate == Fate::Dropped as u8
    }

    /// Does what the state machine asks. Those that touch layers run in the transaction that is open, if one is.
    fn act(&mut self, effects: Effects<Effect>) {
        for e in effects {
            match e {
                Effect::Prepare(_) | Effect::Again => {}
                Effect::Show(leg) => { self.went += 1; self.layers.show(&leg.path); self.note(format_args!("away until {:.3}", leg.path.end() * 1e3)); }
                Effect::Turn { to, at, .. } => { self.layers.turn(&to.path, at); self.note(format_args!("turns at {:.3}, until {:.3}", at * 1e3, to.path.end() * 1e3)); }
                Effect::Until(at) => { self.layers.until(at); self.note(format_args!("the window has it, its layer goes at {:.3}", at * 1e3)); }
                Effect::Hide => { self.layers.hide(); self.note(format_args!("home, {:?}", self.away.why())); }
                Effect::Whole => self.whole = true,
            }
        }
    }

    /// The window shows nothing any more, or has lost what drew it.
    #[doc(hidden)] pub fn drop_all(&mut self) {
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
        g.settle();
        if g.away.leg().is_some() && (!offered || g.made_for != (size, scale)) { let e = g.away.step(Event::GiveBack(Home::Window)); g.act(e); }
        let rt = self.host.app.rt_mut();
        let step = crate::frame::clock::split(frame_time.saturating_duration_since(last).as_secs_f64(), rt.animating || compositing);
        let due = media(frame_time) + period;
        g.refresh = (due, period);
        let ahead = due - (rt.scene.store().now() + step.total());
        g.away.before_step(rt.scene.store_mut(), prop::OFFSET, ahead, due - step.dt);
        g.away.forget(due - OLDEST_INPUT);
        (rt.paint.leaving.offered, rt.paint.leaving.id) = (offered, g.away.leg().map(|leg| leg.id));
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

    /// After the step: what becomes of the group. Returns whether the drawable has to be acquired
    /// again, to be presented together with its layer.
    pub(super) fn plan_moving(&mut self) -> bool {
        if !moves_groups() { return false; }
        let frame_time = self.state.frame_time.unwrap_or_else(crate::time::now);
        let rt = self.host.app.rt();
        let Some(l) = self.host.win.as_mut() else { return false };
        let period = period(l);
        let g = &mut l.native.moving;
        let (due, now) = (media(frame_time) + period, media_now());
        // Work that ran past the refresh this frame was for is seen with a later one.
        let seen = due.max(now + period);
        let leg = g.away.leg();
        let found = moving(rt, leg.as_ref().map(|l| (l.id, &l.path)), due);
        g.picture = found.group.as_ref().and_then(|(_, p)| p.ok());
        let too_long = |id: NodeId| rt.scene.store().path(id, prop::OFFSET, 0.0).is_ok_and(|p| p.end() - rt.scene.store().now() > LONGEST);
        let most = 1.5 * f64::from(l.config.width) * f64::from(l.config.height);
        let group = found.group.map(|(id, p)| (id, match p {
            Err(why) => Err(why),
            Ok(p) if f64::from(p.crop[2] - p.crop[0]) * f64::from(p.crop[3] - p.crop[1]) > most => Err(Home::TooBig),
            Ok(p) if leg.is_some() && p.content != g.content => Err(Home::Changes),
            Ok(_) if too_long(id) => Err(Home::NotASpring),
            Ok(_) if !rt.paint.leaving.offered => Err(Home::Window),
            Ok(_) => Ok(()),
        }));
        // Without a scope of its own the window can't leave it out: then it is home with this frame.
        let scoped = |id: NodeId| rt.paint.spatial.rigid.scopes.iter().any(|rs| rs.by_offset && rs.node_id == id);
        let lost = leg.is_some_and(|leg| !scoped(leg.id));
        let motion = if lost { rune_present::away::Motion::Other(Home::Changes) } else { g.away.motion(rt.scene.store(), prop::OFFSET, group, found.others) };
        let why = g.away.why();
        let effects = g.away.step(Event::Frame { motion, due, seen, period });
        g.act(effects);
        if g.away.why() != why && let Some(why) = g.away.why() { g.stayed[why as usize] += 1; g.note(format_args!("stays home: {why:?}")); }
        if g.away.changes() { g.note(format_args!("changes hands or turns, due {:.3} seen {:.3}", due * 1e3, seen * 1e3)); }
        let Some(surface) = l.surface.as_ref() else { return false };
        g.layers.together(g.away.lifts(), &l.window, surface)
    }
}

fn period(l: &Win) -> f64 { l.native.pacing.as_ref().map_or(1.0 / 60.0, |p| p.hw_period().as_secs_f64()) }

/// Has `present` present the frame, and with it whatever changes about the group.
#[doc(hidden)] pub fn present_moving(l: &mut Win, present: impl FnOnce(&mut Win) -> bool) -> bool {
    if !l.native.moving.away.changes() { return present(l); }
    // One that comes home, or turns, has a layer on the screen all the while.
    let mut tx = l.native.moving.away.lifts().then(|| l.native.moving.layers.transaction());
    let shown = present(l);
    let g = &mut l.native.moving;
    let effects = g.away.step(Event::Presented(shown));
    g.act(effects);
    if let Some(tx) = &mut tx { tx.commit(); g.layers.apart(); }
    g.layers.drop_drawn();
    shown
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
            let place = Place { crop, clip: p.clip, scale };
            let ok = g.layers.draw(gpu, renderer, encoder, p.sid, place);
            let effects = g.away.step(Event::Ready(ok));
            g.act(effects);
            g.content = p.content;
            g.made_for = ((l.config.width, l.config.height), l.window.scale_factor() as f32);
        }
        let sid = g.away.left_out().and_then(|id| self.app.rt().paint.spatial.rigid.scopes.iter().find(|rs| rs.by_offset && rs.node_id == id).map(|rs| rs.sid));
        renderer.core.leave_out(sid);
        g.whole = false;
    }

    /// After presenting: the store goes along with a turn, and the window goes on making frames while
    /// a group is away.
    #[doc(hidden)] pub fn moving_after_present(&mut self) {
        if !moves_groups() { return; }
        let Some(l) = self.win.as_mut() else { return };
        let g = &mut l.native.moving;
        let rt = self.app.rt_mut();
        g.away.after_present(rt.scene.store_mut(), prop::OFFSET);
        rt.paint.leaving.id = g.away.leg().map(|leg| leg.id);
        // The layer of one that is home goes when the screen says so ([`Self::settle_moving`]).
        if g.away.leg().is_some() || g.whole { l.request_redraw(); }
    }

    /// Whenever the app wakes: see [`MovingGroup::settle`].
    #[doc(hidden)] pub fn settle_moving(&mut self) {
        if let Some(l) = self.win.as_mut().filter(|l| l.native.moving.away.covers()) && l.native.moving.settle() { l.request_redraw(); }
    }

    /// Input was made at `at`: puts the group where the screen had it then, for everything that looks
    /// up where things are. `None` when nobody knows any more where that was.
    #[doc(hidden)] pub fn put_group(&mut self, at: Option<Instant>) -> Option<Option<(GroupPlace, Vec2)>> {
        let Some(l) = self.win.as_ref().filter(|_| moves_groups()) else { return Some(None) };
        let Some(at) = at else { return Some(None) };
        match l.native.moving.away.seen(l.native.moving.refreshed(media(at))) {
            Seen::AsPainted => Some(None),
            Seen::At(id, place) => {
                let scale = self.app.rt().env.scale;
                Some(self.app.rt_mut().paint.spatial.put_group(id, place, scale).map(|was| (was, place)))
            }
            Seen::Unknown => { l.native.moving.note(format_args!("input too old to place")); None }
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
