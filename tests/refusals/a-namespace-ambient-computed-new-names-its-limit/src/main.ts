// expect: a computed constructor
namespace Actual {
    export class C { value(): number { return 7; } }
    export function make(): C { return new C(); }
}
type Supplier = typeof Actual;
const key = "C";
type Key = typeof key;
let seen = 0;
function nextKey(): Key { seen++; return key; }
namespace ThroughReceiver {
    declare const Actual: Supplier;
    export function runReceiver(): number {
        seen = 0;
        return new Actual[nextKey()]().value() * 10 + seen;
    }
}
namespace ThroughKey {
    declare const key: Key;
    export function runKey(): number { return new Actual[key]().value(); }
}
export function computed(): number { return ThroughReceiver.runReceiver(); }
export function keyOnly(): number { return ThroughKey.runKey(); }
export function control(): number {
    seen = 0;
    nextKey();
    return Actual.make().value() * 10 + seen;
}
