// More reflected attributes: inputMode, enterKeyHint, role and the ARIA
// strings (ARIA §10, HTML §6.8.7), a video's width, height and playsInline,
// and a media element's crossOrigin. The rules for each are pinned by
// reflect_misc_chrome148.json. Evaluated after web_reflect.js.
(function (g) {
    function P(name) { var C = g[name]; return C && C.prototype; }
    function def(proto, name, get, set) {
        if (!proto) return;
        Object.defineProperty(proto, name, { get: get, set: set, configurable: true, enumerable: true });
    }
    function keyword(proto, prop, attr, words) {
        def(proto, prop, function () {
            var v = (this.getAttribute(attr) || '').toLowerCase();
            return words.indexOf(v) >= 0 ? v : '';
        }, function (v) { this.setAttribute(attr, String(v)); });
    }
    var H = P('HTMLElement'), E = P('Element'), V = P('HTMLVideoElement'), M = P('HTMLMediaElement');
    keyword(H, 'inputMode', 'inputmode', ['none', 'text', 'decimal', 'numeric', 'tel', 'search', 'email', 'url']);
    keyword(H, 'enterKeyHint', 'enterkeyhint', ['enter', 'done', 'go', 'next', 'previous', 'search', 'send']);
    // Null when absent; null and undefined remove the attribute.
    function nullable(proto, prop, attr) {
        def(proto, prop, function () { return this.getAttribute(attr); },
            function (v) { if (v === null || v === undefined) this.removeAttribute(attr); else this.setAttribute(attr, String(v)); });
    }
    nullable(E, 'role', 'role');
    ('Atomic AutoComplete Busy BrailleLabel BrailleRoleDescription Checked ColCount ColIndex ColIndexText ColSpan ' +
        'Current Description Disabled Expanded HasPopup Hidden Invalid KeyShortcuts Label Level Live Modal MultiLine ' +
        'MultiSelectable Orientation Placeholder PosInSet Pressed ReadOnly Relevant Required RoleDescription RowCount ' +
        'RowIndex RowIndexText RowSpan Selected SetSize Sort ValueMax ValueMin ValueNow ValueText').split(' ').forEach(function (n) {
        nullable(E, 'aria' + n, 'aria-' + n.toLowerCase());
    });
    ['width', 'height'].forEach(function (n) {
        def(V, n, function () {
            var m = /^[\t\n\f\r ]*\+?([0-9]+)/.exec(this.getAttribute(n) || ''), v = m ? Number(m[1]) : 0;
            return v <= 2147483647 ? v : 0;
        }, function (v) { v = v >>> 0; this.setAttribute(n, String(v > 2147483647 ? 0 : v)); });
    });
    def(V, 'playsInline', function () { return this.hasAttribute('playsinline'); },
        function (v) { this.toggleAttribute('playsinline', !!v); });
    def(M, 'crossOrigin', function () {
        var v = this.getAttribute('crossorigin');
        return v === null ? null : v.toLowerCase() === 'use-credentials' ? 'use-credentials' : 'anonymous';
    }, function (v) { if (v === null || v === undefined) this.removeAttribute('crossorigin'); else this.setAttribute('crossorigin', String(v)); });
})(globalThis);
