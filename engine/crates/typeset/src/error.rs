use std::fmt;

/// Why typesetting failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A font file the caller passed can't be read.
    BadFont(String),
    /// The document uses a face the caller didn't pass.
    MissingFont(String),
}

impl Error {
    /// Stable machine-readable code, used across the wasm boundary.
    pub fn code(&self) -> &'static str {
        match self {
            Error::BadFont(_) => "bad_font",
            Error::MissingFont(_) => "missing_font",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadFont(name) => write!(f, "The font {name} can't be read."),
            Error::MissingFont(name) => write!(f, "The font {name} wasn't loaded."),
        }
    }
}

impl std::error::Error for Error {}
