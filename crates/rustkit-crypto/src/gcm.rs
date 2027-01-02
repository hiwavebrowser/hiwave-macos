//! AES-GCM (NIST SP 800-38D) as `crypto.subtle` offers it: a key of 128 or 256 bits, an IV of any length from
//! one byte, and a tag of 32 to 128 bits. The cipher is the `aes-gcm` crate's; what is here picks its type for
//! the IV's length and cuts or checks the tag.

use crate::{CryptoError, Secret};
use aes_gcm::aead::generic_array::typenum::*;
use aes_gcm::aead::generic_array::{ArrayLength, GenericArray};
use aes_gcm::aead::{AeadInPlace, KeyInit};
use aes_gcm::aes::cipher::{BlockCipher, BlockEncrypt, BlockSizeUser};
use aes_gcm::aes::{Aes128, Aes256};
use aes_gcm::AesGcm;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

/// The tag lengths taken, in bits (Chrome 148's list; SP 800-38D §5.2.1.2 allows these).
pub const GCM_TAG_BITS: [u32; 7] = [32, 64, 96, 104, 112, 120, 128];

/// The longest IV taken, in bytes. The crate's IV length is a type, so each length is a copy of the cipher's
/// code; 64 bytes is far past what pages use (12, sometimes 16).
pub const GCM_IV_MAX: usize = 64;

/// Encrypt `buffer` in place and give the whole 128-bit tag. Run over a ciphertext it gives back the plaintext
/// (the cipher is a counter mode), with a tag that means nothing.
fn seal<C, N>(key: &[u8], iv: &[u8], aad: &[u8], buffer: &mut [u8]) -> Result<[u8; 16], CryptoError>
where
    C: BlockCipher + BlockSizeUser<BlockSize = U16> + BlockEncrypt + KeyInit,
    N: ArrayLength<u8>,
{
    let cipher = AesGcm::<C, N>::new_from_slice(key).map_err(|_| CryptoError::KeyLength)?;
    let tag = cipher
        .encrypt_in_place_detached(GenericArray::from_slice(iv), aad, buffer)
        .map_err(|_| CryptoError::Failed)?;
    Ok(tag.into())
}

macro_rules! by_iv_length {
    ($f:ident, $aes:ty, $key:expr, $iv:expr, $aad:expr, $buffer:expr $(, $tag:expr)?) => {
        match $iv.len() {
            1 => $f::<$aes, U1>($key, $iv, $aad, $buffer $(, $tag)?),
            2 => $f::<$aes, U2>($key, $iv, $aad, $buffer $(, $tag)?),
            3 => $f::<$aes, U3>($key, $iv, $aad, $buffer $(, $tag)?),
            4 => $f::<$aes, U4>($key, $iv, $aad, $buffer $(, $tag)?),
            5 => $f::<$aes, U5>($key, $iv, $aad, $buffer $(, $tag)?),
            6 => $f::<$aes, U6>($key, $iv, $aad, $buffer $(, $tag)?),
            7 => $f::<$aes, U7>($key, $iv, $aad, $buffer $(, $tag)?),
            8 => $f::<$aes, U8>($key, $iv, $aad, $buffer $(, $tag)?),
            9 => $f::<$aes, U9>($key, $iv, $aad, $buffer $(, $tag)?),
            10 => $f::<$aes, U10>($key, $iv, $aad, $buffer $(, $tag)?),
            11 => $f::<$aes, U11>($key, $iv, $aad, $buffer $(, $tag)?),
            12 => $f::<$aes, U12>($key, $iv, $aad, $buffer $(, $tag)?),
            13 => $f::<$aes, U13>($key, $iv, $aad, $buffer $(, $tag)?),
            14 => $f::<$aes, U14>($key, $iv, $aad, $buffer $(, $tag)?),
            15 => $f::<$aes, U15>($key, $iv, $aad, $buffer $(, $tag)?),
            16 => $f::<$aes, U16>($key, $iv, $aad, $buffer $(, $tag)?),
            17 => $f::<$aes, U17>($key, $iv, $aad, $buffer $(, $tag)?),
            18 => $f::<$aes, U18>($key, $iv, $aad, $buffer $(, $tag)?),
            19 => $f::<$aes, U19>($key, $iv, $aad, $buffer $(, $tag)?),
            20 => $f::<$aes, U20>($key, $iv, $aad, $buffer $(, $tag)?),
            21 => $f::<$aes, U21>($key, $iv, $aad, $buffer $(, $tag)?),
            22 => $f::<$aes, U22>($key, $iv, $aad, $buffer $(, $tag)?),
            23 => $f::<$aes, U23>($key, $iv, $aad, $buffer $(, $tag)?),
            24 => $f::<$aes, U24>($key, $iv, $aad, $buffer $(, $tag)?),
            25 => $f::<$aes, U25>($key, $iv, $aad, $buffer $(, $tag)?),
            26 => $f::<$aes, U26>($key, $iv, $aad, $buffer $(, $tag)?),
            27 => $f::<$aes, U27>($key, $iv, $aad, $buffer $(, $tag)?),
            28 => $f::<$aes, U28>($key, $iv, $aad, $buffer $(, $tag)?),
            29 => $f::<$aes, U29>($key, $iv, $aad, $buffer $(, $tag)?),
            30 => $f::<$aes, U30>($key, $iv, $aad, $buffer $(, $tag)?),
            31 => $f::<$aes, U31>($key, $iv, $aad, $buffer $(, $tag)?),
            32 => $f::<$aes, U32>($key, $iv, $aad, $buffer $(, $tag)?),
            33 => $f::<$aes, U33>($key, $iv, $aad, $buffer $(, $tag)?),
            34 => $f::<$aes, U34>($key, $iv, $aad, $buffer $(, $tag)?),
            35 => $f::<$aes, U35>($key, $iv, $aad, $buffer $(, $tag)?),
            36 => $f::<$aes, U36>($key, $iv, $aad, $buffer $(, $tag)?),
            37 => $f::<$aes, U37>($key, $iv, $aad, $buffer $(, $tag)?),
            38 => $f::<$aes, U38>($key, $iv, $aad, $buffer $(, $tag)?),
            39 => $f::<$aes, U39>($key, $iv, $aad, $buffer $(, $tag)?),
            40 => $f::<$aes, U40>($key, $iv, $aad, $buffer $(, $tag)?),
            41 => $f::<$aes, U41>($key, $iv, $aad, $buffer $(, $tag)?),
            42 => $f::<$aes, U42>($key, $iv, $aad, $buffer $(, $tag)?),
            43 => $f::<$aes, U43>($key, $iv, $aad, $buffer $(, $tag)?),
            44 => $f::<$aes, U44>($key, $iv, $aad, $buffer $(, $tag)?),
            45 => $f::<$aes, U45>($key, $iv, $aad, $buffer $(, $tag)?),
            46 => $f::<$aes, U46>($key, $iv, $aad, $buffer $(, $tag)?),
            47 => $f::<$aes, U47>($key, $iv, $aad, $buffer $(, $tag)?),
            48 => $f::<$aes, U48>($key, $iv, $aad, $buffer $(, $tag)?),
            49 => $f::<$aes, U49>($key, $iv, $aad, $buffer $(, $tag)?),
            50 => $f::<$aes, U50>($key, $iv, $aad, $buffer $(, $tag)?),
            51 => $f::<$aes, U51>($key, $iv, $aad, $buffer $(, $tag)?),
            52 => $f::<$aes, U52>($key, $iv, $aad, $buffer $(, $tag)?),
            53 => $f::<$aes, U53>($key, $iv, $aad, $buffer $(, $tag)?),
            54 => $f::<$aes, U54>($key, $iv, $aad, $buffer $(, $tag)?),
            55 => $f::<$aes, U55>($key, $iv, $aad, $buffer $(, $tag)?),
            56 => $f::<$aes, U56>($key, $iv, $aad, $buffer $(, $tag)?),
            57 => $f::<$aes, U57>($key, $iv, $aad, $buffer $(, $tag)?),
            58 => $f::<$aes, U58>($key, $iv, $aad, $buffer $(, $tag)?),
            59 => $f::<$aes, U59>($key, $iv, $aad, $buffer $(, $tag)?),
            60 => $f::<$aes, U60>($key, $iv, $aad, $buffer $(, $tag)?),
            61 => $f::<$aes, U61>($key, $iv, $aad, $buffer $(, $tag)?),
            62 => $f::<$aes, U62>($key, $iv, $aad, $buffer $(, $tag)?),
            63 => $f::<$aes, U63>($key, $iv, $aad, $buffer $(, $tag)?),
            64 => $f::<$aes, U64>($key, $iv, $aad, $buffer $(, $tag)?),
            _ => Err(CryptoError::IvLength),
        }
    };
}

fn seal_with(key: &Secret, iv: &[u8], aad: &[u8], buffer: &mut [u8]) -> Result<[u8; 16], CryptoError> {
    match key.len() {
        16 => by_iv_length!(seal, Aes128, key.bytes(), iv, aad, buffer),
        32 => by_iv_length!(seal, Aes256, key.bytes(), iv, aad, buffer),
        _ => Err(CryptoError::KeyLength),
    }
}

/// Decrypt `buffer` in place if `tag` is its whole 128-bit tag (the crate compares in constant time and
/// leaves the buffer as it was when it is not).
fn open<C, N>(key: &[u8], iv: &[u8], aad: &[u8], buffer: &mut [u8], tag: &[u8]) -> Result<[u8; 16], CryptoError>
where
    C: BlockCipher + BlockSizeUser<BlockSize = U16> + BlockEncrypt + KeyInit,
    N: ArrayLength<u8>,
{
    let cipher = AesGcm::<C, N>::new_from_slice(key).map_err(|_| CryptoError::KeyLength)?;
    cipher
        .decrypt_in_place_detached(GenericArray::from_slice(iv), aad, buffer, GenericArray::from_slice(tag))
        .map_err(|_| CryptoError::NotAuthentic)?;
    Ok([0; 16])
}

fn open_with(key: &Secret, iv: &[u8], aad: &[u8], buffer: &mut [u8], tag: &[u8]) -> Result<[u8; 16], CryptoError> {
    match key.len() {
        16 => by_iv_length!(open, Aes128, key.bytes(), iv, aad, buffer, tag),
        32 => by_iv_length!(open, Aes256, key.bytes(), iv, aad, buffer, tag),
        _ => Err(CryptoError::KeyLength),
    }
}

fn tag_len(tag_bits: u32) -> Result<usize, CryptoError> {
    if GCM_TAG_BITS.contains(&tag_bits) {
        Ok(tag_bits as usize / 8)
    } else {
        Err(CryptoError::TagLength)
    }
}

/// `plaintext` sealed under `key` with `iv` and `aad`: the ciphertext, then the first `tag_bits` of the tag.
pub fn gcm_encrypt(key: &Secret, iv: &[u8], aad: &[u8], tag_bits: u32, plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let tag_len = tag_len(tag_bits)?;
    let mut out = Vec::with_capacity(plaintext.len() + tag_len);
    out.extend_from_slice(plaintext);
    let tag = seal_with(key, iv, aad, &mut out)?;
    out.extend_from_slice(&tag[..tag_len]);
    Ok(out)
}

/// The plaintext of `sealed` (ciphertext, then `tag_bits` of tag), if this key, IV and additional data sealed it.
///
/// The tag is compared over the length asked for, in time that does not depend on where it differs. A
/// plaintext that is not authentic is wiped, never returned.
pub fn gcm_decrypt(key: &Secret, iv: &[u8], aad: &[u8], tag_bits: u32, sealed: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let tag_len = tag_len(tag_bits)?;
    let Some(text_len) = sealed.len().checked_sub(tag_len) else {
        return Err(CryptoError::NotAuthentic);
    };
    let (ciphertext, given) = sealed.split_at(text_len);
    let mut text = Zeroizing::new(ciphertext.to_vec());
    if tag_len == 16 {
        open_with(key, iv, aad, &mut text, given)?;
        return Ok(std::mem::take(&mut *text));
    }
    // A cut tag: the crate checks whole tags only. The counter mode run over the ciphertext gives the
    // plaintext, and sealing that again gives the tag the ciphertext should carry.
    seal_with(key, iv, aad, &mut text)?;
    let mut again = Zeroizing::new(text.to_vec());
    let tag = seal_with(key, iv, aad, &mut again)?;
    if bool::from(tag[..tag_len].ct_eq(given)) {
        Ok(std::mem::take(&mut *text))
    } else {
        Err(CryptoError::NotAuthentic)
    }
}
