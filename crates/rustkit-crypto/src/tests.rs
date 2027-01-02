//! Every function against outputs it did not produce. `tests/vectors.json` is written by
//! `tests/make_vectors.py`: published vectors (FIPS 180-4, RFC 2202, RFC 4231, RFC 6070, RFC 5869, the GCM
//! specification) that the script checks against a second implementation, and sweeps over lengths answered by
//! that implementation. `tests/gcm_short_iv_cft148.json` is Chrome's `crypto.subtle.encrypt` for IVs the second
//! implementation refuses.
//!
//! Run by `cargo test -p rustkit-crypto` (the crate suites of the hosted checks and of the batch gate).

use super::*;
use serde_json::Value;

fn vectors() -> Value {
    serde_json::from_str(include_str!("../tests/vectors.json")).expect("vectors.json")
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(text.len() % 2 == 0, "odd hex");
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex")).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn text<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_else(|| panic!("no {key} in {row}"))
}

fn bytes(row: &Value, key: &str) -> Vec<u8> {
    unhex(text(row, key))
}

fn number(row: &Value, key: &str) -> usize {
    row[key].as_u64().unwrap_or_else(|| panic!("no {key} in {row}")) as usize
}

fn hash(row: &Value) -> Hash {
    Hash::named(text(row, "hash")).expect("a hash the file names")
}

fn rows<'a>(all: &'a Value, list: &str, at_least: usize) -> &'a Vec<Value> {
    let rows = all[list].as_array().expect("a list");
    assert!(rows.len() >= at_least, "{list}: {} rows, fewer than the {at_least} expected", rows.len());
    rows
}

static LIVE: AtomicBool = AtomicBool::new(false);

#[test]
fn digests_are_those_of_the_published_examples_and_of_a_second_implementation() {
    let all = vectors();
    for row in rows(&all, "digest", 54) {
        assert_eq!(hex(&digest(hash(row), &bytes(row, "data"))), text(row, "out"), "{} of {} bytes", text(row, "hash"), bytes(row, "data").len());
    }
}

#[test]
fn hmac_signs_and_verifies_the_published_cases() {
    let all = vectors();
    for row in rows(&all, "hmac", 43) {
        let (key, data, out) = (Secret::new(bytes(row, "key")), bytes(row, "data"), bytes(row, "out"));
        let what = format!("{} key of {} bytes {}", text(row, "hash"), key.len(), text(row, "note"));
        assert_eq!(hex(&hmac_sign(hash(row), &key, &data)), hex(&out), "{what}");
        assert!(hmac_verify(hash(row), &key, &data, &out), "{what}: its own signature");
        // Each of these must fail: one bit changed, a shorter signature, a longer one, none, other data.
        let mut flipped = out.clone();
        *flipped.last_mut().unwrap() ^= 1;
        assert!(!hmac_verify(hash(row), &key, &data, &flipped), "{what}: a changed bit");
        assert!(!hmac_verify(hash(row), &key, &data, &out[..out.len() - 1]), "{what}: a cut signature");
        let mut longer = out.clone();
        longer.push(0);
        assert!(!hmac_verify(hash(row), &key, &data, &longer), "{what}: a longer signature");
        assert!(!hmac_verify(hash(row), &key, &data, &[]), "{what}: no signature");
        let mut other = data.clone();
        other.push(0);
        assert!(!hmac_verify(hash(row), &key, &other, &out), "{what}: other data");
    }
}

#[test]
fn pbkdf2_gives_the_published_keys_for_every_hash_count_and_length() {
    let all = vectors();
    for row in rows(&all, "pbkdf2", 85) {
        let got = pbkdf2(hash(row), &Secret::new(bytes(row, "password")), &bytes(row, "salt"), number(row, "iterations") as u32, number(row, "len"), &LIVE);
        assert_eq!(
            got.as_ref().map(|s| hex(s.bytes())).map_err(|e| *e),
            Ok(text(row, "out").to_string()),
            "{} x{} len {} {}", text(row, "hash"), number(row, "iterations"), number(row, "len"), text(row, "note")
        );
    }
}

#[test]
fn pbkdf2_refuses_no_iterations_and_stops_when_it_is_no_longer_wanted() {
    let password = Secret::new(b"password".to_vec());
    assert_eq!(pbkdf2(Hash::Sha256, &password, b"salt", 0, 32, &LIVE).map(|_| ()), Err(CryptoError::NoIterations));

    // Already cancelled: a count that would take minutes gives up at its first look.
    let gone = AtomicBool::new(true);
    let started = std::time::Instant::now();
    assert_eq!(pbkdf2(Hash::Sha512, &password, b"salt", u32::MAX, 64, &gone).map(|_| ()), Err(CryptoError::Cancelled));
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "a cancelled derivation ran on: {:?}", started.elapsed());

    // Cancelled while it runs, from another thread.
    let flag = std::sync::Arc::new(AtomicBool::new(false));
    let worker = {
        let flag = flag.clone();
        std::thread::spawn(move || pbkdf2(Hash::Sha256, &Secret::new(b"password".to_vec()), b"salt", u32::MAX, 32, &flag).map(|_| ()))
    };
    std::thread::sleep(std::time::Duration::from_millis(50));
    flag.store(true, Ordering::Relaxed);
    assert_eq!(worker.join().expect("no panic"), Err(CryptoError::Cancelled));

    // A count under one slice never looks, and is not stopped by a flag set before it: the answer is whole
    // or absent, never a partial key. (4095 iterations make no look; the flag is set.)
    assert_eq!(pbkdf2(Hash::Sha1, &password, b"salt", 4096, 20, &gone).map(|s| hex(s.bytes())), Ok("4b007901b765489abead49d926f721d065a429c1".to_string()));
    assert_eq!(pbkdf2(Hash::Sha1, &password, b"salt", 4097, 20, &gone).map(|_| ()), Err(CryptoError::Cancelled));
}

#[test]
fn hkdf_gives_the_published_keys_up_to_its_longest_and_no_further() {
    let all = vectors();
    for row in rows(&all, "hkdf", 36) {
        let got = hkdf(hash(row), &Secret::new(bytes(row, "key")), &bytes(row, "salt"), &bytes(row, "info"), number(row, "len"));
        assert_eq!(
            got.as_ref().map(|s| hex(s.bytes())).map_err(|e| *e),
            Ok(text(row, "out").to_string()),
            "{} len {} {}", text(row, "hash"), number(row, "len"), text(row, "note")
        );
    }
    for hash in [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512] {
        let key = Secret::new(vec![1; 32]);
        assert_eq!(hkdf(hash, &key, b"", b"", 255 * hash.output_len()).map(|s| s.len()), Ok(255 * hash.output_len()));
        assert_eq!(hkdf(hash, &key, b"", b"", 255 * hash.output_len() + 1).map(|_| ()), Err(CryptoError::OutputLength));
    }
}

/// One sealed row: encrypting gives it, decrypting gives the plaintext back, and no changed input opens it.
fn check_gcm(row: &Value, source: &str) {
    let key = Secret::new(bytes(row, "key"));
    let (iv, aad, plaintext, sealed) = (bytes(row, "iv"), bytes(row, "aad"), bytes(row, "plaintext"), bytes(row, "sealed"));
    let bits = number(row, "tag_bits") as u32;
    let what = format!("{source}: key {} iv {} aad {} tag {bits} text {}", key.len(), iv.len(), aad.len(), plaintext.len());
    assert_eq!(gcm_encrypt(&key, &iv, &aad, bits, &plaintext).map(|c| hex(&c)), Ok(hex(&sealed)), "{what}: encrypt");
    assert_eq!(gcm_decrypt(&key, &iv, &aad, bits, &sealed).map(|p| hex(&p)), Ok(hex(&plaintext)), "{what}: decrypt");

    let refused = |key: &Secret, iv: &[u8], aad: &[u8], sealed: &[u8], change: &str| {
        assert_eq!(gcm_decrypt(key, iv, aad, bits, sealed), Err(CryptoError::NotAuthentic), "{what}: {change} must not open");
    };
    // The last bit of the tag as it was cut: a comparison over fewer bytes than asked would let this through.
    let mut last = sealed.clone();
    *last.last_mut().unwrap() ^= 1;
    refused(&key, &iv, &aad, &last, "a tag with its last bit changed");
    let mut first_of_tag = sealed.clone();
    first_of_tag[plaintext.len()] ^= 0x80;
    refused(&key, &iv, &aad, &first_of_tag, "a tag with its first bit changed");
    if !plaintext.is_empty() {
        let mut body = sealed.clone();
        body[0] ^= 1;
        refused(&key, &iv, &aad, &body, "a changed ciphertext");
    }
    let mut other_aad = aad.clone();
    other_aad.push(0);
    refused(&key, &iv, &other_aad, &sealed, "other additional data");
    let mut other_iv = iv.clone();
    other_iv[0] ^= 1;
    refused(&key, &other_iv, &aad, &sealed, "another IV");
    let mut other_key = key.bytes().to_vec();
    other_key[0] ^= 1;
    refused(&Secret::new(other_key), &iv, &aad, &sealed, "another key");
    refused(&key, &iv, &aad, &sealed[..sealed.len() - 1], "a sealed text one byte short");
    refused(&key, &iv, &aad, &sealed[..(bits as usize / 8) - 1], "less than a tag");
}

#[test]
fn aes_gcm_seals_and_opens_the_published_cases_for_every_tag_and_iv_length() {
    let all = vectors();
    let mut iv_lengths = std::collections::BTreeSet::new();
    let mut tags = std::collections::BTreeSet::new();
    for row in rows(&all, "gcm", 117) {
        check_gcm(row, "vectors.json");
        iv_lengths.insert(bytes(row, "iv").len());
        tags.insert(number(row, "tag_bits") as u32);
    }
    let chrome: Value = serde_json::from_str(include_str!("../tests/gcm_short_iv_cft148.json")).expect("the Chrome file");
    for row in rows(&chrome, "gcm", 32) {
        check_gcm(row, "Chrome 148");
        iv_lengths.insert(bytes(row, "iv").len());
    }
    // What was checked: every tag length taken, and every IV length from 1 to 32 bytes and the longest.
    assert_eq!(tags.into_iter().collect::<Vec<_>>(), GCM_TAG_BITS.to_vec());
    for len in (1..=32).chain([48, 63, GCM_IV_MAX]) {
        assert!(iv_lengths.contains(&len), "no vector with an IV of {len} bytes");
    }
}

#[test]
fn aes_gcm_refuses_what_it_does_not_take() {
    let key = Secret::new(vec![1; 16]);
    let iv = [3u8; 12];
    for bits in [0, 8, 16, 24, 31, 33, 40, 100, 127, 129, 136, 256] {
        assert_eq!(gcm_encrypt(&key, &iv, b"", bits, b"abc"), Err(CryptoError::TagLength), "tag of {bits} bits");
        assert_eq!(gcm_decrypt(&key, &iv, b"", bits, &[0; 40]), Err(CryptoError::TagLength), "tag of {bits} bits");
    }
    assert_eq!(gcm_encrypt(&key, &[], b"", 128, b"abc"), Err(CryptoError::IvLength));
    assert_eq!(gcm_encrypt(&key, &[0; GCM_IV_MAX + 1], b"", 128, b"abc"), Err(CryptoError::IvLength));
    assert_eq!(gcm_decrypt(&key, &[], b"", 128, &[0; 40]), Err(CryptoError::IvLength));
    assert_eq!(gcm_decrypt(&key, &[], b"", 96, &[0; 40]), Err(CryptoError::IvLength));
    for len in [0, 1, 15, 17, 24, 31, 33, 64] {
        let key = Secret::new(vec![1; len]);
        assert_eq!(gcm_encrypt(&key, &iv, b"", 128, b"abc"), Err(CryptoError::KeyLength), "key of {len} bytes");
        assert_eq!(gcm_decrypt(&key, &iv, b"", 128, &[0; 40]), Err(CryptoError::KeyLength), "key of {len} bytes");
        assert_eq!(gcm_decrypt(&key, &iv, b"", 32, &[0; 40]), Err(CryptoError::KeyLength), "key of {len} bytes, cut tag");
    }
}

#[test]
fn random_secrets_have_the_length_asked_and_differ() {
    let (a, b) = (random_secret(32).expect("random"), random_secret(32).expect("random"));
    assert_eq!((a.len(), b.len()), (32, 32));
    assert_ne!(a.bytes(), b.bytes(), "two random keys were equal");
    assert_ne!(a.bytes(), &[0u8; 32], "a random key was all zero");
    assert!(random_secret(0).expect("random").is_empty());
}

#[test]
fn a_secret_prints_its_length_and_none_of_its_bytes() {
    let secret = Secret::new(b"hunter2-hunter2".to_vec());
    let shown = format!("{secret:?}");
    assert_eq!(shown, "Secret(15 bytes)");
    assert!(!shown.contains("hunter"));
}

#[test]
fn hash_names_are_read_in_any_case_and_no_other_name_is() {
    for (name, hash) in [("SHA-1", Hash::Sha1), ("sha-256", Hash::Sha256), ("Sha-384", Hash::Sha384), ("SHA-512", Hash::Sha512)] {
        assert_eq!(Hash::named(name), Some(hash));
        assert_eq!(hash.name(), name.to_ascii_uppercase());
        assert_eq!(digest(hash, b"").len(), hash.output_len());
    }
    for name in ["", "SHA-224", "SHA256", "MD5", "SHA-3", " SHA-256", "SHA-256 "] {
        assert_eq!(Hash::named(name), None, "{name:?}");
    }
}

/// Chrome 148 keeps an HMAC key of 250 bits as 32 bytes ending in `c0`, and one of 249 as ending in `80`
/// (`docs/diagnostics/2027-01-02/subtle_crypto/cft148_secure2.json`, "import hmac length 250 of 256").
#[test]
fn a_key_of_a_length_that_is_no_whole_bytes_keeps_its_first_bits() {
    let kept = |bits: usize| {
        let mut secret = Secret::new(vec![0xff; 32]);
        secret.keep_bits(bits);
        secret.bytes().to_vec()
    };
    assert_eq!(kept(256), vec![0xff; 32]);
    assert_eq!(kept(250), [vec![0xff; 31], vec![0xc0]].concat());
    assert_eq!(kept(249), [vec![0xff; 31], vec![0x80]].concat());
    assert_eq!(kept(100), [vec![0xff; 12], vec![0xf0]].concat());
    assert_eq!(kept(8), vec![0xff]);
    assert_eq!(kept(0), Vec::<u8>::new());
}
