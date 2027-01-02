// crypto.subtle beyond digest (Web Cryptography API): importKey, exportKey, generateKey, sign, verify,
// encrypt, decrypt, deriveBits and deriveKey for HMAC, AES-GCM, PBKDF2 and HKDF, and CryptoKey.
//
// This is the page side: it reads the arguments as Web IDL does, with Chrome 148's errors and texts
// (docs/diagnostics/2027-01-02/subtle_crypto/), and hands the work to crypto_host.rs. A key is a number
// here; its bytes, what it may do and whether it may leave are the host's, and the host decides from its
// own record. Bytes cross in the runtime's byte stash, copied when the call is made.
//
// A result is a task: the host's threads end the work, and `__rk.cryptoPump` takes what has ended at the
// top of the tree's timer turn, in the order it ended, as BroadcastChannel's messages come.
//
// A document that is no secure context (http: on a host that is not the machine itself) has no
// `crypto.subtle`, `crypto.randomUUID`, `SubtleCrypto` or `CryptoKey`, as in Chrome; `__rk.cryptoGate`
// is called when the document's address is set.
//
// Stated limits: wrapKey and unwrapKey are refused (NotSupportedError); the spki and pkcs8 formats have
// no algorithm here; a CryptoKey can not be cloned or posted; a worker has digest only.
(function (g) {
    var keyOp = g.__rustkit_subtle_key, startOp = g.__rustkit_subtle_start, pollOp = g.__rustkit_subtle_poll;
    // Captured once; page script does not get the bridge.
    delete g.__rustkit_subtle_key; delete g.__rustkit_subtle_start; delete g.__rustkit_subtle_poll;
    var SubtleCrypto = g.SubtleCrypto, Crypto = g.Crypto;
    if (typeof keyOp !== 'function' || typeof SubtleCrypto !== 'function' || typeof Crypto !== 'function') return;
    var stashBytes = __rk.stashBytes, takeBytes = __rk.takeBytes, later = __rk.queueTask;
    if (typeof stashBytes !== 'function' || typeof takeBytes !== 'function' || typeof later !== 'function') return;

    // The built-ins used here, held from install: page script that replaces them later does not reach a key's record.
    var uncurry = Function.prototype.bind.bind(Function.prototype.call);
    var stateOf = uncurry(WeakMap.prototype.get), setState = uncurry(WeakMap.prototype.set), hasState = uncurry(WeakMap.prototype.has);
    var jsonParse = JSON.parse, jsonStringify = JSON.stringify, isArray = Array.isArray, isView = ArrayBuffer.isView;
    var objToString = uncurry(Object.prototype.toString), defineProperty = Object.defineProperty, objCreate = Object.create;
    var PromiseCtor = g.Promise, TypeErr = g.TypeError, U8 = g.Uint8Array, DOMExc = g.DOMException, NumberOf = g.Number, StringOf = g.String;
    var upper = uncurry(String.prototype.toUpperCase), charCodeAt = uncurry(String.prototype.charCodeAt), fromCharCode = String.fromCharCode;
    var keys = new WeakMap();

    function domError(name, message) { return new DOMExc(message, name); }
    function prefix(method) { return "Failed to execute '" + method + "' on 'SubtleCrypto': "; }
    function isBuffer(v) { return v !== null && typeof v === 'object' && (isView(v) || objToString(v) === '[object ArrayBuffer]'); }

    var USAGES = ['encrypt', 'decrypt', 'sign', 'verify', 'deriveKey', 'deriveBits', 'wrapKey', 'unwrapKey'];
    var HASHES = ['SHA-1', 'SHA-256', 'SHA-384', 'SHA-512'];
    // What each algorithm does here.
    var OPS = {
        'HMAC': ['importKey', 'exportKey', 'generateKey', 'sign', 'verify', 'get key length'],
        'AES-GCM': ['importKey', 'exportKey', 'generateKey', 'encrypt', 'decrypt', 'get key length'],
        'PBKDF2': ['importKey', 'deriveBits', 'deriveKey', 'get key length'],
        'HKDF': ['importKey', 'deriveBits', 'deriveKey', 'get key length'],
        'SHA-1': ['digest'], 'SHA-256': ['digest'], 'SHA-384': ['digest'], 'SHA-512': ['digest']
    };
    function canonical(name) {
        var wanted = upper(name);
        for (var known in OPS) if (known === wanted) return known;
        return null;
    }
    // An `AlgorithmIdentifier`'s name, as written in the registry.
    function nameOf(alg, method, where) {
        // Anything that is no object is read as a name (a number, null); an object gives its `name`.
        var name = alg !== null && (typeof alg === 'object' || typeof alg === 'function') ? (alg.name != null ? StringOf(alg.name) : null) : StringOf(alg);
        if (name === null) throw new TypeErr(prefix(method) + where + 'Algorithm: name: Missing or not a string');
        var known = canonical(name);
        if (known === null) throw domError('NotSupportedError', prefix(method) + where + 'Algorithm: Unrecognized name');
        return known;
    }
    function hashOf(alg, method, dictionary) {
        var hash = alg.hash;
        if (hash == null || (typeof hash !== 'string' && typeof hash !== 'object')) {
            throw new TypeErr(prefix(method) + dictionary + ': hash: Missing or not an AlgorithmIdentifier');
        }
        var name = nameOf(hash, method, dictionary + ': hash: ');
        for (var i = 0; i < HASHES.length; i++) if (HASHES[i] === name) return name;
        throw domError('NotSupportedError', prefix(method) + dictionary + ': hash: Algorithm: Unrecognized name');
    }
    // An `[EnforceRange] unsigned long` member: undefined when absent and not required.
    function longOf(alg, member, method, dictionary, required, max) {
        var v = alg[member];
        if (v === undefined) {
            if (required) throw new TypeErr(prefix(method) + dictionary + ': ' + member + ': Missing required property');
            return undefined;
        }
        var n = NumberOf(v);
        if (n !== n) throw new TypeErr(prefix(method) + dictionary + ': ' + member + ': Is not a number');
        if (!(n >= 0 && n <= max)) throw new TypeErr(prefix(method) + dictionary + ': ' + member + ': Outside of numeric range');
        return n - n % 1;
    }
    function bufferOf(alg, member, method, dictionary, required) {
        var v = alg[member];
        if (v === undefined) {
            if (required) throw new TypeErr(prefix(method) + dictionary + ': ' + member + ': Missing required property');
            return null;
        }
        if (!isBuffer(v)) throw new TypeErr(prefix(method) + dictionary + ': ' + member + ': Not a BufferSource');
        return v;
    }
    // "Normalize an algorithm" for operation `op`: the name and the members the operation reads. Buffers are
    // kept as given and stashed when the host is called.
    function normalize(alg, op, method) {
        var name = nameOf(alg, method, ''), does = OPS[name], ok = false;
        for (var i = 0; i < does.length; i++) if (does[i] === op) ok = true;
        if (!ok) throw domError('NotSupportedError', prefix(method) + name + ': Unsupported operation: ' + (op === 'get key length' ? method : op));
        var out = objCreate(null), o = typeof alg === 'object' && alg !== null ? alg : objCreate(null);
        out.name = name;
        if (name === 'HMAC' && (op === 'importKey' || op === 'generateKey' || op === 'get key length')) {
            var dictionary = op === 'generateKey' ? 'HmacKeyGenParams' : 'HmacImportParams';
            out.hash = hashOf(o, method, dictionary);
            out.length = longOf(o, 'length', method, dictionary, false, 4294967295);
        } else if (name === 'AES-GCM' && op === 'generateKey') {
            out.length = longOf(o, 'length', method, 'AesKeyGenParams', true, 65535);
        } else if (name === 'AES-GCM' && op === 'get key length') {
            out.length = longOf(o, 'length', method, 'AesDerivedKeyParams', true, 65535);
        } else if (name === 'AES-GCM' && (op === 'encrypt' || op === 'decrypt')) {
            out.iv = bufferOf(o, 'iv', method, 'AeadParams', true);
            out.additionalData = bufferOf(o, 'additionalData', method, 'AeadParams', false);
            out.tagLength = longOf(o, 'tagLength', method, 'AeadParams', false, 255);
        } else if (name === 'PBKDF2' && (op === 'deriveBits' || op === 'deriveKey')) {
            out.salt = bufferOf(o, 'salt', method, 'Pbkdf2Params', true);
            out.iterations = longOf(o, 'iterations', method, 'Pbkdf2Params', true, 4294967295);
            out.hash = hashOf(o, method, 'Pbkdf2Params');
        } else if (name === 'HKDF' && (op === 'deriveBits' || op === 'deriveKey')) {
            out.hash = hashOf(o, method, 'HkdfParams');
            out.salt = bufferOf(o, 'salt', method, 'HkdfParams', true);
            out.info = bufferOf(o, 'info', method, 'HkdfParams', true);
        }
        return out;
    }

    function needs(args, count, method) {
        if (args.length < count) {
            throw new TypeErr(prefix(method) + count + ' argument' + (count === 1 ? '' : 's') + ' required, but only ' + args.length + ' present.');
        }
    }
    function usageMask(list, method) {
        var mask = 0;
        if (list === null || typeof list !== 'object') throw new TypeErr(prefix(method) + 'The provided value cannot be converted to a sequence.');
        for (var i = 0, n = list.length >>> 0; i < n; i++) {
            var word = StringOf(list[i]), bit = 0;
            for (var j = 0; j < USAGES.length; j++) if (USAGES[j] === word) bit = 1 << j;
            if (!bit) throw new TypeErr(prefix(method) + 'Invalid keyUsages argument');
            mask |= bit;
        }
        return mask;
    }
    function usageNames(mask) {
        var out = [];
        for (var j = 0; j < USAGES.length; j++) if (mask & (1 << j)) out[out.length] = USAGES[j];
        return out;
    }
    function formatOf(format, method) {
        format = StringOf(format);
        if (format !== 'raw' && format !== 'jwk' && format !== 'spki' && format !== 'pkcs8') {
            throw new TypeErr(prefix(method) + 'Invalid keyFormat argument: ' + format);
        }
        return format;
    }
    function keyArg(key, method, position) {
        if (key === null || typeof key !== 'object' || !hasState(keys, key)) {
            throw new TypeErr(prefix(method) + 'parameter ' + position + " is not of type 'CryptoKey'.");
        }
        return stateOf(keys, key);
    }
    function dataArg(data, method) {
        if (!isBuffer(data)) throw new TypeErr(prefix(method) + "The provided value is not of type '(ArrayBuffer or ArrayBufferView)'.");
        return data;
    }
    // The bytes of a buffer source, left for the host: a number, or null for none (a detached buffer has none).
    function stash(buffer) {
        if (buffer === null || buffer === undefined || buffer.byteLength === 0) return null;
        var key = stashBytes(buffer);
        return typeof key === 'number' ? key : null;
    }
    function hostError(e) { return e[0] === 'TypeError' ? new TypeErr(e[1]) : domError(e[0], e[1]); }

    // ---- CryptoKey
    function CryptoKey() { throw new TypeErr("Failed to construct 'CryptoKey': Illegal constructor"); }
    var keyProto = objCreate(Object.prototype);
    function keyGetter(name, read) {
        defineProperty(keyProto, name, {
            get: function () {
                if (this === null || typeof this !== 'object' || !hasState(keys, this)) throw new TypeErr('Illegal invocation');
                return read(stateOf(keys, this));
            },
            enumerable: true, configurable: true
        });
    }
    keyGetter('type', function () { return 'secret'; });
    keyGetter('extractable', function (st) { return st.extractable; });
    keyGetter('algorithm', function (st) {
        // A new object each time, as in Chrome.
        var out = { name: st.name };
        if (st.name === 'HMAC') { out.hash = { name: st.hash }; out.length = st.length; }
        if (st.name === 'AES-GCM') out.length = st.length;
        return out;
    });
    keyGetter('usages', function (st) { return usageNames(st.usages); });
    defineProperty(keyProto, 'constructor', { value: CryptoKey, writable: true, configurable: true, enumerable: false });
    defineProperty(keyProto, Symbol.toStringTag, { value: 'CryptoKey', configurable: true });
    defineProperty(CryptoKey, 'prototype', { value: keyProto, writable: false, configurable: false, enumerable: false });
    // The key the host made (`made`: its number, length and usages) for algorithm `alg`.
    function newKey(made, alg, extractable) {
        var key = objCreate(keyProto), st = objCreate(null);
        st.h = made.h; st.name = alg.name; st.hash = alg.hash; st.length = made.len; st.usages = made.usages; st.extractable = extractable;
        setState(keys, key, st);
        return key;
    }
    function hostAlg(alg) {
        var out = { name: alg.name };
        if (alg.hash !== undefined) out.hash = alg.hash;
        if (alg.length !== undefined) out.length = alg.length;
        return out;
    }

    // ---- JWK (oct keys)
    var B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';
    function base64url(bytes) {
        var out = '';
        for (var i = 0; i < bytes.length; i += 3) {
            var a = bytes[i], b = i + 1 < bytes.length ? bytes[i + 1] : 0, c = i + 2 < bytes.length ? bytes[i + 2] : 0;
            out += B64[a >> 2] + B64[((a & 3) << 4) | (b >> 4)];
            if (i + 1 < bytes.length) out += B64[((b & 15) << 2) | (c >> 6)];
            if (i + 2 < bytes.length) out += B64[c & 63];
        }
        return out;
    }
    function unbase64url(text) {
        if (text.length % 4 === 1) return null;
        var out = new U8((text.length * 3) >> 2), bits = 0, have = 0, at = 0;
        for (var i = 0; i < text.length; i++) {
            var c = charCodeAt(text, i);
            var v = c >= 65 && c <= 90 ? c - 65 : c >= 97 && c <= 122 ? c - 71 : c >= 48 && c <= 57 ? c + 4 : c === 45 ? 62 : c === 95 ? 63 : -1;
            if (v < 0) return null;
            bits = (bits << 6) | v; have += 6;
            if (have >= 8) { have -= 8; out[at++] = (bits >> have) & 255; }
        }
        return out;
    }
    var JWK_SIG = 4 | 8, JWK_ENC = 1 | 2 | 64 | 128 | 16 | 32;
    function jwkHmacAlg(hash) { return 'HS' + (hash === 'SHA-1' ? '1' : hash.slice(4)); }
    // The bytes of an `oct` JWK for `alg`, checked in Chrome's order.
    function jwkBytes(jwk, alg, extractable, mask) {
        function inconsistent(member) {
            return domError('DataError', 'The JWK "' + member + '" member was inconsistent with that specified by the Web Crypto call. The JWK usage must be a superset of those requested');
        }
        // The members are read as a dictionary's are: what is there is its text.
        if (jwk.kty === undefined) throw domError('DataError', 'The required JWK member "kty" was missing');
        if (StringOf(jwk.kty) !== 'oct') throw domError('DataError', 'The JWK "kty" member was not "oct"');
        if (jwk.ext === false && extractable) {
            throw domError('DataError', 'The "ext" member of the JWK dictionary is inconsistent what that specified by the Web Crypto call');
        }
        if (jwk.key_ops !== undefined) {
            var ops = 0;
            for (var i = 0, n = jwk.key_ops.length >>> 0; i < n; i++) {
                var word = StringOf(jwk.key_ops[i]);
                for (var j = 0; j < USAGES.length; j++) {
                    if (USAGES[j] !== word) continue;
                    if (ops & (1 << j)) throw domError('DataError', 'The "key_ops" member of the JWK dictionary contains duplicate usages.');
                    ops |= 1 << j;
                }
            }
            if ((ops & mask) !== mask) throw inconsistent('key_ops');
        }
        if (jwk.use !== undefined) {
            var use = StringOf(jwk.use);
            if (use !== 'enc' && use !== 'sig') throw domError('DataError', 'The JWK "use" member could not be parsed');
            if (((use === 'enc' ? JWK_ENC : JWK_SIG) & mask) !== mask) throw inconsistent('use');
        }
        if (jwk.k === undefined) throw domError('DataError', 'The required JWK member "k" was missing');
        var bytes = unbase64url(StringOf(jwk.k));
        if (bytes === null) throw domError('DataError', 'The JWK member "k" could not be base64url decoded or contained padding');
        var named = jwk.alg === undefined ? undefined : StringOf(jwk.alg);
        if (alg.name === 'HMAC' && named !== undefined && named !== jwkHmacAlg(alg.hash)) {
            throw domError('DataError', 'The JWK "alg" member was inconsistent with that specified by the Web Crypto call');
        }
        if (alg.name === 'AES-GCM' && named !== undefined) {
            var bits = named === 'A128GCM' ? 128 : named === 'A192GCM' ? 192 : named === 'A256GCM' ? 256 : 0;
            if (!bits) throw domError('DataError', 'The JWK "alg" member was inconsistent with that specified by the Web Crypto call');
            if (bytes.length * 8 !== bits) throw domError('DataError', 'The JWK "k" member did not include the right length of key data for the given algorithm.');
        }
        return bytes;
    }

    // ---- the host
    function hostKey(op, params, stashed) {
        var answer = jsonParse(keyOp(op, jsonStringify(params), stashed === null || stashed === undefined ? -1 : stashed));
        if (answer.e) throw hostError(answer.e);
        return answer;
    }
    var waiting = objCreate(null);
    // Starts work on the host's threads; the promise settles when the pump brings its result. `asKey`: the
    // algorithm and extractable of the key the result becomes.
    function start(op, params, asKey) {
        var answer = jsonParse(startOp(op, jsonStringify(params)));
        if (answer.e) throw hostError(answer.e);
        return new PromiseCtor(function (resolve, reject) {
            var w = objCreate(null);
            w.resolve = resolve; w.reject = reject; w.asKey = asKey;
            waiting[answer.id] = w;
        });
    }
    function settle(item) {
        var w = waiting[item[0]];
        if (!w) return;
        delete waiting[item[0]];
        var kind = item[1];
        if (kind === 'b') w.resolve(item[2]);
        else if (kind === 't' || kind === 'f') w.resolve(kind === 't');
        else if (kind === 'k') w.resolve(newKey(item[2], w.asKey.alg, w.asKey.extractable));
        else w.reject(hostError([item[2], item[3]]));
    }
    // Takes what the host's threads ended and queues one task each, behind the tasks already queued.
    __rk.cryptoPump = function () {
        var raw = pollOp();
        if (raw === '[]') return 0;
        var items = null;
        try { items = jsonParse(raw); } catch (_) {}
        if (!isArray(items)) return 0;
        for (var i = 0; i < items.length; i++) {
            // The bytes are taken now, so that nothing stays in the stash for a promise nobody holds.
            if (items[i][1] === 'b') items[i][2] = takeBytes(items[i][2]) || new ArrayBuffer(0);
            later(settle, items[i]);
        }
        return items.length;
    };

    // ---- the methods. Each answers with a promise; what is wrong with a call rejects it.
    var proto = SubtleCrypto.prototype, digest = proto.digest, subtle = g.crypto && g.crypto.subtle;
    var apply = uncurry(Function.prototype.apply);
    function method(name, count, body) {
        var f = function () {
            try {
                if (this !== subtle) throw new TypeErr(prefix(name) + 'Illegal invocation');
                needs(arguments, count, name);
                return PromiseCtor.resolve(apply(body, this, arguments));
            } catch (err) {
                return PromiseCtor.reject(err);
            }
        };
        defineProperty(f, 'length', { value: count, configurable: true });
        defineProperty(f, 'name', { value: name, configurable: true });
        return f;
    }
    var impl = objCreate(null);
    impl.importKey = method('importKey', 5, function (format, keyData, algorithm, extractable, keyUsages) {
        // The union: a buffer, or anything else read as a JsonWebKey dictionary (null and undefined are an
        // empty one; a string or a number is neither).
        if (keyData !== null && keyData !== undefined && typeof keyData !== 'object' && typeof keyData !== 'function') {
            throw new TypeErr(prefix('importKey') + "The provided value is not of type '(ArrayBuffer or ArrayBufferView or JsonWebKey)'.");
        }
        if (keyData === null || keyData === undefined) keyData = objCreate(null);
        if (!isBuffer(keyData) && keyData.key_ops !== undefined && (keyData.key_ops === null || typeof keyData.key_ops !== 'object')) {
            throw new TypeErr(prefix('importKey') + "Failed to read the 'key_ops' property from 'JsonWebKey': The provided value cannot be converted to a sequence.");
        }
        format = formatOf(format, 'importKey');
        var mask = usageMask(keyUsages, 'importKey');
        extractable = !!extractable;
        if (format === 'jwk' && isBuffer(keyData)) throw new TypeErr(prefix('importKey') + 'Key data must be an object for JWK import');
        if (format !== 'jwk' && !isBuffer(keyData)) throw new TypeErr(prefix('importKey') + 'Key data must be a BufferSource for non-JWK formats');
        var alg = normalize(algorithm, 'importKey', 'importKey');
        if (format === 'spki' || format === 'pkcs8' || (format === 'jwk' && (alg.name === 'PBKDF2' || alg.name === 'HKDF'))) {
            throw domError('NotSupportedError', 'Unsupported import key format for algorithm');
        }
        var bytes = format === 'jwk' ? jwkBytes(keyData, alg, extractable, mask) : keyData;
        var made = hostKey('import', { alg: hostAlg(alg), extractable: extractable, usages: mask }, stash(bytes));
        return newKey(made, alg, extractable);
    });
    impl.exportKey = method('exportKey', 2, function (format, key) {
        var st = keyArg(key, 'exportKey', 2);
        format = formatOf(format, 'exportKey');
        if (format === 'spki' || format === 'pkcs8') throw domError('NotSupportedError', 'Unsupported export key format for algorithm');
        var answer = jsonParse(keyOp('export', jsonStringify({ h: st.h }), -1));
        if (answer.e) throw domError(answer.e[0], prefix('exportKey') + answer.e[1]);
        var raw = takeBytes(answer.b) || new ArrayBuffer(0);
        if (format === 'raw') return raw;
        var jwk = { alg: st.name === 'HMAC' ? jwkHmacAlg(st.hash) : 'A' + st.length + 'GCM', ext: st.extractable };
        jwk.k = base64url(new U8(raw)); jwk.key_ops = usageNames(st.usages); jwk.kty = 'oct';
        return jwk;
    });
    impl.generateKey = method('generateKey', 3, function (algorithm, extractable, keyUsages) {
        var mask = usageMask(keyUsages, 'generateKey');
        var alg = normalize(algorithm, 'generateKey', 'generateKey');
        extractable = !!extractable;
        return newKey(hostKey('generate', { alg: hostAlg(alg), extractable: extractable, usages: mask }, null), alg, extractable);
    });
    impl.sign = method('sign', 3, function (algorithm, key, data) {
        var st = keyArg(key, 'sign', 2);
        dataArg(data, 'sign');
        var alg = normalize(algorithm, 'sign', 'sign');
        return start('sign', { alg: { name: alg.name }, h: st.h, data: stash(data) });
    });
    impl.verify = method('verify', 4, function (algorithm, key, signature, data) {
        var st = keyArg(key, 'verify', 2);
        dataArg(signature, 'verify'); dataArg(data, 'verify');
        var alg = normalize(algorithm, 'verify', 'verify');
        return start('verify', { alg: { name: alg.name }, h: st.h, data: stash(data), sig: stash(signature) });
    });
    function cipher(op) {
        return method(op, 3, function (algorithm, key, data) {
            var st = keyArg(key, op, 2);
            dataArg(data, op);
            var alg = normalize(algorithm, op, op);
            var params = { name: alg.name };
            if (alg.tagLength !== undefined) params.tagLength = alg.tagLength;
            return start(op, { alg: params, h: st.h, data: stash(data), iv: stash(alg.iv), aad: stash(alg.additionalData) });
        });
    }
    impl.encrypt = cipher('encrypt');
    impl.decrypt = cipher('decrypt');
    function deriveParams(alg) {
        var out = { name: alg.name, hash: alg.hash };
        if (alg.iterations !== undefined) out.iterations = alg.iterations;
        return out;
    }
    impl.deriveBits = method('deriveBits', 2, function (algorithm, baseKey, length) {
        var st = keyArg(baseKey, 'deriveBits', 2);
        var alg = normalize(algorithm, 'deriveBits', 'deriveBits');
        var params = { alg: deriveParams(alg), h: st.h };
        // An `unsigned long` that is not range-checked: it wraps, and what is no number is 0.
        if (length !== undefined && length !== null) params.length = NumberOf(length) >>> 0;
        params.salt = stash(alg.salt); params.info = stash(alg.info);
        return start('deriveBits', params);
    });
    impl.deriveKey = method('deriveKey', 5, function (algorithm, baseKey, derivedKeyType, extractable, keyUsages) {
        var st = keyArg(baseKey, 'deriveKey', 2);
        var mask = usageMask(keyUsages, 'deriveKey');
        var alg = normalize(algorithm, 'deriveKey', 'deriveKey');
        // The key is made as importKey makes one of the bits; its length is read after.
        normalize(derivedKeyType, 'importKey', 'deriveKey');
        var made = normalize(derivedKeyType, 'get key length', 'deriveKey');
        extractable = !!extractable;
        var params = { alg: deriveParams(alg), h: st.h, derived: hostAlg(made), extractable: extractable, usages: mask };
        params.salt = stash(alg.salt); params.info = stash(alg.info);
        return start('deriveKey', params, { alg: made, extractable: extractable });
    });
    impl.wrapKey = method('wrapKey', 4, function () {
        throw domError('NotSupportedError', prefix('wrapKey') + 'wrapKey is not done by this engine');
    });
    impl.unwrapKey = method('unwrapKey', 7, function () {
        throw domError('NotSupportedError', prefix('unwrapKey') + 'unwrapKey is not done by this engine');
    });

    // The prototype's members in Chrome's order, `constructor` last.
    delete proto.digest; delete proto.constructor;
    // digest stays the function web_crypto.js made (it is called many times with little data, and a second
    // function around it is paid on every call). It asks here for the checks, in Chrome's order, when it
    // meets an algorithm it has not read before or a call that is not the plain one.
    var setDigestCheck = g.__rustkit_digest_check;
    delete g.__rustkit_digest_check;
    if (typeof setDigestCheck === 'function') {
        setDigestCheck(function (self, args) {
            if (self !== subtle) throw new TypeErr(prefix('digest') + 'Illegal invocation');
            needs(args, 2, 'digest');
            dataArg(args[1], 'digest');
            return normalize(args[0], 'digest', 'digest').name;
        });
    }
    impl.digest = digest;
    var ORDER = ['decrypt', 'deriveBits', 'deriveKey', 'digest', 'encrypt', 'exportKey', 'generateKey', 'importKey', 'sign', 'unwrapKey', 'verify', 'wrapKey'];
    for (var i = 0; i < ORDER.length; i++) {
        defineProperty(proto, ORDER[i], { value: impl[ORDER[i]], writable: true, enumerable: true, configurable: true });
    }
    defineProperty(proto, 'constructor', { value: SubtleCrypto, writable: true, configurable: true, enumerable: false });
    defineProperty(g, 'CryptoKey', { value: CryptoKey, writable: true, configurable: true, enumerable: false });

    // What a document that is no secure context does not have. Put back if the same realm's next address is one.
    var getOwn = Object.getOwnPropertyDescriptor;
    var held = { subtle: getOwn(Crypto.prototype, 'subtle'), randomUUID: getOwn(Crypto.prototype, 'randomUUID') };
    var hidden = false;
    __rk.cryptoGate = function () {
        var p = g.location && g.location.protocol, h = g.location && g.location.hostname;
        var insecure = p === 'http:' && !(h === 'localhost' || h === '127.0.0.1' || h === '[::1]');
        if (insecure === hidden) return;
        hidden = insecure;
        if (insecure) {
            delete Crypto.prototype.subtle; delete Crypto.prototype.randomUUID;
            delete g.SubtleCrypto; delete g.CryptoKey;
        } else {
            if (held.subtle) defineProperty(Crypto.prototype, 'subtle', held.subtle);
            if (held.randomUUID) defineProperty(Crypto.prototype, 'randomUUID', held.randomUUID);
            defineProperty(g, 'SubtleCrypto', { value: SubtleCrypto, writable: true, configurable: true, enumerable: false });
            defineProperty(g, 'CryptoKey', { value: CryptoKey, writable: true, configurable: true, enumerable: false });
        }
    };
})(globalThis);
