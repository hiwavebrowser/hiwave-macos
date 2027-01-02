// Runs in the page (secure context). What a page gets that derives a key from a password, seals a text with it and opens it again.
(async function () {
  var log = []; window.cryptoLog = log;
  var s = crypto.subtle, enc = new TextEncoder();
  function hex(buf) { return Array.prototype.map.call(new Uint8Array(buf), function (b) { return ('0' + b.toString(16)).slice(-2); }).join(''); }
  var iv = new Uint8Array(12).fill(3);
  var base = await s.importKey('raw', enc.encode('password'), 'PBKDF2', false, ['deriveKey']);
  var key = await s.deriveKey({ name: 'PBKDF2', salt: enc.encode('salt'), iterations: 200000, hash: 'SHA-256' }, base, { name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
  var sealed = await s.encrypt({ name: 'AES-GCM', iv: iv }, key, enc.encode('abc'));
  var opened = await s.decrypt({ name: 'AES-GCM', iv: iv }, key, sealed);
  log.push(new TextDecoder().decode(opened) + ' ' + hex(sealed));
  window.cryptoDone = true;
})();
