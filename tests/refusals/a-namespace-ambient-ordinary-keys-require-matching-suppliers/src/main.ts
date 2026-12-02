// expect: a read of ambient `key` declared as `"n"` whose runtime supplier has type `number`
// expect: a read of ambient `bufferOption` declared as `"maxByteLength"` whose runtime supplier has type `number`
// expect: a read of ambient `errorOption` declared as `"cause"` whose runtime supplier has type `number`
const key: number = 4;
const bufferOption: number = 4;
const errorOption: number = 4;
const receiver = { n: 37 };
class Counter { n(): number { return 37; } }
class BaseAccessor {
    value = 37;
    get n(): number { return this.value; }
    set n(value: number) { this.value = value; }
    get key(): number { return 9; }
    set key(value: number) { this.value = value; }
}
enum Choice { n = 37 }
function effect(): number { return 1; }

namespace Trial {
    declare const key: "n";
    declare const bufferOption: "maxByteLength";
    declare const errorOption: "cause";
    class DerivedAccessor extends BaseAccessor {
        read(): number { return super[key]; }
        write(): void { super[key] = 9; }
    }
    export function readKey(): number { return receiver[key]; }
    export function writeKey(): number {
        const target = { n: 37 };
        target[key] = 9;
        return target.n;
    }
    export function callKey(): number { return new Counter()[key](); }
    export function nestedKey(): number { return receiver[(effect(), key)]; }
    export function membershipKey(): boolean { return key in receiver; }
    export function ownKey(): boolean { return Object.hasOwn(receiver, key) && receiver.hasOwnProperty(key); }
    export function enumKey(): number { return Choice[key]; }
    export function bindingKey(): number {
        const { [key]: value } = receiver;
        return value;
    }
    export function assignmentKey(): number {
        let value: number;
        ({ [key]: value } = receiver);
        return value;
    }
    export function bufferOptionKey(): boolean {
        return new ArrayBuffer(4, { [bufferOption]: 16 }).resizable;
    }
    export function errorOptionKey(): number {
        const error = new Error("x", { [errorOption]: 16 });
        return Number(error.cause ?? 0);
    }
    export function superGetterKey(): number { return new DerivedAccessor().read(); }
    export function superSetterKey(): number {
        const target = new DerivedAccessor();
        target.write();
        return target.value;
    }
}

export function read(): number { return Trial.readKey(); }
export function write(): number { return Trial.writeKey(); }
export function call(): number { return Trial.callKey(); }
export function nested(): number { return Trial.nestedKey(); }
export function membership(): boolean { return Trial.membershipKey(); }
export function own(): boolean { return Trial.ownKey(); }
export function enumeration(): number { return Trial.enumKey(); }
export function binding(): number { return Trial.bindingKey(); }
export function assignment(): number { return Trial.assignmentKey(); }
export function bufferOptionRead(): boolean { return Trial.bufferOptionKey(); }
export function errorOptionRead(): number { return Trial.errorOptionKey(); }
export function superGetter(): number { return Trial.superGetterKey(); }
export function superSetter(): number { return Trial.superSetterKey(); }
export function control(): number { return receiver.n + new Counter().n(); }
