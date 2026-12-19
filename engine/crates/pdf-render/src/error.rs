use std::fmt;

/// Every way rendering can fail. Codes match the PDF engine's, so the web
/// client handles both alike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    InvalidPdf,
    PasswordRequired,
    UnsupportedEncryption,
    /// Page `page` (0-based) doesn't exist in a file of `count` pages.
    PageOutOfRange {
        page: usize,
        count: usize,
    },
    /// The bitmap would exceed the renderer's limits.
    TooLarge,
    /// The caller's arguments don't fit together (a bug, not a user mistake).
    BadRequest,
}

impl Error {
    /// Stable machine-readable code, shared with the web client.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidPdf => "invalid_pdf",
            Self::PasswordRequired => "password_required",
            Self::UnsupportedEncryption => "unsupported_encryption",
            Self::PageOutOfRange { .. } => "page_out_of_range",
            Self::TooLarge => "too_large",
            Self::BadRequest => "bad_request",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPdf => write!(f, "This file isn't a valid PDF or is too damaged to read."),
            Self::PasswordRequired => write!(
                f,
                "This file is password-protected. Unlock it first, then try again."
            ),
            Self::UnsupportedEncryption => {
                write!(
                    f,
                    "This file uses an encryption method that isn't supported."
                )
            }
            Self::PageOutOfRange { page, count } => write!(
                f,
                "Page {} doesn't exist: the file has {count} page{}.",
                page + 1,
                if *count == 1 { "" } else { "s" }
            ),
            Self::TooLarge => write!(
                f,
                "The image would be too large. Choose a lower resolution."
            ),
            Self::BadRequest => write!(f, "Something went wrong. Reload the page and try again."),
        }
    }
}

impl std::error::Error for Error {}
