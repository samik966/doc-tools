use std::fmt;

/// Every way a PDF operation can fail, with a stable code for the UI
/// and a message a person can act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// No input files were given.
    NoInput,
    /// File number `index` (0-based) isn't a readable PDF.
    InvalidPdf { index: usize },
    /// File number `index` (0-based) needs a password to open.
    PasswordRequired { index: usize },
    /// File number `index` (0-based) uses encryption we can't read.
    UnsupportedEncryption { index: usize },
}

impl Error {
    /// Stable machine-readable code, shared with the web client.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoInput => "no_input",
            Self::InvalidPdf { .. } => "invalid_pdf",
            Self::PasswordRequired { .. } => "password_required",
            Self::UnsupportedEncryption { .. } => "unsupported_encryption",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoInput => write!(f, "Add at least one PDF file."),
            Self::InvalidPdf { index } => write!(
                f,
                "File {} isn't a valid PDF or is too damaged to read.",
                index + 1
            ),
            Self::PasswordRequired { index } => write!(
                f,
                "File {} is password-protected. Unlock it first, then try again.",
                index + 1
            ),
            Self::UnsupportedEncryption { index } => write!(
                f,
                "File {} uses an encryption method that isn't supported.",
                index + 1
            ),
        }
    }
}

impl std::error::Error for Error {}
