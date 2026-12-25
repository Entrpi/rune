//! Spatial scopes for subtrees moved by their own `prop::OFFSET` (`El::live_offset`, `El::offset`).
//!
//! The subtree paints once as if its offset were zero, and its `SpatialKind::RigidTranslate` node
//! carries the offset. While the offset animates the node takes the same sub-pixel path ordinary
//! paint gives the subtree (`Glides::glide`, easing from the origin's whole pixel to the
//! target's); otherwise it sits on `round(offset * scale)`, the shift `offset_delta_px` gives
//! every box at rest.
//!
//! A group on its way in or out opens one only when somebody else is to show it
//! ([`crate::runtime::paint::leaving`]). It is painted as if it were there, and its node carries how far
//! it is moved. Nothing carries its opacity and its size: the window mustn't draw it.

#![forbid(unsafe_code)]

use rune_motion::{Mover, NodeId, Phase, Pose, Presented, Rect, Scene, Transform, Vec2, flags, prop, snap::{grid, snap_rect}};
use rune_paint::NO_CLIP;
use rune_runtime::runtime::RuntimeCore;
use rune_runtime::runtime::motion::scene_access::{SceneReadCtx, exact_rect_at, exact_x_f64_at, exact_y_f64_at, get_offset_or_zero};
use rune_runtime::runtime::paint::inh::{self, Inh, InhCold};
use rune_runtime::runtime::paint::spatial::{
    MAX_PROMOTED_RIGID, OffsetScopes, SpatialEntry, SpatialKind, SpatialRigidChild, SpatialRigidScope, has_nonzero_fade, offset_scopes,
};
use rune_runtime::runtime::paint::state::pixel_snap as snap;

use super::super::motion_cold::apply_offset_snap_cold;
use super::{live_leaf, rigid};
use crate::el::PaintContain;
use crate::runtime::paint::PaintSlotExt;
use crate::runtime::paint::keep::NONE;
use crate::runtime::paint::pixel_snap::{RigidSnap, motion_from_px};

const MOVED_PX: f32 = 1.0 / 128.0;

/// Whether some node's offset moved this frame: an animating track, or a value set directly.
#[inline]
pub(super) fn offset_moved(scene: &Scene) -> bool {
    if offset_scopes() == OffsetScopes::Off { return false; }
    scene.store().active().any(|(_, p)| p == prop::OFFSET.id)
        || scene.paint_changed().iter().any(|&id| get_offset_or_zero(scene, id) != Vec2::ZERO)
}

/// Inside the scope the owner's motion is the node's, so nothing here is still on its way.
#[inline]
pub(super) fn settle_flags(p: &mut Presented) { p.flags &= !(flags::ANIMATED | flags::ANCESTOR_ANIMATED); }

/// `id`'s rect at owner offset zero, from its unrounded pose so repeated paints agree.
pub(super) fn local_rect(ctx: SceneReadCtx<'_>, slot: usize, id: NodeId, shown: Rect, d: [f64; 2], s: f32) -> Rect {
    match (exact_rect_at(ctx, slot, id), exact_x_f64_at(ctx, slot, id), exact_y_f64_at(ctx, slot, id)) {
        (Some(r), Some(x), Some(y)) => snap_rect(Rect::new((x - d[0]) as f32, (y - d[1]) as f32, r.w, r.h), s),
        _ => Rect::new((f64::from(shown.x) - d[0]) as f32, (f64::from(shown.y) - d[1]) as f32, shown.w, shown.h),
    }
}

/// `local`, or the baseline it had when only rounding moved it (a layout step its offset cancels).
#[inline]
pub(super) fn steady(local: Rect, was: Option<&SpatialRigidChild>, id: NodeId, s: f32) -> Rect {
    let Some(ch) = was.filter(|ch| ch.valid && ch.node_id == id) else { return local; };
    let now = [local.x, local.y, local.w, local.h];
    if now.iter().zip(&ch.base_rect).all(|(a, b)| ((a - b) * s).abs() <= rigid::WOBBLE_PX) {
        Rect::new(ch.base_rect[0], ch.base_rect[1], ch.base_rect[2], ch.base_rect[3])
    } else { local }
}

/// How far something is moved from where it is laid out by its own offset, and by its way in or out if it
/// is `finished`.
fn moved(scene: &Scene, id: NodeId, finished: bool) -> Vec2 {
    let o = get_offset_or_zero(scene, id);
    let way = if finished { scene.pose(id, Mover::Presence).unwrap_or(Pose::REST).offset } else { Vec2::ZERO };
    Vec2::new(o.x + way.x, o.y + way.y)
}

/// The owner's offset when nothing but that offset moved it since its baseline.
pub(super) fn moved_only_by_offset(scene: &Scene, rs: &SpatialRigidScope, finished: bool, owner: Rect, s: f32) -> Option<[f64; 2]> {
    let o = moved(scene, rs.node_id, finished);
    let d = [f64::from(o.x), f64::from(o.y)];
    let same = |now: f32, d: f64, base: f32| (f64::from(now) - d - f64::from(base)).abs() * f64::from(s) <= f64::from(rigid::WOBBLE_PX);
    (same(owner.x, d[0], rs.base_pos_pt[0]) && same(owner.y, d[1], rs.base_pos_pt[1])).then_some(d)
}

/// Whether node `i` inside offset scope `rs` moves in a way the scope can't carry.
pub(super) fn node_spills(rt: &RuntimeCore, rs: &SpatialRigidScope, i: usize) -> bool {
    let n = rt.tree.node(i);
    // A native material's rect goes to the host in window coordinates.
    if n.looping.is_some() || n.material.is_some() { return true; }
    if i == rs.node_idx { return false; }
    if get_offset_or_zero(&rt.scene, n.id) != Vec2::ZERO { return true; }
    let Some(rest) = rt.scene_rest_at(i, n.id) else { return false; };
    let Some(now) = rt.scene_presented_at(i, n.id) else { return true; };
    let off = |rest: f32, now: f32, left: f64| ((f64::from(rest) - f64::from(now) - left) * f64::from(rs.scale)).abs() > f64::from(rigid::WOBBLE_PX);
    off(rest.x, now.rect.x, rs.left_pt[0]) || off(rest.y, now.rect.y, rs.left_pt[1])
        || off(rest.w, now.rect.w, 0.0) || off(rest.h, now.rect.h, 0.0)
}

fn any_node(rt: &RuntimeCore, i: usize, mut is: impl FnMut(&crate::runtime::types::Node) -> bool) -> bool {
    if is(rt.tree.node(i)) { return true; }
    let mut sub = crate::runtime::paint::helpers::SameBandSubtree::descendants(&rt.tree, i);
    while let Some(j) = sub.next(&rt.tree) { if is(rt.tree.node(j)) { return true; } }
    false
}

fn has_text(rt: &RuntimeCore, i: usize) -> bool {
    any_node(rt, i, |n| n.text().is_some() || n.vis.grid.is_some() || n.vis.cold.get().is_some_and(|c| c.icon.is_some()))
}

/// Whether some text in the subtree draws glyphs that can't carry their glide phases.
fn has_unphased_text(rt: &RuntimeCore, i: usize) -> bool {
    any_node(rt, i, |n| n.vis.grid.is_some() || n.text().is_some_and(|t| t.has_glyph_effects() || t.positioned().is_some()))
}

/// How far the node shifts its subtree (device px), and whether it may sit between pixels.
fn shift_px(rt: &mut RuntimeCore, id: NodeId, now: Vec2, target: Option<Vec2>, s: f32) -> ([f32; 2], bool) {
    let key = NodeId(!id.0);
    let Some(target) = target else {
        // At rest it lets go of its glide, as `Glides::at_rest_shifted` does.
        if let Some(ps) = rt.paint.pixel_snap.get_mut() { ps.glides.remove(&key); }
        return ([snap::round(now.x * s) + 0.0, snap::round(now.y * s) + 0.0], false);
    };
    let (mut d_rest, mut d_now, mut travel) = ([0.0; 2], [0.0; 2], [0.0; 2]);
    apply_offset_snap_cold(&rt.scene, id, false, now, s, &mut d_rest, &mut d_now, &mut travel);
    // Any whole-pixel box takes the same path; only its first corner is read.
    let at = |v: Vec2| {
        let (x, y) = (snap::quantize_px(v.x * s + d_rest[0]), snap::quantize_px(v.y * s + d_rest[1]));
        [x, y, x + 64.0, y + 64.0]
    };
    let (r, rest) = (at(now), at(target));
    let m = motion_from_px(r, rest, Rect::new(target.x, target.y, 64.0, 64.0), false);
    let ctx = RigidSnap { off_d_rest: d_rest, off_d_now: d_now, off_travel: travel, ..RigidSnap::default() };
    let (out, _) = rt.paint.pixel_snap.or_insert().glide(key, m, r, ctx, None);
    ([out[0] + 0.0, out[1] + 0.0], true)
}

/// Opens a scope that carries node `i`'s own offset, when its subtree can move as one piece.
#[inline]
#[allow(clippy::too_many_arguments)]
pub(super) fn try_open(
    rt: &mut RuntimeCore, i: usize, p: &mut Presented, pinh: &mut Inh,
    pinh_clips: &mut ([f32; 4], [f32; 4]), pcold_buf: &mut Option<InhCold>,
    layers: &[(usize, usize, usize)], is_flight: bool, raised: bool, s: f32,
) -> bool {
    let mode = offset_scopes();
    if mode == OffsetScopes::Off || !rt.paint.spatial.frame_enabled || rt.paint.spatial.needs_retry { return false; }
    let id = rt.tree.node(i).id;
    if let Some(taken) = rt.paint.leaving.takes(id).filter(|t| t.by == Mover::Presence) {
        let now = moved(&rt.scene, id, true);
        // Its own fade and size, or one around it, would be in the picture, and its own offset wouldn't.
        let store = rt.scene.store();
        let plain = store.get(id, prop::OPACITY).unwrap_or(rt.scene.base_opacity(id)) >= 1.0 && store.get(id, prop::SCALE).unwrap_or(1.0) == 1.0
            && get_offset_or_zero(&rt.scene, id) == Vec2::ZERO && !store.is_animating(id, prop::OFFSET);
        let was = *p;
        (p.opacity, p.phase) = (1.0, Phase::Present);
        p.transform = Transform { scale: Vec2::new(1.0, 1.0), ..p.transform };
        // What only fades others needs no scope, for it shows nothing.
        if plain && (taken.veil || open_cold(rt, i, id, (now, true, rt.paint.spatial.rigid.is_offset_promoted(id), mode), true, p, pinh, pinh_clips, pcold_buf, layers, is_flight, raised, s)) {
            rt.paint.leaving.finished.push(id);
            return !taken.veil;
        }
        *p = was;
        return false;
    }
    let promoted = rt.paint.spatial.rigid.is_offset_promoted(id);
    if !promoted && !rt.paint.spatial.rigid.offset_motion { return false; }
    let now = get_offset_or_zero(&rt.scene, id);
    let moving = rt.scene.store().is_animating(id, prop::OFFSET);
    if !promoted && !moving && now == Vec2::ZERO { return false; }
    open_cold(rt, i, id, (now, moving, promoted, mode), false, p, pinh, pinh_clips, pcold_buf, layers, is_flight, raised, s)
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn open_cold(
    rt: &mut RuntimeCore, i: usize, id: NodeId, (now, moving, promoted, mode): (Vec2, bool, bool, OffsetScopes), finished: bool, p: &mut Presented, pinh: &mut Inh,
    pinh_clips: &mut ([f32; 4], [f32; 4]), pcold_buf: &mut Option<InhCold>,
    layers: &[(usize, usize, usize)], is_flight: bool, raised: bool, s: f32,
) -> bool {
    if rt.paint.spatial.is_spilled(id) { rt.paint.spatial.rigid.evict(id); return false; }
    let clip_px = pinh_clips.1;
    if rt.paint.spatial.is_owner_of_top(i) || rt.paint.spatial.current_is_leaf()
        || rt.paint.spatial.active_rigid_sid().is_some() || !rt.paint.spatial.can_push()
        || rt.paint.spatial.rigid.scopes.len() >= MAX_PROMOTED_RIGID
        || pinh.clip_id == inh::CLIP_OVERFLOW || pinh_clips.0.map(f32::to_bits) != clip_px.map(f32::to_bits)
        || !(clip_px[2] > clip_px[0] && clip_px[3] > clip_px[1])
        || rigid::node_disallows_rigid(rt, i, id, true)
    {
        return false;
    }
    let n = rt.tree.node(i);
    let (cold, steps) = (n.vis.cold.get(), pinh.snap_steps());
    if cold.is_some_and(|c| matches!(c.paint_contain, Some(PaintContain::SelfOrigin))) { return false; }
    let steps = steps || cold.is_some_and(|c| c.motion_snaps) || mode == OffsetScopes::Pixels;
    let worthy_leaf = n.text().is_some() || cold.is_some_and(|c| c.icon.is_some());
    let cap_thin = !n.in_flow();
    let pmod = *rt.paint.inh_mod_of(pinh);
    let pcold = *pcold_buf.as_ref().unwrap_or_else(|| rt.paint.inh_cold_of(pinh));
    if !layers.is_empty() || is_flight || raised || pinh.in_cache() || !rt.paint.row_dy.is_empty()
        || live_leaf::inh_disallows_live_rect(pinh, &pmod, &pcold)
        || pcold.rounded.is_some() || has_nonzero_fade(pcold.paint_fade) || has_nonzero_fade(pcold.fade)
        || pcold.group_hidden || pcold.group_rect != inh::DEFAULT_GROUP_RECT
        || pcold.snap_parent.is_some_and(|sp| sp.left_moving())
        || p.phase != Phase::Present || p.blur != 0.0 || !(p.opacity >= 1.0)
        || !(p.opacity * pinh.opacity > 0.001) || !p.mask.is_none()
        || !live_leaf::is_identity_transform(p.transform)
        || !(p.rect.x.is_finite() && p.rect.y.is_finite() && p.rect.w > 0.0 && p.rect.h > 0.0
            && p.rect.w.is_finite() && p.rect.h.is_finite() && s.is_finite() && s > 0.0 && now.x.is_finite() && now.y.is_finite())
        || rt.scene.store().is_animating(id, prop::FRAME)
    {
        return false;
    }
    let target = if moving && !finished { rt.scene.store().target(id, prop::OFFSET).unwrap_or(now) } else { now };
    // Whoever moves its picture moves the text in it, so that needs no phases, and a plain box is worth it.
    let leaves = rt.paint.leaving.takes(id).is_some();
    // Once its glyphs carry their phases along an axis they keep them while the scope lasts.
    let mut phases = rt.paint.spatial.prev_phases(id);
    if leaves {
        phases = [false; 2];
    } else if moving && !steps && !rt.text.draws_outline_glides() && has_text(rt, i) {
        if rt.paint.spatial.phases_wait.contains(&id) { return false; }
        if rt.host.renderer_kind.is_cpu() || !rt.text.carries_phases() || has_unphased_text(rt, i) {
            rt.paint.spatial.rigid.evict(id);
            return false;
        }
        phases = [phases[0] || target.x != now.x, phases[1] || target.y != now.y];
    }
    let mut left_pt = [f64::from(target.x) - f64::from(now.x), f64::from(target.y) - f64::from(now.y)];
    if finished {
        // What is in it goes where it goes.
        if let Some(rest) = rt.scene_rest_at(i, id) { left_pt = [f64::from(rest.x) - f64::from(p.rect.x), f64::from(rest.y) - f64::from(p.rect.y)]; }
    } else if let Some(rest) = rt.scene_rest_at(i, id) {
        // Its own offset must be all that still moves it.
        let off = |rest: f32, at: f32, left: f64| ((f64::from(rest) - f64::from(at) - left) * f64::from(s)).abs() > f64::from(rigid::WOBBLE_PX);
        if off(rest.x, p.rect.x, left_pt[0]) || off(rest.y, p.rect.y, left_pt[1]) || off(rest.w, p.rect.w, 0.0) || off(rest.h, p.rect.h, 0.0) { return false; }
    }
    let (sub_len, dense) = rigid::subtree_shape(rt, i);
    if !promoted && sub_len <= 1 && !worthy_leaf && !leaves { return false; }
    let (nw, nh) = rt.tree.geom(&rt.commit.layout).size(rt.tree.node(i));
    if !(nw > 0.0 && nh > 0.0 && nw.is_finite() && nh.is_finite()) {
        rt.paint.spatial.rigid.evict(id);
        return false;
    }
    let d = [f64::from(now.x), f64::from(now.y)];
    let base = local_rect(rt.scene_ctx(), i, id, p.rect, d, s);
    let inh_d = [pinh.dx, pinh.dy];
    let rigid_px = [snap::quantize_px(pinh.rigid[0] * s), snap::quantize_px(pinh.rigid[1] * s)];
    let Some((base_lo, base_ext, r_exact)) = live_leaf::snap_box_px(base, inh_d, [nw, nh], rigid_px, pcold.snap_parent.map(|sp| sp.rest), s, cap_thin)
    else { return false; };
    // Centred in its parent, it can round to another size there than at its offset: paint that as ever.
    if pcold.snap_parent.is_some() && live_leaf::snap_box_px(base, inh_d, [nw, nh], rigid_px, None, s, cap_thin).is_none_or(|(lo, ext, _)| (lo, ext) != (base_lo, base_ext)) { return false; }
    let cull_vp = rt.paint.spatial.active_cull_vp(rt.paint.spatial.frame_vp);
    let (sx, sy) = (now.x * s, now.y * s);
    // What comes in may still be outside.
    if !finished && !rigid::overlaps_cull([r_exact[0] + sx, r_exact[1] + sy, r_exact[2] + sx, r_exact[3] + sy], cull_vp) { return false; }
    let parent_sid = rt.paint.spatial.cur_sid();
    if !promoted {
        // A value set directly (a drag) has to have moved the box since the last frame.
        let shifted = moving || {
            let k = rt.paint.keep.or_init();
            let o = if k.on { k.old.get(i).copied().unwrap_or(NONE) as usize } else { NONE as usize };
            (o != NONE as usize && rt.paint.spatial.prev_sid_of(o) == parent_sid).then(|| k.drawn.get(o).copied()).flatten().is_some_and(|was| {
                ((grid(p.rect.x, s) + pinh.dx) - was[0]).abs() * s >= MOVED_PX || ((grid(p.rect.y, s) + pinh.dy) - was[1]).abs() * s >= MOVED_PX
            })
        };
        if !shifted { return false; }
        rt.paint.spatial.rigid.evict(id);
        if !rt.paint.spatial.rigid.promote_offset(id, sub_len as u32) { return false; }
    } else if rt.paint.spatial.rigid.offset_motion {
        rt.paint.spatial.rigid.refresh_ttl(id, sub_len as u32);
    }
    let fresh = SpatialRigidScope {
        by_offset: true,
        ..rigid::fresh_rigid_scope(id, i, sub_len, dense, parent_sid, false, s,
            &Presented { rect: base, anchor: Vec2::new((f64::from(p.anchor.x) - d[0]) as f32, (f64::from(p.anchor.y) - d[1]) as f32), ..*p },
            inh_d, pinh.rigid, [nw, nh], pcold.snap_parent, base_lo, base_ext, r_exact)
    };
    let was = rt.paint.spatial.rigid.prev_scopes.iter().position(|ps| ps.by_offset && ps.node_id == id);
    let kept = was.filter(|&k| {
        let ps = &rt.paint.spatial.rigid.prev_scopes[k];
        ps.parent_sid == parent_sid && ps.node_idx == i && ps.subtree_len == sub_len && ps.dense_preorder == dense
            && ps.scale.to_bits() == s.to_bits() && ps.base_inh_d_pt == fresh.base_inh_d_pt && ps.base_rigid_pt == fresh.base_rigid_pt
            && ps.base_parent_snap == fresh.base_parent_snap && ps.base_layout_sz_pt == fresh.base_layout_sz_pt
            && ps.base_rect.iter().zip(&fresh.base_rect).all(|(a, b)| ((a - b) * s).abs() <= rigid::WOBBLE_PX)
    });
    if was.is_some() && kept.is_none() {
        // `reconcile_rigid_scopes` may have cleared its children against the old baseline, so
        // leave the scope for this frame: nothing painted in it is reused outside it.
        rt.paint.spatial.rigid.evict(id);
        return false;
    }
    let mut scope = match kept {
        Some(k) => SpatialRigidScope { prev_scope_idx: k as u16, children_start: 0, children_len: 0, ..rt.paint.spatial.rigid.prev_scopes[k] },
        None => fresh,
    };
    if phases != rt.paint.spatial.prev_phases(id) { rt.paint.pixel_snap.or_insert().hold(); }
    let (delta_px, between) = shift_px(rt, id, now, (moving && !steps && !finished).then_some(target), s);
    let next_sid = rt.paint.spatial.entries.len().max(1) as u16;
    (scope.sid, scope.delta_pt, scope.delta_px, scope.left_pt) = (next_sid, d, delta_px, left_pt);
    let pe = rt.paint.spatial.entries.get(usize::from(parent_sid)).copied().unwrap_or(SpatialEntry::IDENTITY);
    let entry = SpatialEntry {
        parent: parent_sid, node_id: id, node_idx: i, kind: SpatialKind::RigidTranslate, by_offset: true, phases,
        snap_int: [!between; 2], outline_glide: pe.outline_glide || (between && rt.text.draws_outline_glides()), pixel_locked_y: pe.pixel_locked_y,
        offset_pt: d, local_clip_px: clip_px, own_bounds_px: scope.base_bounds_px, opacity: 1.0, ..SpatialEntry::IDENTITY
    };
    rt.paint.spatial.rigid.scopes.push(scope);
    let Some(sid) = rt.paint.spatial.push_entry(entry, s) else {
        rt.paint.spatial.rigid.scopes.pop();
        return false;
    };
    debug_assert_eq!(sid, next_sid);
    rt.paint.spatial.active_stack.push((i, sid));
    p.rect = Rect::new(scope.base_rect[0], scope.base_rect[1], scope.base_rect[2], scope.base_rect[3]);
    p.anchor = Vec2::new(scope.base_anchor[0], scope.base_anchor[1]);
    settle_flags(p);
    *pinh_clips = (NO_CLIP, NO_CLIP);
    pinh.clip_id = inh::CLIP_DEFAULT;
    true
}
