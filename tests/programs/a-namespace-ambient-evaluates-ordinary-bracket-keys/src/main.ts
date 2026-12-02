const key = "n";
type Key = typeof key;
const bufferOption = "maxByteLength";
const errorOption = "cause";
let order = 0;
function mark(value: number): number { order = order * 10 + value; return value; }

function receiver(): { n: number } {
    mark(1);
    return { n: 37 };
}
class Counter {
    n(value: number): number { return value * 1000 + order; }
}
function methodReceiver(): Counter { mark(1); return new Counter(); }
function maybeReceiver(present: boolean): { n: number } | undefined {
    mark(1);
    return present ? { n: 37 } : undefined;
}
enum Choice { n = 37 }
interface WithMethod { n(): number }
function reflectedReceiver(): WithMethod { return { n: (): number => 37 }; }
class Static {
    static n(value: number): number { return value * 1000 + order; }
}
class BaseAccessor {
    value = 37;
    get n(): number { return this.value; }
    set n(value: number) { this.value = value; }
}

namespace Trial {
    declare const key: Key;
    declare const bufferOption: "maxByteLength";
    declare const errorOption: "cause";
    class DerivedAccessor extends BaseAccessor {
        read(): number { return super[(mark(2), key)]; }
        write(): void { super[(mark(2), key)] = mark(3); }
    }
    class DerivedMethod extends Counter {
        run(): number { return super[(mark(2), key)](mark(3)); }
    }
    export function readKey(): number {
        order = 0;
        return receiver()[(mark(2), key)] * 100 + order;
    }
    export function writeKey(): number {
        order = 0;
        const target = receiver();
        target[(mark(2), key)] = mark(3);
        return target.n * 1000 + order;
    }
    export function callKey(): number {
        order = 0;
        return methodReceiver()[(mark(2), key)](mark(3));
    }
    export function optionalKey(present: boolean): number {
        order = 0;
        const result = maybeReceiver(present)?.[(mark(2), key)] ?? 0;
        return result * 100 + order;
    }
    export function membershipKey(): number {
        order = 0;
        const result = (mark(2), key) in receiver();
        return Number(result) * 100 + order;
    }
    export function ownKey(): number {
        order = 0;
        const target = receiver();
        const own = Object.hasOwn(target, (mark(2), key));
        const method = target.hasOwnProperty((mark(3), key));
        return Number(own && method) * 1000 + order;
    }
    export function reflectedKey(): number {
        order = 0;
        const target = reflectedReceiver();
        const kind = typeof target[(mark(2), key)];
        return Number(kind === "function") * 100 + order;
    }
    export function enumKey(): number {
        order = 0;
        return Choice[(mark(2), key)] * 100 + order;
    }
    export function literalKey(): number {
        order = 0;
        const target = { [(mark(2), key)]: mark(3) };
        return target.n * 100 + order;
    }
    export function bindingKey(): number {
        order = 0;
        const { [(mark(2), key)]: value } = receiver();
        return value * 100 + order;
    }
    export function assignmentKey(): number {
        order = 0;
        let value: number;
        ({ [(mark(2), key)]: value } = receiver());
        return value * 100 + order;
    }
    export function bufferOptionKey(): number {
        order = 0;
        const buffer = new ArrayBuffer(4, { [(mark(2), bufferOption)]: (mark(3), 16) });
        return Number(buffer.resizable) * 100 + order;
    }
    export function errorOptionKey(): number {
        order = 0;
        const error = new Error("x", { [(mark(2), errorOption)]: mark(3) });
        return error.message.length * 100 + order;
    }
    export function superGetterKey(): number {
        order = 0;
        return new DerivedAccessor().read() * 100 + order;
    }
    export function superSetterKey(): number {
        order = 0;
        const target = new DerivedAccessor();
        target.write();
        return target.value * 100 + order;
    }
    export function superMethodKey(): number {
        order = 0;
        return new DerivedMethod().run();
    }
}

export function read(): number { return Trial.readKey(); }
export function write(): number { return Trial.writeKey(); }
export function call(): number { return Trial.callKey(); }
export function optional(present: boolean): number { return Trial.optionalKey(present); }
export function membership(): number { return Trial.membershipKey(); }
export function own(): number { return Trial.ownKey(); }
export function reflected(): number { return Trial.reflectedKey(); }
export function enumeration(): number { return Trial.enumKey(); }
export function literal(): number { return Trial.literalKey(); }
export function binding(): number { return Trial.bindingKey(); }
export function assignment(): number { return Trial.assignmentKey(); }
export function bufferOptionEffects(): number { return Trial.bufferOptionKey(); }
export function errorOptionEffects(): number { return Trial.errorOptionKey(); }
export function superGetterEffects(): number { return Trial.superGetterKey(); }
export function superSetterEffects(): number { return Trial.superSetterKey(); }
export function superMethodEffects(): number { return Trial.superMethodKey(); }
export function staticSelection(): number {
    order = 0;
    return Static[(mark(2), key)](mark(3));
}
function readSingletonParameter(name: "n"): number { return receiver()[name]; }
export function singletonParameter(): number { return readSingletonParameter("n"); }

const first = "n" as const;
const second = (first);
export function literalAliasControl(): number {
    order = 0;
    const target = receiver();
    target[second] = 9;
    return target[second] * 100 + methodReceiver()[second](3);
}
