// Trusted Types (TRUSTED-TYPES): window.trustedTypes, TrustedTypePolicyFactory, TrustedTypePolicy,
// TrustedHTML, TrustedScript and TrustedScriptURL, as a page sees them when no CSP enforces them
// (no `require-trusted-types-for`): policies are created and used, sinks take a trusted object through its
// string value, and no sink refuses a string. Pages (YouTube's Closure code among them) take their
// sanitising branch by `typeof trustedTypes`, so a missing API changed what they rendered.
//
// What the page gets is Chrome 148's (docs/diagnostics/2026-12-16/trusted-types-cft148.json, Chrome for
// Testing 148.0.7778.216; web_trusted_types_tests.rs compares every case).
//
// Not here: enforcement (the `require-trusted-types-for` and `trusted-types` CSP directives, the default
// policy being called by a sink), the TrustedTypeMapping objects `getTypeMapping` returns for the HTML
// namespace (it answers null), and the interfaces in workers.
(function () {
    var g = globalThis;
    var HTML = 'TrustedHTML', SCRIPT = 'TrustedScript', URL_TYPE = 'TrustedScriptURL';
    var SVG_NS = 'http://www.w3.org/2000/svg';
    var XLINK_NS = 'http://www.w3.org/1999/xlink';
    var HTML_NS = 'http://www.w3.org/1999/xhtml';

    // The strings and the options live outside the objects: a page sees no own property on either.
    var values = new WeakMap();
    var options = new WeakMap();
    var minting = null;

    function illegal(name) {
        return new TypeError("Failed to construct '" + name + "': Illegal constructor");
    }
    function defineTrusted(name) {
        var C = {
            [name]: function () {
                if (minting !== C) { throw illegal(name); }
            }
        }[name];
        var proto = C.prototype;
        Object.defineProperty(proto, 'toString', {
            value: function toString() { return read(this, C, 'toString'); },
            writable: true, enumerable: true, configurable: true
        });
        Object.defineProperty(proto, 'toJSON', {
            value: function toJSON() { return read(this, C, 'toJSON'); },
            writable: true, enumerable: true, configurable: true
        });
        Object.defineProperty(proto, Symbol.toStringTag, { value: name, configurable: true });
        Object.defineProperty(g, name, { value: C, writable: true, enumerable: false, configurable: true });
        return C;
    }
    function read(self, C, method) {
        if (!values.has(self) || !(self instanceof C)) {
            throw new TypeError("Failed to execute '" + method + "' on '" + C.name + "': Illegal invocation");
        }
        return values.get(self);
    }
    var TrustedHTMLClass = defineTrusted(HTML);
    var TrustedScriptClass = defineTrusted(SCRIPT);
    // `eval` runs a TrustedScript as its string (Boa patch `trusted-script-eval` reads this key). Chrome shows no
    // such key; a page that forges it only makes `eval` run that object's string, which `eval(string)` could do.
    Object.defineProperty(TrustedScriptClass.prototype, Symbol.for('rustkit.trustedScriptText'), {
        get: function () { return values.has(this) ? values.get(this) : undefined; },
        enumerable: false, configurable: true
    });
    var TrustedScriptURLClass = defineTrusted(URL_TYPE);
    var classes = {};
    classes[HTML] = TrustedHTMLClass;
    classes[SCRIPT] = TrustedScriptClass;
    classes[URL_TYPE] = TrustedScriptURLClass;

    function mint(type, text) {
        var C = classes[type];
        minting = C;
        try {
            var value = new C();
            values.set(value, text);
            return value;
        } finally {
            minting = null;
        }
    }

    // ---- the policy ----
    function Policy() { throw illegal('TrustedTypePolicy'); }
    var making = false;
    var PolicyClass = {
        TrustedTypePolicy: function TrustedTypePolicy() {
            if (!making) { throw illegal('TrustedTypePolicy'); }
        }
    }.TrustedTypePolicy;
    function create(self, method, type, input, rest) {
        var opts = options.get(self);
        if (!opts) {
            throw new TypeError("Failed to execute '" + method + "' on 'TrustedTypePolicy': Illegal invocation");
        }
        var callback = opts[method];
        if (typeof callback !== 'function') {
            throw new TypeError("Failed to execute '" + method + "' on 'TrustedTypePolicy': Policy's TrustedType "
                + type.slice(7) + " creation callback is not defined.");
        }
        var args = [String(input)];
        for (var i = 0; i < rest.length; i++) { args.push(rest[i]); }
        var out = callback.apply(undefined, args);
        return mint(type, out === null || out === undefined ? '' : String(out));
    }
    Object.defineProperty(PolicyClass.prototype, 'name', {
        get: function () {
            var opts = options.get(this);
            if (!opts) { throw new TypeError("Illegal invocation"); }
            return opts.name;
        },
        enumerable: true, configurable: true
    });
    [['createHTML', HTML], ['createScript', SCRIPT], ['createScriptURL', URL_TYPE]].forEach(function (pair) {
        var method = pair[0], type = pair[1];
        var fn = {
            [method]: function (input) {
                return create(this, method, type, input, Array.prototype.slice.call(arguments, 1));
            }
        }[method];
        Object.defineProperty(PolicyClass.prototype, method, {
            value: fn, writable: true, enumerable: true, configurable: true
        });
    });
    Object.defineProperty(PolicyClass.prototype, Symbol.toStringTag, {
        value: 'TrustedTypePolicy', configurable: true
    });

    // ---- the factory ----
    var defaultPolicy = null;
    var emptyHTML = null, emptyScript = null;
    var FactoryClass = {
        TrustedTypePolicyFactory: function TrustedTypePolicyFactory() { throw illegal('TrustedTypePolicyFactory'); }
    }.TrustedTypePolicyFactory;
    var factoryProto = FactoryClass.prototype;
    function define(name, fn) {
        Object.defineProperty(factoryProto, name, { value: fn, writable: true, enumerable: true, configurable: true });
    }
    function accessor(name, get) {
        Object.defineProperty(factoryProto, name, { get: get, enumerable: true, configurable: true });
    }
    define('createPolicy', function createPolicy(name) {
        var given = arguments.length > 1 ? arguments[1] : undefined;
        if (given !== undefined && given !== null && typeof given !== 'object' && typeof given !== 'function') {
            throw new TypeError("Failed to execute 'createPolicy' on 'TrustedTypePolicyFactory': "
                + "The provided value is not of type 'TrustedTypePolicyOptions'.");
        }
        var kept = { name: String(name) };
        ['createHTML', 'createScript', 'createScriptURL'].forEach(function (key) {
            var callback = given === undefined || given === null ? undefined : given[key];
            if (callback !== undefined && callback !== null && typeof callback !== 'function') {
                throw new TypeError("Failed to execute 'createPolicy' on 'TrustedTypePolicyFactory': "
                    + "The provided callback is not a function.");
            }
            kept[key] = callback === null ? undefined : callback;
        });
        if (kept.name === 'default' && defaultPolicy !== null) {
            throw new TypeError("Failed to execute 'createPolicy' on 'TrustedTypePolicyFactory': "
                + "Policy with name \"default\" already exists.");
        }
        making = true;
        var policy;
        try { policy = new PolicyClass(); } finally { making = false; }
        options.set(policy, kept);
        if (kept.name === 'default') { defaultPolicy = policy; }
        return policy;
    });
    function isType(type) {
        var C = classes[type];
        return function (value) {
            return typeof value === 'object' && value !== null && values.has(value) && value instanceof C;
        };
    }
    define('isHTML', { isHTML: isType(HTML) }.isHTML);
    define('isScript', { isScript: isType(SCRIPT) }.isScript);
    define('isScriptURL', { isScriptURL: isType(URL_TYPE) }.isScriptURL);
    accessor('emptyHTML', function () { return emptyHTML || (emptyHTML = mint(HTML, '')); });
    accessor('emptyScript', function () { return emptyScript || (emptyScript = mint(SCRIPT, '')); });
    accessor('defaultPolicy', function () { return defaultPolicy; });

    // The default sinks (https://w3c.github.io/trusted-types/dist/spec/#integrations): tag names compare
    // lower-cased, attribute names lower-cased, property names exactly.
    function lower(v) { return String(v).toLowerCase(); }
    function ns(v) { return v === undefined || v === null ? '' : String(v); }
    define('getAttributeType', function getAttributeType(tagName, attribute) {
        var tag = lower(tagName), attr = lower(attribute);
        var elementNs = ns(arguments[2]), attrNs = ns(arguments[3]);
        if (elementNs === '' || elementNs === HTML_NS) {
            if (attrNs === '' && attr.indexOf('on') === 0) { return SCRIPT; }
            if (attrNs === '') {
                if (tag === 'iframe' && attr === 'srcdoc') { return HTML; }
                if (tag === 'script' && attr === 'src') { return URL_TYPE; }
                if (tag === 'embed' && attr === 'src') { return URL_TYPE; }
                if (tag === 'object' && (attr === 'data' || attr === 'codebase')) { return URL_TYPE; }
            }
        } else if (elementNs === SVG_NS) {
            if (attrNs === '' && attr.indexOf('on') === 0) { return SCRIPT; }
            if (tag === 'script' && attr === 'href' && (attrNs === '' || attrNs === XLINK_NS)) { return URL_TYPE; }
        }
        return null;
    });
    define('getPropertyType', function getPropertyType(tagName, property) {
        var tag = lower(tagName), prop = String(property);
        var elementNs = ns(arguments[2]);
        if (elementNs !== '' && elementNs !== HTML_NS) { return null; }
        if (prop === 'innerHTML' || prop === 'outerHTML') { return HTML; }
        if (tag === 'iframe' && prop === 'srcdoc') { return HTML; }
        if (tag === 'script') {
            if (prop === 'text' || prop === 'innerText' || prop === 'textContent') { return SCRIPT; }
            if (prop === 'src') { return URL_TYPE; }
        }
        if (tag === 'embed' && prop === 'src') { return URL_TYPE; }
        if (tag === 'object' && prop === 'data') { return URL_TYPE; }
        return null;
    });
    define('getTypeMapping', function getTypeMapping() { return null; });
    Object.defineProperty(factoryProto, Symbol.toStringTag, { value: 'TrustedTypePolicyFactory', configurable: true });

    var factory = Object.create(factoryProto);
    function expose(name, value) {
        Object.defineProperty(g, name, { value: value, writable: true, enumerable: false, configurable: true });
    }
    expose('TrustedTypePolicyFactory', FactoryClass);
    expose('TrustedTypePolicy', PolicyClass);
    Object.defineProperty(g, 'trustedTypes', {
        get: function () { return factory; }, enumerable: true, configurable: true
    });
})();
