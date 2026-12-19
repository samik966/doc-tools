//! Unlock (remove encryption) and protect (add it).

use crate::crypt::Crypt;
use crate::import::trailer;
use crate::{Error, Files, Output, PageSpec, Protection};
use hayro_syntax::Pdf;

/// How a file is protected, as far as opening it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encryption {
    None,
    /// Opens without a password; an owner password limits what readers allow.
    Restricted,
    /// Needs a password to open.
    Password,
    /// Encrypted in a way that can't be read.
    Unsupported,
}

/// How file 0 is protected.
///
/// Errors: [`Error::NoInput`] without a file, [`Error::InvalidPdf`] for an
/// unreadable one.
pub fn encryption(file: &Files) -> Result<Encryption, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    match file.open(0) {
        Ok(pdf) if is_encrypted(&pdf) => Ok(Encryption::Restricted),
        Ok(_) => Ok(Encryption::None),
        Err(Error::PasswordRequired { .. }) => Ok(Encryption::Password),
        Err(Error::UnsupportedEncryption { .. }) => Ok(Encryption::Unsupported),
        Err(e) => Err(e),
    }
}

/// The document without encryption or permission limits. `password` is the
/// user or owner password, empty for a file that opens without one.
///
/// Errors: [`Error::NoInput`], [`Error::NotEncrypted`] for a file with
/// nothing to remove, [`Error::PasswordRequired`] or [`Error::WrongPassword`],
/// and the file's other open errors.
pub fn unlock(file: &Files, password: &str) -> Result<Vec<u8>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open_with_password(0, password)?;
    if !is_encrypted(&src) {
        return Err(Error::NotEncrypted);
    }
    Ok(copy(&src, Output::new()))
}

/// The document encrypted with AES-256 (PDF 2.0). An encrypted file is
/// decrypted first, so it must open without a password.
///
/// `seed`: 32 bytes from a cryptographically secure generator.
///
/// Errors: [`Error::NoInput`], [`Error::BadRequest`] for an empty `user`
/// password with no limits (nothing to protect), and the file's open errors.
pub fn protect(file: &Files, protection: Protection<'_>, seed: [u8; 32]) -> Result<Vec<u8>, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    if protection.user.is_empty() && protection.permissions == crate::Permissions::ALL {
        return Err(Error::BadRequest);
    }
    let src = file.open(0)?;
    Ok(copy(&src, Output::encrypted(Crypt::new(protection, seed))))
}

/// Every page, in order, with the catalog and document information.
fn copy(src: &Pdf, mut out: Output) -> Vec<u8> {
    let specs: Vec<PageSpec> = (0..src.pages().len()).map(PageSpec::from).collect();
    let mut importer = out.importer(src);
    importer.catalog();
    importer.pages(&specs);
    importer.finish();
    out.finish()
}

/// The last trailer names an `/Encrypt` dictionary.
fn is_encrypted(pdf: &Pdf) -> bool {
    trailer(pdf).is_some_and(|t| t.contains_key(b"Encrypt"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{build_with_trailer, fixture, qpdf, qpdf_check, stream};
    use crate::Permissions;

    const SEED: [u8; 32] = [9; 32];

    fn file(name: &str) -> Files {
        Files::from_vecs(vec![fixture(name)])
    }

    fn one(pdf: Vec<u8>) -> Files {
        Files::from_vecs(vec![pdf])
    }

    fn protection<'a>(user: &'a str, owner: &'a str, permissions: Permissions) -> Protection<'a> {
        Protection {
            user: user.as_bytes(),
            owner: owner.as_bytes(),
            permissions,
        }
    }

    const PRINT_ONLY: Permissions = Permissions {
        print: true,
        copy: false,
        edit: false,
    };

    /// One page drawing `Secret words`, with a title, all uncompressed.
    fn plain() -> Vec<u8> {
        build_with_trailer(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
                &stream("BT /F1 12 Tf (Secret words) Tj ET"),
                "<< /Title (Secret title) >>",
            ],
            "/Info 5 0 R ",
        )
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn reports_encryption() {
        assert_eq!(encryption(&file("text-2p.pdf")), Ok(Encryption::None));
        assert_eq!(
            encryption(&file("encrypted-owner.pdf")),
            Ok(Encryption::Restricted)
        );
        assert_eq!(
            encryption(&file("encrypted-user.pdf")),
            Ok(Encryption::Password)
        );
        assert_eq!(encryption(&Files::from_vecs(vec![])), Err(Error::NoInput));
    }

    #[test]
    fn unlocks_with_user_or_owner_password() {
        for password in ["user-secret", "owner-secret"] {
            let pdf = unlock(&file("encrypted-user.pdf"), password).unwrap();
            qpdf_check(&pdf);
            assert_eq!(encryption(&one(pdf.clone())), Ok(Encryption::None));
            assert_eq!(Pdf::new(pdf).unwrap().pages().len(), 2);
        }
    }

    #[test]
    fn unlock_errors() {
        assert_eq!(
            unlock(&file("encrypted-user.pdf"), "nope"),
            Err(Error::WrongPassword)
        );
        assert_eq!(
            unlock(&file("encrypted-user.pdf"), ""),
            Err(Error::PasswordRequired { index: 0 })
        );
        assert_eq!(unlock(&file("text-2p.pdf"), ""), Err(Error::NotEncrypted));
        assert_eq!(unlock(&Files::from_vecs(vec![]), ""), Err(Error::NoInput));
    }

    #[test]
    fn removes_owner_restrictions_without_a_password() {
        let pdf = unlock(&file("encrypted-owner.pdf"), "").unwrap();
        qpdf_check(&pdf);
        assert!(!contains(&pdf, b"/Encrypt"));
    }

    #[test]
    fn protects_with_a_password() {
        let pdf = protect(
            &one(plain()),
            protection("open me", "", Permissions::ALL),
            SEED,
        )
        .unwrap();
        assert!(pdf.starts_with(b"%PDF-2.0"));
        assert!(
            !contains(&pdf, b"Secret"),
            "strings and streams are encrypted"
        );
        assert_eq!(encryption(&one(pdf.clone())), Ok(Encryption::Password));

        let opened = one(pdf.clone()).open_with_password(0, "open me").unwrap();
        let page = &opened.pages()[0];
        assert!(contains(page.page_stream().unwrap(), b"(Secret words) Tj"));

        if let Some(out) = qpdf(&pdf, &["--password=open me", "--show-encryption"]) {
            assert!(out.contains("R = 6"), "{out}");
            assert!(out.contains("stream encryption method: AESv3"), "{out}");
            assert!(out.contains("Supplied password is user password"), "{out}");
        }
        qpdf(&pdf, &["--password=open me", "--check"]);
        // Unlocking our own output gives back the original text.
        let back = unlock(&one(pdf), "open me").unwrap();
        assert!(contains(&back, b"(Secret title)"));
    }

    #[test]
    fn limits_permissions_with_an_owner_password() {
        let pdf = protect(&one(plain()), protection("", "owner", PRINT_ONLY), SEED).unwrap();
        // Opens without a password; the owner password lifts the limits.
        assert_eq!(encryption(&one(pdf.clone())), Ok(Encryption::Restricted));
        assert!(one(pdf.clone()).open_with_password(0, "owner").is_ok());
        if let Some(out) = qpdf(&pdf, &["--show-encryption"]) {
            assert!(out.contains("print high resolution: allowed"), "{out}");
            assert!(
                out.contains("extract for any purpose: not allowed"),
                "{out}"
            );
            assert!(out.contains("modify other: not allowed"), "{out}");
            assert!(out.contains("extract for accessibility: allowed"), "{out}");
        }
        if let Some(out) = qpdf(&pdf, &["--password=owner", "--show-encryption"]) {
            assert!(out.contains("Supplied password is owner password"), "{out}");
        }
    }

    #[test]
    fn reencrypts_a_restricted_file() {
        let pdf = protect(
            &file("encrypted-owner.pdf"),
            protection("new", "", Permissions::ALL),
            SEED,
        )
        .unwrap();
        qpdf(&pdf, &["--password=new", "--check"]);
        assert_eq!(
            one(pdf).open_with_password(0, "new").unwrap().pages().len(),
            2
        );
    }

    #[test]
    fn protect_errors() {
        assert_eq!(
            protect(&one(plain()), protection("", "", Permissions::ALL), SEED),
            Err(Error::BadRequest)
        );
        assert_eq!(
            protect(
                &file("encrypted-user.pdf"),
                protection("x", "", Permissions::ALL),
                SEED
            ),
            Err(Error::PasswordRequired { index: 0 })
        );
    }

    #[test]
    fn keeps_the_file_identifier() {
        let src = fixture("text-2p.pdf");
        let pdf = protect(&one(src), protection("x", "", Permissions::ALL), SEED).unwrap();
        assert_eq!(
            pdf.windows(4).filter(|w| w == b"/ID ").count()
                + pdf.windows(4).filter(|w| w == b"/ID[").count(),
            1
        );
    }
}
