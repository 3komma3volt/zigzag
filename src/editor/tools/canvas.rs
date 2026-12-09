//! What the canvas tool keeps between frames (moved from the studio's
//! `canvas.rs`).


/// How stitches are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StitchView {
    /// Shaded thread, close to how it will look sewn.
    #[default]
    Thread,
    /// Thin lines and needle points in a color that stands out from the
    /// fabric: shows stitch direction and type at a glance.
    Lines,
    /// No stitches: the objects as flat shapes (see `shapes_view`).
    Shapes,
}

impl StitchView {
    /// How stitches are drawn where only stitches can be (a stitch-out, a
    /// design being sent): as thread, with Shapes the canvas's view.
    pub fn of_stitches(self) -> StitchView {
        match self {
            StitchView::Shapes => StitchView::Thread,
            v => v,
        }
    }
}
