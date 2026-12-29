// The ways pages ask whether this is a touch screen. Chrome for Testing 148.0.7778.216 on a Mac (no touch input)
// answers touch_tests_cft148.txt; node_apis_tests.rs reads the same expression.
(function () {
    var out = [], names = ['ontouchstart', 'ontouchmove', 'ontouchend', 'ontouchcancel'];
    [['window', window], ['document', document], ['html', document.documentElement], ['body', document.body],
     ['div', document.createElement('div')], ['svg', document.createElementNS('http://www.w3.org/2000/svg', 'svg')],
     ['HTMLElement', HTMLElement.prototype], ['Document', Document.prototype]].forEach(function (host) {
        out.push(host[0] + ' ' + names.filter(function (n) { return n in host[1]; }).length);
    });
    try { document.createEvent('TouchEvent'); out.push('createEvent made one'); } catch (e) { out.push('createEvent ' + e.name); }
    out.push('DocumentTouch ' + typeof window.DocumentTouch, 'createTouch ' + ('createTouch' in document),
        'points ' + navigator.maxTouchPoints, 'coarse ' + matchMedia('(any-pointer: coarse)').matches,
        'fine ' + matchMedia('(pointer: fine)').matches, 'hover ' + matchMedia('(hover: hover)').matches);
    // The attribute is still a handler for an event script makes.
    var d = document.createElement('div'), heard = 0;
    window.touched = function () { heard++; };
    d.setAttribute('ontouchstart', 'touched()');
    d.dispatchEvent(new Event('touchstart'));
    out.push('attribute heard ' + heard);
    return out.join('\n');
})()
