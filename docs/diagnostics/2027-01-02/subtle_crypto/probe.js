// Runs in the page (secure context). First survey of crypto.subtle in Chrome: shapes, key objects, error names and texts.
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
    try { log.push(label + ': ' + show(await f())); }
    catch (e) { log.push(label + ': threw ' + (e && e.name) + ' | ' + (e && e.message) + (e instanceof DOMException ? ' [DOMException]' : e instanceof TypeError ? ' [TypeError]' : '')); }
  }
  log.push('secure=' + isSecureContext + ' subtle=' + typeof s + ' proto=' + Object.prototype.toString.call(s));
  log.push('methods: ' + Object.getOwnPropertyNames(SubtleCrypto.prototype).join(','));
  log.push('CryptoKey: ' + Object.getOwnPropertyNames(CryptoKey.prototype).join(','));
  var raw16 = new Uint8Array(16).fill(1), raw32 = new Uint8Array(32).fill(2), data = enc.encode('abc');
  // importKey, shapes
  await t('import hmac raw', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign', 'verify']); });
  await t('import hmac raw, lower case names', function () { return s.importKey('raw', raw32, { name: 'hmac', hash: 'sha-256' }, false, ['sign']); });
  await t('import hmac raw, hash as object, length', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: { name: 'SHA-1' }, length: 100 }, true, ['sign']); });
  await t('import hmac, length too long', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256', length: 300 }, true, ['sign']); });
  await t('import hmac, empty key', function () { return s.importKey('raw', new Uint8Array(0), { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import hmac, no usages', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256' }, true, []); });
  await t('import hmac, bad usage', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256' }, true, ['encrypt']); });
  await t('import hmac, unknown usage word', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256' }, true, ['nonsense']); });
  await t('import hmac, no hash', function () { return s.importKey('raw', raw32, { name: 'HMAC' }, true, ['sign']); });
  await t('import hmac, bad hash', function () { return s.importKey('raw', raw32, { name: 'HMAC', hash: 'MD5' }, true, ['sign']); });
  await t('import unknown algorithm', function () { return s.importKey('raw', raw32, { name: 'NOPE' }, true, ['sign']); });
  await t('import algorithm as string', function () { return s.importKey('raw', raw16, 'AES-GCM', true, ['encrypt']); });
  await t('import bad format', function () { return s.importKey('nope', raw32, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import hmac spki', function () { return s.importKey('spki', raw32, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import key data not a buffer', function () { return s.importKey('raw', 'text', { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import too few arguments', function () { return s.importKey('raw', raw32); });
  await t('import aes-gcm 16', function () { return s.importKey('raw', raw16, { name: 'AES-GCM' }, false, ['encrypt', 'decrypt']); });
  await t('import aes-gcm 24', function () { return s.importKey('raw', new Uint8Array(24), 'AES-GCM', true, ['encrypt']); });
  await t('import aes-gcm 32, usages order and repeats', function () { return s.importKey('raw', raw32, 'AES-GCM', true, ['decrypt', 'encrypt', 'decrypt', 'wrapKey']); });
  await t('import aes-gcm 15 bytes', function () { return s.importKey('raw', new Uint8Array(15), 'AES-GCM', true, ['encrypt']); });
  await t('import aes-gcm, sign usage', function () { return s.importKey('raw', raw16, 'AES-GCM', true, ['sign']); });
  await t('import pbkdf2', function () { return s.importKey('raw', enc.encode('password'), 'PBKDF2', false, ['deriveBits', 'deriveKey']); });
  await t('import pbkdf2 extractable', function () { return s.importKey('raw', enc.encode('password'), 'PBKDF2', true, ['deriveBits']); });
  await t('import pbkdf2, sign usage', function () { return s.importKey('raw', enc.encode('password'), 'PBKDF2', false, ['sign']); });
  await t('import hkdf', function () { return s.importKey('raw', raw32, 'HKDF', false, ['deriveBits', 'deriveKey']); });
  await t('import hkdf extractable', function () { return s.importKey('raw', raw32, 'HKDF', true, ['deriveBits']); });
  await t('import hmac jwk', function () { return s.importKey('jwk', { kty: 'oct', k: 'AQEBAQEBAQEBAQEBAQEBAQ', alg: 'HS256' }, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import hmac jwk, alg of another hash', function () { return s.importKey('jwk', { kty: 'oct', k: 'AQEBAQEBAQEBAQEBAQEBAQ', alg: 'HS512' }, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import hmac jwk, wrong kty', function () { return s.importKey('jwk', { kty: 'RSA', k: 'AQEBAQEBAQEBAQEBAQEBAQ' }, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import hmac jwk, no k', function () { return s.importKey('jwk', { kty: 'oct' }, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import hmac jwk, k not base64url', function () { return s.importKey('jwk', { kty: 'oct', k: '+/==' }, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import hmac jwk, ext false asked extractable', function () { return s.importKey('jwk', { kty: 'oct', k: 'AQEBAQEBAQEBAQEBAQEBAQ', ext: false }, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import hmac jwk, key_ops without the usage', function () { return s.importKey('jwk', { kty: 'oct', k: 'AQEBAQEBAQEBAQEBAQEBAQ', key_ops: ['verify'] }, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import hmac jwk, use enc', function () { return s.importKey('jwk', { kty: 'oct', k: 'AQEBAQEBAQEBAQEBAQEBAQ', use: 'enc' }, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import jwk given a buffer', function () { return s.importKey('jwk', raw32, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign']); });
  await t('import aes jwk', function () { return s.importKey('jwk', { kty: 'oct', k: 'AQEBAQEBAQEBAQEBAQEBAQ', alg: 'A128GCM' }, 'AES-GCM', true, ['encrypt']); });
  await t('import aes jwk, alg of another size', function () { return s.importKey('jwk', { kty: 'oct', k: 'AQEBAQEBAQEBAQEBAQEBAQ', alg: 'A256GCM' }, 'AES-GCM', true, ['encrypt']); });
  // keys to work with
  var hk = await s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256' }, true, ['sign', 'verify']);
  var hkSignOnly = await s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  var ak = await s.importKey('raw', raw16, 'AES-GCM', true, ['encrypt', 'decrypt']);
  var akNo = await s.importKey('raw', raw16, 'AES-GCM', false, ['encrypt']);
  var pk = await s.importKey('raw', enc.encode('password'), 'PBKDF2', false, ['deriveBits', 'deriveKey']);
  var kk = await s.importKey('raw', raw32, 'HKDF', false, ['deriveBits', 'deriveKey']);
  log.push('key props: ' + [Object.prototype.toString.call(hk), Object.keys(hk).join(), hk.algorithm === hk.algorithm, hk.usages === hk.usages, Object.isFrozen(hk.algorithm), JSON.stringify(Object.getOwnPropertyDescriptor(CryptoKey.prototype, 'type') && { set: typeof Object.getOwnPropertyDescriptor(CryptoKey.prototype, 'type').set })].join(' | '));
  await t('new CryptoKey', function () { return new CryptoKey(); });
  // sign / verify
  await t('sign hmac', function () { return s.sign('HMAC', hk, data); });
  await t('sign hmac, algorithm object with other hash', function () { return s.sign({ name: 'HMAC', hash: 'SHA-1' }, hk, data); });
  await t('sign hmac, empty data', function () { return s.sign('HMAC', hk, new Uint8Array(0)); });
  await t('sign with aes key', function () { return s.sign('HMAC', ak, data); });
  await t('sign with verify-only', async function () { var v = await s.importKey('raw', raw32, { name: 'HMAC', hash: 'SHA-256' }, false, ['verify']); return s.sign('HMAC', v, data); });
  await t('sign, key not a key', function () { return s.sign('HMAC', {}, data); });
  await t('sign, data a string', function () { return s.sign('HMAC', hk, 'abc'); });
  await t('sign, algorithm another', function () { return s.sign('AES-GCM', hk, data); });
  var sig = await s.sign('HMAC', hk, data);
  await t('verify hmac', function () { return s.verify('HMAC', hk, sig, data); });
  await t('verify hmac, wrong data', function () { return s.verify('HMAC', hk, sig, enc.encode('abd')); });
  await t('verify hmac, short signature', function () { return s.verify('HMAC', hk, sig.slice(0, 8), data); });
  await t('verify hmac, empty signature', function () { return s.verify('HMAC', hk, new Uint8Array(0), data); });
  await t('verify with sign-only', function () { return s.verify('HMAC', hkSignOnly, sig, data); });
  // export
  await t('export raw hmac', function () { return s.exportKey('raw', hk); });
  await t('export jwk hmac', function () { return s.exportKey('jwk', hk); });
  await t('export jwk aes', function () { return s.exportKey('jwk', ak); });
  await t('export raw, not extractable', function () { return s.exportKey('raw', hkSignOnly); });
  await t('export jwk, not extractable', function () { return s.exportKey('jwk', akNo); });
  await t('export spki hmac', function () { return s.exportKey('spki', hk); });
  await t('export bad format', function () { return s.exportKey('nope', hk); });
  await t('export pbkdf2 key', function () { return s.exportKey('raw', pk); });
  // aes-gcm
  var iv = new Uint8Array(12).fill(3);
  await t('encrypt gcm', function () { return s.encrypt({ name: 'AES-GCM', iv: iv }, ak, data); });
  await t('encrypt gcm, aad', function () { return s.encrypt({ name: 'AES-GCM', iv: iv, additionalData: enc.encode('aad') }, ak, data); });
  await t('encrypt gcm, empty data', function () { return s.encrypt({ name: 'AES-GCM', iv: iv }, ak, new Uint8Array(0)); });
  for (var tl of [32, 64, 96, 104, 112, 120, 128, 0, 8, 100, 136]) {
    await t('encrypt gcm, tagLength ' + tl, (function (tl) { return function () { return s.encrypt({ name: 'AES-GCM', iv: iv, tagLength: tl }, ak, data); }; })(tl));
  }
  for (var il of [0, 1, 8, 16, 32, 64]) {
    await t('encrypt gcm, iv of ' + il + ' bytes', (function (il) { return function () { return s.encrypt({ name: 'AES-GCM', iv: new Uint8Array(il).fill(3) }, ak, data); }; })(il));
  }
  await t('encrypt gcm, no iv', function () { return s.encrypt({ name: 'AES-GCM' }, ak, data); });
  await t('encrypt gcm, algorithm as string', function () { return s.encrypt('AES-GCM', ak, data); });
  await t('encrypt with hmac key', function () { return s.encrypt({ name: 'AES-GCM', iv: iv }, hk, data); });
  await t('decrypt with encrypt-only key', async function () { var c = await s.encrypt({ name: 'AES-GCM', iv: iv }, akNo, data); return s.decrypt({ name: 'AES-GCM', iv: iv }, akNo, c); });
  var ct = await s.encrypt({ name: 'AES-GCM', iv: iv }, ak, data);
  await t('decrypt gcm', function () { return s.decrypt({ name: 'AES-GCM', iv: iv }, ak, ct); });
  await t('decrypt gcm, wrong iv', function () { return s.decrypt({ name: 'AES-GCM', iv: new Uint8Array(12) }, ak, ct); });
  await t('decrypt gcm, changed byte', function () { var c = new Uint8Array(ct.slice(0)); c[0] ^= 1; return s.decrypt({ name: 'AES-GCM', iv: iv }, ak, c); });
  await t('decrypt gcm, shorter than the tag', function () { return s.decrypt({ name: 'AES-GCM', iv: iv }, ak, new Uint8Array(8)); });
  await t('decrypt gcm, missing aad', async function () { var c = await s.encrypt({ name: 'AES-GCM', iv: iv, additionalData: enc.encode('aad') }, ak, data); return s.decrypt({ name: 'AES-GCM', iv: iv }, ak, c); });
  // pbkdf2
  var salt = enc.encode('salt');
  await t('pbkdf2 bits', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 2, hash: 'SHA-256' }, pk, 256); });
  await t('pbkdf2 bits sha-1 160', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 1, hash: 'SHA-1' }, pk, 160); });
  await t('pbkdf2 bits, length 0', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 1, hash: 'SHA-256' }, pk, 0); });
  await t('pbkdf2 bits, length not of 8', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 1, hash: 'SHA-256' }, pk, 12); });
  await t('pbkdf2 bits, length null', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 1, hash: 'SHA-256' }, pk, null); });
  await t('pbkdf2 bits, no length', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 1, hash: 'SHA-256' }, pk); });
  await t('pbkdf2 bits, iterations 0', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 0, hash: 'SHA-256' }, pk, 256); });
  await t('pbkdf2 bits, no iterations', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, hash: 'SHA-256' }, pk, 256); });
  await t('pbkdf2 bits, no salt', function () { return s.deriveBits({ name: 'PBKDF2', iterations: 1, hash: 'SHA-256' }, pk, 256); });
  await t('pbkdf2 bits, empty salt', function () { return s.deriveBits({ name: 'PBKDF2', salt: new Uint8Array(0), iterations: 1, hash: 'SHA-256' }, pk, 256); });
  await t('pbkdf2 bits, no hash', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 1 }, pk, 256); });
  await t('pbkdf2 bits, with hkdf key', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 1, hash: 'SHA-256' }, kk, 256); });
  await t('pbkdf2 bits, long output', function () { return s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 1, hash: 'SHA-256' }, pk, 8 * 100000).then(function (b) { return b.byteLength; }); });
  await t('pbkdf2 deriveKey aes', function () { return s.deriveKey({ name: 'PBKDF2', salt: salt, iterations: 2, hash: 'SHA-256' }, pk, { name: 'AES-GCM', length: 256 }, true, ['encrypt']).then(function (k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' ' + hex(r); }); }); });
  await t('pbkdf2 deriveKey hmac, default length', function () { return s.deriveKey({ name: 'PBKDF2', salt: salt, iterations: 2, hash: 'SHA-256' }, pk, { name: 'HMAC', hash: 'SHA-512' }, true, ['sign']).then(function (k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' ' + r.byteLength; }); }); });
  await t('pbkdf2 deriveKey aes, no length', function () { return s.deriveKey({ name: 'PBKDF2', salt: salt, iterations: 2, hash: 'SHA-256' }, pk, { name: 'AES-GCM' }, true, ['encrypt']); });
  await t('pbkdf2 deriveKey with deriveBits-only key', async function () { var k = await s.importKey('raw', enc.encode('password'), 'PBKDF2', false, ['deriveBits']); return s.deriveKey({ name: 'PBKDF2', salt: salt, iterations: 2, hash: 'SHA-256' }, k, { name: 'AES-GCM', length: 128 }, true, ['encrypt']); });
  // hkdf
  await t('hkdf bits', function () { return s.deriveBits({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-256' }, kk, 256); });
  await t('hkdf bits, empty salt and info', function () { return s.deriveBits({ name: 'HKDF', salt: new Uint8Array(0), info: new Uint8Array(0), hash: 'SHA-256' }, kk, 128); });
  await t('hkdf bits, no info', function () { return s.deriveBits({ name: 'HKDF', salt: salt, hash: 'SHA-256' }, kk, 128); });
  await t('hkdf bits, no salt', function () { return s.deriveBits({ name: 'HKDF', info: enc.encode('info'), hash: 'SHA-256' }, kk, 128); });
  await t('hkdf bits, too long', function () { return s.deriveBits({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-256' }, kk, 8 * 255 * 32 + 8); });
  await t('hkdf bits, the longest', function () { return s.deriveBits({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-256' }, kk, 8 * 255 * 32).then(function (b) { return b.byteLength; }); });
  await t('hkdf bits, length 0', function () { return s.deriveBits({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-256' }, kk, 0); });
  await t('hkdf bits, length not of 8', function () { return s.deriveBits({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-256' }, kk, 100); });
  await t('hkdf deriveKey aes', function () { return s.deriveKey({ name: 'HKDF', salt: salt, info: enc.encode('info'), hash: 'SHA-256' }, kk, { name: 'AES-GCM', length: 128 }, false, ['encrypt', 'decrypt']); });
  // generateKey
  await t('generate hmac', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-256' }, true, ['sign', 'verify']).then(function (k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' raw ' + r.byteLength; }); }); });
  await t('generate hmac sha-1', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-1' }, true, ['sign']).then(function (k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' raw ' + r.byteLength; }); }); });
  await t('generate hmac length 100', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-256', length: 100 }, true, ['sign']).then(function (k) { return s.exportKey('raw', k).then(function (r) { return show(k) + ' raw ' + r.byteLength; }); }); });
  await t('generate hmac length 0', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-256', length: 0 }, true, ['sign']); });
  await t('generate hmac, no usages', function () { return s.generateKey({ name: 'HMAC', hash: 'SHA-256' }, true, []); });
  await t('generate aes-gcm 256', function () { return s.generateKey({ name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']); });
  await t('generate aes-gcm 192', function () { return s.generateKey({ name: 'AES-GCM', length: 192 }, true, ['encrypt']); });
  await t('generate aes-gcm 100', function () { return s.generateKey({ name: 'AES-GCM', length: 100 }, true, ['encrypt']); });
  await t('generate aes-gcm, no length', function () { return s.generateKey({ name: 'AES-GCM' }, true, ['encrypt']); });
  await t('generate pbkdf2', function () { return s.generateKey('PBKDF2', false, ['deriveBits']); });
  // argument conversion and order
  await t('data views: DataView and offset view', async function () { var b = new Uint8Array([9, 9, 97, 98, 99, 9]); var a = await s.sign('HMAC', hk, new DataView(b.buffer, 2, 3)); var c = await s.sign('HMAC', hk, b.subarray(2, 5)); return hex(a) === hex(sig) && hex(c) === hex(sig); });
  await t('buffer changed after the call', async function () { var b = new Uint8Array([97, 98, 99]); var p = s.sign('HMAC', hk, b); b[0] = 0; return hex(await p) === hex(sig); });
  await t('detached buffer', async function () { var b = new Uint8Array([97, 98, 99]); structuredClone(b.buffer, { transfer: [b.buffer] }); return hex(await s.sign('HMAC', hk, b)); });
  await t('digest sha-256', function () { return s.digest('SHA-256', data); });
  await t('digest bad', function () { return s.digest('SHA-3', data); });
  await t('order of settling', async function () { var order = []; var slow = s.deriveBits({ name: 'PBKDF2', salt: salt, iterations: 300000, hash: 'SHA-256' }, pk, 256).then(function () { order.push('slow'); }); var fast = s.digest('SHA-256', data).then(function () { order.push('fast'); }); await Promise.all([slow, fast]); return order.join(); });
  await t('sync throw or rejection', async function () { var threw = 'rejected'; try { var p = s.importKey('nope'); p.catch(function () {}); } catch (e) { threw = 'threw ' + e.name; } return threw; });
  window.cryptoDone = true;
})();
