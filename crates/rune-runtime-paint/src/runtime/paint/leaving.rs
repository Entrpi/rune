//! Which groups in the frame just painted the system may move ([`rune_present::away`]), and what the
//! picture of each is.

#![forbid(unsafe_code)]

use rune_motion::{Mover, NodeId, Path, Pose, PropId, Vec2, prop};
use rune_present::away::Home;
use rune_runtime::runtime::motion::props as rp;
use rune_runtime::runtime::paint::damage_emit::{EMPTY_LOCAL_BOUNDS, UNBOUNDED_LOCAL_BOUNDS};
use rune_runtime::runtime::paint::leaving::{Moving, Picture, Shows};
use rune_runtime::runtime::paint::state::Taken;
use rune_runtime::runtime::{AnimSource, RuntimeCore};

use super::helpers::{PaintHelpersCoreExt, SameBandSubtree};
use super::keep::cycle::dot_cycle::instance_overlaps_rect;
use crate::render::{Kind, MAX_SPATIAL_NODES};

/// Motion that changes how something looks where it is, so it doesn't have to keep step with a group
/// that moves: while the app is busy it holds, as it does without one.
fn stays_put(p: PropId) -> bool {
    [
        prop::FILL.id, prop::OPACITY.id, prop::PRESENCE_OPACITY.id, rp::P_FILL.id, rp::P_BORDER.id, rp::P_TEXT.id, rp::P_HOVER_C.id,
        rp::P_PRESS_C.id, rp::P_HOVER.id, rp::P_PRESS.id, rp::P_OUTLINE.id, rp::P_BORDER_BOTTOM.id, rp::P_PRESS_SCALE.id, rp::P_PRESS_SCALE_Y.id,
        rp::P_HOVER_SCALE.id, rp::P_GROUP_REST.id, rp::P_GROUP_LIT.id, rp::P_BRIGHTNESS.id,
    ]
    .contains(&p)
}

/// As many go at once. Each is a surface of its own.
const MOST: usize = 6;

/// The groups that could be shown by themselves while they move as wholes, and whether anything else
/// moves that belongs with them, or might. With some `away` it is about those.
fn movers(rt: &RuntimeCore, away: &[(NodeId, Mover)]) -> (Vec<(NodeId, Mover)>, bool) {
    // These hold still too, and nothing placed by a group depends on them.
    const HOLD: u16 = AnimSource::TRACKS | AnimSource::LOOP | AnimSource::CARET_PULSE | AnimSource::ICON_ANIM | AnimSource::LIVE | AnimSource::TEXT_FILL;
    let mut others = rt.motion.anim_sources() & !HOLD != 0;
    let mut groups = away.to_vec();
    for (node, p) in rt.scene.store().active() {
        let by = if p == prop::OFFSET.id { Mover::Offset } else if p == prop::PRESENCE.id || p == prop::PRESENCE_OPACITY.id { Mover::Presence } else { others |= !stays_put(p); continue };
        if groups.contains(&(node, by)) || rt.scene.path(node, by, 0.0) == Err(rune_motion::NoPath::Still) { continue; }
        // What only fades stays where it is. If it doesn't start with the others it holds while the app is
        // busy, as it does without any.
        if (!away.is_empty() || !starts(rt, node, by)) && by == Mover::Presence && rt.scene.path(node, by, 0.0).is_ok_and(|p| p.only_fades()) { continue; }
        if !away.is_empty() { others = true; continue; }
        // One that moves in two ways is no group.
        others |= groups.len() == MOST || groups.iter().any(|(id, _)| *id == node);
        groups.push((node, by));
    }
    (groups, others)
}

/// Whether `by` starts to move `id` with this frame.
fn starts(rt: &RuntimeCore, id: NodeId, by: Mover) -> bool {
    let store = rt.scene.store();
    let started = |t: Option<rune_motion::TrackId>| t.is_some_and(|t| store.started().contains(&t));
    match by {
        Mover::Offset => store.is_animating(id, prop::OFFSET) && started(store.track_id(id, prop::OFFSET)),
        Mover::Presence => started(store.track_id(id, prop::PRESENCE)) || started(store.track_id(id, prop::PRESENCE_OPACITY)),
    }
}

/// Before the frame is painted: the groups that are away, or that all start to move with it and may go, so
/// that each is painted to be shown by itself.
pub fn choose(rt: &mut RuntimeCore) {
    rt.paint.leaving.taken.clear();
    rt.paint.leaving.finished.clear();
    // In the frame that is the first without them: when they come anew they have the same name.
    rt.paint.leaving.unfit.retain(|id| rt.scene.contains(*id));
    let mut all = rt.paint.leaving.away.clone();
    let offered = std::mem::take(&mut rt.paint.leaving.offered);
    if all.is_empty() {
        if !offered { return; }
        let (movers, others) = movers(rt, &[]);
        // Nor what the system can't play: a curve, a delay, a blur.
        if others || !movers.iter().all(|&(id, by)| starts(rt, id, by) && !rt.paint.leaving.cannot(id) && rt.scene.path(id, by, 0.0).is_ok()) { return; }
        all = movers;
    }
    let taken: Vec<Taken> = all.iter().map(|&(id, by)| Taken { id, by, veil: by == Mover::Presence && veils(rt, id, &all) }).collect();
    rt.paint.leaving.taken = taken;
}

/// Whether `id` shows nothing itself, and only fades another of `all` that is inside it. Several would fade
/// as one in the window, and each by itself in layers of their own.
fn veils(rt: &RuntimeCore, id: NodeId, all: &[(NodeId, Mover)]) -> bool {
    let slot = |id| rt.tree.slot_of_id(id);
    let Some(i) = slot(id) else { return false };
    let inside: Vec<usize> = all.iter().filter(|(other, _)| *other != id).filter_map(|(other, _)| slot(*other)).filter(|j| rt.tree.is_descendant(*j, i)).collect();
    if inside.len() != 1 || !rt.scene.path(id, Mover::Presence, 0.0).or_else(|none| rt.scene.arrived(id, Mover::Presence).ok_or(none)).is_ok_and(|p| p.only_fades()) { return false; }
    let shows = |j: usize| rt.live_own_paints(j, 1.0) > 0 || rt.tree.node(j).looping.is_some();
    if shows(i) { return false; }
    let mut sub = SameBandSubtree::descendants(&rt.tree, i);
    while let Some(j) = sub.next(&rt.tree) { if shows(j) && !inside.iter().any(|root| rt.tree.is_descendant(j, *root)) { return false; } }
    true
}

/// The groups that move in the frame just painted. `away` are those that are away already, with the paths
/// the screen has them on: they stay the ones asked about while they stand still. `now` is the time on
/// those paths.
pub fn moving(rt: &RuntimeCore, away: &[(NodeId, Mover, Path)], now: f64) -> Moving {
    let ids: Vec<_> = away.iter().map(|(id, by, _)| (*id, *by)).collect();
    let (all, others) = movers(rt, &ids);
    let sid = |id: NodeId| rt.paint.spatial.rigid.scopes.iter().find(|rs| rs.by_offset && rs.node_id == id).map(|rs| rs.sid);
    let mates: Vec<u16> = all.iter().filter_map(|(id, _)| sid(*id)).collect();
    let mut groups: Vec<_> = all.iter().enumerate().map(|(k, &(id, by))| (id, by, shows(rt, id, by, away.get(k).map(|a| &a.2), now, &mates))).collect();
    // The later one is painted over the earlier.
    if away.is_empty() && groups.len() > 1 {
        let chunks = rt.paint.spatial.draw_chunks();
        groups.sort_by_key(|(id, ..)| sid(*id).and_then(|sid| chunks.iter().position(|c| c.spatial_id == sid)));
    }
    Moving { groups, others }
}

fn shows(rt: &RuntimeCore, id: NodeId, by: Mover, shown: Option<&Path>, now: f64, mates: &[u16]) -> Result<Shows, Home> {
    if shown.is_some() && !rt.scene.contains(id) { return Ok(Shows::Nothing); }
    let leaving = &rt.paint.leaving;
    // Painted as it is on its way, it can't be shown by itself.
    if by == Mover::Presence && !leaving.finished.contains(&id) { return Err(Home::MidWay); }
    if leaving.takes(id).is_some_and(|t| t.veil) { return Ok(Shows::Veil); }
    let slot = rt.tree.slot_of_id(id);
    let mut over = leaving.taken.iter().filter(|t| t.veil && slot.zip(rt.tree.slot_of_id(t.id)).is_some_and(|(i, veil)| rt.tree.is_descendant(i, veil)));
    let veil = over.next().map(|t| t.id);
    if over.next().is_some() { return Err(Home::Kind); }
    picture(rt, id, by, shown, now, mates).map(|p| Shows::Picture(Picture { veil, ..p }))
}

fn picture(rt: &RuntimeCore, id: NodeId, by: Mover, shown: Option<&Path>, now: f64, mates: &[u16]) -> Result<Picture, Home> {
    let sp = &rt.paint.spatial;
    let store = rt.scene.store();
    if !(rt.time_scale == 1.0) { return Err(Home::Window); }
    let scope = sp.rigid.scopes.iter().find(|rs| rs.by_offset && rs.node_id == id).ok_or(Home::Kind)?;
    let sid = scope.sid;
    let entry = sp.entries.get(usize::from(sid)).filter(|e| e.by_offset && e.parent == 0 && usize::from(sid) < MAX_SPATIAL_NODES).ok_or(Home::Kind)?;
    // It steps whole pixels, or something in it moves with it in a scope of its own.
    let moves = by == Mover::Offset && store.is_animating(id, prop::OFFSET);
    if (moves && entry.snap_int[0]) || sp.entries.iter().skip(1).any(|e| e.parent == sid) || sp.has_layer_effects_in_chunks || !rt.surfaces.is_empty() { return Err(Home::Kind); }

    // Every look it takes from now on, along the scene's path and the screen's.
    let s = rt.env.scale;
    let mut poses: Vec<Pose> = rt.scene.pose(id, by).into_iter().collect();
    if let Ok(path) = rt.scene.path(id, by, 0.0) { poses.extend(path.poses(store.now())); }
    if let Some(path) = shown { poses.extend(path.poses(now)); }
    if poses.is_empty() { poses.push(Pose::REST); }
    const SPARE: f32 = 2.0;
    let anchor = scope.base_anchor.map(|v| v * s);
    // Where a span of it is on the way, and which span of it is in one of the window's.
    let there = |k: usize, lo: f32, hi: f32| poses.iter().fold((f32::MAX, f32::MIN), |(a, b), p| {
        let to = |v: f32| anchor[k] + (v - anchor[k]) * p.scale + [p.offset.x, p.offset.y][k] * s;
        (a.min(to(lo) - SPARE), b.max(to(hi) + SPARE))
    });
    let from = |k: usize, lo: f32, hi: f32| poses.iter().filter(|p| p.scale > 0.01).fold((f32::MAX, f32::MIN), |(a, b), p| {
        let back = |v: f32| anchor[k] + (v - [p.offset.x, p.offset.y][k] * s - anchor[k]) / p.scale;
        (a.min(back(lo) - SPARE), b.max(back(hi) + SPARE))
    });

    // What it draws, and what is drawn after it.
    let chunks = sp.draw_chunks();
    let (mut drawn, mut content, mut last) = (EMPTY_LOCAL_BOUNDS, 0xcbf2_9ce4_8422_2325_u64, None);
    for (k, c) in chunks.iter().enumerate().filter(|(_, c)| c.spatial_id == sid) {
        if c.local_bounds == UNBOUNDED_LOCAL_BOUNDS { return Err(Home::Kind); }
        if c.local_bounds != EMPTY_LOCAL_BOUNDS {
            drawn = if drawn == EMPTY_LOCAL_BOUNDS { c.local_bounds } else {
                [drawn[0].min(c.local_bounds[0]), drawn[1].min(c.local_bounds[1]), drawn[2].max(c.local_bounds[2]), drawn[3].max(c.local_bounds[3])]
            };
        }
        for v in [c.chunk_id, c.revision, c.range.len() as u64] { content = (content ^ v).wrapping_mul(0x100_0000_01b3).rotate_left(23); }
        last = Some(k);
    }
    let Some(last) = last.filter(|_| drawn != EMPTY_LOCAL_BOUNDS) else { return Err(Home::Kind) };

    // The part of the group that its clip and the window ever let through on the way.
    let vp = sp.frame_vp;
    let clip = [entry.local_clip_px[0].max(vp[0]), entry.local_clip_px[1].max(vp[1]), entry.local_clip_px[2].min(vp[2]), entry.local_clip_px[3].min(vp[3])];
    let ((x0, x1), (y0, y1)) = (from(0, clip[0], clip[2]), from(1, clip[1], clip[3]));
    let through = [x0, y0, x1, y1];
    let pop = entry.populated_local_rect;
    if through[0] < pop[0] || through[1] < pop[1] || through[2] > pop[2] || through[3] > pop[3] { return Err(Home::Unpainted); }
    let crop = [drawn[0].max(through[0].floor() as i32), drawn[1].max(through[1].floor() as i32), drawn[2].min(through[2].ceil() as i32), drawn[3].min(through[3].ceil() as i32)];
    // Nothing of it to be seen from here on: not worth a trip, but no reason to come back from one.
    if crop[2] <= crop[0] || crop[3] <= crop[1] { return if shown.is_some() { Ok(Picture { sid, crop: [0; 4], clip, content, anchor, plain: None, veil: None }) } else { Err(Home::Kind) }; }

    // Where that is seen in the window, over the whole way.
    let ((x0, x1), (y0, y1)) = (there(0, crop[0] as f32, crop[2] as f32), there(1, crop[1] as f32, crop[3] as f32));
    let swept = [x0.max(clip[0]), y0.max(clip[1]), x1.min(clip[2]), y1.min(clip[3])];
    let meets = |r: [f32; 4]| r[2] > swept[0] && r[0] < swept[2] && r[3] > swept[1] && r[1] < swept[3];
    // Those that go with it lie over it in their layers too.
    for c in chunks[last + 1..].iter().filter(|c| !mates.contains(&c.spatial_id)) {
        let Some(n) = sp.nodes().get(usize::from(c.spatial_id)) else { return Err(Home::Covered) };
        if c.local_bounds == EMPTY_LOCAL_BOUNDS { continue; }
        let b = c.local_bounds.map(|v| v as f32);
        if c.local_bounds != UNBOUNDED_LOCAL_BOUNDS && !meets([b[0] + n.offset[0], b[1] + n.offset[1], b[2] + n.offset[0], b[3] + n.offset[1]]) { continue; }
        if c.spatial_id != 0 || rt.instances[c.range.clone()].iter().any(|q| instance_overlaps_rect(q, swept)) { return Err(Home::Covered); }
    }
    // The system draws these over the window at places of their own.
    let hosted = |r: [f32; 4]| meets([r[0], r[1], r[0] + r[2], r[1] + r[3]]);
    if rt.paint.host_dot_cycles().iter().any(|d| hosted(d.rect)) || rt.paint.host_carets().iter().any(|c| hosted(c.rect)) || !rt.native_views().is_empty() { return Err(Home::Kind); }
    let still = by == Mover::Presence && poses.iter().all(|p| p.offset == Vec2::ZERO && p.scale == 1.0);
    let plain = if still { plain(rt, sid, crop) } else { None };
    Ok(Picture { sid, crop, clip, content, anchor, plain, veil: None })
}

/// The part of `crop` that a scope fills with one colour, if it draws nothing else: a shade.
fn plain(rt: &RuntimeCore, sid: u16, crop: [i32; 4]) -> Option<[i32; 4]> {
    let mut all = rt.paint.spatial.draw_chunks().iter().filter(|c| c.spatial_id == sid).flat_map(|c| &rt.instances[c.range.clone()]);
    let (Some(q), None) = (all.next(), all.next()) else { return None };
    let whole = |k: usize, most: bool| {
        // A place and a size, and two corners.
        let (a, b) = (if most { q.rect[k - 2] + q.rect[k] } else { q.rect[k] }, q.clip[k]);
        let v = if most { a.min(b) } else { a.max(b) };
        (v == v.round()).then_some(v)
    };
    let area = [whole(0, false)?, whole(1, false)?, whole(2, true)?, whole(3, true)?];
    if q.kind() != Some(Kind::Rect) || q.params[0] != 0.0 || q.params[2] != 0.0 || q.radii != [0.0; 4] || q.fade != [0; 4] { return None; }
    let area = [(area[0] as i32).max(crop[0]), (area[1] as i32).max(crop[1]), (area[2] as i32).min(crop[2]), (area[3] as i32).min(crop[3])];
    // Too small to be worth it.
    (area[2] - area[0] >= 64 && area[3] - area[1] >= 64).then_some(area)
}
