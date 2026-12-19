//! Standard security handler, AES-256 (revision 6, ISO 32000-2 §7.6.4).
//!
//! Every string and stream is encrypted with one random 256-bit file key:
//! AES-256-CBC, a random IV in front, PKCS #7 padding (§7.6.3). Passwords
//! wrap that key; the `/Encrypt` dictionary holds the wrapped copies.

use aes::cipher::{BlockCipherEncrypt, BlockModeEncrypt, InnerIvInit, KeyInit, KeyIvInit};
use aes::{Aes128, Aes256};
use cbc::cipher::block_padding::{NoPadding, Pkcs7};
use pdf_writer::{Name, Pdf, Ref, Str};
use sha2::{Digest, Sha256, Sha384, Sha512};

/// What a reader may do without the owner password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    pub print: bool,
    /// Select and copy text and images.
    pub copy: bool,
    /// Change pages, comments and form fields.
    pub edit: bool,
}

impl Permissions {
    /// Everything allowed.
    pub const ALL: Self = Self {
        print: true,
        copy: true,
        edit: true,
    };

    /// The `/P` value (Table 22). Bits 1–2 are clear, bits 7–8 and 13–32
    /// set; accessibility extraction (bit 10) is always allowed.
    fn bits(self) -> i32 {
        let mut p: u32 = !0xFFF | 0xC0 | 0x200;
        if self.print {
            p |= 0x4 | 0x800; // print, at full quality
        }
        if self.edit {
            p |= 0x8 | 0x20 | 0x100 | 0x400; // modify, annotate, fill forms, assemble
        }
        if self.copy {
            p |= 0x10;
        }
        p as i32
    }
}

/// How to protect a document. Passwords are UTF-8 after SASLprep
/// (done by the caller); only the first 127 bytes count.
#[derive(Debug, Clone, Copy)]
pub struct Protection<'a> {
    /// Needed to open the document. Empty: it opens without one.
    pub user: &'a [u8],
    /// Lifts the permission limits. Empty: same as `user`.
    pub owner: &'a [u8],
    pub permissions: Permissions,
}

/// The file key and the source of salts and IVs for one output document.
pub struct Crypt {
    /// AES-256 keyed with the file key, expanded once.
    cipher: Aes256,
    random: Random,
    dict: Dict,
}

/// Values of the `/Encrypt` dictionary.
struct Dict {
    o: Vec<u8>,
    u: Vec<u8>,
    oe: Vec<u8>,
    ue: Vec<u8>,
    perms: Vec<u8>,
    p: i32,
}

impl Crypt {
    /// `seed`: 32 bytes from a cryptographically secure generator. The file
    /// key, salts and IVs are all drawn from it.
    pub fn new(protection: Protection<'_>, seed: [u8; 32]) -> Self {
        let mut random = Random::new(seed);
        let key: [u8; 32] = random.array();
        let user = truncate(protection.user);
        let owner = match truncate(protection.owner) {
            [] => user,
            owner => owner,
        };
        let p = protection.permissions.bits();

        // Algorithm 8: U and UE.
        let (validation, key_salt): ([u8; 8], [u8; 8]) = (random.array(), random.array());
        let mut u = hash(user, &validation, &[]).to_vec();
        u.extend_from_slice(&validation);
        u.extend_from_slice(&key_salt);
        let ue = wrap(&hash(user, &key_salt, &[]), &key);

        // Algorithm 9: O and OE, bound to U.
        let (validation, key_salt): ([u8; 8], [u8; 8]) = (random.array(), random.array());
        let mut o = hash(owner, &validation, &u).to_vec();
        o.extend_from_slice(&validation);
        o.extend_from_slice(&key_salt);
        let oe = wrap(&hash(owner, &key_salt, &u), &key);

        // Algorithm 10: Perms, P sealed under the file key.
        let mut block = [0xFF; 16];
        block[..4].copy_from_slice(&p.to_le_bytes());
        block[8..12].copy_from_slice(b"Tadb"); // T: metadata is encrypted
        block[12..].copy_from_slice(&random.array::<4>());
        let mut block = block.into();
        let cipher = Aes256::new(&key.into());
        cipher.encrypt_block(&mut block);

        Self {
            cipher,
            random,
            dict: Dict {
                o,
                u,
                oe,
                ue,
                perms: block.to_vec(),
                p,
            },
        }
    }

    /// Encrypt one string or stream: IV followed by the ciphertext.
    pub fn seal(&mut self, data: &[u8]) -> Vec<u8> {
        let iv: [u8; 16] = self.random.array();
        let cbc = || cbc::Encryptor::<Aes256>::inner_iv_init(self.cipher.clone(), &iv.into());
        // One buffer: IV, then the data encrypted in place with its padding.
        let padded = (data.len() / 16 + 1) * 16;
        let mut out = Vec::with_capacity(16 + padded);
        out.extend_from_slice(&iv);
        out.extend_from_slice(data);
        out.resize(16 + padded, 0);
        let sealed = out
            .get_mut(16..)
            .is_some_and(|buf| cbc().encrypt_padded::<Pkcs7>(buf, data.len()).is_ok());
        if !sealed {
            // Unreachable (the buffer is sized for the padding); never leak plaintext.
            out.truncate(16);
            out.extend(cbc().encrypt_padded_vec::<Pkcs7>(data));
        }
        out
    }

    /// A random 16-byte file identifier part.
    pub fn file_id(&mut self) -> Vec<u8> {
        self.random.array::<16>().to_vec()
    }

    /// Write the `/Encrypt` dictionary to `id`. Its strings stay in the clear.
    pub fn write_dict(&self, pdf: &mut Pdf, id: Ref) {
        let d = &self.dict;
        let mut dict = pdf.indirect(id).dict();
        dict.pair(Name(b"Filter"), Name(b"Standard"));
        dict.pair(Name(b"V"), 5);
        dict.pair(Name(b"R"), 6);
        dict.pair(Name(b"Length"), 256);
        let mut filters = dict.insert(Name(b"CF")).dict();
        let mut std = filters.insert(Name(b"StdCF")).dict();
        std.pair(Name(b"CFM"), Name(b"AESV3"));
        std.pair(Name(b"AuthEvent"), Name(b"DocOpen"));
        std.pair(Name(b"Length"), 32);
        drop(std);
        drop(filters);
        dict.pair(Name(b"StmF"), Name(b"StdCF"));
        dict.pair(Name(b"StrF"), Name(b"StdCF"));
        dict.pair(Name(b"O"), Str(&d.o));
        dict.pair(Name(b"U"), Str(&d.u));
        dict.pair(Name(b"OE"), Str(&d.oe));
        dict.pair(Name(b"UE"), Str(&d.ue));
        dict.pair(Name(b"Perms"), Str(&d.perms));
        dict.pair(Name(b"P"), d.p);
        dict.pair(Name(b"EncryptMetadata"), true);
    }
}

fn truncate(password: &[u8]) -> &[u8] {
    password.get(..127).unwrap_or(password)
}

/// AES-256-CBC with a zero IV and no padding, for the 32-byte file key.
fn wrap(key: &[u8; 32], data: &[u8; 32]) -> Vec<u8> {
    cbc::Encryptor::<Aes256>::new(key.into(), &[0; 16].into()).encrypt_padded_vec::<NoPadding>(data)
}

/// Algorithm 2.B: the revision 6 password hash.
fn hash(password: &[u8], salt: &[u8], user_key: &[u8]) -> [u8; 32] {
    let mut k = Sha256::digest([password, salt, user_key].concat()).to_vec();
    let mut round = 0u32;
    loop {
        let (key, iv) = k.split_at(16);
        let block = [password, &k, user_key].concat().repeat(64);
        let Ok(cipher) = cbc::Encryptor::<Aes128>::new_from_slices(key, iv.get(..16).unwrap_or(iv))
        else {
            return [0; 32]; // unreachable: k is always at least 32 bytes
        };
        // 64 copies: always a whole number of blocks.
        let e = cipher.encrypt_padded_vec::<NoPadding>(&block);
        // The first 16 bytes as a big-endian number, mod 3: 256 ≡ 1 (mod 3),
        // so the byte sum mod 3 gives the same.
        let pick = e.iter().take(16).map(|&b| u32::from(b)).sum::<u32>() % 3;
        k = match pick {
            0 => Sha256::digest(&e).to_vec(),
            1 => Sha384::digest(&e).to_vec(),
            _ => Sha512::digest(&e).to_vec(),
        };
        round += 1;
        let last = e.last().copied().map_or(0, u32::from);
        if round >= 64 && last + 32 <= round {
            break;
        }
    }
    let mut out = [0; 32];
    out.copy_from_slice(k.get(..32).unwrap_or(&[0; 32]));
    out
}

/// AES-256 in counter mode: a deterministic stream from a random seed.
struct Random {
    cipher: Aes256,
    counter: u128,
}

impl Random {
    fn new(seed: [u8; 32]) -> Self {
        Self {
            cipher: Aes256::new(&seed.into()),
            counter: 0,
        }
    }

    fn array<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0; N];
        for chunk in out.chunks_mut(16) {
            let mut block = self.counter.to_le_bytes().into();
            self.cipher.encrypt_block(&mut block);
            self.counter += 1;
            let block: [u8; 16] = block.into();
            chunk.copy_from_slice(block.get(..chunk.len()).unwrap_or_default());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_bits() {
        let none = Permissions {
            print: false,
            copy: false,
            edit: false,
        };
        assert_eq!(none.bits() as u32, 0xFFFF_F2C0);
        assert_eq!(Permissions::ALL.bits(), -4);
    }

    #[test]
    fn random_stream_differs_per_draw() {
        let mut r = Random::new([7; 32]);
        let (a, b): ([u8; 20], [u8; 20]) = (r.array(), r.array());
        assert_ne!(a, b);
        assert_eq!(Random::new([7; 32]).array::<20>(), a);
    }
}
