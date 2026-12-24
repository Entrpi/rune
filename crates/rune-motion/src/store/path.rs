//! What a [`crate::Path`] reads of a track and writes back to it.

use super::{AnimationStore, NONE};
use crate::layer::Layer;
use crate::path::{Lane, NoPath};
use crate::props::{NodeId, Prop};
use crate::value::Vec2;

impl AnimationStore {
    /// Both axes of a track, at rest or on springs.
    pub(crate) fn spring_lanes(&self, node: NodeId, prop: Prop<Vec2>) -> Result<[Lane; 2], NoPath> {
        let Some(&t) = self.index.get(&(node.0, prop.id.0)) else { return Err(NoPath::Still) };
        let t = t as usize;
        self.check_lanes(t, 2);
        // A node with a clock of its own runs at another speed, or not at all.
        let moves = self.t_slot[t] != NONE;
        if moves && (self.t_clock[t] != 0 || self.t_next_due[t].is_finite()) { return Err(NoPath::NotASpring); }
        let l0 = self.t_lane0[t] as usize;
        let lane = |l: usize| {
            if self.l_more[l] != NONE { return None; }
            // Once settled, what is left of a motion means nothing.
            Lane::new(self.l_target[l], if moves { self.l_layer[l] } else { Layer::REST }, &self.l_curve[l])
        };
        match (lane(l0), lane(l0 + 1)) {
            (Some(x), Some(y)) => Ok([x, y]),
            _ => Err(NoPath::NotASpring),
        }
    }

    /// Puts a track's axes on `lanes`, if they go where it goes, and has it move again if it stood
    /// still. Its completion comes as much earlier or later as its end does.
    pub(crate) fn set_spring_lanes(&mut self, node: NodeId, prop: Prop<Vec2>, lanes: &[(f32, Layer); 2]) -> bool {
        let Some(&t) = self.index.get(&(node.0, prop.id.0)) else { return false };
        let t = t as usize;
        self.check_lanes(t, 2);
        let l0 = self.t_lane0[t] as usize;
        if self.t_clock[t] != 0 || self.t_next_due[t].is_finite()
            || lanes.iter().enumerate().any(|(k, (target, _))| self.l_target[l0 + k].to_bits() != target.to_bits() || self.l_more[l0 + k] != NONE)
        {
            return false;
        }
        let end = self.t_settle_at[t];
        for (k, (_, layer)) in lanes.iter().enumerate() { self.l_layer[l0 + k] = *layer; }
        self.recompute(t);
        let by = self.t_settle_at[t] - end;
        if by.is_finite() { self.t_meta[t].logical_at += by; }
        self.activate(t);
        true
    }
}
