//! Which group in the frame just painted the system may move ([`rune_present::away`]), and what its
//! picture is. Nothing here changes the frame.

#![forbid(unsafe_code)]

use rune_motion::{Mover, NodeId, Path, Pose, PropId, Vec2, prop};
use rune_present::away::Home;
use rune_runtime::runtime::motion::props as rp;
use rune_runtime::runtime::paint::damage_emit::{EMPTY_LOCAL_BOUNDS, UNBOUNDED_LOCAL_BOUNDS};
use rune_runtime::runtime::paint::leaving::{Moving, Picture};
use rune_runtime::runtime::{AnimSource, RuntimeCore};

use super::keep::cycle::dot_cycle::instance_overlaps_rect;
use crate::render::MAX_SPATIAL_NODES;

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

/// The group that could be shown by itself while it moves as a whole, and whether anything else moves
/// that belongs with it, or might. With `only` it is about that group.
fn mover(rt: &RuntimeCore, only: Option<(NodeId, Mover)>) -> (Option<(NodeId, Mover)>, bool) {
    // These hold still too, and nothing placed by a group depends on them.
    const HOLD: u16 = AnimSource::TRACKS | AnimSource::LOOP | AnimSource::CARET_PULSE | AnimSource::ICON_ANIM | AnimSource::LIVE | AnimSource::TEXT_FILL;
    let mut others = rt.motion.anim_sources() & !HOLD != 0;
    let (mut group, mut fades, mut fade) = (only, None, false);
    for (node, p) in rt.scene.store().active() {
        let by = if p == prop::OFFSET.id { Mover::Offset } else if p == prop::PRESENCE.id || p == prop::PRESENCE_OPACITY.id { Mover::Presence } else { others |= !stays_put(p); continue };
        if only == Some((node, by)) { continue; }
        if by == Mover::Presence && rt.scene.path(node, by, 0.0).is_ok_and(|p| p.only_fades()) {
            fade |= fades.is_some_and(|f| f != node);
            fades = Some(node);
        } else if group.is_none_or(|g| g == (node, by)) { group = Some((node, by)); } else { others = true; }
    }
    // What only fades stays where it is. Beside a group that goes it holds while the app is busy, as it
    // does without one. By itself it can go too.
    match group { Some(_) => (group, others), None => (fades.map(|f| (f, Mover::Presence)), others || fade) }
}

/// Before the frame is painted: the group that starts to move with it and may go, so that it is painted
/// to be shown by itself.
pub fn choose(rt: &mut RuntimeCore) {
    let leaving = &mut rt.paint.leaving;
    (leaving.next, leaving.finished) = (None, None);
    if !leaving.offered || leaving.id.is_some() { return; }
    let (Some((id, by)), false) = mover(rt, None) else { return };
    let store = rt.scene.store();
    let started = |t: Option<rune_motion::TrackId>| t.is_some_and(|t| store.started().contains(&t));
    let starts = match by {
        Mover::Offset => store.is_animating(id, prop::OFFSET) && started(store.track_id(id, prop::OFFSET)),
        Mover::Presence => started(store.track_id(id, prop::PRESENCE)) || started(store.track_id(id, prop::PRESENCE_OPACITY)),
    };
    if starts { rt.paint.leaving.next = Some((id, by)); }
}

/// The group that moves in the frame just painted. `away` is the one that is away already, with the
/// path the screen has it on: it stays the one asked about while it stands still. `now` is the time on
/// that path.
pub fn moving(rt: &RuntimeCore, away: Option<(NodeId, Mover, &Path)>, now: f64) -> Moving {
    let (group, others) = mover(rt, away.map(|(id, by, _)| (id, by)));
    let group = group.map(|(id, by)| (id, by, picture(rt, id, by, away.filter(|a| a.0 == id).map(|a| a.2), now)));
    Moving { group, others }
}

fn picture(rt: &RuntimeCore, id: NodeId, by: Mover, shown: Option<&Path>, now: f64) -> Result<Picture, Home> {
    let sp = &rt.paint.spatial;
    let store = rt.scene.store();
    if !(rt.time_scale == 1.0) { return Err(Home::Window); }
    // Painted as it is on its way, it can't be shown by itself.
    if by == Mover::Presence && rt.paint.leaving.finished != Some(id) { return Err(Home::MidWay); }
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
    if crop[2] <= crop[0] || crop[3] <= crop[1] { return if shown.is_some() { Ok(Picture { sid, crop: [0; 4], clip, content, anchor }) } else { Err(Home::Kind) }; }

    // Where that is seen in the window, over the whole way.
    let ((x0, x1), (y0, y1)) = (there(0, crop[0] as f32, crop[2] as f32), there(1, crop[1] as f32, crop[3] as f32));
    let swept = [x0.max(clip[0]), y0.max(clip[1]), x1.min(clip[2]), y1.min(clip[3])];
    let meets = |r: [f32; 4]| r[2] > swept[0] && r[0] < swept[2] && r[3] > swept[1] && r[1] < swept[3];
    for c in &chunks[last + 1..] {
        let Some(n) = sp.nodes().get(usize::from(c.spatial_id)) else { return Err(Home::Covered) };
        if c.local_bounds == EMPTY_LOCAL_BOUNDS { continue; }
        let b = c.local_bounds.map(|v| v as f32);
        if c.local_bounds != UNBOUNDED_LOCAL_BOUNDS && !meets([b[0] + n.offset[0], b[1] + n.offset[1], b[2] + n.offset[0], b[3] + n.offset[1]]) { continue; }
        if c.spatial_id != 0 || rt.instances[c.range.clone()].iter().any(|q| instance_overlaps_rect(q, swept)) { return Err(Home::Covered); }
    }
    // The system draws these over the window at places of their own.
    let hosted = |r: [f32; 4]| meets([r[0], r[1], r[0] + r[2], r[1] + r[3]]);
    if rt.paint.host_dot_cycles().iter().any(|d| hosted(d.rect)) || rt.paint.host_carets().iter().any(|c| hosted(c.rect)) || !rt.native_views().is_empty() { return Err(Home::Kind); }
    Ok(Picture { sid, crop, clip, content, anchor })
}
