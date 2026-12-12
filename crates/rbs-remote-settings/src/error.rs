//! Why a settings file, a key file, a port or an access token is refused. Each kind
//! keeps the sentence the window and `rbs-cli` showed before these types existed;
//! callers show the text at the UI edge.

use std::fmt;
use std::path::PathBuf;

use crate::MIN_PORT;

/// Why a port cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortError {
    /// The text is not a port number.
    NotANumber,
    /// Below [`MIN_PORT`]: the port given.
    TooLow(u16),
}

impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Use a port from {MIN_PORT} to 65535.")
    }
}

impl std::error::Error for PortError {}

/// Why an access token cannot be made or put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenError {
    /// The name is empty.
    NoName,
    /// The name is longer than [`MAX_NAME`](crate::MAX_NAME) characters.
    NameTooLong,
    /// The name holds a tab, a line break or another control character.
    ControlCharacter,
    /// The name is the AI tools token's (ADR-0134).
    Reserved,
    /// Another token has the name.
    Taken(String),
    /// Undo of a revoke: another token was given the name since.
    RestoreTaken(String),
    /// The system could not make a random token: its message.
    NoRandom(String),
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenError::NoName => {
                f.write_str("Give the access token a name, such as \"Stream Deck\".")
            }
            TokenError::NameTooLong => {
                write!(f, "Use a name of at most {} characters.", crate::MAX_NAME)
            }
            TokenError::ControlCharacter => {
                f.write_str("Use a name without tabs, line breaks or other control characters.")
            }
            TokenError::Reserved => write!(
                f,
                "\"{}\" is the name of the token RBS makes for AI tools. Choose another name.",
                rbs_api::AI_TOOLS_NAME
            ),
            TokenError::Taken(name) => write!(
                f,
                "An access token named \"{name}\" exists. Choose another name."
            ),
            TokenError::RestoreTaken(name) => write!(
                f,
                "\"{name}\" cannot be restored: another access token has that name."
            ),
            TokenError::NoRandom(e) => write!(
                f,
                "The system could not make a random token ({e}). Try again."
            ),
        }
    }
}

impl std::error::Error for TokenError {}

/// Why the user's own certificate settings cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnCertificateError {
    /// The certificate or the key file is not chosen.
    NotChosen,
    /// A path is not absolute.
    NotFullPath,
}

impl fmt::Display for OwnCertificateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            OwnCertificateError::NotChosen => "Choose both the certificate file and the key file.",
            OwnCertificateError::NotFullPath => {
                "The certificate and key files must be given with full paths."
            }
        })
    }
}

impl std::error::Error for OwnCertificateError {}

/// What is wrong with a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileProblem {
    /// It does not exist, and its pair does.
    Missing,
    /// It could not be read or written: the system's message.
    Io(String),
    /// Its text is not valid: the parser's message.
    Parse(String),
    /// It parses but holds settings that cannot be used: why.
    Content(String),
    /// Other users can change it (a settings file) or read or change it (a key
    /// file), or the system cannot say: why, with how to fix it.
    NotPrivate(String),
}

/// Why a settings, key or token file cannot be used: the file and what is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileError {
    /// The file.
    pub path: PathBuf,
    /// What is wrong.
    pub problem: FileProblem,
}

impl FileError {
    /// `problem` with `path`.
    pub fn new(path: impl Into<PathBuf>, problem: FileProblem) -> Self {
        Self {
            path: path.into(),
            problem,
        }
    }

    /// An I/O error on `path`.
    pub fn io(path: impl Into<PathBuf>, e: &std::io::Error) -> Self {
        Self::new(path, FileProblem::Io(e.to_string()))
    }
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = self.path.display();
        match &self.problem {
            FileProblem::Missing => write!(f, "{path} is missing"),
            FileProblem::Io(why)
            | FileProblem::Parse(why)
            | FileProblem::Content(why)
            | FileProblem::NotPrivate(why) => write!(f, "{path}: {why}"),
        }
    }
}

impl std::error::Error for FileError {}

/// Why a certificate and key cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    /// The own-certificate settings are refused.
    Own(OwnCertificateError),
    /// A file cannot be used.
    File(FileError),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::Own(e) => e.fmt(f),
            KeyError::File(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for KeyError {}

impl From<OwnCertificateError> for KeyError {
    fn from(e: OwnCertificateError) -> Self {
        KeyError::Own(e)
    }
}

impl From<FileError> for KeyError {
    fn from(e: FileError) -> Self {
        KeyError::File(e)
    }
}

/// Why the AI tools token could not be prepared or renewed (ADR-0134).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiToolsError {
    /// A settings file cannot be read or written.
    File(FileError),
    /// The system could not make a random token: its message.
    NoRandom(String),
    /// The token file could not be written: the file and the system's message.
    TokenFile(PathBuf, String),
}

impl fmt::Display for AiToolsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiToolsError::File(e) => e.fmt(f),
            AiToolsError::NoRandom(e) => write!(
                f,
                "The system could not make a random token ({e}). Try again."
            ),
            AiToolsError::TokenFile(path, e) => write!(
                f,
                "The token file {} could not be written: {e}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for AiToolsError {}

impl From<FileError> for AiToolsError {
    fn from(e: FileError) -> Self {
        AiToolsError::File(e)
    }
}
