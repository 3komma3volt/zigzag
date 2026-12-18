//! Bars over the canvas, as data: the bar a drawing tool shows at the top
//! of the canvas (the Pen's kind of path, the Brush's width, a shape's
//! corners), and the task bar under the selection, said as what they hold
//! rather than drawn. A window draws them its own way, and hands back what
//! was changed in them as a [`Change`].

use crate::editor::icon::Icon;

/// A tool's bar: its options, left to right.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    /// Whose bar this is ("brush", "pen"): it names its parts too.
    pub id: &'static str,
    pub items: Vec<Item>,
}

/// One of a bar's options.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// One of several, as words side by side.
    Words {
        id: &'static str,
        options: Vec<String>,
        chosen: usize,
    },
    /// One of several, as icons.
    Icons {
        id: &'static str,
        options: Vec<IconOption>,
        chosen: usize,
    },
    /// A number typed or dragged.
    Number(Number),
    /// A number from little to much, with no figure shown.
    Slider {
        id: &'static str,
        label: String,
        value: f64,
        /// What it starts as, to go back to.
        home: f64,
        range: (f64, f64),
        tip: String,
    },
    /// One of several in a menu, the one chosen shown on its button (the
    /// stitch type). None chosen: the selection's are mixed.
    Menu {
        id: &'static str,
        /// What it is ("Stitch type"), for those who can't see it.
        name: String,
        /// What its button says.
        label: String,
        options: Vec<MenuOption>,
        chosen: Option<usize>,
    },
    /// Stitch types as their icons, one of them chosen.
    Kinds {
        id: &'static str,
        kinds: Vec<crate::params::Kind>,
        chosen: Option<usize>,
    },
    /// A thread, as its color: clicked to change it.
    Thread {
        id: &'static str,
        /// What it is ("Thread color"), for those who can't see it.
        name: String,
        /// None: several threads, no one to show.
        color: Option<[u8; 3]>,
        /// An outline's thread, shown as a ring rather than a filled
        /// swatch.
        ring: bool,
        tip: String,
    },
    /// A font, picked from those there are.
    Font { id: &'static str, font: String },
    /// On or off, as a word in its style (a bold B, an italic I).
    Toggle {
        id: &'static str,
        text: String,
        style: Emphasis,
        on: bool,
        tip: String,
    },
    /// Something to do, as its icon.
    Action {
        id: &'static str,
        icon: Icon,
        name: String,
        tip: Option<String>,
    },
    /// A shape's outline: adds one, or (with one) opens and closes the
    /// outline's row of the task bar, shown in the outline's thread.
    Outline {
        id: &'static str,
        on: bool,
        thread: Option<[u8; 3]>,
        open: bool,
    },
    /// A line between groups of items.
    Separator,
}

impl Item {
    /// What a change to it is known by (none for a separator). (For a
    /// window that isn't egui's, and tests: this one's knows its items.)
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn id(&self) -> &'static str {
        match self {
            Item::Words { id, .. }
            | Item::Icons { id, .. }
            | Item::Slider { id, .. }
            | Item::Menu { id, .. }
            | Item::Kinds { id, .. }
            | Item::Thread { id, .. }
            | Item::Font { id, .. }
            | Item::Toggle { id, .. }
            | Item::Action { id, .. }
            | Item::Outline { id, .. } => id,
            Item::Number(n) => n.id,
            Item::Separator => "",
        }
    }
}

/// One of an [`Item::Menu`].
#[derive(Clone, Debug, PartialEq)]
pub struct MenuOption {
    pub name: String,
    pub icon: MenuIcon,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MenuIcon {
    Kind(crate::params::Kind),
    Brush(crate::stitch::satin::SatinBrush),
}

/// How an [`Item::Toggle`]'s word is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emphasis {
    Bold,
    Italic,
}

/// One of an [`Item::Icons`].
#[derive(Clone, Debug, PartialEq)]
pub struct IconOption {
    pub icon: Icon,
    pub name: String,
    /// Said when the pointer rests on it, if more than its name.
    pub tip: Option<String>,
}

/// An [`Item::Number`].
#[derive(Clone, Debug, PartialEq)]
pub struct Number {
    pub id: &'static str,
    pub label: String,
    pub value: f64,
    pub range: (f64, f64),
    /// How much dragging changes it, per point.
    pub speed: f64,
    pub unit: Unit,
    pub tip: Option<String>,
    /// What it is, for those who can't see it, when there's no label.
    pub name: Option<String>,
    /// Taken only once it's let go of or typed in, not while it's
    /// dragged or typed (and a value past its range is left as it is).
    pub late: bool,
}

impl Number {
    /// A number labelled `label`, taken as it changes.
    pub fn new(
        id: &'static str,
        label: &str,
        value: f64,
        range: (f64, f64),
        speed: f64,
        unit: Unit,
    ) -> Self {
        Number {
            id,
            label: label.into(),
            value,
            range,
            speed,
            unit,
            tip: None,
            name: None,
            late: false,
        }
    }

    pub fn tip(self, tip: &str) -> Self {
        Number { tip: Some(tip.into()), ..self }
    }
}

/// What an [`Item::Number`] counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Whole things (a polygon's sides).
    Count,
    /// Millimetres, shown as such to one decimal.
    Mm,
    /// A length shown in the units chosen in View › Units.
    Length,
    /// A percentage, in whole percent.
    Percent,
    /// An angle, in whole degrees.
    Degrees,
}

/// Something changed in a bar: the item (by its id) and what to.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// The option at this place was chosen.
    Choose(&'static str, usize),
    /// The number is now this.
    Set(&'static str, f64),
    /// It was clicked.
    Press(&'static str),
    /// It's on, or off.
    Toggle(&'static str, bool),
    /// The words are now these (a font's name).
    Text(&'static str, String),
}
