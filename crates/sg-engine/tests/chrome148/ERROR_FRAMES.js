// Chrome's oracle runs the script through indirect eval. Remove the harness location only.
function show(e) {
    for (let line of e.stack.split('\n')) {
        let start = line.indexOf('eval at ');
        let end = line.indexOf(', <anonymous>:');
        print(start >= 0 && end > start ? line.slice(0, start) + line.slice(end + 2) : line);
    }
}
function leaf() {
    return new TypeError('bad');
}
function middle() {
    return leaf();
}
function take(skip) {
    let obj = {name:'Saved', message:'here'};
    Error.captureStackTrace(obj, skip);
    return obj;
}
function via() { return take(take); }
function direct() { return Error('direct'); }
Error.stackTraceLimit = 2;
var e = middle();
Error.stackTraceLimit = 1;
e.name = 'Renamed';
show(e);
e.name = 'Again';
show(e);
show(middle());
show(direct());
show(take());
show(via());
show(take(middle));
function Builder() { this.error = new Error('inside'); }
show(new Builder().error);
function recurse(n) { return n ? recurse(n-1) : new Error(); }
Error.stackTraceLimit = 2.9;
show(recurse(4));
Error.stackTraceLimit = 10;
var o = {}; if (Error.captureStackTrace) Error.captureStackTrace(o); print(typeof o.stack);
Error.stackTraceLimit = 1; print(typeof new Error('m').stack);
Error.stackTraceLimit = 10;
var e = new Error('m'); Error.stackTraceLimit = 0; print(typeof e.stack);
Error.stackTraceLimit = 10;
var e = new Error('m'); print(typeof e.stack);
function wide() { let marker = '🌊🌊'; return new Error(marker); }
Error.stackTraceLimit = 1;
show(wide());
Error.stackTraceLimit = 5;
function nested() {
    return [1].map(function outer() {
        return [2].map(function inner() { return new Error('nested'); })[0];
    })[0];
}
show(nested());
Error.stackTraceLimit = 2;
show(nested());
for (let limit of [0,1,3,4]) {
    Error.stackTraceLimit = limit;
    show(nested());
}
