class Base {
    constructor(value) { this.value = value; }
    read() { return this.value; }
}
class Derived extends Base {
    constructor(...args) {
        const early = async () => this.value;
        super(...args);
        this.early = early;
        this.run = async () => {
            print('start', this.value);
            await 0;
            print('resume', this.value);
            return this.value;
        };
    }
    loader() { return async () => super.read(); }
}
const instance = new Derived(42);
const detached = instance.run;
const failed = e => print('error', e.name);
detached.call({value: 7}).then(v => print('done', v), failed);
instance.early().then(v => print('early', v), failed);
instance.loader()().then(v => print('super', v), failed);
