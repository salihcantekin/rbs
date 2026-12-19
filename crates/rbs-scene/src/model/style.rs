//! How an item's picture is shaped, framed and filled on the canvas (ADR-0053,
//! ADR-0214, ADR-0274).

/// The outline of an item's picture inside its box (ADR-0053).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// The box, with rounded corners of `radius` box units (0: square corners). A radius
    /// larger than half the shorter side is drawn as half the shorter side.
    Rectangle {
        /// Corner radius, not negative.
        radius: f32,
    },
    /// The largest circle centred in the box.
    Circle,
    /// The ellipse that fills the box.
    Ellipse,
    /// An isosceles triangle with its tip on the top edge of the box and its base
    /// along the bottom.
    Triangle,
    /// An arrow pointing toward the right edge of the box.
    Arrow,
}

impl Default for Shape {
    fn default() -> Self {
        Self::Rectangle { radius: 0.0 }
    }
}

/// A line drawn inside the edge of an item's shape (ADR-0053).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    /// Width in box units, more than 0.
    pub width: f32,
    /// sRGB colour with straight alpha: red, green, blue, alpha. With a `gradient`, the
    /// colour the gradient starts with.
    pub color: [u8; 4],
    /// A linear gradient from `color` to the gradient's end colour (ADR-0214); `None`
    /// draws `color` alone.
    pub gradient: Option<BorderGradient>,
}

impl Border {
    /// A solid border of `width` box units in `color` (sRGB, straight alpha).
    pub const fn new(width: f32, color: [u8; 4]) -> Self {
        Self {
            width,
            color,
            gradient: None,
        }
    }

    /// The same border with `gradient` (ADR-0214).
    pub const fn with_gradient(mut self, gradient: Option<BorderGradient>) -> Self {
        self.gradient = gradient;
        self
    }
}

/// The end of a border's two-colour linear gradient (ADR-0214). The gradient runs across
/// the item's whole box from the border colour to `color2`, in sRGB with straight alpha,
/// like the colour source's gradient (ADR-0074).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderGradient {
    /// The end colour, sRGB with straight alpha.
    pub color2: [u8; 4],
    /// Direction in degrees, -360 to 360: 0 runs top to bottom, 90 left to right.
    pub angle: f32,
    /// A motion of the gradient (ADR-0214 phase 2); `None` keeps it still.
    pub motion: Option<GradientMotion>,
}

/// How a border gradient moves: its colours slide along the axis and back, or its
/// angle turns, at `speed` (ADR-0214 decisions 10 and 11).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientMotion {
    /// What moves.
    pub kind: MotionKind,
    /// Slide: cycles per second, [`MIN_SLIDE_SPEED`] to [`MAX_SLIDE_SPEED`]. Rotate:
    /// degrees per second, [`MIN_ROTATE_SPEED`] to [`MAX_ROTATE_SPEED`].
    pub speed: f32,
}

/// What a moving gradient does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionKind {
    /// The colours run along the gradient axis and back again.
    Slide,
    /// The gradient's angle turns.
    Rotate,
}

/// Slowest and fastest slide, in cycles per second.
pub const MIN_SLIDE_SPEED: f32 = 0.05;
/// See [`MIN_SLIDE_SPEED`].
pub const MAX_SLIDE_SPEED: f32 = 4.0;
/// Slowest and fastest rotation, in degrees per second.
pub const MIN_ROTATE_SPEED: f32 = 5.0;
/// See [`MIN_ROTATE_SPEED`].
pub const MAX_ROTATE_SPEED: f32 = 360.0;

impl GradientMotion {
    /// A motion of `kind` at `speed`.
    pub const fn new(kind: MotionKind, speed: f32) -> Self {
        Self { kind, speed }
    }

    /// The speed a new motion of `kind` starts at.
    pub const fn default_speed(kind: MotionKind) -> f32 {
        match kind {
            MotionKind::Slide => 0.25,
            MotionKind::Rotate => 45.0,
        }
    }

    /// True if the speed is finite and in the range of its kind.
    pub fn is_valid(&self) -> bool {
        let (lo, hi) = match self.kind {
            MotionKind::Slide => (MIN_SLIDE_SPEED, MAX_SLIDE_SPEED),
            MotionKind::Rotate => (MIN_ROTATE_SPEED, MAX_ROTATE_SPEED),
        };
        self.speed.is_finite() && (lo..=hi).contains(&self.speed)
    }
}

/// Thinnest and widest border, in box units.
pub const MIN_BORDER_WIDTH: f32 = 1.0;
/// See [`MIN_BORDER_WIDTH`].
pub const MAX_BORDER_WIDTH: f32 = 1024.0;
/// Largest corner radius, in box units (the largest canvas side).
pub const MAX_CORNER_RADIUS: f32 = 16_384.0;

/// Largest absolute gradient angle in degrees (the colour source's limit).
pub const MAX_GRADIENT_ANGLE: f32 = 360.0;

impl BorderGradient {
    /// A gradient to `color2` at `angle` degrees.
    pub const fn new(color2: [u8; 4], angle: f32) -> Self {
        Self {
            color2,
            angle,
            motion: None,
        }
    }

    /// The same gradient with `motion` (ADR-0214 phase 2).
    pub const fn with_motion(mut self, motion: Option<GradientMotion>) -> Self {
        self.motion = motion;
        self
    }

    /// True if the angle is finite and within [`MAX_GRADIENT_ANGLE`], and the motion
    /// is valid.
    pub fn is_valid(&self) -> bool {
        self.angle.is_finite()
            && self.angle.abs() <= MAX_GRADIENT_ANGLE
            && self.motion.is_none_or(|m| m.is_valid())
    }
}

/// A shadow under an item's shape (ADR-0053). Saved and validated; drawn from a later
/// step of ADR-0053 on.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    /// Offset in box units, x right and y down.
    pub offset: [f32; 2],
    /// Blur radius in box units, not negative.
    pub blur: f32,
    /// sRGB colour with straight alpha.
    pub color: [u8; 4],
}

impl Shadow {
    /// A shadow.
    pub const fn new(offset: [f32; 2], blur: f32, color: [u8; 4]) -> Self {
        Self {
            offset,
            blur,
            color,
        }
    }
}

/// A fill of an item's box under its picture, inside its shape (ADR-0274). Drawn in box
/// space, so it stays still while a scrolling picture moves across it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Background {
    /// sRGB colour with straight alpha. With a `gradient`, the colour it starts with.
    pub color: [u8; 4],
    /// A linear gradient from `color` to the gradient's end colour, the border's model
    /// (ADR-0214); `None` fills with `color` alone.
    pub gradient: Option<BorderGradient>,
}

impl Background {
    /// A solid background in `color` (sRGB, straight alpha).
    pub const fn new(color: [u8; 4]) -> Self {
        Self {
            color,
            gradient: None,
        }
    }

    /// The same background with `gradient`.
    pub const fn with_gradient(mut self, gradient: Option<BorderGradient>) -> Self {
        self.gradient = gradient;
        self
    }
}

/// How an item's picture is shaped and framed on the canvas (ADR-0053). Lengths are in
/// the item's box units (those of [`Layout::size`](super::Layout::size)), so the shape scales, rotates and
/// flips with the picture. The default draws the picture as it is.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ItemStyle {
    /// The outline.
    pub shape: Shape,
    /// A line inside the outline's edge.
    pub border: Option<Border>,
    /// A shadow under the shape.
    pub shadow: Option<Shadow>,
    /// A fill of the box under the picture (ADR-0274).
    pub background: Option<Background>,
}

impl ItemStyle {
    /// A style with `shape` and no border.
    pub const fn new(shape: Shape) -> Self {
        Self {
            shape,
            border: None,
            shadow: None,
            background: None,
        }
    }

    /// The same style with `border`.
    pub const fn with_border(mut self, border: Option<Border>) -> Self {
        self.border = border;
        self
    }

    /// The same style with `shadow`.
    pub const fn with_shadow(mut self, shadow: Option<Shadow>) -> Self {
        self.shadow = shadow;
        self
    }

    /// The same style with `background` (ADR-0274).
    pub const fn with_background(mut self, background: Option<Background>) -> Self {
        self.background = background;
        self
    }

    /// True if it is the default: no rounding, no border, no shadow, no background.
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// Lengths multiplied by `factor` (ADR-0110). A factor of 1, or one that is not
    /// finite and positive, leaves the style unchanged.
    pub fn scaled(self, factor: f32) -> Self {
        if !(factor.is_finite() && factor > 0.0) || factor == 1.0 {
            return self;
        }
        let mut out = self;
        if let Shape::Rectangle { radius } = &mut out.shape {
            *radius *= factor;
        }
        if let Some(b) = &mut out.border {
            b.width *= factor;
        }
        if let Some(sh) = &mut out.shadow {
            sh.offset = sh.offset.map(|v| v * factor);
            sh.blur *= factor;
        }
        out
    }

    /// True if every length is finite, radius and blur are not negative, the radius is at
    /// most [`MAX_CORNER_RADIUS`], and a border is from [`MIN_BORDER_WIDTH`] to
    /// [`MAX_BORDER_WIDTH`] wide.
    pub fn is_valid(&self) -> bool {
        let shape = match self.shape {
            Shape::Rectangle { radius } => {
                radius.is_finite() && (0.0..=MAX_CORNER_RADIUS).contains(&radius)
            }
            Shape::Circle | Shape::Ellipse | Shape::Triangle | Shape::Arrow => true,
        };
        let border = self.border.is_none_or(|b| {
            b.width.is_finite()
                && (MIN_BORDER_WIDTH..=MAX_BORDER_WIDTH).contains(&b.width)
                && b.gradient.is_none_or(|g| g.is_valid())
        });
        let shadow = self.shadow.is_none_or(|s| {
            s.offset.iter().all(|v| v.is_finite()) && s.blur.is_finite() && s.blur >= 0.0
        });
        let background = self
            .background
            .is_none_or(|b| b.gradient.is_none_or(|g| g.is_valid()));
        shape && border && shadow && background
    }
}
