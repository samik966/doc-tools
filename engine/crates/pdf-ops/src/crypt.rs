//! Standard security handler, AES-256 (revision 6, ISO 32000-2 §7.6.4).
//!
//! Every string and stream is encrypted with one random 256-bit file key:
//! AES-256-CBC, a random IV in front, PKCS #7 padding (§7.6.3). Passwords
//! wrap that key; the `/Encrypt` dictionary holds the wrapped copies.

use aes::cipher::{
    BlockCipherDecrypt, BlockCipherEncrypt, BlockModeDecrypt, BlockModeEncrypt, InnerIvInit,
    KeyInit, KeyIvInit,
};
use aes::{Aes128, Aes256};
use cbc::cipher::block_padding::{NoPadding, Pkcs7};
use hayro_syntax::object::{
    Array, Dict as SrcDict, Name as SrcName, ObjectIdentifier, Stream, String as SrcString,
};
use hayro_syntax::reader::{Reader, ReaderExt};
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
    key: [u8; 32],
    /// AES-256 keyed with the file key, expanded once.
    cipher: Aes256,
    /// Streams this long or longer are left to the caller (`seal_later`).
    defer: Option<usize>,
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
            key,
            cipher,
            defer: None,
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

    /// Leave streams of `min` bytes or more to the caller.
    pub fn defer_from(mut self, min: usize) -> Self {
        self.defer = Some(min);
        self
    }

    /// Whether a stream this long is left to the caller.
    pub fn defers(&self, len: usize) -> bool {
        self.defer.is_some_and(|min| len >= min)
    }

    /// A stream to be encrypted by the caller: its IV, the plaintext and
    /// room for the padding. The caller must encrypt it in place before the
    /// document is used (`pending::Job`).
    pub fn seal_later(&mut self, data: &[u8]) -> ([u8; 16], Vec<u8>) {
        let iv: [u8; 16] = self.random.array();
        let mut out = Vec::with_capacity(16 + crate::pending::padded(data.len()));
        out.extend_from_slice(&iv);
        out.extend_from_slice(data);
        out.resize(16 + crate::pending::padded(data.len()), 0);
        (iv, out)
    }

    pub fn key(&self) -> [u8; 32] {
        self.key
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

/// A source's file key, to decrypt its large streams outside the parser,
/// whose AES is far slower. Only AES-256 (revision 6) with the standard
/// filter for streams; other files are decrypted by the parser.
pub struct Opener {
    key: [u8; 32],
    cipher: Aes256,
    /// `/EncryptMetadata false`: the catalog's `/Metadata` stream, which
    /// isn't encrypted then.
    plain_metadata: Option<ObjectIdentifier>,
    min: usize,
}

impl Opener {
    /// The file key `password` (or, failing it, the empty password) unwraps,
    /// for streams of `min` bytes or more. `metadata`: the catalog's
    /// `/Metadata` stream. `None` for other encryption, or a password this
    /// can't check.
    pub fn new(
        encrypt: &SrcDict<'_>,
        password: &[u8],
        metadata: Option<ObjectIdentifier>,
        min: usize,
    ) -> Option<Self> {
        // Read again without the parser's context: its strings stay as stored.
        let encrypt = Reader::new(encrypt.data()).read_without_context::<SrcDict<'_>>()?;
        let int = |key: &[u8]| encrypt.get::<i64>(key);
        if int(b"V")? != 5 || int(b"R")? != 6 {
            return None;
        }
        let stream_filter = encrypt.get::<SrcName<'_>>(b"StmF")?;
        // Always no encryption to the parser, whatever `/CF` says of it.
        if stream_filter.as_ref() == b"Identity" {
            return None;
        }
        let filter = encrypt
            .get::<SrcDict<'_>>(b"CF")?
            .get::<SrcDict<'_>>(stream_filter.as_ref())?;
        if filter.get::<SrcName<'_>>(b"CFM")?.as_ref() != b"AESV3" {
            return None;
        }
        let string = |key: &[u8]| {
            encrypt
                .get::<SrcString<'_>>(key)
                .map(|s| s.as_bytes().to_vec())
        };
        let (o, u, oe, ue) = (string(b"O")?, string(b"U")?, string(b"OE")?, string(b"UE")?);
        let (o, u) = (o.get(..48)?, u.get(..48)?);
        let oe: &[u8; 32] = oe.get(..32)?.try_into().ok()?;
        let ue: &[u8; 32] = ue.get(..32)?.try_into().ok()?;
        let key = [password, b""].into_iter().find_map(|password| {
            let password = truncate(password);
            // Algorithms 2.A and 11–12: user, then owner.
            if hash(password, u.get(32..40)?, &[]) == *u.get(..32)? {
                Some(unwrap(&hash(password, u.get(40..48)?, &[]), ue))
            } else if hash(password, o.get(32..40)?, u) == *o.get(..32)? {
                Some(unwrap(&hash(password, o.get(40..48)?, u), oe))
            } else {
                None
            }
        })?;
        Some(Self {
            key,
            cipher: Aes256::new(&key.into()),
            // Left to the parser, which leaves it as it is, whether or not
            // the catalog names one.
            plain_metadata: (encrypt.get::<bool>(b"EncryptMetadata") == Some(false))
                .then_some(metadata.unwrap_or(ObjectIdentifier::new(0, 0))),
            min,
        })
    }

    pub fn key(&self) -> [u8; 32] {
        self.key
    }

    /// A large stream's ciphertext, found where the parser finds it: its IV,
    /// the ciphertext without its padding and the rest. `None` for a stream
    /// the parser decrypts in another way, or finds in another way.
    pub fn open_later<'a>(
        &self,
        file: &'a [u8],
        stream: &Stream<'a>,
    ) -> Option<([u8; 16], &'a [u8], &'a [u8])> {
        let dict = stream.dict();
        let kind = dict.get::<SrcName<'_>>(b"Type");
        let metadata = self
            .plain_metadata
            .is_some_and(|id| dict.obj_id() == Some(id) || kind.as_deref() == Some(b"Metadata"));
        if kind.as_deref() == Some(b"XRef")
            || metadata
            || first_filter(dict).as_deref() == Some(b"Crypt")
        {
            return None;
        }
        let body = stream_body(file, dict)?;
        if body.len() < 32 || body.len() < self.min || body.len() % 16 != 0 {
            return None;
        }
        let (iv, cipher) = body.split_first_chunk::<16>()?;
        // The padding's length, from the last block alone.
        let (last, before) = (cipher.len() - 16, cipher.len().checked_sub(32));
        let mut block: [u8; 16] = cipher.get(last..)?.try_into().ok()?;
        let mut aes_block = block.into();
        self.cipher.decrypt_block(&mut aes_block);
        block = aes_block.into();
        let previous = match before {
            Some(at) => cipher.get(at..last)?,
            None => iv.as_slice(),
        };
        block.iter_mut().zip(previous).for_each(|(b, p)| *b ^= p);
        let pad = usize::from(*block.last()?);
        // The parser keeps data whose padding is wrong as it is: left to it.
        if !(1..=16).contains(&pad)
            || block
                .get(16 - pad..)?
                .iter()
                .any(|&b| usize::from(b) != pad)
        {
            return None;
        }
        let (start, tail) = cipher.split_at(cipher.len() - pad);
        Some((*iv, start, tail))
    }
}

/// The stream's first filter.
fn first_filter<'a>(dict: &SrcDict<'a>) -> Option<SrcName<'a>> {
    dict.get::<SrcName<'a>>(b"Filter").or_else(|| {
        dict.get::<Array<'a>>(b"Filter")?
            .iter::<SrcName<'a>>()
            .next()
    })
}

/// A stream's data in the file, as the parser reads it when its `/Length`
/// is right (`hayro_syntax`'s `parse_proper`). `None` for a stream outside
/// the file's own bytes (in an object stream) or with a wrong length.
fn stream_body<'a>(file: &'a [u8], dict: &SrcDict<'a>) -> Option<&'a [u8]> {
    let raw = dict.data();
    let start = (raw.as_ptr() as usize).checked_sub(file.as_ptr() as usize)?;
    let end = start.checked_add(raw.len())?;
    if end > file.len() {
        return None;
    }
    let length = usize::try_from(dict.get::<u32>(b"Length")?).ok()?;
    let mut r = Reader::new(file);
    r.jump(end);
    r.skip_white_spaces_and_comments();
    r.forward_tag(b"stream")?;
    while matches!(r.peek_byte(), Some(b' ' | b'\t')) {
        r.read_byte();
    }
    r.forward_tag(b"\n")
        .or_else(|| r.forward_tag(b"\r\n"))
        .or_else(|| r.forward_tag(b"\r"))?;
    let data = r.read_bytes(length)?;
    r.skip_white_spaces();
    r.forward_tag(b"endstream")?;
    Some(data)
}

/// AES-256-CBC with a zero IV and no padding: the wrapped file key back.
fn unwrap(key: &[u8; 32], data: &[u8; 32]) -> [u8; 32] {
    let mut out = *data;
    let opened = cbc::Decryptor::<Aes256>::new(key.into(), &[0; 16].into())
        .decrypt_padded::<NoPadding>(&mut out)
        .is_ok();
    if opened {
        out
    } else {
        [0; 32]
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
