// Non-BMP text before a definition changes the offset measured in UTF-16.
let marker = '🌊';
function outer /* keep */(x) {
    return function nested( y ) { /* body */ return x + y; };
}
const arrow = ( x /* a */ ) => (x + 1);
const object = {
    ['m' + marker](x) {return x},
    get size() { return 3; },
    set size(n) {},
    async work(x) { return x; }
};
class Example {
    constructor( x ) { this.x = x; }
    static hello( ) { return 1; }
    method(){ return this.x; }
}
class Empty extends Example {}
function* generator(x) { yield x; }
async function task() { return 1; }
const later = async (x) => x;
let get = Object.getOwnPropertyDescriptor(object,'size');
let values = [outer, outer(1), arrow, object['m'+marker], get.get, get.set, object.work,
              Example, Example.hello, Example.prototype.method, Empty, generator, task, later,
              function () { return '🌊'; }, class { value(){} }, x=>x, outer.bind(null), Array];
Object.defineProperty(outer, 'name', {value:'renamed'});
for (let f of values) print(JSON.stringify(Function.prototype.toString.call(f)));
print((function() { return 1; }).toString().length > 0);
