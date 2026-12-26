//! AES left to the caller (ADR 0030). The engine writes the document around
//! its large streams and lists their AES-256-CBC work; a caller with faster
//! AES (Web Crypto in the browser) does it, others call [`Pending::finish`].

use crate::Error;
use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use aes::Aes256;
use cbc::cipher::block_padding::Pkcs7;

/// What the jobs of one document do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Encrypt,
    Decrypt,
}

/// One stream's AES-256-CBC with PKCS #7 padding, under the document's key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// Where the job's bytes start in the document.
    pub at: usize,
    /// The plaintext's length.
    ///
    /// Encrypt: `bytes[at..at + len]` is the plaintext and room for its
    /// padding follows, `padded(len)` bytes in all, which the ciphertext fills.
    ///
    /// Decrypt: `bytes[at..at + len]` is the ciphertext's start and `tail`
    /// its end; the plaintext replaces the start.
    pub len: usize,
    pub iv: [u8; 16],
    /// Decrypt only: the ciphertext's last bytes, its padding included.
    pub tail: Vec<u8>,
}

/// A document with its AES still to do. It must not be used before.
pub struct Pending {
    pub bytes: Vec<u8>,
    /// The key of every job; `None` for a document without encryption to
    /// add or remove, which has no jobs.
    pub key: Option<[u8; 32]>,
    pub direction: Direction,
    pub jobs: Vec<Job>,
}

/// The ciphertext's length for `len` bytes of plaintext.
pub fn padded(len: usize) -> usize {
    (len / 16 + 1) * 16
}

impl Pending {
    /// Do the jobs here.
    ///
    /// Errors: [`Error::InvalidPdf`] for a ciphertext that doesn't decrypt.
    pub fn finish(mut self) -> Result<Vec<u8>, Error> {
        let broken = Error::InvalidPdf { index: 0 };
        let Some(key) = self.key else {
            return if self.jobs.is_empty() {
                Ok(self.bytes)
            } else {
                Err(Error::BadRequest)
            };
        };
        for job in &self.jobs {
            let end = job.at.checked_add(match self.direction {
                Direction::Encrypt => padded(job.len),
                Direction::Decrypt => job.len,
            });
            let region = end
                .and_then(|end| self.bytes.get_mut(job.at..end))
                .ok_or(Error::BadRequest)?;
            match self.direction {
                Direction::Encrypt => {
                    cbc::Encryptor::<Aes256>::new(&key.into(), &job.iv.into())
                        .encrypt_padded::<Pkcs7>(region, job.len)
                        .map_err(|_| Error::BadRequest)?;
                }
                Direction::Decrypt => {
                    let mut whole = [&*region, &job.tail].concat();
                    let plain = cbc::Decryptor::<Aes256>::new(&key.into(), &job.iv.into())
                        .decrypt_padded::<Pkcs7>(&mut whole)
                        .map_err(|_| broken.clone())?;
                    if plain.len() != region.len() {
                        return Err(broken);
                    }
                    region.copy_from_slice(plain);
                }
            }
        }
        Ok(self.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_region() {
        let key = [3; 32];
        let iv = [5; 16];
        let plain = b"Some stream data, more than one block long.".to_vec();
        let mut bytes = b"head ".to_vec();
        bytes.extend_from_slice(&plain);
        bytes.resize(5 + padded(plain.len()), 0);
        bytes.extend_from_slice(b" tail");
        let job = Job {
            at: 5,
            len: plain.len(),
            iv,
            tail: Vec::new(),
        };
        let sealed = Pending {
            bytes,
            key: Some(key),
            direction: Direction::Encrypt,
            jobs: vec![job],
        }
        .finish()
        .unwrap();
        assert!(sealed.starts_with(b"head ") && sealed.ends_with(b" tail"));
        let cipher = &sealed[5..5 + padded(plain.len())];
        assert_ne!(&cipher[..plain.len()], plain.as_slice());

        // Back again: the ciphertext's start in place, its end on the side.
        let mut bytes = sealed[..5 + plain.len()].to_vec();
        bytes.extend_from_slice(b" tail");
        let job = Job {
            at: 5,
            len: plain.len(),
            iv,
            tail: cipher[plain.len()..].to_vec(),
        };
        let opened = Pending {
            bytes,
            key: Some(key),
            direction: Direction::Decrypt,
            jobs: vec![job.clone()],
        }
        .finish()
        .unwrap();
        assert_eq!(&opened[5..5 + plain.len()], plain.as_slice());

        let wrong = Pending {
            bytes: opened.clone(),
            key: Some([4; 32]),
            direction: Direction::Decrypt,
            jobs: vec![job],
        };
        assert!(wrong.finish().is_err());
    }
}
