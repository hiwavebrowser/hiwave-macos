class Parent {
    constructor() { this.busy = false; }
}
class Child extends Parent {
    constructor(...args) {
        super(...args);
        this.activate = async () => {
            print('receiver', typeof this);
            if (!this.busy) {
                this.busy = true;
                await 0;
                this.busy = false;
                return 'finished';
            }
            return 'busy';
        };
    }
}
const child = new Child();
const fn = child.activate;
const reject = e => print('rejected', e.name);
fn().then(print, reject);
child.activate().then(print, reject);
