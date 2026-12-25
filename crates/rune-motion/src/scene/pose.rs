//! The motion of a whole node as a [`Path`], and back.

use super::Scene;
use crate::path::{NoPath, Path, Pose};
use crate::props::{NodeId, Prop, prop};
use crate::value::Vec2;

/// What moves a node as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mover {
    /// Its own offset.
    Offset,
    /// Its way in or out.
    Presence,
}

impl Scene {
    fn presence_axes(&self, id: NodeId) -> Result<Path, NoPath> {
        let i = self.slot(id).ok_or(NoPath::Still)?;
        let [there] = self.store.spring_lanes(id, prop::PRESENCE.id)?;
        // Its opacity goes along unless it has a motion of its own.
        let [shows] = if self.presence_opacity_track(i).is_some() { self.store.spring_lanes(id, prop::PRESENCE_OPACITY.id)? } else { [there] };
        // Where it rests, for it may not have been shown yet.
        let frame = self.nodes[i].frame;
        let eps = prop::PRESENCE.class.eps(self.store.pixel_scale());
        Path::presence([there, shows], eps, self.presence_pair(i), Vec2::new(frame.w, frame.h), self.store.reduced_motion())
    }

    /// The opacity `id` has of its own, before any motion.
    pub fn base_opacity(&self, id: NodeId) -> f32 {
        match self.slot(id) { Some(i) => self.nodes[i].opacity, None => self.presented(id).map_or(1.0, |p| p.opacity) }
    }

    /// The motion `by` gives `id`, on a clock that reads `ahead` more than the scene's.
    pub fn path(&self, id: NodeId, by: Mover, ahead: f64) -> Result<Path, NoPath> {
        match by {
            Mover::Offset => self.store.path(id, prop::OFFSET, ahead),
            Mover::Presence => self.presence_axes(id)?.runs(ahead),
        }
    }

    /// How `by` has `id` shown now: `None` if it isn't there, or on its way as no [`Pose`] can say.
    pub fn pose(&self, id: NodeId, by: Mover) -> Option<Pose> {
        let moved = match by {
            Mover::Offset => self.store.get(id, prop::OFFSET).map(|offset| Pose { offset, ..Pose::REST }),
            Mover::Presence => match self.presence_axes(id) {
                Ok(p) => Some(p.pose(self.store.now())),
                Err(NoPath::Still) => None,
                Err(NoPath::NotASpring | NoPath::Looks) => return None,
            },
        };
        // What stands where it belongs may have no motion to its name any more.
        moved.or_else(|| self.contains(id).then_some(Pose::REST))
    }

    /// Where a spring has brought `id`, now that it stands still: `None` when it moves or was put there.
    pub fn arrived(&self, id: NodeId, by: Mover) -> Option<Path> {
        match by {
            Mover::Offset => self.store.arrived(id, prop::OFFSET),
            Mover::Presence => self.presence_axes(id).ok()?.still(),
        }
    }

    /// Has `id` go along `path`, as read by a clock `ahead` of the scene's: from now on the scene has it
    /// where the path does, and going between the same looks. Says whether it did, which it doesn't once it was put somewhere or sent
    /// elsewhere.
    pub fn follow(&mut self, id: NodeId, by: Mover, path: &Path, ahead: f64) -> bool {
        match by {
            Mover::Offset => self.store.follow(id, prop::OFFSET, path, ahead),
            Mover::Presence => {
                let path = path.later(-ahead);
                let [there, shows] = *path.lanes();
                let of = |p: Prop<f32>| p.id;
                let (Some(i), Some((at0, at1)), Ok(own)) = (self.slot(id), path.between_looks(), self.presence_axes(id)) else { return false };
                // All of it or nothing: the looks belong to the way.
                if own.lanes().iter().zip(path.lanes()).any(|(a, b)| a.target.to_bits() != b.target.to_bits()) { return false; }
                let both = self.presence_opacity_track(i).is_some();
                self.set_presence_pair(i, at0, at1)
                    && self.store.set_spring_lanes(id, of(prop::PRESENCE), &[there])
                    && (!both || self.store.set_spring_lanes(id, of(prop::PRESENCE_OPACITY), &[shows]))
            }
        }
    }
}

#[cfg(test)]
#[path = "pose_tests.rs"]
mod tests;
