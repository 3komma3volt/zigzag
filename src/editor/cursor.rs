//! The cursors a tool asks for over the canvas, by what they show: the
//! window draws them (the studio paints its own, after VectorCraft's).

use super::icon::Icon;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    Pen(&'static str),
    Cross(Option<Icon>),
    /// Direct Selection's arrow; `true` over a point or handle.
    Hollow(bool),
    /// A filled square marks an anchor on a selected path.
    DirectAnchorSelected,
    /// A rounded corner beside the arrow marks a radius widget.
    CornerRadius,
    /// Rotate, the arrow facing `angle` (radians, screen y down).
    Rotate(f32),
    /// The Brush: a circle as wide as the line it paints (radius, points).
    Brush(f32),
    /// The Anchor Point tool: a caret, its tip on the hotspot.
    Convert,
    /// Reshaping a segment: the caret with a small curve beside it.
    Reshape,
    /// Illustrator's cursor for dragging a copy (Option with the Selection
    /// tool): the black arrow, and a white one behind it.
    Copy,
}
