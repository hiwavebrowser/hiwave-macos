// Runs in the page (secure context). Second survey of crypto.subtle in Chrome: key lengths that are no whole bytes,
// derived keys, the members of the parameter dictionaries, JWK members, and what is not there.
(async function () {
  var log = []; window.cryptoLog = log;
  var s = crypto.subtle, enc = new TextEncoder();
  function hex(buf) { return Array.prototype.map.call(new Uint8Array(buf), function (b) { return ('0' + b.toString(16)).slice(-2); }).join(''); }
  function show(v) {
    if (v instanceof ArrayBuffer) return 'ArrayBuffer(' + v.byteLength + ') ' + hex(v).slice(0, 64);
    if (v instanceof CryptoKey) return 'CryptoKey ' + v.type + ' extractable=' + v.extractable + ' alg=' + JSON.stringify(v.algorithm) + ' usages=' + JSON.stringify(v.usages);
    if (v && typeof v === 'object') return JSON.stringify(v);
    return String(v);
  }
  async function t(label, f) {
    console.debug('case ' + label);
    try { log.push(label + ': ' + show(await f())); }
    catch (e) { log.push(label + ': threw ' + (e && e.name) + ' | ' + (e && e.message) + (e instanceof DOMException ? ' [DOMException]' : e instanceof TypeError ? ' [TypeError]' : '')); }
  }
  var raw16 = new Uint8Array(16).fill(1), raw32 = new Uint8Array(32).fill(0xff), data = enc.encode('abc'), salt = enc.encode('salt'), iv = new Uint8Array(12).fill(3);
  var H = { name: 'HMAC', hash: 'SHA-256' };
  function exported(k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' raw ' + hex(r); }); }
  // HMAC keys of a length that is no whole number of bytes
  await t('import hmac length 250 of 256', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256', length: 250 }, true, ['sign']).then(exported); });
  await t('import hmac length 249 of 256', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256', length: 249 }, true, ['sign']).then(exported); });
  await t('import hmac length 248 of 256', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256', length: 248 }, true, ['sign']); });
  await t('import hmac length 256 of 256', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256', length: 256 }, true, ['sign']).then(exported); });
  await t('import hmac length 0', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256', length: 0 }, true, ['sign']); });
  await t('sign with a key of 250 bits', async function () { var k = await s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256', length: 250 }, true, ['sign']); return s.sign('HMAC', k, data); });
  await t('sign with the same bytes, whole', async function () { var k = await s.importKey('raw', raw32, H, true, ['sign']); return s.sign('HMAC', k, data); });
  await t('export jwk of a key of 250 bits', async function () { var k = await s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256', length: 250 }, true, ['sign']); return s.exportKey('jwk', k); });
  await t('generate hmac length 100, low bits of 40 keys', async function () { var seen = 0; for (var i = 0; i < 40; i++) { var k = await s.generateKey({ name: 'HMAC', hash: 'SHA-256', length: 100 }, true, ['sign']); var r = new Uint8Array(await s.exportKey('raw', k)); seen |= r[12] & 0x0f; } return 'bytes 13, low four bits ever set: ' + seen; });
  await t('generate hmac sha-384 default', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-384' }, true, ['sign']).then(function (k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' raw ' + r.byteLength; }); }); });
  await t('generate hmac sha-512 default', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-512' }, true, ['verify']).then(function (k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' raw ' + r.byteLength; }); }); });
  await t('generate hmac, no hash', function () { return s.generateKey({ name: 'HMAC' }, true, ['sign']); });
  await t('generate hmac, bad hash', function () { return s.generateKey({ name: 'HMAC', hash: 'MD5' }, true, ['sign']); });
  await t('generate hmac, bad usage', function () { return s.generateKey(H, true, ['encrypt']); });
  await t('generate hmac, length a string', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-256', length: '128' }, true, ['sign']); });
  await t('generate hmac, length negative', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-256', length: -1 }, true, ['sign']); });
  await t('generate hmac, length not a number', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-256', length: 'x' }, true, ['sign']); });
  await t('generate aes-gcm 128', function () { return s.generateKey({ name: 'AES-GCM', length: 128 }, true, ['encrypt', 'wrapKey']).then(function (k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' raw ' + r.byteLength; }); }); });
  await t('generate aes-gcm, no usages', function () { return s.generateKey({ name: 'AES-GCM', length: 128 }, true, []); });
  await t('generate hkdf', function () { return s.generateKey('HKDF', false, ['deriveBits']); });
  await t('generate sha-256', function () { return s.generateKey('SHA-256', false, ['sign']); });
  await t('generate too few arguments', function () { return s.generateKey(H); });
  // keys
  var hk = await s.importKey('raw', raw32, H, true, ['sign', 'verify']);
  var ak = await s.importKey('raw', raw16, 'AES-GCM', true, ['encrypt', 'decrypt']);
  var pk = await s.importKey('raw', enc.encode('password'), 'PBKDF2', false, ['deriveBits', 'deriveKey']);
  var kk = await s.importKey('raw', raw32, 'HKDF', false, ['deriveBits', 'deriveKey']);
  var P = { name: 'PBKDF2', salt: salt, iterations: 2, hash: 'SHA-256' }, K = { name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-256' };
  // import: the rest of the arguments
  await t('import raw, key data a plain object', function () { return s.importKey('raw', {}, H, true, ['sign']); });
  await t('import raw, key data null', function () { return s.importKey('raw', null, H, true, ['sign']); });
  await t('import, usages not a list', function () { return s.importKey('raw', raw32, H, true, 'sign'); });
  await t('import, usages a number', function () { return s.importKey('raw', raw32, H, true, 5); });
  await t('import, algorithm a number', function () { return s.importKey('raw', raw32, 5, true, ['sign']); });
  await t('import, algorithm null', function () { return s.importKey('raw', raw32, null, true, ['sign']); });
  await t('import, algorithm with no name', function () { return s.importKey('raw', raw32, {}, true, ['sign']); });
  await t('import, bad format and bad usage', function () { return s.importKey('nope', raw32, H, true, ['nonsense']); });
  await t('import, bad usage and unknown algorithm', function () { return s.importKey('raw', raw32, 'NOPE', true, ['nonsense']); });
  await t('import, key data a string and bad format', function () { return s.importKey('nope', 'text', H, true, ['sign']); });
  await t('import sha-256 as a key', function () { return s.importKey('raw', raw32, 'SHA-256', true, ['sign']); });
  await t('import pkcs8 aes', function () { return s.importKey('pkcs8', raw16, 'AES-GCM', true, ['encrypt']); });
  await t('import pbkdf2, no usages', function () { return s.importKey('raw', raw32, 'PBKDF2', false, []); });
  await t('import pbkdf2 jwk', function () { return s.importKey('jwk', { kty: 'oct', k: 'AQEBAQEBAQEBAQEBAQEBAQ' }, 'PBKDF2', false, ['deriveBits']); });
  await t('import aes-gcm, empty key and bad usage', function () { return s.importKey('raw', new Uint8Array(0), 'AES-GCM', true, ['sign']); });
  await t('import pbkdf2, extractable and bad usage', function () { return s.importKey('raw', raw32, 'PBKDF2', true, ['sign']); });
  await t('import extractable as a string', function () { return s.importKey('raw', raw32, H, 'yes', ['sign']); });
  // JWK members
  var k64 = 'AQEBAQEBAQEBAQEBAQEBAQ';
  await t('jwk, no kty', function () { return s.importKey('jwk', { k: k64 }, H, true, ['sign']); });
  await t('jwk, kty a number', function () { return s.importKey('jwk', { kty: 5, k: k64 }, H, true, ['sign']); });
  await t('jwk, k a number', function () { return s.importKey('jwk', { kty: 'oct', k: 5 }, H, true, ['sign']); });
  await t('jwk, k with padding', function () { return s.importKey('jwk', { kty: 'oct', k: k64 + '==' }, H, true, ['sign']); });
  await t('jwk, k empty', function () { return s.importKey('jwk', { kty: 'oct', k: '' }, H, true, ['sign']); });
  await t('jwk, k of one letter', function () { return s.importKey('jwk', { kty: 'oct', k: 'A' }, H, true, ['sign']); });
  await t('jwk, use sig', function () { return s.importKey('jwk', { kty: 'oct', k: k64, use: 'sig' }, H, true, ['sign']); });
  await t('jwk, use another word', function () { return s.importKey('jwk', { kty: 'oct', k: k64, use: 'nope' }, H, true, ['sign']); });
  await t('jwk, use enc for aes', function () { return s.importKey('jwk', { kty: 'oct', k: k64, use: 'enc' }, 'AES-GCM', true, ['encrypt', 'wrapKey']); });
  await t('jwk, key_ops with unknown words', function () { return s.importKey('jwk', { kty: 'oct', k: k64, key_ops: ['sign', 'nope'] }, H, true, ['sign']); });
  await t('jwk, key_ops repeated', function () { return s.importKey('jwk', { kty: 'oct', k: k64, key_ops: ['sign', 'sign'] }, H, true, ['sign']); });
  await t('jwk, key_ops not a list', function () { return s.importKey('jwk', { kty: 'oct', k: k64, key_ops: 'sign' }, H, true, ['sign']); });
  await t('jwk, use and key_ops that disagree', function () { return s.importKey('jwk', { kty: 'oct', k: k64, use: 'enc', key_ops: ['sign'] }, H, true, ['sign']); });
  await t('jwk, ext true asked not extractable', function () { return s.importKey('jwk', { kty: 'oct', k: k64, ext: true }, H, false, ['sign']); });
  await t('jwk, ext false asked not extractable', function () { return s.importKey('jwk', { kty: 'oct', k: k64, ext: false }, H, false, ['sign']); });
  await t('jwk, alg for sha-1', function () { return s.importKey('jwk', { kty: 'oct', k: k64, alg: 'HS1' }, { name: 'HMAC', hash: 'SHA-1' }, true, ['sign']); });
  await t('jwk, alg a number', function () { return s.importKey('jwk', { kty: 'oct', k: k64, alg: 5 }, H, true, ['sign']); });
  await t('jwk aes, alg of no size', function () { return s.importKey('jwk', { kty: 'oct', k: k64, alg: 'HS256' }, 'AES-GCM', true, ['encrypt']); });
  await t('jwk aes 192', function () { return s.importKey('jwk', { kty: 'oct', k: 'AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEB', alg: 'A192GCM' }, 'AES-GCM', true, ['encrypt']); });
  await t('jwk, bad key_ops and wrong kty', function () { return s.importKey('jwk', { kty: 'RSA', k: k64, key_ops: ['verify'] }, H, true, ['sign']); });
  await t('jwk, bad ext and bad use', function () { return s.importKey('jwk', { kty: 'oct', k: k64, ext: false, use: 'enc' }, H, true, ['sign']); });
  await t('jwk, bad use and bad key_ops', function () { return s.importKey('jwk', { kty: 'oct', k: k64, use: 'enc', key_ops: ['verify'] }, H, true, ['sign']); });
  await t('jwk, bad alg and no k', function () { return s.importKey('jwk', { kty: 'oct', alg: 'HS512' }, H, true, ['sign']); });
  await t('export jwk hmac sha-1', async function () { var k = await s.importKey('raw', raw16, { name: 'HMAC', hash: 'SHA-1' }, true, ['verify']); return s.exportKey('jwk', k); });
  await t('export jwk aes 256', async function () { var k = await s.importKey('raw', raw32, 'AES-GCM', true, ['wrapKey', 'unwrapKey', 'decrypt']); return s.exportKey('jwk', k); });
  await t('export, key not a key', function () { return s.exportKey('raw', {}); });
  await t('export too few arguments', function () { return s.exportKey('raw'); });
  await t('export bad format and not a key', function () { return s.exportKey('nope', {}); });
  // encrypt and decrypt: the members
  await t('encrypt, iv a string', function () { return s.encrypt({ name: 'AES-GCM', iv: 'abc' }, ak, data); });
  await t('encrypt, additionalData a string', function () { return s.encrypt({ name: 'AES-GCM', iv: iv, additionalData: 'abc' }, ak, data); });
  await t('encrypt, tagLength 256', function () { return s.encrypt({ name: 'AES-GCM', iv: iv, tagLength: 256 }, ak, data); });
  await t('encrypt, tagLength a string', function () { return s.encrypt({ name: 'AES-GCM', iv: iv, tagLength: '96' }, ak, data); });
  await t('encrypt, tagLength bad and iv empty', function () { return s.encrypt({ name: 'AES-GCM', iv: new Uint8Array(0), tagLength: 8 }, ak, data); });
  await t('encrypt, iv of 65 bytes', function () { return s.encrypt({ name: 'AES-GCM', iv: new Uint8Array(65).fill(3) }, ak, data); });
  await t('encrypt, iv of 1024 bytes', function () { return s.encrypt({ name: 'AES-GCM', iv: new Uint8Array(1024).fill(3) }, ak, data).then(function (b) { return b.byteLength; }); });
  await t('encrypt, key not a key', function () { return s.encrypt({ name: 'AES-GCM', iv: iv }, 5, data); });
  await t('encrypt, data a number', function () { return s.encrypt({ name: 'AES-GCM', iv: iv }, ak, 5); });
  await t('encrypt with hmac algorithm', function () { return s.encrypt('HMAC', ak, data); });
  await t('decrypt, tag of 32 bits', async function () { var c = await s.encrypt({ name: 'AES-GCM', iv: iv, tagLength: 32 }, ak, data); return s.decrypt({ name: 'AES-GCM', iv: iv, tagLength: 32 }, ak, c); });
  await t('decrypt, tag cut to 32 bits read as 128', async function () { var c = await s.encrypt({ name: 'AES-GCM', iv: iv, tagLength: 32 }, ak, data); return s.decrypt({ name: 'AES-GCM', iv: iv }, ak, c); });
  await t('decrypt, empty data', function () { return s.decrypt({ name: 'AES-GCM', iv: iv }, ak, new Uint8Array(0)); });
  await t('verify, signature a string', function () { return s.verify('HMAC', hk, 'abc', data); });
  await t('verify too few arguments', function () { return s.verify('HMAC', hk, data); });
  // derive: the members and the lengths
  await t('pbkdf2, nothing but the name', function () { return s.deriveBits({ name: 'PBKDF2' }, pk, 256); });
  await t('pbkdf2, salt a string', function () { return s.deriveBits({ name: 'PBKDF2', salt: 'salt', iterations: 1, hash: 'SHA-256' }, pk, 256); });
  await t('pbkdf2, iterations negative', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: -1, hash: 'SHA-256' }, pk, 256); });
  await t('pbkdf2, iterations a fraction', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 2.9, hash: 'SHA-256' }, pk, 256); });
  await t('pbkdf2, bad hash', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 1, hash: 'MD5' }, pk, 256); });
  await t('pbkdf2, iterations 0 and length 0', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 0, hash: 'SHA-256' }, pk, 0); });
  await t('pbkdf2, iterations 0 and length not of 8', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 0, hash: 'SHA-256' }, pk, 12); });
  await t('pbkdf2, length a string', function () { return s.deriveBits(P, pk, '256'); });
  // Not asked: deriveBits(P, pk, -8). The length is an unsigned long that wraps (4294967288 bits), and Chrome 148's
  // page ends while it derives them ("THE PAGE CRASHED in the case"). -4294967040 wraps to 256 and is asked instead.
  await t('pbkdf2, length negative that wraps to 256', function () { return s.deriveBits(P, pk, -4294967040); });
  await t('pbkdf2, length a fraction', function () { return s.deriveBits(P, pk, 256.9); });
  await t('pbkdf2, length not a number', function () { return s.deriveBits(P, pk, 'x'); });
  await t('pbkdf2, key not a key', function () { return s.deriveBits(P, {}, 256); });
  await t('pbkdf2 as a string', function () { return s.deriveBits('PBKDF2', pk, 256); });
  await t('deriveBits with hmac key and algorithm', function () { return s.deriveBits('HMAC', hk, 256); });
  await t('deriveBits too few arguments', function () { return s.deriveBits(P); });
  await t('hkdf, nothing but the name', function () { return s.deriveBits({ name: 'HKDF' }, kk, 256); });
  await t('hkdf, length null', function () { return s.deriveBits(K, kk, null); });
  await t('hkdf, no length', function () { return s.deriveBits(K, kk); });
  await t('hkdf, salt a string', function () { return s.deriveBits({ name: 'HKDF', salt: 'salt', info: enc.encode('info'), hash: 'SHA-256' }, kk, 256); });
  await t('hkdf sha-512, the longest', function () { return s.deriveBits({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-512' }, kk, 8 * 255 * 64).then(function (b) { return b.byteLength; }); });
  await t('hkdf sha-512, too long', function () { return s.deriveBits({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-512' }, kk, 8 * 255 * 64 + 8); });
  await t('hkdf sha-1 and sha-384', async function () { var a = await s.deriveBits({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-1' }, kk, 160); var b = await s.deriveBits({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-384' }, kk, 384); return hex(a) + ' ' + hex(b); });
  await t('deriveKey aes 192', function () { return s.deriveKey(P, pk, { name: 'AES-GCM', length: 192 }, true, ['encrypt']); });
  await t('deriveKey aes 100', function () { return s.deriveKey(P, pk, { name: 'AES-GCM', length: 100 }, true, ['encrypt']); });
  await t('deriveKey aes, bad usage', function () { return s.deriveKey(P, pk, { name: 'AES-GCM', length: 128 }, true, ['sign']); });
  await t('deriveKey aes, no usages', function () { return s.deriveKey(P, pk, { name: 'AES-GCM', length: 128 }, true, []); });
  await t('deriveKey hmac length 100', function () { return s.deriveKey(P, pk, { name: 'HMAC', hash: 'SHA-256', length: 100 }, true, ['sign']); });
  await t('deriveKey hmac length 128', function () { return s.deriveKey(P, pk, { name: 'HMAC', hash: 'SHA-256', length: 128 }, true, ['sign']).then(exported); });
  await t('deriveKey hmac length 0', function () { return s.deriveKey(P, pk, { name: 'HMAC', hash: 'SHA-256', length: 0 }, true, ['sign']); });
  await t('deriveKey hmac, no hash', function () { return s.deriveKey(P, pk, { name: 'HMAC' }, true, ['sign']); });
  await t('deriveKey hmac sha-1, default length', function () { return s.deriveKey(P, pk, { name: 'HMAC', hash: 'SHA-1' }, true, ['sign']).then(function (k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' raw ' + r.byteLength; }); }); });
  await t('deriveKey to hkdf', function () { return s.deriveKey(P, pk, 'HKDF', false, ['deriveBits']); });
  await t('deriveKey to pbkdf2', function () { return s.deriveKey(K, kk, 'PBKDF2', false, ['deriveBits']); });
  await t('deriveKey to pbkdf2, extractable', function () { return s.deriveKey(K, kk, 'PBKDF2', true, ['deriveBits']); });
  await t('deriveKey to sha-256', function () { return s.deriveKey(P, pk, 'SHA-256', true, ['sign']); });
  await t('deriveKey to an unknown algorithm', function () { return s.deriveKey(P, pk, 'NOPE', true, ['sign']); });
  await t('deriveKey, hkdf to hmac', function () { return s.deriveKey(K, kk, { name: 'HMAC', hash: 'SHA-256', length: 256 }, true, ['sign', 'verify']).then(exported); });
  await t('deriveKey, key not a key', function () { return s.deriveKey(P, 5, { name: 'AES-GCM', length: 128 }, true, ['encrypt']); });
  await t('deriveKey too few arguments', function () { return s.deriveKey(P, pk); });
  await t('deriveKey, base key of hmac', function () { return s.deriveKey(P, hk, { name: 'AES-GCM', length: 128 }, true, ['encrypt']); });
  // what is there beside
  await t('wrapKey raw with aes-gcm', async function () { var w = await s.importKey('raw', raw16, 'AES-GCM', true, ['wrapKey', 'unwrapKey']); return s.wrapKey('raw', hk, w, { name: 'AES-GCM', iv: iv }).then(function (b) { return b.byteLength; }); });
  await t('wrapKey too few arguments', function () { return s.wrapKey('raw', hk); });
  await t('unwrapKey too few arguments', function () { return s.unwrapKey('raw', data); });
  await t('lengths of the methods', function () { return ['decrypt', 'deriveBits', 'deriveKey', 'digest', 'encrypt', 'exportKey', 'generateKey', 'importKey', 'sign', 'unwrapKey', 'verify', 'wrapKey'].map(function (n) { return n + '=' + s[n].length; }).join(' '); });
  await t('members are enumerable', function () { var d = Object.getOwnPropertyDescriptor(SubtleCrypto.prototype, 'sign'), k = Object.getOwnPropertyDescriptor(CryptoKey.prototype, 'type'); return [d.enumerable, d.writable, d.configurable, k.enumerable, k.configurable, typeof k.get].join(); });
  await t('getter on another object', function () { return Object.getOwnPropertyDescriptor(CryptoKey.prototype, 'type').get.call({}); });
  await t('method on another object', function () { return s.sign.call({}, 'HMAC', hk, data); });
  await t('structuredClone of a key', function () { var c = structuredClone(hk); return (c instanceof CryptoKey) + ' ' + (c !== hk) + ' ' + show(c); });
  await t('a key as JSON', function () { return JSON.stringify(hk) + ' ' + Object.prototype.toString.call(hk) + ' ' + String(CryptoKey).slice(0, 30); });
  await t('crypto members', function () { return Object.getOwnPropertyNames(Crypto.prototype).join(',') + ' | ' + (crypto.subtle === crypto.subtle) + ' | ' + typeof SubtleCrypto + ' ' + typeof CryptoKey; });
  await t('new SubtleCrypto', function () { return new SubtleCrypto(); });
  await t('digest sha-1 384 512', async function () { return [hex(await s.digest('SHA-1', data)).slice(0, 16), hex(await s.digest({ name: 'sha-384' }, data)).slice(0, 16), hex(await s.digest('SHA-512', data)).slice(0, 16)].join(' '); });
  await t('digest, data a string', function () { return s.digest('SHA-256', 'abc'); });
  await t('digest hmac', function () { return s.digest('HMAC', data); });
  await t('digest too few arguments', function () { return s.digest('SHA-256'); });
  window.cryptoDone = true;
})();
