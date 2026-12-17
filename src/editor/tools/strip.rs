//! The tools as the tool strip shows them: in groups (Illustrator's: a
//! slot shows the one last used, the rest in its flyout), in the strip's
//! order. Every window lays its tools out from these.

use crate::editor::icon::Icon;
use crate::editor::tool::Tool;
use crate::i18n::tr;

/// One tool of a group: (tool, name, key, icon). (Its name is translated
/// where it's shown, as `trc("tool", name)`, like the names in
/// `commands::TOOLS`; "Tool" is put after it there.)
pub type Entry = (Tool, &'static str, &'static str, Icon);

/// The tools that select parts of things: points, by hand or by a loop.
pub const DIRECT_GROUP: [Entry; 2] = [
    (Tool::Direct, "Direct Selection", "A", Icon::Direct),
    (Tool::Lasso, "Lasso", "Q", Icon::Lasso),
];

/// Illustrator's Pen group, and its Curvature tool.
pub const PEN_GROUP: [Entry; 6] = [
    (Tool::Pen, "Pen", "P", Icon::Pen),
    (Tool::Curvature, "Curvature", "Shift+`", Icon::Curvature),
    (Tool::Column, "Satin Column", "Shift+P", Icon::Column),
    (Tool::AddAnchor, "Add Anchor Point", "+", Icon::PenAdd),
    (
        Tool::DeleteAnchor,
        "Delete Anchor Point",
        "-",
        Icon::PenDelete,
    ),
    (Tool::Anchor, "Anchor Point", "Shift+C", Icon::AnchorPoint),
];

/// VectorCraft's Brush group: the brushes and the path clean-up tools.
pub const BRUSH_GROUP: [Entry; 6] = [
    (Tool::Brush, "Brush", "B", Icon::Brush),
    (Tool::Pencil, "Pencil", "", Icon::Pencil),
    (Tool::Blob, "Blob Brush", "Shift+B", Icon::BlobBrush),
    (Tool::Smooth, "Smooth", "", Icon::Smooth),
    (Tool::PathEraser, "Path Eraser", "", Icon::PathEraser),
    (Tool::Join, "Join", "", Icon::Join),
];

/// The tools that make shapes out of shapes: joining their parts, filling
/// what they enclose, and cutting them.
pub const BUILD_GROUP: [Entry; 5] = [
    (Tool::ShapeBuilder, "Shape Builder", "Shift+M", Icon::ShapeBuilder),
    (Tool::PaintBucket, "Paint Bucket", "Shift+K", Icon::PaintBucket),
    (Tool::Eraser, "Eraser", "Shift+E", Icon::Eraser),
    (Tool::Scissors, "Scissors", "", Icon::Scissors),
    (Tool::Knife, "Knife", "K", Icon::Knife),
];

/// Illustrator's Eyedropper group: the tools that read the design.
pub const SAMPLE_GROUP: [Entry; 2] = [
    (Tool::Eyedropper, "Eyedropper", "E", Icon::Eyedropper),
    (Tool::Measure, "Measure", "I", Icon::Measure),
];

/// Text, anywhere or along a path.
pub const TYPE_GROUP: [Entry; 2] = [
    (Tool::Text, "Type", "T", Icon::Text),
    (Tool::TypeOnPath, "Type on a Path", "", Icon::TypeOnPath),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Direct,
    Pen,
    Shape,
    Brush,
    Build,
    Sample,
    Type,
}

impl Group {
    /// The groups of tools (the shapes' is of kinds of one tool).
    pub const OF_TOOLS: [Group; 6] = [
        Group::Direct,
        Group::Pen,
        Group::Brush,
        Group::Build,
        Group::Sample,
        Group::Type,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Group::Direct => tr("Direct Selection Tools"),
            Group::Pen => tr("Pen Tools"),
            Group::Shape => tr("Shape Tools"),
            Group::Brush => tr("Brush Tools"),
            Group::Build => tr("Shape Builder Tools"),
            Group::Sample => tr("Eyedropper Tools"),
            Group::Type => tr("Type Tools"),
        }
    }

    /// Its tools, in the flyout's order.
    pub fn tools(self) -> &'static [Entry] {
        match self {
            Group::Direct => &DIRECT_GROUP,
            Group::Pen => &PEN_GROUP,
            Group::Brush => &BRUSH_GROUP,
            Group::Build => &BUILD_GROUP,
            Group::Sample => &SAMPLE_GROUP,
            Group::Type => &TYPE_GROUP,
            Group::Shape => &[],
        }
    }

    /// The group `t` is in, if it's in one.
    pub fn of(t: Tool) -> Option<Group> {
        Self::OF_TOOLS
            .into_iter()
            .find(|g| g.tools().iter().any(|e| e.0 == t))
    }
}

/// The tool of group `g` that its slot in the tool strip shows.
pub fn slot(vt: &mut super::view_tools::ViewTools, g: Group) -> Option<&mut Tool> {
    match g {
        Group::Direct => Some(&mut vt.direct_slot),
        Group::Pen => Some(&mut vt.pen_slot),
        Group::Brush => Some(&mut vt.brush_slot),
        Group::Build => Some(&mut vt.build_slot),
        Group::Sample => Some(&mut vt.sample_slot),
        Group::Type => Some(&mut vt.type_slot),
        Group::Shape => None,
    }
}

/// Read-only version of [`slot`]: the tool currently shown in `g`'s slot.
pub fn slot_tool(vt: &super::view_tools::ViewTools, g: Group) -> Tool {
    match g {
        Group::Direct => vt.direct_slot,
        Group::Pen => vt.pen_slot,
        Group::Brush => vt.brush_slot,
        Group::Build => vt.build_slot,
        Group::Sample => vt.sample_slot,
        Group::Type => vt.type_slot,
        Group::Shape => Tool::Shape,
    }
}

/// One place in the tool strip: a tool alone, or a group of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Tool(Tool, &'static str, Icon),
    Group(Group),
}

/// The tool strip, top to bottom.
pub const STRIP: [Slot; 11] = [
    Slot::Tool(Tool::Select, "Select", Icon::Select),
    Slot::Group(Group::Direct),
    Slot::Tool(Tool::Hand, "Hand", Icon::Hand),
    Slot::Group(Group::Pen),
    Slot::Group(Group::Brush),
    Slot::Group(Group::Shape),
    Slot::Tool(Tool::Rotate, "Rotate", Icon::RotateTool),
    Slot::Group(Group::Build),
    Slot::Tool(Tool::Angle, "Fill Angle", Icon::Angle),
    Slot::Group(Group::Sample),
    Slot::Group(Group::Type),
];
