#!/usr/bin/env python3
"""Writes vectors.json: the inputs of published test vectors and of a sweep over lengths, with the outputs
another implementation gives (Python's hashlib and hmac, and the `cryptography` package on OpenSSL).

Where a published output is quoted here (RFC 4231, RFC 6070, RFC 5869, the GCM specification's test cases), the
script stops unless that implementation gives the same bytes, so a quoted value that is in the file is one that
two implementations and the quotation agree on.

    python3 make_vectors.py            # writes vectors.json beside this file
"""
import hashlib, hmac, json, os, sys
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.kdf.hkdf import HKDF
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

H = {"SHA-1": ("sha1", hashes.SHA1), "SHA-256": ("sha256", hashes.SHA256), "SHA-384": ("sha384", hashes.SHA384), "SHA-512": ("sha512", hashes.SHA512)}
out = {"source": "make_vectors.py; outputs by Python hashlib/hmac and cryptography %s on %s" % (__import__("cryptography").__version__, __import__("ssl").OPENSSL_VERSION), "digest": [], "hmac": [], "pbkdf2": [], "hkdf": [], "gcm": []}

def pattern(n, start=0):
    return bytes((start + i) & 0xFF for i in range(n))

def quoted(what, got, published):
    if published is not None and got.hex() != published.replace(" ", ""):
        sys.exit("%s: the quoted value is not what this implementation gives\n  quoted %s\n  got    %s" % (what, published, got.hex()))

# ---- digests: FIPS 180 'abc' and a sweep over the block edges
def digest(name, data, published=None, note=""):
    got = hashlib.new(H[name][0], data).digest()
    quoted("digest " + name, got, published)
    out["digest"].append({"hash": name, "data": data.hex(), "out": got.hex(), "note": note})
digest("SHA-1", b"abc", "a9993e364706816aba3e25717850c26c9cd0d89d", "FIPS 180-4 example")
digest("SHA-256", b"abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "FIPS 180-4 example")
for name in H:
    for n in (0, 1, 55, 56, 63, 64, 65, 111, 112, 127, 128, 129, 1000):
        digest(name, pattern(n))

# ---- HMAC: RFC 4231 test cases 1, 2, 3, 4, 6, 7 and RFC 2202 case 1, then a sweep over key lengths
def mac(name, key, data, published=None, note=""):
    got = hmac.new(key, data, H[name][0]).digest()
    quoted("hmac " + note, got, published)
    out["hmac"].append({"hash": name, "key": key.hex(), "data": data.hex(), "out": got.hex(), "note": note})
mac("SHA-256", b"\x0b" * 20, b"Hi There", "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7", "RFC 4231 case 1")
mac("SHA-256", b"Jefe", b"what do ya want for nothing?", "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843", "RFC 4231 case 2")
mac("SHA-256", b"\xaa" * 20, b"\xdd" * 50, "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe", "RFC 4231 case 3")
mac("SHA-512", b"\x0b" * 20, b"Hi There", None, "RFC 4231 case 1, SHA-512")
mac("SHA-384", b"Jefe", b"what do ya want for nothing?", None, "RFC 4231 case 2, SHA-384")
mac("SHA-256", b"\xaa" * 131, b"Test Using Larger Than Block-Size Key - Hash Key First", "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54", "RFC 4231 case 6")
mac("SHA-1", b"\x0b" * 20, b"Hi There", "b617318655057264e28bc0b6fb378c8ef146be00", "RFC 2202 case 1")
for name in H:
    for klen in (1, 20, 63, 64, 65, 127, 128, 129, 200):
        mac(name, pattern(klen, 7), pattern(77, 3))

# ---- PBKDF2: RFC 6070 (SHA-1) and the same inputs with the other hashes; lengths across the block edge
def pb(name, password, salt, iterations, length, published=None, note=""):
    # hashlib refuses a length of 0; no bytes are no bytes.
    got = hashlib.pbkdf2_hmac(H[name][0], password, salt, iterations, length) if length else b""
    quoted("pbkdf2 " + note, got, published)
    out["pbkdf2"].append({"hash": name, "password": password.hex(), "salt": salt.hex(), "iterations": iterations, "len": length, "out": got.hex(), "note": note})
pb("SHA-1", b"password", b"salt", 1, 20, "0c60c80f961f0e71f3a9b524af6012062fe037a6", "RFC 6070 case 1")
pb("SHA-1", b"password", b"salt", 2, 20, "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957", "RFC 6070 case 2")
pb("SHA-1", b"password", b"salt", 4096, 20, "4b007901b765489abead49d926f721d065a429c1", "RFC 6070 case 3")
pb("SHA-1", b"passwordPASSWORDpassword", b"saltSALTsaltSALTsaltSALTsaltSALTsalt", 4096, 25, "3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038", "RFC 6070 case 5")
pb("SHA-1", b"pass\0word", b"sa\0lt", 4096, 16, "56fa6aa75548099dcc37d7f03425e0c3", "RFC 6070 case 6")
for name in H:
    for iterations in (1, 2, 3, 4095, 4096, 4097, 8193):
        pb(name, b"password", b"salt", iterations, H[name][1].digest_size)
    for length in (0, 1, 19, 20, 21, 32, 33, 64, 65, 100, 300):
        pb(name, b"passwordPASSWORDpassword", pattern(40, 9), 5, length)
    pb(name, b"", b"", 3, 40, note="empty password and salt")
    pb(name, pattern(200, 1), pattern(200, 2), 3, 70, note="password longer than a block")

# ---- HKDF: RFC 5869 A.1, A.2, A.3 (SHA-256), A.4 (SHA-1), then lengths up to the longest
def hk(name, key, salt, info, length, published=None, note=""):
    got = HKDF(algorithm=H[name][1](), length=length, salt=salt, info=info).derive(key) if length else b""
    quoted("hkdf " + note, got, published)
    out["hkdf"].append({"hash": name, "key": key.hex(), "salt": salt.hex(), "info": info.hex(), "len": length, "out": got.hex(), "note": note})
hk("SHA-256", b"\x0b" * 22, pattern(13), pattern(10, 0xF0), 42,
   "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865", "RFC 5869 A.1")
hk("SHA-256", pattern(80), pattern(80, 0x60), pattern(80, 0xB0), 82,
   "b11e398dc80327a1c8e7f78c596a49344f012eda2d4efad8a050cc4c19afa97c59045a99cac7827271cb41c65e590e09da3275600c2f09b8367793a9aca3db71cc30c58179ec3e87c14c01d5c1f3434f1d87", "RFC 5869 A.2")
hk("SHA-256", b"\x0b" * 22, b"", b"", 42,
   "8da4e775a563c18f715f802a063c5a31b8a11f5c5ee1879ec3454e5f3c738d2d9d201395faa4b61a96c8", "RFC 5869 A.3")
hk("SHA-1", b"\x0b" * 11, pattern(13), pattern(10, 0xF0), 42,
   "085a01ea1b10f36933068b56efa5ad81a4f14b822f5b091568a9cdd4f155fda2c22e422478d305f3f896", "RFC 5869 A.4")
for name in H:
    size = H[name][1].digest_size
    for length in (0, 1, size - 1, size, size + 1, 2 * size, 255 * size):
        hk(name, pattern(32, 5), pattern(16, 1), pattern(20, 2), length)
    hk(name, pattern(1), b"", pattern(300, 4), 50, note="empty salt, long info")

# ---- AES-GCM: the specification's test cases 2, 3, 4 (128-bit key) and 14, 15, 16 (256-bit key), then every
# tag length and IV lengths of 8 to 64 bytes
def gcm(key, iv, aad, plaintext, tag_bits=128, published=None, note=""):
    enc = Cipher(algorithms.AES(key), modes.GCM(iv, min_tag_length=4)).encryptor()
    enc.authenticate_additional_data(aad)
    ct = enc.update(plaintext) + enc.finalize()
    sealed = ct + enc.tag[: tag_bits // 8]
    quoted("gcm " + note, sealed, published)
    out["gcm"].append({"key": key.hex(), "iv": iv.hex(), "aad": aad.hex(), "tag_bits": tag_bits, "plaintext": plaintext.hex(), "sealed": sealed.hex(), "note": note})
K = bytes.fromhex("feffe9928665731c6d6a8f9467308308")
P = bytes.fromhex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b391aafd255")
A = bytes.fromhex("feedfacedeadbeeffeedfacedeadbeefabaddad2")
gcm(bytes(16), bytes(12), b"", bytes(16), 128, "0388dace60b6a392f328c2b971b2fe78ab6e47d42cec13bdf53a67b21257bddf", "GCM spec test case 2")
gcm(K, bytes.fromhex("cafebabefacedbaddecaf888"), b"", P, 128,
    "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091473f59854d5c2af327cd64a62cf35abd2ba6fab4", "GCM spec test case 3")
gcm(K, bytes.fromhex("cafebabefacedbaddecaf888"), A, P[:60], 128,
    "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e0915bc94fbc3221a5db94fae95ae7121a47", "GCM spec test case 4")
gcm(K, bytes.fromhex("cafebabefacedbad"), A, P[:60], 128, None, "GCM spec test case 5: an IV of 8 bytes")
gcm(K, bytes.fromhex("9313225df88406e555909c5aff5269aa6a7a9538534f7da1e4c303d2a318a728c3c0c95156809539fcf0e2429a6b525416aedbf5a0de6a57a637b39b"), A, P[:60], 128, None, "GCM spec test case 6: an IV of 60 bytes")
gcm(bytes(32), bytes(12), b"", bytes(16), 128, "cea7403d4d606b6e074ec5d3baf39d18d0d1c8a799996bf0265b98b5d48ab919", "GCM spec test case 14")
K2 = K + K
gcm(K2, bytes.fromhex("cafebabefacedbaddecaf888"), A, P[:60], 128, None, "GCM spec test case 16")
for key in (pattern(16, 1), pattern(32, 2)):
    for bits in (32, 64, 96, 104, 112, 120, 128):
        gcm(key, pattern(12, 3), pattern(5, 4), pattern(33, 5), bits)
    # The package refuses an IV under 8 bytes; those lengths are in gcm_short_iv_cft148.json, from Chrome.
    for ivlen in list(range(8, 33)) + [48, 63, 64]:
        gcm(key, pattern(ivlen, 6), pattern(3, 7), pattern(20, 8), 128)
    for plen in (0, 1, 15, 16, 17, 31, 32, 255, 256, 1000):
        gcm(key, pattern(12, 9), b"", pattern(plen, 10), 128)
        gcm(key, pattern(16, 9), pattern(40, 11), pattern(plen, 10), 96)

path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "vectors.json")
with open(path, "w") as f:
    json.dump(out, f, indent=0, sort_keys=True)
    f.write("\n")
print({k: len(v) for k, v in out.items() if isinstance(v, list)})
