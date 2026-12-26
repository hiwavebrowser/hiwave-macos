// Chrome's oracle runs the script through indirect eval. Remove the harness location only.
function show(e) {
    print(e.stack.replace(/eval at [^\n]*, <anonymous>:/g, '<anonymous>:'));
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
let e = middle();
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
