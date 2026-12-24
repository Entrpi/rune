//! Which group in the frame just painted the system may move ([`rune_present::away`]), and what its
//! picture is. Nothing here changes the frame.

#![forbid(unsafe_code)]

use rune_motion::{NodeId, Path, PropId, Vec2, prop};
use rune_present::away::Home;
use rune_runtime::runtime::motion::props as rp;
use rune_runtime::runtime::paint::damage_emit::{EMPTY_LOCAL_BOUNDS, UNBOUNDED_LOCAL_BOUNDS};
use rune_runtime::runtime::{AnimSource, RuntimeCore};

use super::keep::cycle::dot_cycle::instance_overlaps_rect;
use crate::render::MAX_SPATIAL_NODES;

/// A group's picture: what it draws at offset zero, in the window's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    /// Its scope in the frame's spatial table.
    pub sid: u16,
    /// What it covers at offset zero that can ever be seen on its way.
    pub crop: [i32; 4],
    /// The window's part it is seen in.
    pub clip: [f32; 4],
    /// Changes with anything it draws.
    pub content: u64,
}

/// What moves in the frame just painted.
#[derive(Clone, Debug, PartialEq)]
pub struct Moving {
    /// The one group that moves by its own offset, or the one asked about, and whether it could go.
    pub group: Option<(NodeId, Result<Picture, Home>)>,
    /// Something else moves that belongs with it, or might.
    pub others: bool,
}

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

/// The group that moves in the frame just painted. `away` is the one that is away already, with the
/// path the screen has it on: it stays the one asked about while it stands still. `now` is the time on
/// that path.
pub fn moving(rt: &RuntimeCore, away: Option<(NodeId, &Path)>, now: f64) -> Moving {
    // These hold still too, and nothing placed by an offset depends on them.
    const HOLD: u16 = AnimSource::TRACKS | AnimSource::LOOP | AnimSource::CARET_PULSE | AnimSource::ICON_ANIM | AnimSource::LIVE | AnimSource::TEXT_FILL;
    let store = rt.scene.store();
    let mut others = rt.motion.anim_sources() & !HOLD != 0;
    let mut id = away.map(|(id, _)| id);
    for (node, p) in store.active() {
        if p == prop::OFFSET.id && id.is_none_or(|id| id == node) { id = Some(node); }
        else if !stays_put(p) { others = true; }
    }
    let group = id.map(|id| (id, picture(rt, id, away.filter(|a| a.0 == id).map(|a| a.1), now)));
    Moving { group, others }
}

fn picture(rt: &RuntimeCore, id: NodeId, shown: Option<&Path>, now: f64) -> Result<Picture, Home> {
    let sp = &rt.paint.spatial;
    let store = rt.scene.store();
    if !(rt.time_scale == 1.0) { return Err(Home::Window); }
    let scope = sp.rigid.scopes.iter().find(|rs| rs.by_offset && rs.node_id == id).ok_or(Home::Kind)?;
    let sid = scope.sid;
    let entry = sp.entries.get(usize::from(sid)).filter(|e| e.by_offset && e.parent == 0 && usize::from(sid) < MAX_SPATIAL_NODES).ok_or(Home::Kind)?;
    // It steps whole pixels, or something in it moves with it in a scope of its own.
    let moves = store.is_animating(id, prop::OFFSET);
    if (moves && entry.snap_int[0]) || sp.entries.iter().skip(1).any(|e| e.parent == sid) || sp.has_layer_effects_in_chunks || !rt.surfaces.is_empty() { return Err(Home::Kind); }

    // Every place it takes from now on, in pixels: along the store's path and the screen's.
    let s = rt.env.scale;
    let (mut lo, mut hi) = (store.get(id, prop::OFFSET).unwrap_or(Vec2::ZERO), store.get(id, prop::OFFSET).unwrap_or(Vec2::ZERO));
    let mut along = |(a, b): (Vec2, Vec2)| { lo = Vec2::new(lo.x.min(a.x), lo.y.min(a.y)); hi = Vec2::new(hi.x.max(b.x), hi.y.max(b.y)); };
    if let Ok(path) = store.path(id, prop::OFFSET, 0.0) { along(path.extent(store.now())); }
    if let Some(path) = shown { along(path.extent(now)); }
    const SPARE: f32 = 2.0;
    let (lo, hi) = ([lo.x * s - SPARE, lo.y * s - SPARE], [hi.x * s + SPARE, hi.y * s + SPARE]);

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
    let through = [clip[0] - hi[0], clip[1] - hi[1], clip[2] - lo[0], clip[3] - lo[1]];
    let pop = entry.populated_local_rect;
    if through[0] < pop[0] || through[1] < pop[1] || through[2] > pop[2] || through[3] > pop[3] { return Err(Home::Unpainted); }
    let crop = [drawn[0].max(through[0].floor() as i32), drawn[1].max(through[1].floor() as i32), drawn[2].min(through[2].ceil() as i32), drawn[3].min(through[3].ceil() as i32)];
    // Nothing of it to be seen from here on: not worth a trip, but no reason to come back from one.
    if crop[2] <= crop[0] || crop[3] <= crop[1] { return if shown.is_some() { Ok(Picture { sid, crop: [0; 4], clip, content }) } else { Err(Home::Kind) }; }

    // Where that is seen in the window, over the whole way.
    let swept = [
        (crop[0] as f32 + lo[0]).max(clip[0]), (crop[1] as f32 + lo[1]).max(clip[1]),
        (crop[2] as f32 + hi[0]).min(clip[2]), (crop[3] as f32 + hi[1]).min(clip[3]),
    ];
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
    Ok(Picture { sid, crop, clip, content })
}
