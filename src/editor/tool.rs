//! The tools of the canvas (the tool strip's), by name.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Tool {
    Select,
    /// Illustrator's Direct Selection: points, handles and segments.
    Direct,
    /// Lasso (Q): draw a loop round points, or round objects, to select
    /// them.
    Lasso,
    /// Drag to pan the view.
    Hand,
    Angle,
    /// Draw shapes, lines or manual stitches point by point.
    Pen,
    /// Curvature (Shift+`): click points and the curve runs smoothly
    /// through them, with no handles to drag.
    Curvature,
    /// Satin Column (Shift+P): click one edge, then the other, and on
    /// down it; each pair is a stitch across (a rung).
    Column,
    /// Illustrator's Anchor Point tool (Shift+C): convert points, pull out
    /// or take in handles, bend segments.
    Anchor,
    /// Add Anchor Point (+): click a path's outline to add a point there.
    AddAnchor,
    /// Delete Anchor Point (-): click a point to take it out.
    DeleteAnchor,
    /// Paint a smoothed line (satin or run).
    Brush,
    /// VectorCraft's Pencil: draw freehand and it comes out a smooth path;
    /// with Fill on (the default), a filled shape, closed if it wasn't.
    Pencil,
    /// Blob Brush (Shift+B): paint a filled shape, which joins the fills
    /// in the same thread that it touches.
    Blob,
    /// Smooth: drag along a selected path to take the wobble out of it.
    Smooth,
    /// Path Eraser: drag across a selected path to cut that part away.
    PathEraser,
    /// Join: scrub between two open ends to join them.
    Join,
    /// Shape Builder (Shift+M): drag across the parts of overlapping
    /// shapes to make one shape of them; Alt takes a part away.
    ShapeBuilder,
    /// Paint Bucket (Shift+K): click inside an area that shapes or lines
    /// enclose (a face inside a traced outline) to make a filled shape of
    /// it, as Photoshop's bucket pours into it.
    PaintBucket,
    /// Knife (K): draw a cut across shapes, open lines or satin columns.
    Knife,
    /// Scissors: click a path to cut it there.
    Scissors,
    /// Eraser (Shift+E): rub out part of shapes and lines.
    Eraser,
    /// Rectangle, Ellipse, Polygon, Star and Line.
    Shape,
    /// Rotate (Shift+R): turn the selection about a point you place.
    Rotate,
    Measure,
    /// Eyedropper (E): click an object to give the selection its thread
    /// and stitch settings.
    Eyedropper,
    /// Not a mode: opens the Add Text window.
    Text,
    /// Type on a Path: click a path to put text along it.
    TypeOnPath,
}

impl Tool {
    /// Whether it types text on the canvas.
    pub fn types(self) -> bool {
        matches!(self, Tool::Text | Tool::TypeOnPath)
    }
}
