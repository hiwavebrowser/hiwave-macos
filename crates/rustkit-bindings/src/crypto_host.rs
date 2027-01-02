//! `crypto.subtle`: the keys a document holds and the work done with them. `web_subtle.js` is the page side.
//!
//! A key's bytes stay on this side. Script holds a number for a key; what the key may be used for, and whether
//! it may be exported, is decided here from the key's own record, whatever the page side says. The bytes are
//! kept in [`rustkit_crypto::Secret`] (wiped when dropped, its `Debug` shows a length), are never written to a
//! log, and leave only through `export` of an extractable key.
//!
//! Work runs on two threads for the whole process. They take the documents in turn, one job of a document at a
//! time, so a document with a long queue holds one thread at most. Each document has a flag the long work
//! looks at: when the document goes, its queued jobs are dropped and a running PBKDF2 stops at its next slice.
//!
//! Results wait in the document's list until its timer turn takes them (`__rk.cryptoPump`, as
//! BroadcastChannel's messages do), in the order the work ended.
//!
//! Limits of this engine, each answered with an `OperationError`: [`MAX_JOBS`] jobs of a document queued or
//! running, [`MAX_KEYS`] keys of a document, [`MAX_DATA`] bytes in one call, [`MAX_ITERATIONS`] PBKDF2
//! iterations, [`MAX_PBKDF2_WORK`] iterations times output blocks and [`MAX_DERIVED`] bytes derived, and an
//! AES-GCM IV of at most [`rustkit_crypto::GCM_IV_MAX`] bytes.

use rustkit_crypto::{self as rc, CryptoError, Hash, Secret};
use rustkit_js::{JsRuntime, JsValue};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once, OnceLock};

/// Jobs of one document that are queued or running.
pub(crate) const MAX_JOBS: usize = 64;
/// Keys one document holds.
pub(crate) const MAX_KEYS: usize = 65_536;
/// Bytes of data, additional data, salt or info in one call.
pub(crate) const MAX_DATA: usize = 256 << 20;
/// PBKDF2 iterations in one call.
pub(crate) const MAX_ITERATIONS: u64 = 10_000_000;
/// PBKDF2 iterations times the blocks of output asked for, in one call.
pub(crate) const MAX_PBKDF2_WORK: u64 = 40_000_000;
/// Bytes derived in one call.
pub(crate) const MAX_DERIVED: u64 = 1 << 20;
/// Bytes of an HMAC key made here.
const MAX_HMAC_KEY: u64 = 65_536;
const THREADS: usize = 2;
/// Where this file's keys in the runtime's byte stash start (script's own count up from 0, sockets' from 1 << 52).
const STASH: u64 = 1 << 51;

/// What a key may do, as bits in Chrome's order of `CryptoKey.usages`.
pub(crate) mod usage {
    pub const ENCRYPT: u8 = 1;
    pub const DECRYPT: u8 = 2;
    pub const SIGN: u8 = 4;
    pub const VERIFY: u8 = 8;
    pub const DERIVE_KEY: u8 = 16;
    pub const DERIVE_BITS: u8 = 32;
    pub const WRAP_KEY: u8 = 64;
    pub const UNWRAP_KEY: u8 = 128;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Hmac(Hash),
    AesGcm,
    Pbkdf2,
    Hkdf,
}

impl Kind {
    fn allowed(self) -> u8 {
        match self {
            Kind::Hmac(_) => usage::SIGN | usage::VERIFY,
            Kind::AesGcm => usage::ENCRYPT | usage::DECRYPT | usage::WRAP_KEY | usage::UNWRAP_KEY,
            Kind::Pbkdf2 | Kind::Hkdf => usage::DERIVE_KEY | usage::DERIVE_BITS,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Hmac(_) => "HMAC",
            Kind::AesGcm => "AES-GCM",
            Kind::Pbkdf2 => "PBKDF2",
            Kind::Hkdf => "HKDF",
        }
    }

    /// From the page side's `{"name": .., "hash": ..}`.
    fn of(alg: &Value) -> Result<Kind, Fail> {
        Ok(match alg["name"].as_str().unwrap_or("") {
            "HMAC" => Kind::Hmac(hash_of(alg)?),
            "AES-GCM" => Kind::AesGcm,
            "PBKDF2" => Kind::Pbkdf2,
            "HKDF" => Kind::Hkdf,
            _ => return Err(fail("NotSupportedError", "Algorithm: Unrecognized name")),
        })
    }
}

fn hash_of(alg: &Value) -> Result<Hash, Fail> {
    alg["hash"].as_str().and_then(Hash::named).ok_or_else(|| fail("NotSupportedError", "Algorithm: Unrecognized name"))
}

struct Key {
    kind: Kind,
    /// The length `CryptoKey.algorithm` gives: the key's bits for HMAC and AES, 0 for a key to derive from.
    bits: u64,
    extractable: bool,
    usages: u8,
    secret: Arc<Secret>,
}

/// An error's name and the text Chrome 148 gives with it.
type Fail = (&'static str, String);

fn fail(name: &'static str, message: &str) -> Fail {
    (name, message.to_string())
}

const BAD_USAGES: &str = "Cannot create a key using the specified key usages.";
const NO_USAGES: &str = "Usages cannot be empty when creating a key.";
const AES_192: &str = "192-bit AES keys are not supported";
const WRONG_ALGORITHM: &str = "key.algorithm does not match that of operation";
const WRONG_USAGE: &str = "key.usages does not permit this operation";

/// The key `bytes` are, as `importKey` of raw bytes makes it. The checks are in Chrome's order.
fn import(kind: Kind, mut bytes: Secret, length: Option<u64>, extractable: bool, usages: u8) -> Result<Key, Fail> {
    if usages & !kind.allowed() != 0 {
        return Err(fail("SyntaxError", BAD_USAGES));
    }
    let bits = match kind {
        Kind::Pbkdf2 | Kind::Hkdf => {
            if extractable {
                return Err(fail("SyntaxError", "KDF keys must set extractable=false"));
            }
            0
        }
        Kind::AesGcm => match bytes.len() {
            16 | 32 => bytes.len() as u64 * 8,
            24 => return Err(fail("OperationError", AES_192)),
            _ => return Err(fail("DataError", "AES key data must be 128 or 256 bits")),
        },
        Kind::Hmac(_) => {
            if bytes.is_empty() {
                return Err(fail("DataError", "HMAC key data must not be empty"));
            }
            let whole = bytes.len() as u64 * 8;
            match length {
                None => whole,
                Some(asked) if asked <= whole && asked + 8 > whole => {
                    bytes.keep_bits(asked as usize);
                    asked
                }
                Some(_) => {
                    return Err(fail(
                        "DataError",
                        "The optional HMAC key length must be shorter than the key data, and by no more than 7 bits.",
                    ))
                }
            }
        }
    };
    if usages == 0 {
        return Err(fail("SyntaxError", NO_USAGES));
    }
    Ok(Key { kind, bits, extractable, usages, secret: Arc::new(bytes) })
}

/// A new key of random bytes, as `generateKey` makes it.
fn generate(kind: Kind, length: Option<u64>, extractable: bool, usages: u8) -> Result<Key, Fail> {
    if usages & !kind.allowed() != 0 {
        return Err(fail("SyntaxError", BAD_USAGES));
    }
    let bits = derived_bits(kind, length, "OperationError")?.ok_or_else(|| fail("NotSupportedError", "Unsupported operation: generateKey"))?;
    if usages == 0 {
        return Err(fail("SyntaxError", NO_USAGES));
    }
    let mut bytes = rc::random_secret(bits.div_ceil(8) as usize).map_err(|_| fail("OperationError", ""))?;
    bytes.keep_bits(bits as usize);
    Ok(Key { kind, bits, extractable, usages, secret: Arc::new(bytes) })
}

/// How many bits a new key of `kind` has when `length` was asked for: `None` for a kind that has no length
/// of its own (a key to derive from). `zero` is the error an HMAC length of 0 is: Chrome 148 answers
/// generateKey with an OperationError and deriveKey with a TypeError.
fn derived_bits(kind: Kind, length: Option<u64>, zero: &'static str) -> Result<Option<u64>, Fail> {
    Ok(Some(match kind {
        Kind::Pbkdf2 | Kind::Hkdf => return Ok(None),
        Kind::AesGcm => match length {
            Some(128) => 128,
            Some(256) => 256,
            Some(192) => return Err(fail("OperationError", AES_192)),
            _ => return Err(fail("OperationError", "AES key length must be 128 or 256 bits")),
        },
        Kind::Hmac(hash) => match length {
            None => hash.block_len() as u64 * 8,
            Some(0) => return Err(fail(zero, "HMAC key length must not be zero")),
            Some(bits) if bits <= MAX_HMAC_KEY * 8 => bits,
            Some(_) => return Err(fail("OperationError", "The HMAC key length is more than this engine makes")),
        },
    }))
}

/// What a job gave.
enum Outcome {
    Bytes(Vec<u8>),
    Bool(bool),
    /// Bytes derived to become a key, and what the key is to be.
    NewKey { kind: Kind, bits: u64, extractable: bool, usages: u8, secret: Secret },
    Fail(Fail),
}

type Work = Box<dyn FnOnce(&AtomicBool) -> Outcome + Send>;

/// One document's side of the pool.
struct Doc {
    queue: Mutex<VecDeque<(u64, Work)>>,
    /// In the pool's ready list, or held by a thread. Changed under `queue`'s lock.
    scheduled: AtomicBool,
    done: Mutex<Vec<(u64, Outcome)>>,
    /// Jobs queued or running.
    open: AtomicUsize,
    /// The document has gone: its work is dropped.
    gone: AtomicBool,
}

struct Pool {
    ready: Mutex<VecDeque<Arc<Doc>>>,
    bell: Condvar,
    started: Once,
}

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| Pool { ready: Mutex::new(VecDeque::new()), bell: Condvar::new(), started: Once::new() })
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn submit(doc: &Arc<Doc>, id: u64, work: Work) {
    let pool = pool();
    pool.started.call_once(|| {
        for n in 0..THREADS {
            // A thread that can not be started leaves the work to the others; with none, jobs wait.
            let _ = std::thread::Builder::new().name(format!("subtle-crypto-{n}")).spawn(serve);
        }
    });
    doc.open.fetch_add(1, Ordering::SeqCst);
    let mut queue = lock(&doc.queue);
    queue.push_back((id, work));
    let ready = !doc.scheduled.swap(true, Ordering::SeqCst);
    drop(queue);
    if ready {
        lock(&pool.ready).push_back(doc.clone());
        pool.bell.notify_one();
    }
}

fn serve() {
    let pool = pool();
    loop {
        let doc = {
            let mut ready = lock(&pool.ready);
            loop {
                if let Some(doc) = ready.pop_front() {
                    break doc;
                }
                ready = pool.bell.wait(ready).unwrap_or_else(|e| e.into_inner());
            }
        };
        let job = lock(&doc.queue).pop_front();
        if let Some((id, work)) = job {
            if !doc.gone.load(Ordering::SeqCst) {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&doc.gone)))
                    .unwrap_or_else(|_| Outcome::Fail(fail("OperationError", "")));
                if !doc.gone.load(Ordering::SeqCst) {
                    lock(&doc.done).push((id, outcome));
                }
            }
            doc.open.fetch_sub(1, Ordering::SeqCst);
            crate::broadcast_host::wake();
        }
        // One job a turn: a document with more goes to the back of the line.
        let queue = lock(&doc.queue);
        if queue.is_empty() {
            doc.scheduled.store(false, Ordering::SeqCst);
        } else {
            drop(queue);
            lock(&pool.ready).push_back(doc.clone());
            pool.bell.notify_one();
        }
    }
}

struct Registry {
    keys: RefCell<HashMap<u64, Key>>,
    next_key: Cell<u64>,
    next_job: Cell<u64>,
    next_stash: Cell<u64>,
    stash: Rc<RefCell<HashMap<u64, Vec<u8>>>>,
    doc: Arc<Doc>,
}

impl Registry {
    fn keep(&self, key: Key) -> Result<Value, Fail> {
        let mut keys = self.keys.borrow_mut();
        if keys.len() >= MAX_KEYS {
            return Err(fail("OperationError", "This document holds as many keys as this engine keeps for one"));
        }
        let handle = self.next_key.get();
        self.next_key.set(handle + 1);
        let answer = json!({ "h": handle, "len": key.bits, "usages": key.usages });
        keys.insert(handle, key);
        Ok(answer)
    }

    /// The bytes script stashed under `key` (taken: they are there once), or none.
    fn taken(&self, key: &Value) -> Result<Vec<u8>, Fail> {
        let Some(key) = key.as_u64() else { return Ok(Vec::new()) };
        let bytes = self.stash.borrow_mut().remove(&key).unwrap_or_default();
        if bytes.len() > MAX_DATA {
            return Err(fail("OperationError", "The data is more than this engine takes in one call"));
        }
        Ok(bytes)
    }

    fn stashed(&self, bytes: Vec<u8>) -> u64 {
        let key = STASH + self.next_stash.get();
        self.next_stash.set(self.next_stash.get() + 1);
        self.stash.borrow_mut().insert(key, bytes);
        key
    }

    /// The key behind `handle`, if it is of `kind` and may be used for `usage`.
    fn key_for(&self, handle: &Value, kind: &str, usage: u8) -> Result<(Kind, Arc<Secret>), Fail> {
        let keys = self.keys.borrow();
        let key = handle.as_u64().and_then(|h| keys.get(&h)).ok_or_else(|| fail("InvalidAccessError", WRONG_ALGORITHM))?;
        if key.kind.name() != kind {
            return Err(fail("InvalidAccessError", WRONG_ALGORITHM));
        }
        if key.usages & usage == 0 {
            return Err(fail("InvalidAccessError", WRONG_USAGE));
        }
        Ok((key.kind, key.secret.clone()))
    }

    fn key_op(&self, op: &str, p: &Value, stash: &Value) -> Result<Value, Fail> {
        let length = p["alg"]["length"].as_u64();
        let extractable = p["extractable"].as_bool().unwrap_or(false);
        let usages = p["usages"].as_u64().unwrap_or(0) as u8;
        match op {
            "import" => {
                // Taken first, so that a refused import leaves nothing behind.
                let bytes = Secret::new(self.taken(stash)?);
                self.keep(import(Kind::of(&p["alg"])?, bytes, length, extractable, usages)?)
            }
            "generate" => self.keep(generate(Kind::of(&p["alg"])?, length, extractable, usages)?),
            "export" => {
                let keys = self.keys.borrow();
                let key = p["h"].as_u64().and_then(|h| keys.get(&h)).ok_or_else(|| fail("InvalidAccessError", "key is not extractable"))?;
                if !key.extractable {
                    return Err(fail("InvalidAccessError", "key is not extractable"));
                }
                Ok(json!({ "b": self.stashed(key.secret.bytes().to_vec()) }))
            }
            _ => Err(fail("NotSupportedError", "Unsupported operation")),
        }
    }

    /// Checks a job and puts it in the line. The checks are in Chrome's order; the bytes script stashed for it
    /// are taken whatever comes of it.
    fn start(&self, op: &str, p: &Value) -> Result<Value, Fail> {
        let input = |name: &str| self.taken(&p[name]);
        let (data, other, iv, aad, salt, info) =
            (input("data"), input("sig"), input("iv"), input("aad"), input("salt"), input("info"));
        let (data, other, iv, aad, salt, info) = (data?, other?, iv?, aad?, salt?, info?);
        let name = p["alg"]["name"].as_str().unwrap_or("");
        let work: Work = match op {
            "sign" | "verify" => {
                let usage = if op == "sign" { usage::SIGN } else { usage::VERIFY };
                let (kind, key) = self.key_for(&p["h"], name, usage)?;
                let Kind::Hmac(hash) = kind else { return Err(fail("NotSupportedError", "Unsupported operation")) };
                if op == "sign" {
                    Box::new(move |_| Outcome::Bytes(rc::hmac_sign(hash, &key, &data)))
                } else {
                    Box::new(move |_| Outcome::Bool(rc::hmac_verify(hash, &key, &data, &other)))
                }
            }
            "encrypt" | "decrypt" => {
                let usage = if op == "encrypt" { usage::ENCRYPT } else { usage::DECRYPT };
                let (kind, key) = self.key_for(&p["h"], name, usage)?;
                if kind != Kind::AesGcm {
                    return Err(fail("NotSupportedError", "Unsupported operation"));
                }
                let tag = p["alg"]["tagLength"].as_u64().unwrap_or(128);
                let Some(&tag) = rc::GCM_TAG_BITS.iter().find(|bits| u64::from(**bits) == tag) else {
                    return Err(fail("OperationError", "The tag length is invalid: Must be 32, 64, 96, 104, 112, 120, or 128 bits"));
                };
                if iv.len() > rc::GCM_IV_MAX {
                    return Err(fail("OperationError", "The IV is longer than this engine takes"));
                }
                if op == "decrypt" && data.len() < (tag / 8) as usize {
                    return Err(fail("OperationError", "The provided data is too small"));
                }
                let seal = op == "encrypt";
                Box::new(move |_| {
                    let made = if seal { rc::gcm_encrypt(&key, &iv, &aad, tag, &data) } else { rc::gcm_decrypt(&key, &iv, &aad, tag, &data) };
                    // Chrome gives no text with these: nothing says which of key, IV, data or tag was wrong.
                    made.map_or_else(|_| Outcome::Fail(fail("OperationError", "")), Outcome::Bytes)
                })
            }
            "deriveBits" | "deriveKey" => {
                let usage = if op == "deriveBits" { usage::DERIVE_BITS } else { usage::DERIVE_KEY };
                let (kind, key) = self.key_for(&p["h"], name, usage)?;
                // What the bits become: the page's, or a key.
                let target = if op == "deriveKey" {
                    let made = Kind::of(&p["derived"])?;
                    let usages = p["usages"].as_u64().unwrap_or(0) as u8;
                    if usages & !made.allowed() != 0 {
                        return Err(fail("SyntaxError", BAD_USAGES));
                    }
                    Some((made, p["extractable"].as_bool().unwrap_or(false), usages))
                } else {
                    None
                };
                let length = match target {
                    Some((made, ..)) => derived_bits(made, p["derived"]["length"].as_u64(), "TypeError")?,
                    None => p["length"].as_u64(),
                };
                let derive = self.derive(kind, key, &p["alg"], length, salt, info)?;
                match target {
                    None => Box::new(move |gone| derive(gone).map_or_else(Outcome::Fail, |bits| Outcome::Bytes(bits.bytes().to_vec()))),
                    Some((kind, extractable, usages)) => Box::new(move |gone| {
                        derive(gone).map_or_else(Outcome::Fail, |secret| Outcome::NewKey {
                            kind,
                            bits: length.unwrap_or(0),
                            extractable,
                            usages,
                            secret,
                        })
                    }),
                }
            }
            _ => return Err(fail("NotSupportedError", "Unsupported operation")),
        };
        if self.doc.open.load(Ordering::SeqCst) >= MAX_JOBS {
            return Err(fail("OperationError", "This document has as much work waiting as this engine queues for one"));
        }
        let id = self.next_job.get();
        self.next_job.set(id + 1);
        submit(&self.doc, id, work);
        Ok(json!({ "id": id }))
    }

    /// The derivation `alg` asks of `key`, checked, as work for a thread.
    #[allow(clippy::type_complexity)]
    fn derive(
        &self,
        kind: Kind,
        key: Arc<Secret>,
        alg: &Value,
        length: Option<u64>,
        salt: Vec<u8>,
        info: Vec<u8>,
    ) -> Result<Box<dyn FnOnce(&AtomicBool) -> Result<Secret, Fail> + Send>, Fail> {
        let failed = |e: CryptoError| match e {
            CryptoError::OutputLength => fail("OperationError", "The length provided for HKDF is too large."),
            _ => fail("OperationError", ""),
        };
        match kind {
            Kind::Pbkdf2 => {
                let Some(bits) = length else {
                    return Err(fail("OperationError", "No length was specified for the PBKDF2 Derive Bits operation."));
                };
                if bits % 8 != 0 {
                    return Err(fail("OperationError", "Length for PBKDF2 key derivation must be a multiple of 8 bits."));
                }
                let iterations = alg["iterations"].as_u64().unwrap_or(0);
                if iterations == 0 {
                    return Err(fail("OperationError", "PBKDF2 requires iterations > 0"));
                }
                let hash = hash_of(alg)?;
                let len = (bits / 8) as usize;
                let blocks = (len as u64).div_ceil(hash.output_len() as u64);
                if bits / 8 > MAX_DERIVED || iterations > MAX_ITERATIONS || iterations.saturating_mul(blocks) > MAX_PBKDF2_WORK {
                    return Err(fail("OperationError", "PBKDF2 was asked for more work than this engine does in one call"));
                }
                Ok(Box::new(move |gone| rc::pbkdf2(hash, &key, &salt, iterations as u32, len, gone).map_err(failed)))
            }
            Kind::Hkdf => {
                let Some(bits) = length else {
                    return Err(fail("OperationError", "No length was specified for the HKDF Derive Bits operation."));
                };
                if bits % 8 != 0 {
                    return Err(fail("OperationError", "The length provided for HKDF is not a multiple of 8 bits."));
                }
                let hash = hash_of(alg)?;
                let len = (bits / 8) as usize;
                if len > 255 * hash.output_len() {
                    return Err(fail("OperationError", "The length provided for HKDF is too large."));
                }
                Ok(Box::new(move |_| rc::hkdf(hash, &key, &salt, &info, len).map_err(failed)))
            }
            _ => Err(fail("NotSupportedError", "Unsupported operation")),
        }
    }

    /// What has ended since the last call, in the order it ended, as the page side reads it.
    fn poll(&self) -> Value {
        let done = std::mem::take(&mut *lock(&self.doc.done));
        let mut out = Vec::with_capacity(done.len());
        for (id, outcome) in done {
            out.push(match outcome {
                Outcome::Bytes(bytes) => json!([id, "b", self.stashed(bytes)]),
                Outcome::Bool(yes) => json!([id, if yes { "t" } else { "f" }]),
                Outcome::Fail((name, message)) => json!([id, "e", name, message]),
                Outcome::NewKey { kind, bits, extractable, usages, secret } => {
                    let length = matches!(kind, Kind::Hmac(_)).then_some(bits);
                    match import(kind, secret, length, extractable, usages).and_then(|key| self.keep(key)) {
                        Ok(key) => json!([id, "k", key]),
                        Err((name, message)) => json!([id, "e", name, message]),
                    }
                }
            });
        }
        Value::Array(out)
    }
}

/// Ends the document's work and forgets its keys when its bindings go (the JS context may keep the host
/// functions past the page).
pub struct Guard(Rc<Registry>);

impl Guard {
    /// Results that wait for the document's timer turn.
    pub fn pending(&self) -> usize {
        lock(&self.0.doc.done).len()
    }

    /// Jobs queued or running.
    pub fn in_flight(&self) -> usize {
        self.0.doc.open.load(Ordering::SeqCst)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.doc.gone.store(true, Ordering::SeqCst);
        lock(&self.0.doc.queue).clear();
        lock(&self.0.doc.done).clear();
        self.0.keys.borrow_mut().clear();
    }
}

fn answer(result: Result<Value, Fail>) -> JsValue {
    JsValue::String(match result {
        Ok(value) => value.to_string(),
        Err((name, message)) => json!({ "e": [name, message] }).to_string(),
    })
}

fn text(args: &[JsValue], i: usize) -> &str {
    match args.get(i) {
        Some(JsValue::String(s)) => s,
        _ => "",
    }
}

fn parsed(args: &[JsValue], i: usize) -> Value {
    serde_json::from_str(text(args, i)).unwrap_or(Value::Null)
}

pub fn install(runtime: &mut JsRuntime) -> Result<Guard, rustkit_js::JsError> {
    let reg = Rc::new(Registry {
        keys: RefCell::new(HashMap::new()),
        next_key: Cell::new(1),
        next_job: Cell::new(1),
        next_stash: Cell::new(0),
        stash: runtime.byte_stash(),
        doc: Arc::new(Doc {
            queue: Mutex::new(VecDeque::new()),
            scheduled: AtomicBool::new(false),
            done: Mutex::new(Vec::new()),
            open: AtomicUsize::new(0),
            gone: AtomicBool::new(false),
        }),
    });

    // key(op, params JSON, stash key) -> JSON: "import", "generate", "export".
    let r = reg.clone();
    runtime.register_host_function_by_op(
        "__rustkit_subtle_key",
        3,
        0,
        Box::new(move |args| {
            let stash = match args.get(2) {
                Some(JsValue::Number(n)) if *n >= 0.0 => json!(*n as u64),
                _ => Value::Null,
            };
            answer(r.key_op(text(args, 0), &parsed(args, 1), &stash))
        }),
    )?;

    // start(op, params JSON) -> {"id": n} or {"e": [name, text]}.
    let r = reg.clone();
    runtime.register_host_function_by_op(
        "__rustkit_subtle_start",
        2,
        0,
        Box::new(move |args| answer(r.start(text(args, 0), &parsed(args, 1)))),
    )?;

    // poll() -> [[id, kind, ..], ..] of what ended.
    let r = reg.clone();
    runtime.register_host_function("__rustkit_subtle_poll", 0, Box::new(move |_| JsValue::String(r.poll().to_string())))?;

    Ok(Guard(reg))
}
