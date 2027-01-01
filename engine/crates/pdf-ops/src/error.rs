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
    /// The password given doesn't open the file.
    WrongPassword,
    /// The file isn't encrypted, so there's nothing to unlock.
    NotEncrypted,
    /// The selection contains no pages.
    NoPages,
    /// Page `page` (0-based) doesn't exist in a file of `count` pages.
    PageOutOfRange { page: usize, count: usize },
    /// Image number `index` (0-based) can't be read or embedded.
    InvalidImage { index: usize },
    /// Stamp text has characters neither Helvetica nor the bundled font has.
    UnsupportedText,
    /// The document has no form fields to fill.
    NoForm,
    /// A search term is still in a redacted file outside its pages'
    /// content, as in an attached file.
    TermsLeft,
    /// The caller's arguments don't fit together (a bug, not a user mistake).
    BadRequest,
}

impl Error {
    /// Stable machine-readable code, shared with the web client.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoInput => "no_input",
            Self::InvalidPdf { .. } => "invalid_pdf",
            Self::PasswordRequired { .. } => "password_required",
            Self::UnsupportedEncryption { .. } => "unsupported_encryption",
            Self::WrongPassword => "wrong_password",
            Self::NotEncrypted => "not_encrypted",
            Self::NoPages => "no_pages",
            Self::PageOutOfRange { .. } => "page_out_of_range",
            Self::InvalidImage { .. } => "invalid_image",
            Self::UnsupportedText => "unsupported_text",
            Self::NoForm => "no_form",
            Self::TermsLeft => "terms_left",
            Self::BadRequest => "bad_request",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoInput => write!(f, "Add at least one PDF file."),
            Self::InvalidPdf { index } => write!(
                f,
                "File {} isn't a valid PDF or is too damaged to read. If it opens elsewhere, save a new copy from there and try again.",
                index + 1
            ),
            Self::PasswordRequired { index } => write!(
                f,
                "File {} is password-protected. Unlock it first, then try again.",
                index + 1
            ),
            Self::UnsupportedEncryption { index } => write!(
                f,
                "File {} uses an encryption method that isn't supported. Open it in the app that made it and save a copy without a password.",
                index + 1
            ),
            Self::WrongPassword => write!(f, "That password is incorrect."),
            Self::NotEncrypted => {
                write!(f, "This PDF isn't protected, so there's nothing to unlock.")
            }
            Self::NoPages => write!(f, "Select at least one page."),
            Self::InvalidImage { index } => write!(
                f,
                "Image {} can't be read. Try saving it as JPEG or PNG.",
                index + 1
            ),
            Self::UnsupportedText => write!(
                f,
                "The text has characters the bundled fonts can't show."
            ),
            Self::NoForm => write!(f, "This PDF has no form fields to fill."),
            Self::TermsLeft => write!(
                f,
                "A search word is still in the file outside its pages, for example in an attached file, so it wasn't saved. Turn on removing hidden content and try again; if it's on already, the word is somewhere this tool can't remove it from."
            ),
            Self::BadRequest => write!(f, "Something went wrong. Reload the page and try again."),
            Self::PageOutOfRange { page, count } => write!(
                f,
                "Page {} doesn't exist: the file has {count} page{}.",
                page + 1,
                if *count == 1 { "" } else { "s" }
            ),
        }
    }
}

impl std::error::Error for Error {}
