//! The frame's geometry as it was at another time, for input made then.

#![forbid(unsafe_code)]

use rune_motion::{NodeId, Vec2};

use super::SpatialTree;

/// Where a group was before [`SpatialTree::put_group`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc(hidden)] pub struct GroupPlace { id: NodeId, offset_pt: [f64; 2], delta_pt: [f64; 2], delta_px: [f32; 2] }

impl SpatialTree {
    /// Puts the group moved by `id`'s own offset at `at`, for everything that looks up where things
    /// are: both tables, and the clips with them. Nothing is painted. Returns where it was, or `None`
    /// when `id` has no scope or is there already.
    #[doc(hidden)] pub fn put_group(&mut self, id: NodeId, at: Vec2, scale: f32) -> Option<GroupPlace> {
        let d = [f64::from(at.x), f64::from(at.y)];
        self.place(id, d, d, [at.x * scale + 0.0, at.y * scale + 0.0], scale)
    }

    /// Undoes [`Self::put_group`]. A frame painted since then has put it where it belongs itself, and
    /// is left alone.
    #[doc(hidden)] pub fn put_back(&mut self, was: GroupPlace, put: Vec2, scale: f32) {
        let still = self.entries.iter().any(|e| e.by_offset && e.node_id == was.id && e.offset_pt == [f64::from(put.x), f64::from(put.y)]);
        if still { self.place(was.id, was.offset_pt, was.delta_pt, was.delta_px, scale); }
    }

    fn place(&mut self, id: NodeId, offset_pt: [f64; 2], delta_pt: [f64; 2], delta_px: [f32; 2], scale: f32) -> Option<GroupPlace> {
        let k = self.rigid.scopes.iter().position(|rs| rs.by_offset && rs.node_id == id)?;
        let sid = usize::from(self.rigid.scopes[k].sid);
        if self.nodes.len() != self.entries.len() { return None; }
        let entry = self.entries.get_mut(sid).filter(|e| e.by_offset && e.node_id == id)?;
        let rs = &mut self.rigid.scopes[k];
        let was = GroupPlace { id, offset_pt: entry.offset_pt, delta_pt: rs.delta_pt, delta_px: rs.delta_px };
        if was.offset_pt == offset_pt && was.delta_px == delta_px { return None; }
        entry.offset_pt = offset_pt;
        (rs.delta_pt, rs.delta_px) = (delta_pt, delta_px);
        self.flatten(scale);
        Some(was)
    }
}
