namespace Actual {
    export function run(value: number): number { return seen * 10 + value; }
}
type Supplier = typeof Actual;
const key = "run";
type Key = typeof key;
let seen = 0;
function nextKey(): Key { seen = seen * 10 + 1; return key; }
function argument(): number { seen = seen * 10 + 2; return 3; }
namespace ThroughReceiver {
    declare const Actual: Supplier;
    export function testReceiver(): number {
        seen = 0;
        return Actual[nextKey()](argument());
    }
}
namespace ThroughKey {
    declare const key: Key;
    export function testKey(): number {
        seen = 0;
        return Actual[key](argument());
    }
}
export function computed(): number { return ThroughReceiver.testReceiver(); }
export function keyOnly(): number { return ThroughKey.testKey(); }
export function computedControl(): number {
    seen = 0;
    nextKey();
    return Actual.run(argument());
}
export function keyOnlyControl(): number {
    seen = 0;
    return Actual.run(argument());
}
