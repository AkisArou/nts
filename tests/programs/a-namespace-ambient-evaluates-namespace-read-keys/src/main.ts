import * as Actual from "./supplier.ts";
type Supplier = typeof Actual;
const key = "value";
type Key = typeof key;
let seen = 0;
function nextKey(): Key { seen++; return key; }
namespace ThroughReceiver {
    declare const Actual: Supplier;
    export function runReceiver(): number {
        seen = 0;
        return Actual[nextKey()] * 10 + seen;
    }
}
namespace ThroughKey {
    declare const key: Key;
    export function runKey(): number { return Actual[key]; }
}
export function computed(): number { return ThroughReceiver.runReceiver(); }
export function keyOnly(): number { return ThroughKey.runKey(); }
export function computedControl(): number {
    seen = 0;
    nextKey();
    return Actual.value * 10 + seen;
}
export function keyOnlyControl(): number { return Actual.value; }
