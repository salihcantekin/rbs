//! The lines of a cursor file.

/// The first line: which recording picture the positions belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// The canvas whose recording this track follows (`"main"` in v1).
    pub canvas: String,
    /// The master file's size in pixels.
    pub size: [u32; 2],
    /// The master's frame duration, `"num/den"` seconds.
    pub frame_duration: String,
}

/// A mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Button {
    /// The primary button.
    Left,
    /// The secondary button.
    Right,
    /// The wheel button.
    Middle,
    /// The first side button.
    Back,
    /// The second side button.
    Forward,
}

impl Button {
    /// The name written in the file.
    pub const fn as_str(self) -> &'static str {
        match self {
            Button::Left => "left",
            Button::Right => "right",
            Button::Middle => "middle",
            Button::Back => "back",
            Button::Forward => "forward",
        }
    }

    /// The button for a name in the file.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "left" => Button::Left,
            "right" => Button::Right,
            "middle" => Button::Middle,
            "back" => Button::Back,
            "forward" => Button::Forward,
            _ => return None,
        })
    }
}

/// Where the pointer is, and whether the cursor is drawn there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Position {
    /// Master pixels, rounded to 0.01.
    pub x: f64,
    /// Master pixels, rounded to 0.01.
    pub y: f64,
    /// Whether the cursor is visible at this point (ADR-0247 decision 3).
    pub v: bool,
}

/// A cursor shape, written once before its first use.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeDef {
    /// The id the `shape` lines use, `s1`, `s2`, ...
    pub id: String,
    /// The PNG's file name inside the `<stem>.cursors/` folder.
    pub png: String,
    /// Size in the cursor's points.
    pub size: [f32; 2],
    /// Hot spot in points from the top-left.
    pub hot: [f32; 2],
    /// PNG pixels per point.
    pub scale: f32,
    /// A standard cursor's name, when the OS tells it.
    pub name: Option<String>,
    /// The OS cursor inverts pixels under it in places.
    pub invert: bool,
}

/// One line after the header. Every `t` is nanoseconds from the manifest's `t0`.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// A position on the 4 ms grid, written only when the position or `v` changed.
    Move {
        /// Time from `t0`, ns.
        t: u64,
        /// Where.
        at: Position,
    },
    /// A button went down.
    Down {
        /// Time from `t0`, ns.
        t: u64,
        /// Which button.
        button: Button,
        /// Where.
        at: Position,
    },
    /// A button went up.
    Up {
        /// Time from `t0`, ns.
        t: u64,
        /// Which button.
        button: Button,
        /// Where.
        at: Position,
    },
    /// The wheel turned.
    Wheel {
        /// Time from `t0`, ns.
        t: u64,
        /// Horizontal and vertical steps as the OS reports them.
        delta: [f32; 2],
        /// Where.
        at: Position,
    },
    /// The cursor shape changed to the shape with this id.
    Shape {
        /// Time from `t0`, ns.
        t: u64,
        /// A [`ShapeDef::id`] written earlier.
        id: String,
    },
    /// A new shape, written once before its first `Shape` line.
    ShapeDef(ShapeDef),
    /// The OS hid or showed the cursor (only where the platform tells it).
    Hidden {
        /// Time from `t0`, ns.
        t: u64,
        /// Whether the OS hides the cursor from now on.
        hidden: bool,
    },
    /// The writer lost pointer samples or events here.
    Gap {
        /// Time from `t0`, ns.
        t: u64,
        /// How many were lost.
        n: u64,
    },
}
