//! The kinds of argument a message takes (ADR-0215 decision 5).
//!
//! Each kind has a parameter type of the same name, which the generated constructors
//! take as `impl Into<…>`, so a call site passes a `&str`, a `u32` or a `Duration`
//! directly and cannot pass a number where a name belongs.

use std::fmt::Display;

use super::Message as Msg;

/// What kind of value an argument holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Text the user typed (a source, scene or file name), inserted as it is.
    Name,
    /// A whole number that picks the plural form; at most one per message.
    Count,
    /// Any other whole number.
    Int,
    /// A decimal, formatted by the locale.
    Number,
    /// A length of time.
    Duration,
    /// A size in bytes.
    Bytes,
    /// A key chord, shown with the platform's key names.
    Shortcut,
    /// A file or folder path, as it is.
    Path,
    /// Text from the operating system or a library, inserted as it is.
    Detail,
    /// Another message, rendered first.
    Message,
}

/// One argument's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arg {
    /// See [`Kind::Name`].
    Name(String),
    /// See [`Kind::Count`].
    Count(u64),
    /// See [`Kind::Int`].
    Int(i64),
    /// See [`Kind::Number`].
    Number(Decimal),
    /// See [`Kind::Duration`]; milliseconds.
    Duration(u64),
    /// See [`Kind::Bytes`].
    Bytes(u64),
    /// See [`Kind::Shortcut`].
    Shortcut(String),
    /// See [`Kind::Path`].
    Path(String),
    /// See [`Kind::Detail`].
    Detail(String),
    /// See [`Kind::Message`].
    Message(Box<Msg>),
}

impl Arg {
    /// The argument's kind.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Arg::Name(_) => Kind::Name,
            Arg::Count(_) => Kind::Count,
            Arg::Int(_) => Kind::Int,
            Arg::Number(_) => Kind::Number,
            Arg::Duration(_) => Kind::Duration,
            Arg::Bytes(_) => Kind::Bytes,
            Arg::Shortcut(_) => Kind::Shortcut,
            Arg::Path(_) => Kind::Path,
            Arg::Detail(_) => Kind::Detail,
            Arg::Message(_) => Kind::Message,
        }
    }
}

/// A decimal held as an integer and a count of decimals, so a message stays `Eq`:
/// `Decimal { value: 125, decimals: 1 }` is 12.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decimal {
    /// The value times ten to the power of `decimals`.
    pub value: i64,
    /// How many decimals are shown.
    pub decimals: u8,
}

impl Decimal {
    /// `value` rounded to `decimals` decimals (at most 9). Not a number is 0.
    #[must_use]
    pub fn new(value: f64, decimals: u8) -> Self {
        let decimals = decimals.min(9);
        let scaled = (value * 10f64.powi(i32::from(decimals))).round();
        // `as` saturates on overflow and maps NaN to 0, which is what a shown number
        // wants.
        #[allow(clippy::cast_possible_truncation)]
        let value = scaled as i64;
        Self { value, decimals }
    }
}

macro_rules! text_param {
    ($(#[$doc:meta])* $ty:ident, $variant:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $ty(pub String);

        impl From<String> for $ty {
            fn from(s: String) -> Self {
                Self(s)
            }
        }

        impl<T: Display + ?Sized> From<&T> for $ty {
            fn from(s: &T) -> Self {
                Self(s.to_string())
            }
        }

        impl From<$ty> for Arg {
            fn from(p: $ty) -> Self {
                Arg::$variant(p.0)
            }
        }
    };
}

text_param!(
    /// The parameter of a [`Kind::Name`] argument.
    Name,
    Name
);
text_param!(
    /// The parameter of a [`Kind::Shortcut`] argument.
    Shortcut,
    Shortcut
);
text_param!(
    /// The parameter of a [`Kind::Detail`] argument: anything `Display`, such as an
    /// I/O error.
    Detail,
    Detail
);

/// The parameter of a [`Kind::Path`] argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathText(pub String);

impl From<&std::path::Path> for PathText {
    fn from(p: &std::path::Path) -> Self {
        Self(p.display().to_string())
    }
}

impl From<&std::path::PathBuf> for PathText {
    fn from(p: &std::path::PathBuf) -> Self {
        Self(p.display().to_string())
    }
}

impl From<std::path::PathBuf> for PathText {
    fn from(p: std::path::PathBuf) -> Self {
        Self(p.display().to_string())
    }
}

impl From<&str> for PathText {
    fn from(p: &str) -> Self {
        Self(p.to_owned())
    }
}

impl From<String> for PathText {
    fn from(p: String) -> Self {
        Self(p)
    }
}

impl From<&String> for PathText {
    fn from(p: &String) -> Self {
        Self(p.clone())
    }
}

impl From<PathText> for Arg {
    fn from(p: PathText) -> Self {
        Arg::Path(p.0)
    }
}

/// The parameter of a [`Kind::Count`] argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Count(pub u64);

/// The parameter of a [`Kind::Int`] argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Int(pub i64);

/// The parameter of a [`Kind::Bytes`] argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bytes(pub u64);

macro_rules! unsigned_from {
    ($ty:ident: $($from:ty),*) => {$(
        impl From<$from> for $ty {
            fn from(n: $from) -> Self {
                Self(u64::try_from(n).unwrap_or(u64::MAX))
            }
        }

        impl From<&$from> for $ty {
            fn from(n: &$from) -> Self {
                Self::from(*n)
            }
        }
    )*};
}

unsigned_from!(Count: u8, u16, u32, u64, usize);
unsigned_from!(Bytes: u32, u64, usize);

macro_rules! signed_from {
    ($($from:ty),*) => {$(
        impl From<$from> for Int {
            fn from(n: $from) -> Self {
                Self(i64::try_from(n).unwrap_or(i64::MAX))
            }
        }

        impl From<&$from> for Int {
            fn from(n: &$from) -> Self {
                Self::from(*n)
            }
        }
    )*};
}

signed_from!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl From<Count> for Arg {
    fn from(p: Count) -> Self {
        Arg::Count(p.0)
    }
}

impl From<Int> for Arg {
    fn from(p: Int) -> Self {
        Arg::Int(p.0)
    }
}

impl From<Bytes> for Arg {
    fn from(p: Bytes) -> Self {
        Arg::Bytes(p.0)
    }
}

impl From<Decimal> for Arg {
    fn from(p: Decimal) -> Self {
        Arg::Number(p)
    }
}

/// The parameter of a [`Kind::Duration`] argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DurationParam(pub std::time::Duration);

impl From<std::time::Duration> for DurationParam {
    fn from(d: std::time::Duration) -> Self {
        Self(d)
    }
}

impl From<DurationParam> for Arg {
    fn from(p: DurationParam) -> Self {
        Arg::Duration(u64::try_from(p.0.as_millis()).unwrap_or(u64::MAX))
    }
}

/// The parameter of a [`Kind::Message`] argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageParam(pub Msg);

impl From<Msg> for MessageParam {
    fn from(m: Msg) -> Self {
        Self(m)
    }
}

impl From<MessageParam> for Arg {
    fn from(p: MessageParam) -> Self {
        Arg::Message(Box::new(p.0))
    }
}

/// The parameter type of each kind, by the kind's name, for the table macro.
pub mod param {
    pub use super::Bytes;
    pub use super::Count;
    pub use super::Decimal as Number;
    pub use super::Detail;
    pub use super::DurationParam as Duration;
    pub use super::Int;
    pub use super::MessageParam as Message;
    pub use super::Name;
    pub use super::PathText as Path;
    pub use super::Shortcut;
}
