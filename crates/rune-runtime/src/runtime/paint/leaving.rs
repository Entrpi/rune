//! What the painter says about the group that moves ([`rune_present::away`]).

#![forbid(unsafe_code)]

use rune_motion::{Mover, NodeId};
use rune_present::away::Home;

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
    /// What it is scaled about, in the window's pixels at offset zero.
    pub anchor: [f32; 2],
}

/// What moves in the frame just painted.
#[derive(Clone, Debug, PartialEq)]
pub struct Moving {
    /// The one group that moves as a whole, or the one asked about, what moves it, and whether it could
    /// go.
    pub group: Option<(NodeId, Mover, Result<Picture, Home>)>,
    /// Something else moves that belongs with it, or might.
    pub others: bool,
}
