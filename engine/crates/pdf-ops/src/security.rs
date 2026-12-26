//! Unlock (remove encryption) and protect (add it).

use crate::crypt::{Crypt, Opener};
use crate::input::{is_encrypted, trailer};
use crate::pending::Pending;
use crate::{Error, Files, Output, PageSpec, Protection};
use hayro_syntax::object::{Dict, ObjectIdentifier};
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
        // A damaged file is rebuilt only once decrypted, so without the
        // password it reads as invalid.
        Err(Error::InvalidPdf { .. }) if file.mentions(0, b"/Encrypt") => Ok(Encryption::Password),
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
    unlock_pending(file, password, 0)?.finish()
}

/// [`unlock`], with the decryption of streams of `min` bytes or more left to
/// the caller (ADR 0030). Only AES-256 files leave any.
pub fn unlock_pending(file: &Files, password: &str, min: usize) -> Result<Pending, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    let src = file.open_with_password(0, password)?;
    if !is_encrypted(&src) {
        return Err(Error::NotEncrypted);
    }
    let mut out = Output::sized_for(file.size(0));
    if let Some(opener) = opener(&src, password, min) {
        out = out.opening(opener);
    }
    copy(&src, out)
}

/// The source's file key, read from its `/Encrypt` dictionary.
fn opener(src: &Pdf, password: &str, min: usize) -> Option<Opener> {
    let trailer = trailer(src)?;
    let encrypt = match trailer.get_ref(b"Encrypt") {
        Some(id) => src.xref().get::<Dict<'_>>(ObjectIdentifier::from(id))?,
        None => trailer.get::<Dict<'_>>(b"Encrypt")?,
    };
    let catalog = src.xref().get::<Dict<'_>>(src.xref().root_id());
    let metadata = catalog
        .and_then(|c| c.get_ref(b"Metadata"))
        .map(ObjectIdentifier::from);
    Opener::new(&encrypt, password.as_bytes(), metadata, min)
}

/// The document encrypted with AES-256 (PDF 2.0). An encrypted file is
/// decrypted first, so it must open without a password.
///
/// `seed`: 32 bytes from a cryptographically secure generator.
///
/// Errors: [`Error::NoInput`], [`Error::BadRequest`] when nothing would be
/// protected (no password and no limits, or limits with no password to lift
/// them), and the file's open errors.
pub fn protect(file: &Files, protection: Protection<'_>, seed: [u8; 32]) -> Result<Vec<u8>, Error> {
    protect_pending(file, protection, seed, 0)?.finish()
}

/// [`protect`], with the encryption of streams of `min` bytes or more left
/// to the caller (ADR 0030).
pub fn protect_pending(
    file: &Files,
    protection: Protection<'_>,
    seed: [u8; 32],
    min: usize,
) -> Result<Pending, Error> {
    if file.is_empty() {
        return Err(Error::NoInput);
    }
    // Without any password there is nothing to protect, and limits that the
    // empty owner password lifts protect nothing either.
    let limited = protection.permissions != crate::Permissions::ALL;
    let owner = if protection.owner.is_empty() {
        protection.user
    } else {
        protection.owner
    };
    if (protection.user.is_empty() && !limited) || (limited && owner.is_empty()) {
        return Err(Error::BadRequest);
    }
    let src = file.open(0)?;
    let crypt = Crypt::new(protection, seed).defer_from(min);
    copy(&src, Output::encrypted(crypt, file.size(0)))
}

/// Every page, in order, with the catalog and document information.
fn copy(src: &Pdf, mut out: Output) -> Result<Pending, Error> {
    let specs: Vec<PageSpec> = (0..src.pages().len()).map(PageSpec::from).collect();
    let mut importer = out.importer(src);
    importer.catalog();
    importer.pages(&specs);
    importer.finish();
    out.finish_pending()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pending::Direction;
    use crate::test_util::{build, build_with_trailer, fixture, qpdf, qpdf_check, stream};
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
    fn unlocks_aes_128_with_a_pdfdocencoding_password() {
        let pdf = unlock(&file("encrypted-legacy.pdf"), "5\u{b5}m").unwrap();
        qpdf_check(&pdf);
        assert_eq!(Pdf::new(pdf).unwrap().pages().len(), 2);
    }

    #[test]
    fn decrypts_large_streams_outside_the_parser() {
        let ours = protect(
            &one(plain()),
            protection("open me", "", Permissions::ALL),
            SEED,
        )
        .unwrap();
        let cases = [
            (fixture("encrypted-user.pdf"), "user-secret"),
            (fixture("encrypted-user.pdf"), "owner-secret"),
            (fixture("encrypted-owner.pdf"), ""),
            (ours, "open me"),
        ];
        for (case, (pdf, password)) in cases.into_iter().enumerate() {
            // The parser's own decryption, for comparison.
            let parser = unlock_pending(&one(pdf.clone()), password, usize::MAX).unwrap();
            assert!(parser.jobs.is_empty());
            let later = unlock_pending(&one(pdf), password, 0).unwrap();
            assert!(!later.jobs.is_empty(), "case {case}");
            assert_eq!(later.direction, Direction::Decrypt);
            assert_eq!(
                later.finish().unwrap(),
                parser.finish().unwrap(),
                "case {case}"
            );
        }
        // AES-128 is left to the parser.
        let legacy = unlock_pending(&file("encrypted-legacy.pdf"), "5\u{b5}m", 0).unwrap();
        assert!(legacy.jobs.is_empty());
    }

    #[test]
    fn leaves_clear_metadata_to_the_parser() {
        // The catalog's metadata, a whole number of blocks long. qpdf leaves
        // it in the clear for its /Type, taken out afterwards: the parser
        // knows it by the catalog's reference.
        let xmp = "<x:xmpmeta>Clear metadata, 48 bytes long.</x:xmpmeta>";
        let xmp = &xmp[..48];
        let pdf = build(&[
            "<< /Type /Catalog /Pages 2 0 R /Metadata 5 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
            &stream(&"BT /F1 12 Tf (Secret words) Tj ET ".repeat(8)),
            &format!("<< /Type /Metadata /Length 48 >>\nstream\n{xmp}\nendstream"),
        ]);
        let dir = std::env::temp_dir().join(format!("pdf-ops-meta-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (plain, sealed) = (dir.join("plain.pdf"), dir.join("sealed.pdf"));
        std::fs::write(&plain, &pdf).unwrap();
        let made = std::process::Command::new("qpdf")
            .args([
                "--compress-streams=n",
                "--encrypt",
                "u",
                "o",
                "256",
                "--cleartext-metadata",
                "--",
            ])
            .args([&plain, &sealed])
            .status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("qpdf not found: skipped");
            return;
        }
        let mut sealed = std::fs::read(&sealed).unwrap();
        let xmp_at = sealed
            .windows(xmp.len())
            .position(|w| w == xmp.as_bytes())
            .expect("qpdf left the metadata in the clear");
        // Its dictionary, however qpdf spaces it: blank `/Type` and its value.
        let dict = sealed[..xmp_at]
            .windows(2)
            .rposition(|w| w == b"<<")
            .unwrap();
        let key = dict
            + sealed[dict..xmp_at]
                .windows(5)
                .position(|w| w == b"/Type")
                .expect("the metadata's /Type");
        let value = key
            + 5
            + sealed[key + 5..xmp_at]
                .windows(9)
                .position(|w| w == b"/Metadata")
                .expect("its /Metadata value");
        sealed[key..value + 9].fill(b' ');
        let parser = unlock_pending(&one(sealed.clone()), "u", usize::MAX).unwrap();
        let later = unlock_pending(&one(sealed), "u", 0).unwrap();
        assert!(!later.jobs.is_empty());
        let later = later.finish().unwrap();
        assert!(contains(&later, xmp.as_bytes()));
        assert_eq!(later, parser.finish().unwrap());
    }

    #[test]
    fn encrypts_large_streams_outside_the_engine() {
        let p = protection("open me", "", Permissions::ALL);
        let here = protect_pending(&one(plain()), p, SEED, usize::MAX).unwrap();
        assert!(here.jobs.is_empty());
        let later = protect_pending(&one(plain()), p, SEED, 0).unwrap();
        assert!(!later.jobs.is_empty());
        assert_eq!(later.direction, Direction::Encrypt);
        // In the clear until the jobs are done: never used before.
        assert!(contains(&later.bytes, b"Secret words"));
        let done = later.finish().unwrap();
        assert!(!contains(&done, b"Secret words"));
        assert_eq!(done, here.finish().unwrap());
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
    fn rejects_limits_nobody_could_lift() {
        assert_eq!(
            protect(&one(plain()), protection("", "", PRINT_ONLY), SEED),
            Err(Error::BadRequest)
        );
    }

    #[test]
    fn unlocks_a_file_whose_cross_reference_table_was_rebuilt() {
        let mut pdf = protect(&one(plain()), protection("pw", "", Permissions::ALL), SEED).unwrap();
        // Junk in front shifts every offset: the parser rebuilds the table.
        pdf.splice(0..0, b"junk\n".iter().copied());
        let damaged = one(pdf);
        assert_eq!(encryption(&damaged), Ok(Encryption::Password));
        let back = unlock(&damaged, "pw").unwrap();
        assert!(contains(&back, b"(Secret words) Tj"));
    }

    #[test]
    fn leaves_signature_values_in_the_clear() {
        let src = build_with_trailer(
            &[
                "<< /Type /Catalog /Pages 2 0 R /Sig 4 0 R >>",
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
                "<< /Type /Sig /Contents (sigvalue) /Name (Secret signer) >>",
            ],
            "",
        );
        let pdf = protect(&one(src), protection("pw", "", Permissions::ALL), SEED).unwrap();
        assert!(contains(&pdf, b"(sigvalue)"));
        assert!(!contains(&pdf, b"Secret"));
        qpdf(&pdf, &["--password=pw", "--check"]);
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
