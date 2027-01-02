//! The cryptography behind `crypto.subtle` (Web Cryptography API): digests, HMAC, AES-GCM, PBKDF2, HKDF and
//! random keys. No DOM and no script: the bindings check what a page may do with a key and call in here with
//! bytes.
//!
//! Nothing here is written from scratch except what joins the pieces:
//!
//! - digests, HMAC, HKDF and random bytes are `aws-lc-rs`, the library TLS uses in this tree;
//! - AES-GCM is the `aes-gcm` crate, because a page may give an IV of any length and the library above takes
//!   96 bits only;
//! - PBKDF2 is RFC 8018's loop over the library's HMAC, written out here so that it can stop when the document
//!   that asked has gone (a page names the iteration count).
//!
//! Key bytes: [`Secret`] wipes them when it is dropped and prints none of them.

mod gcm;

pub use gcm::{gcm_decrypt, gcm_encrypt, GCM_IV_MAX, GCM_TAG_BITS};

use aws_lc_rs::{digest, hkdf, hmac};
use std::sync::atomic::{AtomicBool, Ordering};
use zeroize::Zeroizing;

/// The hash functions `crypto.subtle` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    /// By the name a page gives (`SHA-256`), in any case.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name.to_ascii_uppercase().as_str() {
            "SHA-1" => Hash::Sha1,
            "SHA-256" => Hash::Sha256,
            "SHA-384" => Hash::Sha384,
            "SHA-512" => Hash::Sha512,
            _ => return None,
        })
    }

    /// The name as `CryptoKey.algorithm` gives it.
    pub fn name(self) -> &'static str {
        match self {
            Hash::Sha1 => "SHA-1",
            Hash::Sha256 => "SHA-256",
            Hash::Sha384 => "SHA-384",
            Hash::Sha512 => "SHA-512",
        }
    }

    /// The length of a digest, in bytes.
    pub fn output_len(self) -> usize {
        match self {
            Hash::Sha1 => 20,
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
            Hash::Sha512 => 64,
        }
    }

    /// The length of the block the function works on, in bytes: the length of an HMAC key made for it.
    pub fn block_len(self) -> usize {
        match self {
            Hash::Sha1 | Hash::Sha256 => 64,
            Hash::Sha384 | Hash::Sha512 => 128,
        }
    }

    fn digest(self) -> &'static digest::Algorithm {
        match self {
            Hash::Sha1 => &digest::SHA1_FOR_LEGACY_USE_ONLY,
            Hash::Sha256 => &digest::SHA256,
            Hash::Sha384 => &digest::SHA384,
            Hash::Sha512 => &digest::SHA512,
        }
    }

    fn hmac(self) -> hmac::Algorithm {
        match self {
            Hash::Sha1 => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
            Hash::Sha256 => hmac::HMAC_SHA256,
            Hash::Sha384 => hmac::HMAC_SHA384,
            Hash::Sha512 => hmac::HMAC_SHA512,
        }
    }

    fn hkdf(self) -> hkdf::Algorithm {
        match self {
            Hash::Sha1 => hkdf::HKDF_SHA1_FOR_LEGACY_USE_ONLY,
            Hash::Sha256 => hkdf::HKDF_SHA256,
            Hash::Sha384 => hkdf::HKDF_SHA384,
            Hash::Sha512 => hkdf::HKDF_SHA512,
        }
    }
}

/// Why an operation gave nothing. The bindings turn these into the errors a page sees; none says anything of
/// the key or the data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CryptoError {
    /// The key is not of a length the algorithm takes.
    KeyLength,
    /// The IV is empty or longer than [`GCM_IV_MAX`].
    IvLength,
    /// The tag length is not one of [`GCM_TAG_BITS`].
    TagLength,
    /// The ciphertext is not what this key, IV and additional data sealed (or is shorter than its tag).
    NotAuthentic,
    /// More bytes were asked for than the function derives.
    OutputLength,
    /// No iteration was asked for.
    NoIterations,
    /// The one that asked has gone: the work was dropped.
    Cancelled,
    /// The system gave no random bytes, or the library refused.
    Failed,
}

/// Key bytes, or bytes derived to become a key. Wiped when dropped; `Debug` shows the length only.
pub struct Secret(Zeroizing<Vec<u8>>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Self {
        Secret(Zeroizing::new(bytes))
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Keeps the first `bits` bits: the bytes past them go, and the bits past them in the last byte kept are
    /// cleared. A key of a length that is no whole number of bytes is held this way.
    pub fn keep_bits(&mut self, bits: usize) {
        self.0.truncate(bits.div_ceil(8));
        if bits % 8 != 0 {
            if let Some(last) = self.0.last_mut() {
                *last &= 0xffu8 << (8 - bits % 8);
            }
        }
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secret({} bytes)", self.0.len())
    }
}

/// `len` random bytes from the system, for a generated key.
pub fn random_secret(len: usize) -> Result<Secret, CryptoError> {
    let mut bytes = Zeroizing::new(vec![0u8; len]);
    aws_lc_rs::rand::fill(&mut bytes).map_err(|_| CryptoError::Failed)?;
    Ok(Secret(bytes))
}

/// The digest of `data`.
pub fn digest(hash: Hash, data: &[u8]) -> Vec<u8> {
    digest::digest(hash.digest(), data).as_ref().to_vec()
}

/// HMAC (RFC 2104) of `data` under `key`.
pub fn hmac_sign(hash: Hash, key: &Secret, data: &[u8]) -> Vec<u8> {
    hmac::sign(&hmac::Key::new(hash.hmac(), key.bytes()), data).as_ref().to_vec()
}

/// Whether `signature` is the HMAC of `data` under `key`. The time taken does not say where they differ; a
/// signature of another length is not it.
pub fn hmac_verify(hash: Hash, key: &Secret, data: &[u8], signature: &[u8]) -> bool {
    hmac::verify(&hmac::Key::new(hash.hmac(), key.bytes()), data, signature).is_ok()
}

/// How many iterations PBKDF2 runs between two looks at whether it is still wanted.
const PBKDF2_SLICE: u32 = 4096;

/// PBKDF2 with HMAC (RFC 8018 §5.2): `len` bytes from `password`, `salt` and `iterations`.
///
/// The count is the page's, so the work looks at `cancelled` every [`PBKDF2_SLICE`] iterations and stops with
/// [`CryptoError::Cancelled`] when it is set: a document that has gone holds no thread.
pub fn pbkdf2(
    hash: Hash,
    password: &Secret,
    salt: &[u8],
    iterations: u32,
    len: usize,
    cancelled: &AtomicBool,
) -> Result<Secret, CryptoError> {
    if iterations == 0 {
        return Err(CryptoError::NoIterations);
    }
    let key = hmac::Key::new(hash.hmac(), password.bytes());
    let mut out = Zeroizing::new(Vec::with_capacity(len));
    let mut block = 0u32;
    while out.len() < len {
        // More blocks than the counter can number: RFC 8018's "derived key too long".
        block = block.checked_add(1).ok_or(CryptoError::OutputLength)?;
        let mut first = hmac::Context::with_key(&key);
        first.update(salt);
        first.update(&block.to_be_bytes());
        let mut round = Zeroizing::new(first.sign().as_ref().to_vec());
        let mut sum = round.clone();
        for done in 1..iterations {
            if done % PBKDF2_SLICE == 0 && cancelled.load(Ordering::Relaxed) {
                return Err(CryptoError::Cancelled);
            }
            let next = hmac::sign(&key, &round);
            round.copy_from_slice(next.as_ref());
            for (byte, with) in sum.iter_mut().zip(round.iter()) {
                *byte ^= with;
            }
        }
        let take = (len - out.len()).min(sum.len());
        out.extend_from_slice(&sum[..take]);
    }
    Ok(Secret(out))
}

/// The length HKDF is asked for.
struct HkdfLen(usize);

impl hkdf::KeyType for HkdfLen {
    fn len(&self) -> usize {
        self.0
    }
}

/// HKDF (RFC 5869), extract and expand: `len` bytes from `key`, `salt` and `info`. At most 255 digests' worth.
pub fn hkdf(hash: Hash, key: &Secret, salt: &[u8], info: &[u8], len: usize) -> Result<Secret, CryptoError> {
    if len > 255 * hash.output_len() {
        return Err(CryptoError::OutputLength);
    }
    let mut out = Zeroizing::new(vec![0u8; len]);
    if len > 0 {
        let prk = hkdf::Salt::new(hash.hkdf(), salt).extract(key.bytes());
        let info = [info];
        let okm = prk.expand(&info, HkdfLen(len)).map_err(|_| CryptoError::OutputLength)?;
        okm.fill(&mut out).map_err(|_| CryptoError::Failed)?;
    }
    Ok(Secret(out))
}

#[cfg(test)]
mod tests;
