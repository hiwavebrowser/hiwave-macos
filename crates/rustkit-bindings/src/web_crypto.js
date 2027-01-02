// crypto.getRandomValues / crypto.randomUUID / crypto.subtle.digest (Web Crypto §10, §14).
(function (g) {
    var randomHex = g.__rustkit_random_bytes;
    var subtleDigestHex = g.__rustkit_subtle_digest;
    delete g.__rustkit_random_bytes;
    delete g.__rustkit_subtle_digest;
    if (g.crypto !== undefined) return;

    function domError(message, name) {
        var D = g.DOMException;
        if (typeof D === 'function') return new D(message, name);
        var e = new Error(message); e.name = name; return e;
    }
    function hexToBytes(hex) {
        var n = hex.length >> 1;
        var out = new Uint8Array(n);
        for (var i = 0; i < n; i++) out[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
        return out;
    }
    function bytesToHex(u8) {
        var parts = new Array(u8.length);
        for (var i = 0; i < u8.length; i++) {
            var v = u8[i];
            parts[i] = (v < 16 ? '0' : '') + v.toString(16);
        }
        return parts.join('');
    }
    function randomBytes(n) {
        var hex = randomHex(n);
        if (typeof hex !== 'string') throw domError('The operating system random source could not be read.', 'OperationError');
        return hexToBytes(hex);
    }
    function toBufferSourceBytes(data) {
        if (data instanceof ArrayBuffer) return new Uint8Array(data);
        if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
        return null;
    }
    // The integer typed arrays; floats and DataView are TypeMismatchError.
    var INTEGER = ['Int8Array', 'Uint8Array', 'Uint8ClampedArray', 'Int16Array', 'Uint16Array',
                   'Int32Array', 'Uint32Array', 'BigInt64Array', 'BigUint64Array'];

    function SubtleCrypto() { throw new TypeError("Failed to construct 'SubtleCrypto': Illegal constructor"); }
    // A document's web_subtle.js gives the argument checks (`digestCheck`: the hash's name, or it throws). A
    // string that passed them is kept as the page wrote it, at most 16, so that the plain call (a known
    // name, on crypto.subtle, with its data) reads nothing twice. A worker has no web_subtle.js.
    // The function does not name `arguments`: the engine makes that object on every call of a function
    // that does, and digest is called many times with little data. So data given as `undefined` is
    // answered as data not given (Chrome tells the two apart: web_subtle_tests pins it by name).
    var digestCheck = null, digestNames = Object.create(null), digestNamesKept = 0;
    g.__rustkit_digest_check = function (check) { digestCheck = check; };
    SubtleCrypto.prototype.digest = function digest(algorithm, data) {
        try {
            var algName = typeof algorithm === 'string' ? digestNames[algorithm] : undefined;
            if (algName === undefined || this !== subtle || data === undefined) {
                if (digestCheck !== null) {
                    algName = digestCheck(this, data === undefined ? [algorithm] : [algorithm, data]);
                    if (typeof algorithm === 'string' && digestNamesKept < 16 && digestNames[algorithm] === undefined) {
                        digestNames[algorithm] = algName;
                        digestNamesKept++;
                    }
                } else {
                    algName = typeof algorithm === 'string'
                        ? algorithm
                        : (algorithm && typeof algorithm === 'object' && algorithm.name != null ? String(algorithm.name) : '');
                    if (!algName) {
                        return Promise.reject(new TypeError("Failed to execute 'digest' on 'SubtleCrypto': Algorithm: name: Missing or not a string"));
                    }
                }
            }
            var bytes = toBufferSourceBytes(data);
            if (!bytes) {
                return Promise.reject(new TypeError("Failed to execute 'digest' on 'SubtleCrypto': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'."));
            }
            var hex = typeof subtleDigestHex === 'function' ? subtleDigestHex(algName, bytesToHex(bytes)) : null;
            if (typeof hex !== 'string') {
                return Promise.reject(domError("Failed to execute 'digest' on 'SubtleCrypto': Algorithm: Unrecognized name", 'NotSupportedError'));
            }
            return Promise.resolve(hexToBytes(hex).buffer);
        } catch (err) {
            return Promise.reject(err);
        }
    };
    Object.defineProperty(SubtleCrypto.prototype, Symbol.toStringTag, { value: 'SubtleCrypto', configurable: true });
    var subtle = Object.create(SubtleCrypto.prototype);

    function Crypto() { throw new TypeError('Illegal constructor'); }
    Object.defineProperty(Crypto.prototype, 'subtle', {
        get: function () { return subtle; },
        enumerable: true,
        configurable: true
    });
    Crypto.prototype.getRandomValues = function getRandomValues(array) {
        if (!ArrayBuffer.isView(array)) {
            throw new TypeError("Failed to execute 'getRandomValues' on 'Crypto': parameter 1 is not of type 'ArrayBufferView'.");
        }
        var tag = Object.prototype.toString.call(array).slice(8, -1);
        if (INTEGER.indexOf(tag) < 0) {
            throw domError("Failed to execute 'getRandomValues' on 'Crypto': The provided ArrayBufferView is of type '" + tag + "', which is not an integer array type.", 'TypeMismatchError');
        }
        if (array.byteLength > 65536) {
            throw domError("Failed to execute 'getRandomValues' on 'Crypto': The ArrayBufferView's byte length (" + array.byteLength + ") exceeds the number of bytes of entropy available via this API (65536).", 'QuotaExceededError');
        }
        new Uint8Array(array.buffer, array.byteOffset, array.byteLength).set(randomBytes(array.byteLength));
        return array;
    };
    // RFC 9562 version 4: 122 random bits, version nibble 4, variant 10xx.
    Crypto.prototype.randomUUID = function randomUUID() {
        var b = randomBytes(16), h = '';
        b[6] = (b[6] & 0x0F) | 0x40;
        b[8] = (b[8] & 0x3F) | 0x80;
        for (var i = 0; i < 16; i++) {
            if (i === 4 || i === 6 || i === 8 || i === 10) h += '-';
            h += (b[i] < 16 ? '0' : '') + b[i].toString(16);
        }
        return h;
    };
    Object.defineProperty(Crypto.prototype, Symbol.toStringTag, { value: 'Crypto', configurable: true });

    // The members in Chrome's order: getRandomValues, constructor, subtle, randomUUID.
    (function (p) {
        var order = ['getRandomValues', 'constructor', 'subtle', 'randomUUID'], held = {};
        for (var i = 0; i < order.length; i++) { held[order[i]] = Object.getOwnPropertyDescriptor(p, order[i]); delete p[order[i]]; }
        for (var j = 0; j < order.length; j++) Object.defineProperty(p, order[j], held[order[j]]);
    })(Crypto.prototype);

    var crypto = Object.create(Crypto.prototype);
    Object.defineProperty(g, 'SubtleCrypto', { value: SubtleCrypto, writable: true, configurable: true, enumerable: false });
    Object.defineProperty(g, 'Crypto', { value: Crypto, writable: true, configurable: true, enumerable: false });
    Object.defineProperty(g, 'crypto', { value: crypto, writable: true, configurable: true, enumerable: true });
})(globalThis);
