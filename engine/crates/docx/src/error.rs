use std::fmt;

/// Why a Word document couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Not a .docx (ZIP) package, or a damaged one.
    NotDocx,
    /// A Word 97–2003 (.doc) file, or a password-protected .docx: both are
    /// OLE compound files, not ZIP packages.
    Legacy,
    /// A required part is missing.
    MissingPart(String),
    /// A part isn't well-formed XML.
    BadXml(String),
    /// A part inflates past the size limit.
    TooLarge,
    /// Typesetting failed.
    Typeset(typeset::Error),
}

impl Error {
    /// Stable machine-readable code, used across the wasm boundary.
    pub fn code(&self) -> &'static str {
        match self {
            Error::NotDocx | Error::MissingPart(_) | Error::BadXml(_) => "bad_docx",
            Error::Legacy => "legacy_doc",
            Error::TooLarge => "too_large",
            Error::Typeset(e) => e.code(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotDocx => write!(f, "This isn't a Word document (.docx), or it's damaged."),
            Error::Legacy => write!(f, "This is a Word 97–2003 document or a password-protected one. Save it as .docx without a password, then try again."),
            Error::MissingPart(part) => write!(f, "The document is incomplete: {part} is missing."),
            Error::BadXml(part) => write!(f, "The document is damaged: {part} can't be read."),
            Error::TooLarge => write!(f, "The document is too large to open here."),
            Error::Typeset(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<typeset::Error> for Error {
    fn from(e: typeset::Error) -> Self {
        Error::Typeset(e)
    }
}
