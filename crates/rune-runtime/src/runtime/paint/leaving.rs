//! What the painter says about the groups that move ([`rune_present::away`]).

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
    /// It only fades, and this part of it is all there is to see, in one colour: a bit of it will do.
    pub plain: Option<[i32; 4]>,
    /// The [veil](Shows::Veil) it is under.
    pub veil: Option<NodeId>,
}

/// What a group that moves shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shows {
    Picture(Picture),
    /// Nothing itself. It only fades those under it.
    Veil,
    /// Nothing any more: the app has it gone.
    Nothing,
}

/// What moves in the frame just painted.
#[derive(Clone, Debug, PartialEq)]
pub struct Moving {
    /// The groups that move as wholes, in the order they are painted, or the ones asked about, in theirs:
    /// what moves each, and what it shows if it could go.
    pub groups: Vec<(NodeId, Mover, Result<Shows, Home>)>,
    /// Something else moves that belongs with them, or might.
    pub others: bool,
}
